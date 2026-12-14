package main

import (
	"bytes"
	"net"
	"testing"
	"time"
)

func fastLimits() Limits {
	lim := DefaultLimits()
	lim.Burst, lim.Refill = 1<<30, 1<<30
	return lim
}

func joined(t *testing.T, addr string, pin [32]byte, peers ...deviceID) *client {
	t.Helper()
	c := newClient(t, addr, pin)
	c.hello(peers...)
	c.ping()
	if got := c.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("pong: %x", got)
	}
	return c
}

func TestOversizeFrameCloses(t *testing.T) {
	lim := fastLimits()
	lim.MaxFrame = 1024
	addr, pin, _ := startServer(t, lim)
	c := joined(t, addr, pin, id(1))
	c.send(id(1), make([]byte, 1024))
	if !c.closed(t) {
		t.Fatal("oversize frame kept the connection")
	}
}

func TestTooManyPeersCloses(t *testing.T) {
	lim := fastLimits()
	lim.MaxPeers = 2
	addr, pin, _ := startServer(t, lim)
	c := newClient(t, addr, pin)
	c.hello(id(1), id(2), id(3))
	if !c.closed(t) {
		t.Fatal("too many peers kept the connection")
	}
}

func refused(t *testing.T, addr string, pin [32]byte) bool {
	t.Helper()
	cert := p256Cert(t)
	c, err := dialWith(t, addr, clientConfig(pin, &cert, alpn), &cert)
	return refusedAfterDial(t, c, err)
}

func TestConnectionCap(t *testing.T) {
	lim := fastLimits()
	lim.MaxConns = 2
	addr, pin, _ := startServer(t, lim)
	first := joined(t, addr, pin, id(1))
	joined(t, addr, pin, id(1))
	if !refused(t, addr, pin) {
		t.Fatal("third connection was served")
	}
	_ = first.conn.Close()
	deadline := time.Now().Add(2 * time.Second)
	for refused(t, addr, pin) {
		if time.Now().After(deadline) {
			t.Fatal("slot was not released")
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestPerIPCapCountsHandshakes(t *testing.T) {
	lim := fastLimits()
	lim.MaxPerIP = 2
	addr, pin, _ := startServer(t, lim)
	for range 2 {
		raw, err := net.Dial("tcp", addr)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = raw.Close() })
	}
	time.Sleep(50 * time.Millisecond)
	if !refused(t, addr, pin) {
		t.Fatal("third connection from one IP was served")
	}
}

func TestHelloDeadline(t *testing.T) {
	lim := fastLimits()
	lim.Handshake = 100 * time.Millisecond
	addr, pin, _ := startServer(t, lim)
	c := newClient(t, addr, pin)
	start := time.Now()
	if !c.closed(t) {
		t.Fatal("client without HELLO kept the connection")
	}
	if took := time.Since(start); took > time.Second {
		t.Fatalf("closed after %v", took)
	}
}

func TestRawTCPWithoutHandshakeIsClosed(t *testing.T) {
	lim := fastLimits()
	lim.Handshake = 100 * time.Millisecond
	addr, _, _ := startServer(t, lim)
	raw, err := net.Dial("tcp", addr)
	if err != nil {
		t.Fatal(err)
	}
	defer raw.Close()
	_ = raw.SetReadDeadline(time.Now().Add(2 * time.Second))
	if _, err := raw.Read(make([]byte, 1)); err == nil {
		t.Fatal("server wrote to a silent TCP client")
	} else if ne, ok := err.(net.Error); ok && ne.Timeout() {
		t.Fatal("silent TCP client was not closed")
	}
}

func TestStalledHeaderClosedAtIdle(t *testing.T) {
	lim := fastLimits()
	lim.Idle = 100 * time.Millisecond
	addr, pin, _ := startServer(t, lim)
	c := joined(t, addr, pin, id(1))
	_, _ = c.conn.Write([]byte{0, 0})
	if !c.closed(t) {
		t.Fatal("stalled header kept the connection")
	}
}

func TestIdleKeptAliveByPing(t *testing.T) {
	lim := fastLimits()
	lim.Idle = 150 * time.Millisecond
	addr, pin, _ := startServer(t, lim)
	c := joined(t, addr, pin, id(1))
	for range 6 {
		time.Sleep(50 * time.Millisecond)
		c.ping()
		if got := c.next(t); !bytes.Equal(got, []byte{kindPong}) {
			t.Fatalf("got %x", got)
		}
	}
}

func floodUntil(t *testing.T, a *client, to deviceID, want []byte) {
	t.Helper()
	stop := make(chan struct{})
	defer close(stop)
	big := make([]byte, 256*1024)
	go func() {
		for {
			select {
			case <-stop:
				return
			default:
				a.send(to, big)
				time.Sleep(time.Millisecond)
			}
		}
	}()
	deadline := time.Now().Add(10 * time.Second)
	for time.Now().Before(deadline) {
		if got := a.next(t); bytes.Equal(got, want) {
			return
		}
	}
	t.Fatalf("never got %x", want)
}

func TestFullQueueNacksBusy(t *testing.T) {
	lim := fastLimits()
	lim.Queue = 1
	addr, pin, _ := startServer(t, lim)
	a, b := pair(t, addr, pin)
	floodUntil(t, a, b.id(), nackFrame(b.id(), nackBusy))
}

func TestSlowPeerDoesNotStallOthers(t *testing.T) {
	lim := fastLimits()
	lim.Queue = 1
	addr, pin, _ := startServer(t, lim)
	a := newClient(t, addr, pin)
	b := joined(t, addr, pin, a.id())
	c := newClient(t, addr, pin)
	a.hello(b.id(), c.id())
	c.hello(a.id())
	c.ping()
	c.next(t)
	floodUntil(t, a, b.id(), nackFrame(b.id(), nackBusy))
	a.send(c.id(), []byte{5})
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		if got := c.next(t); bytes.Equal(got, deliverFrame(a.id(), []byte{5})) {
			return
		}
	}
	t.Fatal("C never got A's frame")
}

func TestReceiverGoneMidQueue(t *testing.T) {
	lim := fastLimits()
	lim.Queue = 1
	addr, pin, _ := startServer(t, lim)
	a, b := pair(t, addr, pin)
	floodUntil(t, a, b.id(), nackFrame(b.id(), nackBusy))
	_ = b.conn.Close()
	floodUntil(t, a, b.id(), nackFrame(b.id(), nackUndeliverable))
}

func TestStuckWriterClosed(t *testing.T) {
	lim := fastLimits()
	lim.Write = 100 * time.Millisecond
	addr, pin, _ := startServer(t, lim)
	a, b := pair(t, addr, pin)
	floodUntil(t, a, b.id(), nackFrame(b.id(), nackUndeliverable))
}

func TestRateSlowsNotCloses(t *testing.T) {
	lim := DefaultLimits()
	lim.Burst, lim.Refill = 64*1024, 64*1024
	addr, pin, _ := startServer(t, lim)
	a, b := pair(t, addr, pin)
	payload := make([]byte, 32*1024)
	start := time.Now()
	for range 4 {
		a.send(b.id(), payload)
	}
	for range 4 {
		if got := b.next(t); !bytes.Equal(got, deliverFrame(a.id(), payload)) {
			t.Fatal("frame changed")
		}
	}
	if took := time.Since(start); took < 800*time.Millisecond {
		t.Fatalf("128 KiB at 64 KiB/s after a 64 KiB burst took only %v", took)
	}
	a.ping()
	if got := a.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("sender was closed: %x", got)
	}
}

func TestBucketMinCost(t *testing.T) {
	b := newBucket(10240, 10240, 1024)
	start := time.Now()
	for range 10 {
		b.wait(1)
	}
	if took := time.Since(start); took > 50*time.Millisecond {
		t.Fatalf("burst waited %v", took)
	}
	b.wait(1)
	if took := time.Since(start); took < 80*time.Millisecond {
		t.Fatalf("11th small frame waited only %v", took)
	}
}
