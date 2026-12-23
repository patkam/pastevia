package main

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"strings"
	"testing"
	"time"
)

var (
	logKeys    = map[string]bool{"time": true, "level": true, "msg": true, "addr": true, "peer": true, "peers": true, "reason": true, "device": true, "pin": true, "devices": true, "error": true}
	logMsgs    = map[string]bool{"listening": true, "connected": true, "hello": true, "closed": true, "rejected": true, "allow-reloaded": true, "allow-kept": true}
	logReasons = map[string]bool{"bad-frame": true, "timeout": true, "replaced": true, "capacity": true, "ip-limit": true, "tls": true, "gone": true, "shutdown": true, "busy": true, "not-allowed": true, "room-abuse": true, "origin": true, "auth": true, "accept": true, "removed": true}
	peerShape  = regexp.MustCompile(`^[0-9a-f]{8}$`)
	fullShape  = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

func checkLogLine(line []byte) error {
	var rec map[string]any
	if err := json.Unmarshal(line, &rec); err != nil {
		return err
	}
	for k := range rec {
		if !logKeys[k] {
			return fmt.Errorf("key %q not allowed", k)
		}
	}
	if msg, _ := rec["msg"].(string); !logMsgs[msg] {
		return fmt.Errorf("msg %q not allowed", rec["msg"])
	}
	if r, ok := rec["reason"]; ok {
		if s, _ := r.(string); !logReasons[s] {
			return fmt.Errorf("reason %q not allowed", r)
		}
	}
	if p, ok := rec["peer"]; ok {
		if s, _ := p.(string); !peerShape.MatchString(s) {
			return fmt.Errorf("peer %q has the wrong shape", p)
		}
	}
	if d, ok := rec["device"]; ok {
		if s, _ := d.(string); !fullShape.MatchString(s) || rec["msg"] != "rejected" || rec["reason"] != "not-allowed" {
			return fmt.Errorf("device %q outside a not-allowed rejection", d)
		}
	}
	if p, ok := rec["pin"]; ok {
		if s, _ := p.(string); !fullShape.MatchString(s) || rec["msg"] != "listening" {
			return fmt.Errorf("pin %q outside listening", p)
		}
	}
	if _, ok := rec["devices"]; ok && rec["msg"] != "allow-reloaded" {
		return errors.New("devices outside allow-reloaded")
	}
	if _, ok := rec["error"]; ok && rec["msg"] != "allow-kept" {
		return errors.New("error outside allow-kept")
	}
	if _, ok := rec["addr"]; ok && rec["msg"] != "listening" {
		return errors.New("addr outside listening")
	}
	return nil
}

func TestLogsCarryNoPayload(t *testing.T) {
	lim := fastLimits()
	lim.MaxConns = 4
	addr, pin, logs := startServer(t, lim)
	marker := []byte("PV26-MARKER-" + hex.EncodeToString(randomBytes(t, 8)))
	bCert := p256Cert(t)
	a := newClient(t, addr, pin)
	b := newClientWith(t, addr, pin, bCert)
	a.hello(b.id())
	b.hello(a.id())
	b.ping()
	b.next(t)
	a.send(b.id(), marker)
	b.next(t)
	a.send(id(77), marker)
	a.next(t)
	b2 := newClientWith(t, addr, pin, bCert)
	b2.hello(a.id())
	b2.ping()
	b2.next(t)
	b.closed(t)
	c, err := dialWith(t, addr, clientConfig(pin, nil, alpn), nil)
	refusedAfterDial(t, c, err)
	time.Sleep(100 * time.Millisecond)
	joined(t, addr, pin, id(1))
	joined(t, addr, pin, id(1))
	refused(t, addr, pin)
	time.Sleep(200 * time.Millisecond)

	out := logs.Bytes()
	seen := map[string]bool{}
	for _, line := range bytes.Split(bytes.TrimSpace(out), []byte("\n")) {
		if err := checkLogLine(line); err != nil {
			t.Fatalf("%v in %s", err, line)
		}
		var rec map[string]any
		_ = json.Unmarshal(line, &rec)
		seen[rec["msg"].(string)] = true
	}
	for _, msg := range []string{"listening", "connected", "hello", "closed", "rejected"} {
		if !seen[msg] {
			t.Fatalf("no %q line; the check saw nothing to judge", msg)
		}
	}
	if bytes.Contains(out, marker) {
		t.Fatal("payload marker in logs")
	}
	for _, cl := range []*client{a, b} {
		full := hex.EncodeToString(cl.me[:])
		if bytes.Contains(out, []byte(full)) || bytes.Contains(out, []byte(full[8:24])) {
			t.Fatal("full device id in logs")
		}
		if bytes.Contains(out, []byte(cl.conn.LocalAddr().String())) {
			t.Fatal("client address in logs")
		}
	}
	short := hex.EncodeToString(id(77).bytes()[:4])
	if bytes.Contains(out, []byte(short)) {
		t.Fatal("target id in logs")
	}
}

func TestLogCheckerBites(t *testing.T) {
	good := []byte(`{"time":"t","level":"INFO","msg":"hello","peer":"0a0b0c0d","peers":2}`)
	if err := checkLogLine(good); err != nil {
		t.Fatalf("good line refused: %v", err)
	}
	bad := map[string]string{
		"payload key":      `{"time":"t","level":"INFO","msg":"hello","payload":"x"}`,
		"remote key":       `{"time":"t","level":"INFO","msg":"connected","remote":"1.2.3.4:5"}`,
		"unknown msg":      `{"time":"t","level":"INFO","msg":"frame"}`,
		"not json":         `msg=hello`,
		"unknown reason":   `{"time":"t","level":"INFO","msg":"closed","reason":"PV26-MARKER"}`,
		"long peer":        `{"time":"t","level":"INFO","msg":"hello","peer":"0a0b0c0d0e0f"}`,
		"addr on connect":  `{"time":"t","level":"INFO","msg":"connected","addr":"1.2.3.4:5"}`,
		"device on closed": `{"time":"t","level":"INFO","msg":"closed","reason":"gone","device":"` + strings.Repeat("ab", 32) + `"}`,
		"error on hello":   `{"time":"t","level":"INFO","msg":"hello","error":"x"}`,
		"devices on hello": `{"time":"t","level":"INFO","msg":"hello","devices":2}`,
		"short pin":        `{"time":"t","level":"INFO","msg":"listening","pin":"` + strings.Repeat("a", 63) + `"}`,
	}
	for name, line := range bad {
		if checkLogLine([]byte(line)) == nil {
			t.Fatalf("%s: checker let it through", name)
		}
	}
}
