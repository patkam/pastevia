package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func writeAllow(t *testing.T, body string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "allow.txt")
	if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestLoadAllowAcceptsIdsNamesAndBlankLines(t *testing.T) {
	a, b := id(1), id(2)
	body := "\ufeff" + strings.ToUpper(hex.EncodeToString(a[:])) + " laptop\r\n\r\n" +
		hex.EncodeToString(b[:]) + "\r\n" + hex.EncodeToString(b[:]) + "\r\n"
	got, err := loadAllow(writeAllow(t, body))
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 {
		t.Fatalf("got %d ids", len(got))
	}
	for _, want := range []deviceID{a, b} {
		if _, ok := got[want]; !ok {
			t.Fatalf("missing %x", want)
		}
	}
}

func TestLoadAllowEmptyRefusesEveryone(t *testing.T) {
	for _, body := range []string{"", "\n \r\n\n"} {
		got, err := loadAllow(writeAllow(t, body))
		if err != nil || got == nil || len(got) != 0 {
			t.Fatalf("%q: got %v, %v; want an empty non-nil list", body, got, err)
		}
	}
	addr, pin, _ := startServerAllow(t, fastLimits(), map[deviceID]struct{}{})
	c := newClient(t, addr, pin)
	c.hello(id(1))
	if !c.closed(t) {
		t.Fatal("empty allow-list let a device in")
	}
}

func TestLoadAllowRefuses(t *testing.T) {
	good := hex.EncodeToString(id(1).bytes())
	cases := map[string]struct{ body, want string }{
		"short id": {good + "\n" + good[:62] + "\n", "line 2"},
		"not hex":  {strings.Repeat("zz", 32) + "\n", "line 1"},
	}
	for name, c := range cases {
		if _, err := loadAllow(writeAllow(t, c.body)); err == nil || !strings.Contains(err.Error(), c.want) {
			t.Fatalf("%s: err %v, want %q", name, err, c.want)
		}
	}
	missing := filepath.Join(t.TempDir(), "absent.txt")
	if _, err := loadAllow(missing); err == nil || !strings.Contains(err.Error(), "absent.txt") {
		t.Fatalf("missing: err %v", err)
	}
}

func allowOf(certs ...tls.Certificate) map[deviceID]struct{} {
	allow := map[deviceID]struct{}{}
	for _, c := range certs {
		allow[sha256.Sum256(c.Certificate[0])] = struct{}{}
	}
	return allow
}

func logLines(t *testing.T, logs *syncBuffer, msg string) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, line := range bytes.Split(bytes.TrimSpace(logs.Bytes()), []byte("\n")) {
		var rec map[string]any
		if err := json.Unmarshal(line, &rec); err != nil {
			t.Fatal(err)
		}
		if rec["msg"] == msg {
			out = append(out, rec)
		}
	}
	return out
}

func TestListedDeviceIsRouted(t *testing.T) {
	aCert, bCert := p256Cert(t), p256Cert(t)
	addr, pin, _ := startServerAllow(t, fastLimits(), allowOf(aCert, bCert))
	a, b := newClientWith(t, addr, pin, aCert), newClientWith(t, addr, pin, bCert)
	a.hello(b.id())
	b.hello(a.id())
	b.ping()
	b.next(t)
	a.send(b.id(), []byte{7})
	if got := b.next(t); !bytes.Equal(got, deliverFrame(a.id(), []byte{7})) {
		t.Fatalf("got %x", got)
	}
}

func TestUnlistedDeviceClosedBeforeHello(t *testing.T) {
	aCert, bCert := p256Cert(t), p256Cert(t)
	addr, pin, logs := startServerAllow(t, fastLimits(), allowOf(aCert))
	b := newClientWith(t, addr, pin, bCert)
	b.hello(sha256.Sum256(aCert.Certificate[0]))
	b.ping()
	if !b.closed(t) {
		t.Fatal("unlisted device kept the connection")
	}
	time.Sleep(100 * time.Millisecond)
	want := hex.EncodeToString(b.me[:])
	for _, rec := range logLines(t, logs, "rejected") {
		if rec["reason"] == "not-allowed" && rec["device"] == want {
			return
		}
	}
	t.Fatalf("no not-allowed line for %s in %s", want, logs.Bytes())
}

func TestRefusalFreesIPSlot(t *testing.T) {
	lim := fastLimits()
	lim.MaxPerIP = 1
	aCert := p256Cert(t)
	addr, pin, _ := startServerAllow(t, lim, allowOf(aCert))
	b := newClient(t, addr, pin)
	b.hello()
	if !b.closed(t) {
		t.Fatal("unlisted device kept the connection")
	}
	time.Sleep(100 * time.Millisecond)
	a := newClientWith(t, addr, pin, aCert)
	a.hello(id(1))
	a.ping()
	if got := a.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("pong: %x", got)
	}
}

func TestListeningLogsPin(t *testing.T) {
	_, pin, logs := startServer(t, fastLimits())
	time.Sleep(50 * time.Millisecond)
	lines := logLines(t, logs, "listening")
	if len(lines) != 1 || lines[0]["pin"] != hex.EncodeToString(pin[:]) {
		t.Fatalf("listening lines %v, want pin %x", lines, pin)
	}
}
