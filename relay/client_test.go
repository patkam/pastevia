package main

import (
	"bytes"
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"log/slog"
	"math/big"
	"net"
	"sync"
	"testing"
	"time"
)

type syncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *syncBuffer) Bytes() []byte {
	b.mu.Lock()
	defer b.mu.Unlock()
	return bytes.Clone(b.buf.Bytes())
}

func selfSigned(t *testing.T, key crypto.Signer) tls.Certificate {
	t.Helper()
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     time.Now().Add(time.Hour),
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, key.Public(), key)
	if err != nil {
		t.Fatal(err)
	}
	return tls.Certificate{Certificate: [][]byte{der}, PrivateKey: key}
}

func p256Cert(t *testing.T) tls.Certificate {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return selfSigned(t, key)
}

func rsaCert(t *testing.T) tls.Certificate {
	t.Helper()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	return selfSigned(t, key)
}

func p384Cert(t *testing.T) tls.Certificate {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P384(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return selfSigned(t, key)
}

func startServer(t *testing.T, lim Limits) (string, [32]byte, *syncBuffer) {
	t.Helper()
	return startServerAllow(t, lim, nil)
}

func startServerAllow(t *testing.T, lim Limits, allow map[deviceID]struct{}) (string, [32]byte, *syncBuffer) {
	t.Helper()
	cert := p256Cert(t)
	logs := &syncBuffer{}
	s := NewServer(cert, lim, slog.New(slog.NewJSONHandler(logs, nil)))
	s.allow = allow
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- s.Serve(ln) }()
	t.Cleanup(func() {
		_ = s.Close()
		<-done
	})
	return ln.Addr().String(), sha256.Sum256(cert.Certificate[0]), logs
}

type client struct {
	conn *tls.Conn
	me   deviceID
}

func clientConfig(pin [32]byte, cert *tls.Certificate, alpn string) *tls.Config {
	cfg := &tls.Config{
		MinVersion:         tls.VersionTLS13,
		InsecureSkipVerify: true,
		NextProtos:         []string{alpn},
		VerifyPeerCertificate: func(raw [][]byte, _ [][]*x509.Certificate) error {
			if sha256.Sum256(raw[0]) != pin {
				return errors.New("server pin mismatch")
			}
			return nil
		},
	}
	if cert != nil {
		cfg.Certificates = []tls.Certificate{*cert}
	}
	return cfg
}

func dialWith(t *testing.T, addr string, cfg *tls.Config, cert *tls.Certificate) (*client, error) {
	t.Helper()
	conn, err := tls.DialWithDialer(&net.Dialer{Timeout: 2 * time.Second}, "tcp", addr, cfg)
	if err != nil {
		return nil, err
	}
	t.Cleanup(func() { _ = conn.Close() })
	c := &client{conn: conn}
	if cert != nil {
		c.me = sha256.Sum256(cert.Certificate[0])
	}
	return c, nil
}

func newClientWith(t *testing.T, addr string, pin [32]byte, cert tls.Certificate) *client {
	t.Helper()
	c, err := dialWith(t, addr, clientConfig(pin, &cert, alpn), &cert)
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func newClient(t *testing.T, addr string, pin [32]byte) *client {
	t.Helper()
	return newClientWith(t, addr, pin, p256Cert(t))
}

func (c *client) id() deviceID { return c.me }

func (c *client) raw(body []byte) {
	_ = c.conn.SetWriteDeadline(time.Now().Add(2 * time.Second))
	_ = writeFrame(c.conn, body)
}

func (c *client) hello(peers ...deviceID) { c.raw(helloBody(peers...)) }

func (c *client) send(to deviceID, payload []byte) {
	c.raw(append(append([]byte{kindSend}, to[:]...), payload...))
}

func (c *client) ping() { c.raw([]byte{kindPing}) }

func (c *client) next(t *testing.T) []byte {
	t.Helper()
	_ = c.conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	body, err := readFrame(c.conn, maxFrame)
	if err != nil {
		t.Fatalf("next frame: %v", err)
	}
	return body
}

func (c *client) closed(t *testing.T) bool {
	t.Helper()
	_ = c.conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	_, err := readFrame(c.conn, maxFrame)
	var ne net.Error
	if errors.As(err, &ne) && ne.Timeout() {
		return false
	}
	return err != nil
}

func (c *client) quiet(t *testing.T, d time.Duration) bool {
	t.Helper()
	_ = c.conn.SetReadDeadline(time.Now().Add(d))
	_, err := readFrame(c.conn, maxFrame)
	var ne net.Error
	return errors.As(err, &ne) && ne.Timeout()
}

func pair(t *testing.T, addr string, pin [32]byte) (*client, *client) {
	t.Helper()
	a, b := newClient(t, addr, pin), newClient(t, addr, pin)
	a.hello(b.id())
	b.hello(a.id())
	a.ping()
	b.ping()
	for _, c := range []*client{a, b} {
		if got := c.next(t); !bytes.Equal(got, []byte{kindPong}) {
			t.Fatalf("pong: %x", got)
		}
	}
	return a, b
}
