package main

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"net/http"
	"testing"
	"time"

	"github.com/coder/websocket"
)

type wsClient struct {
	conn *websocket.Conn
	me   deviceID
}

func dialWS(t *testing.T, env webEnv, origins ...string) (*websocket.Conn, *http.Response, error) {
	t.Helper()
	h := http.Header{}
	for _, o := range origins {
		h.Add("Origin", o)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	conn, resp, err := websocket.Dial(ctx, "wss://"+env.web+"/v1/ws", &websocket.DialOptions{HTTPClient: webHTTP(), HTTPHeader: h})
	if err == nil {
		conn.SetReadLimit(1 << 21)
		t.Cleanup(func() { _ = conn.CloseNow() })
	}
	return conn, resp, err
}

func (c *wsClient) raw(t *testing.T, body []byte) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_ = c.conn.Write(ctx, websocket.MessageBinary, body)
}

func (c *wsClient) next(t *testing.T) []byte {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_, body, err := c.conn.Read(ctx)
	if err != nil {
		t.Fatalf("next: %v", err)
	}
	return body
}

func (c *wsClient) closed(t *testing.T) bool {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_, _, err := c.conn.Read(ctx)
	return err != nil && ctx.Err() == nil
}

func sign(t *testing.T, key *ecdsa.PrivateKey, msg []byte) []byte {
	t.Helper()
	sum := sha256.Sum256(msg)
	r, s, err := ecdsa.Sign(rand.Reader, key, sum[:])
	if err != nil {
		t.Fatal(err)
	}
	return append(r.FillBytes(make([]byte, 32)), s.FillBytes(make([]byte, 32))...)
}

func challenged(t *testing.T, env webEnv) (*wsClient, [32]byte) {
	t.Helper()
	conn, _, err := dialWS(t, env, testOrigin)
	if err != nil {
		t.Fatal(err)
	}
	c := &wsClient{conn: conn}
	got := c.next(t)
	var nonce [32]byte
	if len(got) != 33 || got[0] != kindChallenge {
		t.Fatalf("challenge: %x", got)
	}
	copy(nonce[:], got[1:])
	return c, nonce
}

func authBody(cert []byte, sig []byte) []byte {
	return append(append([]byte{kindAuth}, cert...), sig...)
}

func webClientWith(t *testing.T, env webEnv, cert tls.Certificate) *wsClient {
	t.Helper()
	c, nonce := challenged(t, env)
	c.raw(t, authBody(cert.Certificate[0], sign(t, cert.PrivateKey.(*ecdsa.PrivateKey), authMessage(nonce, testOrigin))))
	c.me = sha256.Sum256(cert.Certificate[0])
	return c
}

func webJoined(t *testing.T, env webEnv, peers ...deviceID) *wsClient {
	t.Helper()
	c := webClientWith(t, env, p256Cert(t))
	c.raw(t, helloBody(peers...))
	c.raw(t, []byte{kindPing})
	if got := c.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("pong: %x", got)
	}
	return c
}

func reasonCounts(t *testing.T, logs *syncBuffer) map[string]int {
	t.Helper()
	out := map[string]int{}
	for _, msg := range []string{"rejected", "closed"} {
		for _, rec := range logLines(t, logs, msg) {
			if r, ok := rec["reason"].(string); ok {
				out[r]++
			}
		}
	}
	return out
}

func waitReason(t *testing.T, logs *syncBuffer, reason string, n int) {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for reasonCounts(t, logs)[reason] < n {
		if time.Now().After(deadline) {
			t.Fatalf("want %d %q, got %v", n, reason, reasonCounts(t, logs))
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestWebSessionRoutesToTCP(t *testing.T) {
	env := startWeb(t, fastLimits(), nil)
	webCert := p256Cert(t)
	webID := deviceID(sha256.Sum256(webCert.Certificate[0]))
	tcp := newClient(t, env.tcp, env.pin)
	tcp.hello(webID)
	w := webClientWith(t, env, webCert)
	w.raw(t, helloBody(tcp.id()))
	payload := randomBytes(t, 300)
	w.raw(t, append(append([]byte{kindSend}, tcp.id().bytes()...), payload...))
	if got := tcp.next(t); !bytes.Equal(got, deliverFrame(webID, payload)) {
		t.Fatalf("to tcp: %x", got)
	}
	tcp.send(webID, payload)
	if got := w.next(t); !bytes.Equal(got, deliverFrame(tcp.id(), payload)) {
		t.Fatalf("to web: %x", got)
	}
	for _, line := range bytes.Split(bytes.TrimSpace(env.logs.Bytes()), []byte("\n")) {
		if err := checkLogLine(line); err != nil {
			t.Fatalf("log %s: %v", line, err)
		}
		if bytes.Contains(line, payload[:8]) {
			t.Fatal("payload in log")
		}
	}
}

func TestWebSessionRooms(t *testing.T) {
	env := startWeb(t, roomLimits(), nil)
	opener := joined(t, env.tcp, env.pin)
	opener.open("AAAAAAAA")
	opener.ping()
	expect(t, opener, []byte{kindPong}, "pong")
	w := webJoined(t, env)
	w.raw(t, roomFrame(kindRoomJoin, "AAAAAAAA"))
	if got := w.next(t); !bytes.Equal(got, roomPeerFrame(opener.id())) {
		t.Fatalf("web peer: %x", got)
	}
	expect(t, opener, roomPeerFrame(w.me), "opener peer")
}

func TestWebOriginRefused(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	cases := map[string][]string{
		"missing":        nil,
		"other":          {"https://evil.test"},
		"trailing slash": {testOrigin + "/"},
		"doubled":        {testOrigin, testOrigin},
	}
	for name, origins := range cases {
		_, resp, err := dialWS(t, env, origins...)
		if err == nil || resp == nil || resp.StatusCode != http.StatusForbidden {
			t.Fatalf("%s: upgraded or wrong status: %v %v", name, err, resp)
		}
	}
	waitReason(t, env.logs, "origin", len(cases))
}

func TestWebAuthRefused(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	own := p256Cert(t)
	ownKey := own.PrivateKey.(*ecdsa.PrivateKey)
	other, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	cases := map[string]func(nonce [32]byte) []byte{
		"other key": func(n [32]byte) []byte {
			return authBody(own.Certificate[0], sign(t, other, authMessage(n, testOrigin)))
		},
		"no label": func(n [32]byte) []byte { return authBody(own.Certificate[0], sign(t, ownKey, n[:])) },
		"rsa cert": func(n [32]byte) []byte {
			return authBody(rsaCert(t).Certificate[0], sign(t, ownKey, authMessage(n, testOrigin)))
		},
		"p384 cert": func(n [32]byte) []byte {
			return authBody(p384Cert(t).Certificate[0], sign(t, ownKey, authMessage(n, testOrigin)))
		},
		"garbage cert": func(n [32]byte) []byte {
			return authBody([]byte("not a certificate"), sign(t, ownKey, authMessage(n, testOrigin)))
		},
		"truncated":  func([32]byte) []byte { return append([]byte{kindAuth}, make([]byte, 10)...) },
		"bad scalar": func([32]byte) []byte { return authBody(own.Certificate[0], make([]byte, 64)) },
	}
	for name, body := range cases {
		c, nonce := challenged(t, env)
		c.raw(t, body(nonce))
		if !c.closed(t) {
			t.Fatalf("%s: session stayed open", name)
		}
	}
	waitReason(t, env.logs, "auth", len(cases))
	c, _ := challenged(t, env)
	c.raw(t, helloBody())
	if !c.closed(t) {
		t.Fatal("hello before auth stayed open")
	}
	waitReason(t, env.logs, "bad-frame", 1)
}

func TestWebAuthUsesConfiguredOrigin(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	cert := p256Cert(t)
	c, nonce := challenged(t, env)
	c.raw(t, authBody(cert.Certificate[0], sign(t, cert.PrivateKey.(*ecdsa.PrivateKey), authMessage(nonce, "https://evil.test"))))
	if !c.closed(t) {
		t.Fatal("signature over another origin accepted")
	}
	waitReason(t, env.logs, "auth", 1)
}

func TestWebAllowList(t *testing.T) {
	listed := p256Cert(t)
	env := startWeb(t, fastLimits(), allowOf(listed))
	c := webClientWith(t, env, p256Cert(t))
	c.raw(t, helloBody())
	if !c.closed(t) {
		t.Fatal("unlisted web device kept its session")
	}
	waitReason(t, env.logs, "not-allowed", 1)
	ok := webClientWith(t, env, listed)
	ok.raw(t, helloBody())
	ok.raw(t, []byte{kindPing})
	if got := ok.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("listed: %x", got)
	}
}

func TestWebBadMessages(t *testing.T) {
	lim := fastLimits()
	lim.MaxFrame = 1024
	env := startWeb(t, lim, nil)
	text := webJoined(t, env)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_ = text.conn.Write(ctx, websocket.MessageText, []byte{kindPing})
	if !text.closed(t) {
		t.Fatal("text message kept the session")
	}
	big := webJoined(t, env)
	big.raw(t, make([]byte, 1025))
	if !big.closed(t) {
		t.Fatal("oversize message kept the session")
	}
	huge := webJoined(t, env)
	huge.raw(t, make([]byte, 4096))
	if !huge.closed(t) {
		t.Fatal("far oversize message kept the session")
	}
	waitReason(t, env.logs, "bad-frame", 3)
}

func TestWebAuthDeadline(t *testing.T) {
	lim := fastLimits()
	lim.Handshake = 200 * time.Millisecond
	lim.MaxPerIP = 1
	env := startWeb(t, lim, nil)
	c, _ := challenged(t, env)
	if !c.closed(t) {
		t.Fatal("silent browser kept its connection")
	}
	deadline := time.Now().Add(3 * time.Second)
	for {
		conn, _, err := dialWS(t, env, testOrigin)
		if err == nil {
			_ = conn.CloseNow()
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("slot never freed: %v", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func TestWebPingsAreRateLimited(t *testing.T) {
	lim := roomLimits()
	lim.Burst, lim.Refill, lim.MinCost = 10*1024, 10*1024, 1024
	env := startWeb(t, lim, nil)
	c := webJoined(t, env)
	start := time.Now()
	done := make(chan struct{})
	go func() {
		defer close(done)
		_, _, _ = c.conn.Read(context.Background())
	}()
	for range 20 {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		if err := c.conn.Ping(ctx); err != nil {
			t.Fatal(err)
		}
		cancel()
	}
	if took := time.Since(start); took < 800*time.Millisecond {
		t.Fatalf("20 pings at 10 a second after a burst of 10 took only %v", took)
	}
	_ = c.conn.CloseNow()
	<-done
}
