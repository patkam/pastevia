package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/x509"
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

func TestRunServesWithPemFiles(t *testing.T) {
	certPath, keyPath, pin := writePEM(t)
	ready := make(chan net.Addr, 1)
	go run([]string{"-addr", "127.0.0.1:0", "-cert", certPath, "-key", keyPath}, &syncBuffer{}, func(a net.Addr) { ready <- a })
	var addr string
	select {
	case a := <-ready:
		addr = a.String()
	case <-time.After(5 * time.Second):
		t.Fatal("run never became ready")
	}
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
