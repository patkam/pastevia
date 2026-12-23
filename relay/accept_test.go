package main

import (
	"crypto/sha256"
	"errors"
	"log/slog"
	"net"
	"os"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

type flakyListener struct {
	net.Listener
	mu   sync.Mutex
	good int
	errs []error
}

func (l *flakyListener) Accept() (net.Conn, error) {
	l.mu.Lock()
	if l.good == 0 && len(l.errs) > 0 {
		err := l.errs[0]
		l.errs = l.errs[1:]
		l.mu.Unlock()
		return nil, err
	}
	l.good--
	l.mu.Unlock()
	return l.Listener.Accept()
}

func tooManyFiles() error {
	return &net.OpError{Op: "accept", Net: "tcp", Err: os.NewSyscallError("accept", syscall.EMFILE)}
}

func flaky(t *testing.T, good int, errs ...error) *flakyListener {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ln.Close() })
	return &flakyListener{Listener: ln, good: good, errs: errs}
}

func serveOn(t *testing.T, ln net.Listener) (*Server, [32]byte, *syncBuffer, chan error) {
	t.Helper()
	cert := p256Cert(t)
	logs := &syncBuffer{}
	s := NewServer(cert, DefaultLimits(), slog.New(slog.NewJSONHandler(logs, nil)))
	done := make(chan error, 1)
	go func() { done <- s.Serve(ln) }()
	t.Cleanup(func() { _ = s.Close() })
	return s, sha256.Sum256(cert.Certificate[0]), logs, done
}

func ended(t *testing.T, done chan error) error {
	t.Helper()
	select {
	case err := <-done:
		return err
	case <-time.After(3 * time.Second):
		t.Fatal("the relay kept running without accepting connections")
	}
	return nil
}

func TestPassingAcceptErrorsKeepTheRelayServing(t *testing.T) {
	ln := flaky(t, 1, tooManyFiles(), tooManyFiles(), tooManyFiles())
	_, pin, logs, _ := serveOn(t, ln)
	joined(t, ln.Addr().String(), pin, id(1))
	joined(t, ln.Addr().String(), pin, id(2))
	if got := strings.Count(string(logs.Bytes()), `"reason":"accept"`); got != 3 {
		t.Fatalf("%d accept errors logged:\n%s", got, string(logs.Bytes()))
	}
}

func TestLastingAcceptErrorEndsTheRelayWithClientsConnected(t *testing.T) {
	broken := errors.New("broken listener")
	ln := flaky(t, 1, broken)
	_, _, _, done := serveOn(t, ln)
	c, err := net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	if err := ended(t, done); !errors.Is(err, broken) {
		t.Fatalf("got %v", err)
	}
}

func TestLastingWebAcceptErrorEndsTheRelay(t *testing.T) {
	s, _, _, done := serveOn(t, flaky(t, 0))
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	broken := errors.New("broken listener")
	if err := s.ServeWeb(flaky(t, 0, broken), p256Cert(t), webConfig{origin: testOrigin, root: root}); !errors.Is(err, broken) {
		t.Fatalf("got %v", err)
	}
	_ = ended(t, done)
}
