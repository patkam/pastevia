package main

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"net/netip"
	"sync"
	"sync/atomic"
	"time"
)

const alpn = "pastevia-relay/1"

var errBadCert = errors.New("client certificate must be one ECDSA P-256 certificate")

type session struct {
	id       deviceID
	peers    map[deviceID]struct{}
	link     link
	out      chan []byte
	done     chan struct{}
	once     sync.Once
	why      string
	maxBytes int
	queued   atomic.Int64
	room     *room
	fails    int
}

func (s *session) allows(other deviceID) bool {
	_, ok := s.peers[other]
	return ok
}

func (s *session) close(why string) {
	s.once.Do(func() {
		s.why = why
		close(s.done)
		_ = s.link.close()
	})
}

func (s *session) offer(frame []byte) bool {
	n := int64(len(frame))
	if s.queued.Add(n) > int64(s.maxBytes) {
		s.queued.Add(-n)
		return false
	}
	select {
	case s.out <- frame:
		return true
	default:
		s.queued.Add(-n)
		return false
	}
}

func (s *session) reply(frame []byte) {
	if !s.offer(frame) {
		s.close("busy")
	}
}

const (
	minAcceptDelay = 5 * time.Millisecond
	maxAcceptDelay = time.Second
)

type Server struct {
	cfg    *tls.Config
	lim    Limits
	log    *slog.Logger
	allow  map[deviceID]struct{}
	pin    string
	mu     sync.Mutex
	routes map[deviceID]*session
	rooms  map[string]*room
	conns  map[net.Conn]struct{}
	perIP  map[string]int
	perNet map[string]int
	ln     net.Listener
	webs   []*http.Server
	closed bool
	wg     sync.WaitGroup
}

func NewServer(cert tls.Certificate, lim Limits, log *slog.Logger) *Server {
	return &Server{
		cfg: &tls.Config{
			Certificates:           []tls.Certificate{cert},
			MinVersion:             tls.VersionTLS13,
			NextProtos:             []string{alpn},
			ClientAuth:             tls.RequireAnyClientCert,
			SessionTicketsDisabled: true,
			VerifyPeerCertificate:  verifyDeviceCert,
		},
		lim:    lim,
		pin:    certPin(cert),
		log:    log,
		routes: map[deviceID]*session{},
		rooms:  map[string]*room{},
		conns:  map[net.Conn]struct{}{},
		perIP:  map[string]int{},
		perNet: map[string]int{},
	}
}

func verifyDeviceCert(raw [][]byte, _ [][]*x509.Certificate) error {
	if len(raw) != 1 {
		return errBadCert
	}
	cert, err := x509.ParseCertificate(raw[0])
	if err != nil {
		return errBadCert
	}
	key, ok := cert.PublicKey.(*ecdsa.PublicKey)
	if !ok || key.Curve != elliptic.P256() {
		return errBadCert
	}
	return nil
}

func (s *Server) Serve(ln net.Listener) error {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return net.ErrClosed
	}
	s.ln = ln
	s.mu.Unlock()
	s.log.Info("listening", "addr", ln.Addr().String(), "pin", s.pin)
	var delay time.Duration
	for {
		raw, err := ln.Accept()
		if passing(err) {
			delay = min(max(2*delay, minAcceptDelay), maxAcceptDelay)
			s.log.Info("rejected", "reason", "accept")
			time.Sleep(delay)
			continue
		}
		if err != nil {
			_ = s.Close()
			s.wg.Wait()
			return err
		}
		delay = 0
		if why := s.track(raw); why != "" {
			_ = raw.Close()
			s.log.Info("rejected", "reason", why)
			continue
		}
		s.wg.Add(1)
		go func() {
			defer s.wg.Done()
			defer s.untrack(raw)
			s.handle(raw)
		}()
	}
}

func passing(err error) bool {
	var ne interface{ Temporary() bool }
	return errors.As(err, &ne) && ne.Temporary()
}

var nat64 = netip.MustParsePrefix("64:ff9b::/96")

func sourceIP(c net.Conn) (string, string) {
	host, _, err := net.SplitHostPort(c.RemoteAddr().String())
	if err != nil {
		return c.RemoteAddr().String(), ""
	}
	ip, err := netip.ParseAddr(host)
	if err != nil {
		return host, ""
	}
	ip = ip.Unmap().WithZone("")
	if nat64.Contains(ip) {
		full := ip.As16()
		ip = netip.AddrFrom4([4]byte(full[12:]))
	}
	if ip.Is4() {
		return ip.String(), ""
	}
	return netip.PrefixFrom(ip, 64).Masked().String(), netip.PrefixFrom(ip, 48).Masked().String()
}

func (l Limits) maxPerNet() int {
	return max(l.MaxConns/4, l.MaxPerIP)
}

func (s *Server) track(c net.Conn) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	ip, network := sourceIP(c)
	switch {
	case s.closed:
		return "shutdown"
	case len(s.conns) >= s.lim.MaxConns:
		return "capacity"
	case s.perIP[ip] >= s.lim.MaxPerIP || (network != "" && s.perNet[network] >= s.lim.maxPerNet()):
		return "ip-limit"
	}
	s.conns[c] = struct{}{}
	s.perIP[ip]++
	if network != "" {
		s.perNet[network]++
	}
	return ""
}

func (s *Server) reason(err error) string {
	s.mu.Lock()
	closed := s.closed
	s.mu.Unlock()
	var ne net.Error
	switch {
	case closed:
		return "shutdown"
	case errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, errBadFrame):
		return "bad-frame"
	case errors.Is(err, errRoomAbuse):
		return "room-abuse"
	case errors.Is(err, errAuth):
		return "auth"
	case errors.Is(err, context.DeadlineExceeded):
		return "timeout"
	}
	return "gone"
}

func short(id deviceID) string {
	return hex.EncodeToString(id[:4])
}

func (s *Server) untrack(c net.Conn) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.conns, c)
	ip, network := sourceIP(c)
	release(s.perIP, ip)
	if network != "" {
		release(s.perNet, network)
	}
}

func release(counts map[string]int, key string) {
	if counts[key]--; counts[key] == 0 {
		delete(counts, key)
	}
}

func (s *Server) Close() error {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	ln := s.ln
	webs := s.webs
	conns := make([]net.Conn, 0, len(s.conns))
	for c := range s.conns {
		conns = append(conns, c)
	}
	s.mu.Unlock()
	if ln != nil {
		_ = ln.Close()
	}
	for _, w := range webs {
		_ = w.Close()
	}
	for _, c := range conns {
		_ = c.Close()
	}
	return nil
}

func (s *Server) handle(raw net.Conn) {
	conn := tls.Server(raw, s.cfg)
	defer conn.Close()
	deadline := time.Now().Add(s.lim.Handshake)
	_ = conn.SetDeadline(deadline)
	if err := conn.Handshake(); err != nil {
		if why := s.reason(err); why == "gone" {
			s.log.Info("rejected", "reason", "tls")
		} else {
			s.log.Info("rejected", "reason", why)
		}
		return
	}
	state := conn.ConnectionState()
	if state.NegotiatedProtocol != alpn {
		s.log.Info("rejected", "reason", "tls")
		return
	}
	s.serve(deviceID(sha256.Sum256(state.PeerCertificates[0].Raw)), tcpLink{conn: conn}, deadline)
}

func (s *Server) serve(id deviceID, l link, deadline time.Time) {
	defer l.close()
	if !s.allowed(id) {
		s.log.Info("rejected", "reason", "not-allowed", "device", hex.EncodeToString(id[:]))
		return
	}
	s.log.Info("connected", "peer", short(id))
	peers, err := s.hello(l, deadline)
	if err != nil {
		s.log.Info("rejected", "peer", short(id), "reason", s.reason(err))
		return
	}
	s.log.Info("hello", "peer", short(id), "peers", len(peers))
	sess := &session{
		id:       id,
		peers:    peers,
		link:     l,
		out:      make(chan []byte, s.lim.Queue),
		maxBytes: s.lim.QueueBytes,
		done:     make(chan struct{}),
	}
	if !s.register(sess) {
		s.log.Info("rejected", "reason", "not-allowed", "device", hex.EncodeToString(id[:]))
		return
	}
	go s.write(sess)
	sess.close(s.reason(s.read(sess)))
	s.unregister(sess)
	s.log.Info("closed", "peer", short(id), "reason", sess.why)
}

func (s *Server) hello(l link, deadline time.Time) (map[deviceID]struct{}, error) {
	body, err := l.read(s.lim.MaxFrame, deadline)
	if err != nil {
		return nil, err
	}
	return parseHello(body, s.lim.MaxPeers)
}

func (s *Server) register(sess *session) bool {
	s.mu.Lock()
	if !s.lists(sess.id) {
		s.mu.Unlock()
		return false
	}
	old := s.routes[sess.id]
	s.routes[sess.id] = sess
	s.mu.Unlock()
	if old != nil {
		old.close("replaced")
	}
	return true
}

func (s *Server) unregister(sess *session) {
	s.mu.Lock()
	if s.routes[sess.id] == sess {
		delete(s.routes, sess.id)
	}
	r := sess.room
	s.mu.Unlock()
	if r != nil {
		s.endRoom(r)
	}
}

func (s *Server) read(sess *session) error {
	rate := newBucket(s.lim.Burst, s.lim.Refill, s.lim.MinCost)
	for {
		body, err := sess.link.read(s.lim.MaxFrame, time.Now().Add(s.lim.Idle))
		if err != nil {
			return err
		}
		rate.wait(len(body))
		switch body[0] {
		case kindSend:
			to, payload, err := parseSend(body)
			if err != nil {
				return err
			}
			s.route(sess, to, payload)
		case kindPing:
			if len(body) != 1 {
				return errBadFrame
			}
			sess.reply([]byte{kindPong})
		case kindRoomOpen:
			code, err := parseRoomCode(body, kindRoomOpen)
			if err != nil {
				return err
			}
			if err := s.openRoom(sess, code); err != nil {
				return err
			}
		case kindRoomJoin:
			code, err := parseRoomCode(body, kindRoomJoin)
			if err != nil {
				return err
			}
			if err := s.joinRoom(sess, code); err != nil {
				return err
			}
		default:
			return errBadFrame
		}
	}
}

func (s *Server) route(from *session, to deviceID, payload []byte) {
	s.mu.Lock()
	target := s.routes[to]
	s.mu.Unlock()
	if target == nil || !target.allows(from.id) || !from.allows(to) {
		if !s.roomRoute(from, target, payload) {
			from.reply(nackFrame(to, nackUndeliverable))
			return
		}
	}
	if !target.offer(deliverFrame(from.id, payload)) {
		from.reply(nackFrame(to, nackBusy))
	}
}

func (s *Server) write(sess *session) {
	for {
		select {
		case <-sess.done:
			return
		case frame := <-sess.out:
			sess.queued.Add(-int64(len(frame)))
			if err := sess.link.write(frame, time.Now().Add(s.lim.Write)); err != nil {
				sess.close(s.reason(err))
				return
			}
		}
	}
}

func certPin(cert tls.Certificate) string {
	sum := sha256.Sum256(cert.Certificate[0])
	return hex.EncodeToString(sum[:])
}
