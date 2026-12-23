package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func allowText(certs ...tls.Certificate) string {
	var out string
	for id := range allowOf(certs...) {
		out += hex.EncodeToString(id[:]) + "\n"
	}
	return out
}

func replaceFile(t *testing.T, path, body string) {
	t.Helper()
	next := filepath.Join(filepath.Dir(path), "next")
	if err := os.WriteFile(next, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(next, path); err != nil {
		t.Fatal(err)
	}
}

func startWatched(t *testing.T, path string) (string, [32]byte, *syncBuffer, *Server) {
	t.Helper()
	cert := p256Cert(t)
	logs := &syncBuffer{}
	s := NewServer(cert, fastLimits(), slog.New(slog.NewJSONHandler(logs, nil)))
	list := &allowFile{path: path}
	allow, _, err := list.next()
	if err != nil {
		t.Fatal(err)
	}
	s.setAllow(allow)
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	served, watched := make(chan struct{}), make(chan struct{})
	go func() { _ = s.Serve(ln); close(served) }()
	go func() { s.watchAllow(list, 5*time.Millisecond); close(watched) }()
	t.Cleanup(func() {
		_ = s.Close()
		<-served
		<-watched
	})
	return ln.Addr().String(), sha256.Sum256(cert.Certificate[0]), logs, s
}

func waitLines(t *testing.T, logs *syncBuffer, msg string, n int) []map[string]any {
	t.Helper()
	for end := time.Now().Add(3 * time.Second); time.Now().Before(end); time.Sleep(5 * time.Millisecond) {
		if len(logs.Bytes()) == 0 {
			continue
		}
		if lines := logLines(t, logs, msg); len(lines) >= n {
			return lines
		}
	}
	t.Fatalf("fewer than %d %q lines in %s", n, msg, logs.Bytes())
	return nil
}

func TestReloadAddsAndRemovesDevices(t *testing.T) {
	aCert, bCert, cCert := p256Cert(t), p256Cert(t), p256Cert(t)
	path := writeAllow(t, allowText(aCert, bCert))
	addr, pin, logs, _ := startWatched(t, path)
	a, b := newClientWith(t, addr, pin, aCert), newClientWith(t, addr, pin, bCert)
	c := newClientWith(t, addr, pin, cCert)
	for _, cl := range []*client{a, b} {
		cl.hello(sha256.Sum256(cCert.Certificate[0]))
		cl.ping()
		cl.next(t)
	}
	if c.hello(a.id()); !c.closed(t) {
		t.Fatal("unlisted device kept the connection")
	}

	replaceFile(t, path, allowText(aCert, cCert))
	if got := waitLines(t, logs, "allow-reloaded", 1)[0]["devices"]; got != float64(2) {
		t.Fatalf("devices %v", got)
	}
	if !b.closed(t) {
		t.Fatal("removed device kept its session")
	}
	c = newClientWith(t, addr, pin, cCert)
	c.hello(a.id())
	c.ping()
	c.next(t)
	c.send(a.id(), []byte{9})
	if got := a.next(t); !bytes.Equal(got, deliverFrame(c.id(), []byte{9})) {
		t.Fatalf("kept device got %x", got)
	}
	found := false
	for _, rec := range waitLines(t, logs, "closed", 1) {
		found = found || rec["reason"] == "removed"
	}
	if !found {
		t.Fatalf("no removed line in %s", logs.Bytes())
	}
	for _, line := range bytes.Split(bytes.TrimSpace(logs.Bytes()), []byte("\n")) {
		if err := checkLogLine(line); err != nil {
			t.Fatalf("%v in %s", err, line)
		}
	}
}

func TestBadReloadKeepsTheListAndLogsOnce(t *testing.T) {
	aCert := p256Cert(t)
	path := writeAllow(t, allowText(aCert))
	addr, pin, logs, _ := startWatched(t, path)
	a := newClientWith(t, addr, pin, aCert)
	a.hello(id(1))
	a.ping()
	a.next(t)

	replaceFile(t, path, "nonsense\n")
	waitLines(t, logs, "allow-kept", 1)
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	waitLines(t, logs, "allow-kept", 2)
	time.Sleep(50 * time.Millisecond)
	if n := len(logLines(t, logs, "allow-kept")); n != 2 {
		t.Fatalf("%d allow-kept lines, want 2", n)
	}
	a.ping()
	if got := a.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("pong: %x", got)
	}
	replaceFile(t, path, "")
	waitLines(t, logs, "allow-reloaded", 1)
	if !a.closed(t) {
		t.Fatal("empty list kept a session")
	}
}

func TestDeviceRemovedBeforeHelloIsNotRegistered(t *testing.T) {
	aCert := p256Cert(t)
	addr, pin, logs, s := startWatched(t, writeAllow(t, allowText(aCert)))
	a := newClientWith(t, addr, pin, aCert)
	waitLines(t, logs, "connected", 1)
	s.setAllow(map[deviceID]struct{}{})
	a.hello(id(1))
	if !a.closed(t) {
		t.Fatal("device removed during HELLO was registered")
	}
	waitLines(t, logs, "rejected", 1)
}

func TestRoomCapFollowsTheReloadedList(t *testing.T) {
	aCert, bCert := p256Cert(t), p256Cert(t)
	cert := p256Cert(t)
	lim := fastLimits()
	lim.MaxRooms = 1
	s := NewServer(cert, lim, slog.New(slog.DiscardHandler))
	s.setAllow(allowOf(aCert))
	open := func(code string) bool {
		sess := &session{out: make(chan []byte, 1), maxBytes: 1024}
		_ = s.openRoom(sess, code)
		return sess.room != nil
	}
	if !open("one") || open("two") {
		t.Fatal("cap of one room not applied")
	}
	s.setAllow(allowOf(aCert, bCert))
	if !open("two") {
		t.Fatal("cap did not grow with the list")
	}
}

func TestRunReloadsTheAllowFile(t *testing.T) {
	aCert := p256Cert(t)
	path := writeAllow(t, "")
	addr, pin, logs := startRun(t, "-allow", path)
	replaceFile(t, path, allowText(aCert))
	time.Sleep(allowCheck)
	waitLines(t, logs, "allow-reloaded", 1)
	a := newClientWith(t, addr, pin, aCert)
	a.hello(id(1))
	a.ping()
	a.next(t)
}
