package main

import (
	"context"
	"crypto/ecdsa"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"io"
	"log"
	"math/big"
	"net"
	"net/http"
	"net/url"
	"os"
	"path"
	"strings"
	"sync"
	"time"

	"github.com/coder/websocket"
)

const contentSecurityPolicy = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"

var (
	errBadOrigin = errors.New("origin must be https://host[:port] with nothing after it")
	errAuth      = errors.New("browser authentication failed")
)

type webConfig struct {
	origin string
	root   *os.Root
}

func parseOrigin(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "https" || u.Host == "" || raw != "https://"+u.Host {
		return "", errBadOrigin
	}
	return raw, nil
}

func (s *Server) ServeWeb(ln net.Listener, cert tls.Certificate, cfg webConfig) error {
	srv := &http.Server{
		Handler:           s.webHandler(cfg),
		ReadHeaderTimeout: s.lim.Handshake,
		ReadTimeout:       s.lim.Handshake,
		WriteTimeout:      s.lim.Write,
		IdleTimeout:       s.lim.Idle,
		MaxHeaderBytes:    8 << 10,
		ErrorLog:          log.New(io.Discard, "", 0),
	}
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		_ = ln.Close()
		return net.ErrClosed
	}
	s.webs = append(s.webs, srv)
	s.mu.Unlock()
	tlsCfg := &tls.Config{
		Certificates:           []tls.Certificate{cert},
		MinVersion:             tls.VersionTLS13,
		NextProtos:             []string{"http/1.1"},
		SessionTicketsDisabled: true,
	}
	defer s.Close()
	return srv.Serve(tls.NewListener(s.limitListener(ln), tlsCfg))
}

func (s *Server) webHandler(cfg webConfig) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("Content-Security-Policy", contentSecurityPolicy)
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		h.Set("Strict-Transport-Security", "max-age=2592000")
		if r.URL.Path == "/v1/ws" {
			s.webSocket(cfg)(w, r)
			return
		}
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		name := strings.TrimPrefix(path.Clean("/"+r.URL.Path), "/")
		if name == "" {
			name = "index.html"
		}
		if strings.HasPrefix(name, ".") || strings.Contains(name, "/.") {
			http.NotFound(w, r)
			return
		}
		f, err := cfg.root.Open(name)
		if err != nil {
			http.NotFound(w, r)
			return
		}
		defer f.Close()
		st, err := f.Stat()
		if err != nil || st.IsDir() {
			http.NotFound(w, r)
			return
		}
		http.ServeContent(w, r, name, st.ModTime(), f)
	})
}

func (s *Server) webSocket(cfg webConfig) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if got := r.Header.Values("Origin"); len(got) != 1 || got[0] != cfg.origin {
			s.log.Info("rejected", "reason", "origin")
			w.Header().Set("Connection", "close")
			http.Error(w, "forbidden", http.StatusForbidden)
			return
		}
		deadline := time.Now().Add(s.lim.Handshake)
		conn, err := websocket.Accept(w, r, s.webOptions())
		if err != nil {
			return
		}
		conn.SetReadLimit(maxAuth + 1)
		l := wsLink{conn: conn}
		id, err := s.authenticate(l, cfg.origin, deadline)
		if err != nil {
			_ = l.close()
			s.log.Info("rejected", "reason", s.reason(err))
			return
		}
		conn.SetReadLimit(int64(s.lim.MaxFrame) + 1)
		s.serve(id, l, deadline)
	}
}

func (s *Server) webOptions() *websocket.AcceptOptions {
	rate := newBucket(s.lim.Burst, s.lim.Refill, s.lim.MinCost)
	return &websocket.AcceptOptions{
		InsecureSkipVerify: true,
		OnPingReceived: func(_ context.Context, payload []byte) bool {
			rate.wait(len(payload))
			return true
		},
		OnPongReceived: func(_ context.Context, payload []byte) {
			rate.wait(len(payload))
		},
	}
}

func (s *Server) authenticate(l link, origin string, deadline time.Time) (deviceID, error) {
	var nonce [32]byte
	if _, err := rand.Read(nonce[:]); err != nil {
		return deviceID{}, err
	}
	if err := l.write(challengeFrame(nonce), deadline); err != nil {
		return deviceID{}, err
	}
	body, err := l.read(maxAuth, deadline)
	if err != nil {
		return deviceID{}, err
	}
	if body[0] != kindAuth {
		return deviceID{}, errBadFrame
	}
	return verifyAuth(body, nonce, origin)
}

func verifyAuth(body []byte, nonce [32]byte, origin string) (deviceID, error) {
	der, sig, err := parseAuth(body)
	if err != nil || verifyDeviceCert([][]byte{der}, nil) != nil {
		return deviceID{}, errAuth
	}
	cert, _ := x509.ParseCertificate(der)
	key := cert.PublicKey.(*ecdsa.PublicKey)
	sum := sha256.Sum256(authMessage(nonce, origin))
	r, sv := new(big.Int).SetBytes(sig[:32]), new(big.Int).SetBytes(sig[32:])
	if !ecdsa.Verify(key, sum[:], r, sv) {
		return deviceID{}, errAuth
	}
	return deviceID(sha256.Sum256(der)), nil
}

type limitedListener struct {
	net.Listener
	s *Server
}

func (s *Server) limitListener(ln net.Listener) net.Listener {
	return limitedListener{Listener: ln, s: s}
}

func (l limitedListener) Accept() (net.Conn, error) {
	for {
		c, err := l.Listener.Accept()
		if err != nil {
			return nil, err
		}
		if why := l.s.track(c); why != "" {
			_ = c.Close()
			l.s.log.Info("rejected", "reason", why)
			continue
		}
		return &trackedConn{Conn: c, s: l.s}, nil
	}
}

type trackedConn struct {
	net.Conn
	s    *Server
	once sync.Once
}

func (c *trackedConn) Close() error {
	err := c.Conn.Close()
	c.once.Do(func() { c.s.untrack(c.Conn) })
	return err
}
