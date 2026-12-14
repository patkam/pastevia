package main

import (
	"bytes"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestHealthHandler(t *testing.T) {
	for path, want := range map[string]int{"/healthz": http.StatusOK, "/": http.StatusNotFound} {
		rec := httptest.NewRecorder()
		healthHandler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, path, nil))
		if rec.Code != want {
			t.Fatalf("%s: code %d, want %d", path, rec.Code, want)
		}
	}
	rec := httptest.NewRecorder()
	healthHandler().ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/healthz", nil))
	if rec.Body.String() != "ok" {
		t.Fatalf("body %q", rec.Body.String())
	}
}

func freeAddr(t *testing.T) string {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := ln.Addr().String()
	_ = ln.Close()
	return addr
}

func TestRunHealthAndProbe(t *testing.T) {
	health := freeAddr(t)
	startRun(t, "-health", health)
	var errOut bytes.Buffer
	if code := run([]string{"-probe", "http://" + health + "/healthz"}, &errOut, nil); code != 0 {
		t.Fatalf("probe exit %d: %s", code, errOut.String())
	}
}

func TestProbeFails(t *testing.T) {
	var errOut bytes.Buffer
	if code := run([]string{"-probe", "http://" + freeAddr(t) + "/healthz"}, &errOut, nil); code != 1 || errOut.Len() == 0 {
		t.Fatalf("closed port: exit %d, stderr %q", code, errOut.String())
	}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()
	errOut.Reset()
	if code := run([]string{"-probe", srv.URL}, &errOut, nil); code != 1 || !strings.Contains(errOut.String(), "500") {
		t.Fatalf("500: exit %d, stderr %q", code, errOut.String())
	}
}

func TestRunHealthAddressInUse(t *testing.T) {
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	certPath, keyPath, _ := writePEM(t)
	var errOut bytes.Buffer
	readied := false
	code := run([]string{"-addr", "127.0.0.1:0", "-cert", certPath, "-key", keyPath, "-health", held.Addr().String()}, &errOut, func(net.Addr) { readied = true })
	if code != 2 || readied || !strings.Contains(errOut.String(), held.Addr().String()) {
		t.Fatalf("exit %d, ready %v, stderr %q", code, readied, errOut.String())
	}
}
