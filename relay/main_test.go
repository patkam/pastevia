package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/x509"
	"encoding/hex"
	"encoding/pem"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func writePEM(t *testing.T) (string, string, [32]byte) {
	t.Helper()
	cert := p256Cert(t)
	key, err := x509.MarshalPKCS8PrivateKey(cert.PrivateKey)
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	certPath, keyPath := filepath.Join(dir, "relay.crt"), filepath.Join(dir, "relay.key")
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert.Certificate[0]})
	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: key})
	if os.WriteFile(certPath, certPEM, 0o600) != nil || os.WriteFile(keyPath, keyPEM, 0o600) != nil {
		t.Fatal("write pem")
	}
	return certPath, keyPath, sha256.Sum256(cert.Certificate[0])
}

func startRun(t *testing.T, args ...string) (string, [32]byte, *syncBuffer) {
	t.Helper()
	certPath, keyPath, pin := writePEM(t)
	ready := make(chan net.Addr, 1)
	logs := &syncBuffer{}
	go run(append([]string{"-addr", "127.0.0.1:0", "-cert", certPath, "-key", keyPath}, args...), logs, func(a net.Addr) { ready <- a })
	select {
	case a := <-ready:
		return a.String(), pin, logs
	case <-time.After(5 * time.Second):
		t.Fatal("run never became ready")
	}
	return "", pin, nil
}

func TestRunServesWithPemFiles(t *testing.T) {
	addr, pin, _ := startRun(t)
	a, b := pair(t, addr, pin)
	a.send(b.id(), []byte{1})
	if got := b.next(t); !bytes.Equal(got, deliverFrame(a.id(), []byte{1})) {
		t.Fatalf("got %x", got)
	}
}

func TestRunBadArgs(t *testing.T) {
	certPath, keyPath, _ := writePEM(t)
	cases := map[string]struct {
		args []string
		want string
	}{
		"unknown flag": {[]string{"-nope"}, "nope"},
		"missing cert": {[]string{"-key", keyPath}, "-cert"},
		"missing key":  {[]string{"-cert", certPath}, "-key"},
		"unreadable":   {[]string{"-cert", certPath, "-key", certPath + ".missing"}, "relay.crt.missing"},
		"bad address":  {[]string{"-addr", "127.0.0.1:99999", "-cert", certPath, "-key", keyPath}, "99999"},
		"extra args":   {[]string{"-cert", certPath, "-key", keyPath, "more"}, "more"},
		"zero conns":   {[]string{"-cert", certPath, "-key", keyPath, "-max-conns", "0"}, "-max-conns"},
		"negative ip":  {[]string{"-cert", certPath, "-key", keyPath, "-max-per-ip", "-1"}, "-max-per-ip"},
		"rate not int": {[]string{"-cert", certPath, "-key", keyPath, "-rate", "x"}, "rate"},
		"zero burst":   {[]string{"-cert", certPath, "-key", keyPath, "-burst", "0"}, "-burst"},
		"no allow":     {[]string{"-cert", certPath, "-key", keyPath, "-allow", certPath + ".absent"}, "relay.crt.absent"},
	}
	for name, c := range cases {
		var errOut bytes.Buffer
		if code := run(c.args, &errOut, nil); code != 2 {
			t.Fatalf("%s: exit %d", name, code)
		}
		if !strings.Contains(errOut.String(), c.want) {
			t.Fatalf("%s: message %q lacks %q", name, errOut.String(), c.want)
		}
	}
}

func TestRunAppliesAllowList(t *testing.T) {
	aCert := p256Cert(t)
	a := sha256.Sum256(aCert.Certificate[0])
	addr, pin, _ := startRun(t, "-allow", writeAllow(t, hex.EncodeToString(a[:])+"\n"))
	ca := newClientWith(t, addr, pin, aCert)
	ca.hello(id(1))
	ca.ping()
	if got := ca.next(t); !bytes.Equal(got, []byte{kindPong}) {
		t.Fatalf("pong: %x", got)
	}
	cb := newClient(t, addr, pin)
	cb.hello(a)
	if !cb.closed(t) {
		t.Fatal("unlisted device kept the connection")
	}
}

func TestRunAppliesPerIPFlag(t *testing.T) {
	addr, pin, _ := startRun(t, "-max-per-ip", "1")
	joined(t, addr, pin, id(1))
	if !refused(t, addr, pin) {
		t.Fatal("second connection from one IP was accepted")
	}
}
