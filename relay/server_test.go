package main

import (
	"bytes"
	"crypto/rand"
	"io"
	"log/slog"
	"testing"
	"time"
)

func randomBytes(t *testing.T, n int) []byte {
	t.Helper()
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		t.Fatal(err)
	}
	return b
}

func TestTwoPeersExchangeCiphertext(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	a, b := pair(t, addr, pin)
	toB, toA := randomBytes(t, 4096), randomBytes(t, 4096)
	a.send(b.id(), toB)
	b.send(a.id(), toA)
	if got := b.next(t); !bytes.Equal(got, deliverFrame(a.id(), toB)) {
		t.Fatal("B got wrong frame")
	}
	if got := a.next(t); !bytes.Equal(got, deliverFrame(b.id(), toA)) {
		t.Fatal("A got wrong frame")
	}
}

func assertStillServes(t *testing.T, addr string, pin [32]byte) {
	t.Helper()
	a, b := pair(t, addr, pin)
	a.send(b.id(), []byte{1})
	if got := b.next(t); !bytes.Equal(got, deliverFrame(a.id(), []byte{1})) {
		t.Fatal("server stopped serving")
	}
}

func refusedAfterDial(t *testing.T, c *client, err error) bool {
	t.Helper()
	if err != nil {
		return true
	}
	c.hello(id(1))
	return c.closed(t)
}

func TestNoClientCertRefused(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	c, err := dialWith(t, addr, clientConfig(pin, nil, alpn), nil)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("client without certificate was served")
	}
	assertStillServes(t, addr, pin)
}

func TestRSACertRefused(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	cert := rsaCert(t)
	c, err := dialWith(t, addr, clientConfig(pin, &cert, alpn), &cert)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("RSA certificate was served")
	}
	assertStillServes(t, addr, pin)
}

func TestP384CertRefused(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	cert := p384Cert(t)
	c, err := dialWith(t, addr, clientConfig(pin, &cert, alpn), &cert)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("P-384 certificate was served")
	}
}

func TestTwoCertChainRefused(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	cert := p256Cert(t)
	cert.Certificate = append(cert.Certificate, p256Cert(t).Certificate[0])
	c, err := dialWith(t, addr, clientConfig(pin, &cert, alpn), &cert)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("two-certificate chain was served")
	}
}

func TestWrongALPNRefused(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	cert := p256Cert(t)
	c, err := dialWith(t, addr, clientConfig(pin, &cert, "http/1.1"), &cert)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("wrong ALPN was served")
	}
	cfg := clientConfig(pin, &cert, alpn)
	cfg.NextProtos = nil
	c, err = dialWith(t, addr, cfg, &cert)
	if !refusedAfterDial(t, c, err) {
		t.Fatal("missing ALPN was served")
	}
	assertStillServes(t, addr, pin)
}

func TestFramesBeforeOrAfterHelloClose(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	cases := map[string]func(c *client){
		"send before hello": func(c *client) { c.send(id(1), []byte{1}) },
		"ping before hello": func(c *client) { c.ping() },
		"second hello":      func(c *client) { c.hello(id(1)); c.hello(id(1)) },
		"unknown kind":      func(c *client) { c.hello(id(1)); c.raw([]byte{9}) },
		"empty payload":     func(c *client) { c.hello(id(1)); c.raw(append([]byte{kindSend}, id(1).bytes()...)) },
		"pong from client":  func(c *client) { c.hello(id(1)); c.raw([]byte{kindPong}) },
	}
	for name, act := range cases {
		c := newClient(t, addr, pin)
		act(c)
		if !c.closed(t) {
			t.Fatalf("%s: connection stayed open", name)
		}
	}
}

func TestOneSidedListNacks(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	a, b, c := newClient(t, addr, pin), newClient(t, addr, pin), newClient(t, addr, pin)
	a.hello(b.id())
	b.hello(c.id())
	b.ping()
	b.next(t)
	a.send(b.id(), []byte{1})
	if got := a.next(t); !bytes.Equal(got, nackFrame(b.id(), nackUndeliverable)) {
		t.Fatalf("got %x", got)
	}
	if !b.quiet(t, 200*time.Millisecond) {
		t.Fatal("B received a frame it did not allow")
	}
}

func TestOfflineTargetNacksSameBytes(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	a := newClient(t, addr, pin)
	x := id(42)
	a.hello(x)
	a.send(x, []byte{1})
	if got := a.next(t); !bytes.Equal(got, nackFrame(x, nackUndeliverable)) {
		t.Fatalf("got %x", got)
	}
}

func TestRevokeByReconnect(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	bCert := p256Cert(t)
	a := newClient(t, addr, pin)
	b := newClientWith(t, addr, pin, bCert)
	a.hello(b.id())
	b.hello(a.id())
	b.ping()
	b.next(t)
	a.send(b.id(), []byte{1})
	b.next(t)
	b2 := newClientWith(t, addr, pin, bCert)
	b2.hello(id(7))
	b2.ping()
	b2.next(t)
	a.send(b.id(), []byte{2})
	if got := a.next(t); !bytes.Equal(got, nackFrame(b.id(), nackUndeliverable)) {
		t.Fatalf("got %x", got)
	}
}

func TestReplacedSessionKeepsNewRoute(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	bCert := p256Cert(t)
	a := newClient(t, addr, pin)
	b1 := newClientWith(t, addr, pin, bCert)
	a.hello(b1.id())
	b1.hello(a.id())
	b1.ping()
	b1.next(t)
	b2 := newClientWith(t, addr, pin, bCert)
	b2.hello(a.id())
	b2.ping()
	b2.next(t)
	if !b1.closed(t) {
		t.Fatal("old session stayed open")
	}
	time.Sleep(100 * time.Millisecond)
	a.send(b2.id(), []byte{3})
	if got := b2.next(t); !bytes.Equal(got, deliverFrame(a.id(), []byte{3})) {
		t.Fatalf("got %x", got)
	}
}

func TestPingPong(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	c := newClient(t, addr, pin)
	c.hello(id(1))
	c.ping()
	if got := c.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("got %x", got)
	}
}

func TestDefaultLimitsMatchSpec(t *testing.T) {
	got := DefaultLimits()
	want := Limits{
		MaxFrame: 512 * 1024, MaxPeers: 64, MaxConns: 1024, MaxPerIP: 16, Queue: 32,
		Handshake: 10 * time.Second, Idle: 90 * time.Second, Write: 10 * time.Second,
		Burst: 4 << 20, Refill: 2 << 20, MinCost: 1024, QueueBytes: 1 << 20,
		MaxRooms: 256, RoomBytes: 64 << 10, RoomFails: 3, RoomTTL: 2 * time.Minute,
	}
	if got != want {
		t.Fatalf("got %+v", got)
	}
}

func TestCloseTwice(t *testing.T) {
	s := NewServer(p256Cert(t), DefaultLimits(), slog.New(slog.NewJSONHandler(io.Discard, nil)))
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestSenderMustListTarget(t *testing.T) {
	addr, pin, _ := startServer(t, DefaultLimits())
	a, b := newClient(t, addr, pin), newClient(t, addr, pin)
	a.hello(id(9))
	b.hello(a.id())
	b.ping()
	b.next(t)
	a.send(b.id(), []byte{1})
	if got := a.next(t); !bytes.Equal(got, nackFrame(b.id(), nackUndeliverable)) {
		t.Fatalf("got %x", got)
	}
}

func TestOfferRespectsQueueBytes(t *testing.T) {
	s := &session{out: make(chan []byte, 10), done: make(chan struct{}), maxBytes: 1000}
	if !s.offer(make([]byte, 600)) {
		t.Fatal("first frame refused")
	}
	if s.offer(make([]byte, 600)) {
		t.Fatal("frame past the byte cap accepted")
	}
	if !s.offer(make([]byte, 400)) {
		t.Fatal("frame within the byte cap refused")
	}
}

func TestUnreadNacksCloseSender(t *testing.T) {
	lim := fastLimits()
	lim.Queue = 1
	addr, pin, _ := startServer(t, lim)
	a := joined(t, addr, pin, id(1))
	body := append(append([]byte{kindSend}, id(1).bytes()...), 1)
	frame := append([]byte{0, 0, 0, byte(len(body))}, body...)
	burst := bytes.Repeat(frame, 4096)
	deadline := time.Now().Add(15 * time.Second)
	for time.Now().Before(deadline) {
		_ = a.conn.SetWriteDeadline(time.Now().Add(time.Second))
		if _, err := a.conn.Write(burst); err != nil {
			return
		}
	}
	t.Fatal("sender that never reads its NACKs stayed connected")
}
