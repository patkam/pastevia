package main

import (
	"net"
	"net/netip"
	"sync"
	"time"
)

type limits struct {
	maxDevices, maxLogins, maxConns, maxPerIP int
	loginBurst                                int
	loginEvery, loginTTL                      time.Duration
	handshake, write, idle, google            time.Duration
	maxBody                                   int64
}

func defaultLimits() limits {
	return limits{
		maxDevices: 16,
		maxLogins:  10000,
		maxConns:   4096,
		maxPerIP:   64,
		loginBurst: 10,
		loginEvery: 30 * time.Second,
		loginTTL:   5 * time.Minute,
		handshake:  10 * time.Second,
		write:      20 * time.Second,
		idle:       90 * time.Second,
		google:     10 * time.Second,
		maxBody:    4 << 10,
	}
}

func source(addr string) string {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		return addr
	}
	ip, err := netip.ParseAddr(host)
	if err != nil {
		return host
	}
	ip = ip.Unmap().WithZone("")
	if ip.Is4() {
		return ip.String()
	}
	return netip.PrefixFrom(ip, 64).Masked().String()
}

type rate struct {
	mu    sync.Mutex
	burst int
	every time.Duration
	now   func() time.Time
	full  map[string]time.Time
}

func newRate(burst int, every time.Duration, now func() time.Time) *rate {
	return &rate{burst: burst, every: every, now: now, full: map[string]time.Time{}}
}

func (r *rate) allow(key string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	now := r.now()
	for k, at := range r.full {
		if !at.After(now) {
			delete(r.full, k)
		}
	}
	at := r.full[key]
	if at.Before(now) {
		at = now
	}
	at = at.Add(r.every)
	if at.Sub(now) > time.Duration(r.burst)*r.every {
		return false
	}
	r.full[key] = at
	return true
}

type gate struct {
	mu         sync.Mutex
	total, per int
	open       int
	perIP      map[string]int
}

func newGate(total, per int) *gate {
	return &gate{total: total, per: per, perIP: map[string]int{}}
}

func (g *gate) enter(ip string) bool {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.open >= g.total || g.perIP[ip] >= g.per {
		return false
	}
	g.open++
	g.perIP[ip]++
	return true
}

func (g *gate) leave(ip string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	g.open--
	if g.perIP[ip]--; g.perIP[ip] == 0 {
		delete(g.perIP, ip)
	}
}

type gatedListener struct {
	net.Listener
	gate *gate
}

func (l gatedListener) Accept() (net.Conn, error) {
	for {
		c, err := l.Listener.Accept()
		if err != nil {
			return nil, err
		}
		ip := source(c.RemoteAddr().String())
		if l.gate.enter(ip) {
			return &gatedConn{Conn: c, leave: sync.OnceFunc(func() { l.gate.leave(ip) })}, nil
		}
		_ = c.Close()
	}
}

type gatedConn struct {
	net.Conn
	leave func()
}

func (c *gatedConn) Close() error {
	defer c.leave()
	return c.Conn.Close()
}
