package main

import (
	"bytes"
	"context"
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/coder/websocket"
)

func TestWebOriginRefusalLogIsBounded(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	conn, err := tls.Dial("tcp", env.web, &tls.Config{InsecureSkipVerify: true, MinVersion: tls.VersionTLS13})
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(5 * time.Second))
	go func() {
		_, _ = io.WriteString(conn, strings.Repeat("GET /v1/ws HTTP/1.1\r\nHost: relay.test\r\n\r\n", 200))
	}()
	replies := make([]byte, 1<<20)
	n := 0
	for n < len(replies) {
		got, err := conn.Read(replies[n:])
		n += got
		if err != nil || bytes.Count(replies[:n], []byte("HTTP/1.1 403")) == 200 {
			break
		}
	}
	if !bytes.Contains(replies[:n], []byte("HTTP/1.1 403")) {
		t.Fatalf("no refusal: %q", replies[:n])
	}
	if got := reasonCounts(t, env.logs)["origin"]; got != 1 {
		t.Fatalf("one connection wrote %d refusal lines", got)
	}
}

func TestWebAuthFrameSizeCap(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	c, _ := challenged(t, env)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	w, err := c.conn.Writer(ctx, websocket.MessageBinary)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = w.Write(append([]byte{kindAuth}, make([]byte, 64<<10)...))
	if !c.closed(t) {
		t.Fatal("unfinished 64 KiB login message kept its connection")
	}
	waitReason(t, env.logs, "bad-frame", 1)
}

type fromAddr struct {
	net.Conn
	addr string
}

func (c fromAddr) RemoteAddr() net.Addr {
	a, _ := net.ResolveTCPAddr("tcp", c.addr)
	return a
}

func TestPerIPCapGroupsIPv6Prefix(t *testing.T) {
	cases := map[string]struct {
		first, second string
		want          string
	}{
		"same /64":           {"[2001:db8:0:1::1]:1", "[2001:db8:0:1:ffff::2]:2", "ip-limit"},
		"other /64":          {"[2001:db8:0:1::1]:1", "[2001:db8:0:2::1]:2", ""},
		"same IPv4":          {"192.0.2.1:1", "192.0.2.1:2", "ip-limit"},
		"other IPv4":         {"192.0.2.1:1", "192.0.2.2:2", ""},
		"mapped, other IPv4": {"[::ffff:192.0.2.1]:1", "[::ffff:192.0.2.2]:2", ""},
		"mapped, same IPv4":  {"[::ffff:192.0.2.1]:1", "192.0.2.1:2", "ip-limit"},
		"NAT64, other IPv4":  {"[64:ff9b::192.0.2.1]:1", "[64:ff9b::192.0.2.2]:2", ""},
		"NAT64, same IPv4":   {"[64:ff9b::192.0.2.1]:1", "[64:ff9b::192.0.2.1]:2", "ip-limit"},
	}
	for name, c := range cases {
		lim := DefaultLimits()
		lim.MaxPerIP = 1
		s := NewServer(p256Cert(t), lim, nil)
		first := &fromAddr{addr: c.first}
		if why := s.track(first); why != "" {
			t.Fatalf("%s: first refused: %s", name, why)
		}
		if why := s.track(&fromAddr{addr: c.second}); why != c.want {
			t.Fatalf("%s: got %q, want %q", name, why, c.want)
		}
		s.untrack(first)
		if why := s.track(&fromAddr{addr: c.first}); why != "" {
			t.Fatalf("%s: slot not freed: %s", name, why)
		}
	}
}

func TestOneIPv6NetworkCannotFillTheRelay(t *testing.T) {
	lim := DefaultLimits()
	s := NewServer(p256Cert(t), lim, nil)
	var held []net.Conn
	for n := range lim.MaxConns {
		c := &fromAddr{addr: fmt.Sprintf("[2001:db8:0:%x::1]:1", n)}
		if s.track(c) == "" {
			held = append(held, c)
		}
	}
	if len(held) != lim.MaxConns/4 {
		t.Fatalf("one /48 holds %d of %d connections", len(held), lim.MaxConns)
	}
	for _, addr := range []string{"[2001:db8:1::1]:1", "192.0.2.1:1"} {
		if why := s.track(&fromAddr{addr: addr}); why != "" {
			t.Fatalf("%s refused: %s", addr, why)
		}
	}
	s.untrack(held[0])
	if why := s.track(held[0]); why != "" {
		t.Fatalf("slot not freed: %s", why)
	}
}
