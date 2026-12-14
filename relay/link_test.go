package main

import (
	"net"
	"testing"
	"time"
)

func TestTCPLinkDeadline(t *testing.T) {
	a, b := net.Pipe()
	defer a.Close()
	defer b.Close()
	l := tcpLink{conn: a}
	_, err := l.read(maxFrame, time.Now().Add(-time.Second))
	if err == nil {
		t.Fatal("read past deadline succeeded")
	}
	if got := (&Server{}).reason(err); got != "timeout" {
		t.Fatalf("reason %q", got)
	}
	if err := l.write([]byte{kindPong}, time.Now().Add(-time.Second)); err == nil {
		t.Fatal("write past deadline succeeded")
	}
}
