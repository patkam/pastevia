package main

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"errors"
	"log/slog"
	"net"
	"sync"
	"sync/atomic"
	"time"
)

const alpn = "pastevia-relay/1"

var errBadCert = errors.New("client certificate must be one ECDSA P-256 certificate")

type session struct {
	id       deviceID
	peers    map[deviceID]struct{}
	conn     net.Conn
	out      chan []byte
	done     chan struct{}
	once     sync.Once
	why      string
	maxBytes int
	queued   atomic.Int64
}

func (s *session) allows(other deviceID) bool {
	_, ok := s.peers[other]
	return ok
}

func (s *session) close(why string) {
	s.once.Do(func() {
		s.why = why
		close(s.done)
		_ = s.conn.Close()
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

type Server struct {
	cfg    *tls.Config
	lim    Limits
	log    *slog.Logger
	allow  map[deviceID]struct{}
	pin    string
	mu     sync.Mutex
	routes map[deviceID]*session
	conns  map[net.Conn]struct{}
	perIP  map[string]int
	ln     net.Listener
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
		conns:  map[net.Conn]struct{}{},
		perIP:  map[string]int{},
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
	for {
		raw, err := ln.Accept()
		if err != nil {
			s.wg.Wait()
			return err
		}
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

func sourceIP(c net.Conn) string {
	host, _, err := net.SplitHostPort(c.RemoteAddr().String())
	if err != nil {
		return c.RemoteAddr().String()
	}
	return host
}

func (s *Server) track(c net.Conn) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	ip := sourceIP(c)
	switch {
	case s.closed:
		return "shutdown"
	case len(s.conns) >= s.lim.MaxConns:
		return "capacity"
	case s.perIP[ip] >= s.lim.MaxPerIP:
		return "ip-limit"
	}
	s.conns[c] = struct{}{}
	s.perIP[ip]++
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
	ip := sourceIP(c)
	if s.perIP[ip]--; s.perIP[ip] == 0 {
		delete(s.perIP, ip)
	}
}

func (s *Server) Close() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return nil
	}
	s.closed = true
	if s.ln != nil {
		_ = s.ln.Close()
	}
	for c := range s.conns {
		_ = c.Close()
	}
	return nil
}

func (s *Server) handle(raw net.Conn) {
	conn := tls.Server(raw, s.cfg)
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(s.lim.Handshake))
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
	id := deviceID(sha256.Sum256(state.PeerCertificates[0].Raw))
	if _, ok := s.allow[id]; s.allow != nil && !ok {
		s.log.Info("rejected", "reason", "not-allowed", "device", hex.EncodeToString(id[:]))
		return
	}
	s.log.Info("connected", "peer", short(id))
	peers, err := s.hello(conn)
	if err != nil {
		s.log.Info("rejected", "peer", short(id), "reason", s.reason(err))
		return
	}
	s.log.Info("hello", "peer", short(id), "peers", len(peers))
	sess := &session{
		id:       id,
		peers:    peers,
		conn:     conn,
		out:      make(chan []byte, s.lim.Queue),
		maxBytes: s.lim.QueueBytes,
		done:     make(chan struct{}),
	}
	_ = conn.SetDeadline(time.Time{})
	s.register(sess)
	go s.write(sess)
	sess.close(s.reason(s.read(sess)))
	s.unregister(sess)
	s.log.Info("closed", "peer", short(id), "reason", sess.why)
}

func (s *Server) hello(conn net.Conn) (map[deviceID]struct{}, error) {
	body, err := readFrame(conn, s.lim.MaxFrame)
	if err != nil {
		return nil, err
	}
	return parseHello(body, s.lim.MaxPeers)
}

func (s *Server) register(sess *session) {
	s.mu.Lock()
	old := s.routes[sess.id]
	s.routes[sess.id] = sess
	s.mu.Unlock()
	if old != nil {
		old.close("replaced")
	}
}

func (s *Server) unregister(sess *session) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.routes[sess.id] == sess {
		delete(s.routes, sess.id)
	}
}

func (s *Server) read(sess *session) error {
	rate := newBucket(s.lim.Burst, s.lim.Refill, s.lim.MinCost)
	for {
		_ = sess.conn.SetReadDeadline(time.Now().Add(s.lim.Idle))
		body, err := readFrame(sess.conn, s.lim.MaxFrame)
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
		from.reply(nackFrame(to, nackUndeliverable))
		return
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
			_ = sess.conn.SetWriteDeadline(time.Now().Add(s.lim.Write))
			if err := writeFrame(sess.conn, frame); err != nil {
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
