package main

import (
	"bytes"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"io"
	"log"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const wantCSP = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"

const testOrigin = "https://relay.test"

type webEnv struct {
	tcp, web string
	pin      [32]byte
	logs     *syncBuffer
	root     string
	srv      *Server
}

func webRoot(t *testing.T) string {
	t.Helper()
	parent := t.TempDir()
	root := filepath.Join(parent, "web")
	if err := os.MkdirAll(filepath.Join(root, "sub"), 0o700); err != nil {
		t.Fatal(err)
	}
	files := map[string]string{
		filepath.Join(root, "index.html"):  "<!doctype html>index",
		filepath.Join(root, "app.js"):      "app()",
		filepath.Join(parent, "relay.key"): "secret",
	}
	for p, body := range files {
		if err := os.WriteFile(p, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	return root
}

func startWeb(t *testing.T, lim Limits, allow map[deviceID]struct{}) webEnv {
	t.Helper()
	root := webRoot(t)
	dir, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = dir.Close() })
	cert := p256Cert(t)
	logs := &syncBuffer{}
	s := NewServer(cert, lim, slog.New(slog.NewJSONHandler(logs, nil)))
	s.allow = allow
	tcp, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	web, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 2)
	go func() { done <- s.Serve(tcp) }()
	go func() { done <- s.ServeWeb(web, p256Cert(t), webConfig{origin: testOrigin, root: dir}) }()
	t.Cleanup(func() {
		_ = s.Close()
		<-done
		<-done
	})
	return webEnv{tcp: tcp.Addr().String(), web: web.Addr().String(), pin: sha256.Sum256(cert.Certificate[0]), logs: logs, root: root, srv: s}
}

func webHTTP() *http.Client {
	return &http.Client{
		Timeout: 3 * time.Second,
		Transport: &http.Transport{
			TLSClientConfig:   &tls.Config{InsecureSkipVerify: true, MinVersion: tls.VersionTLS13},
			DisableKeepAlives: true,
		},
	}
}

func get(t *testing.T, method, url string) (*http.Response, string, error) {
	t.Helper()
	req, err := http.NewRequest(method, url, nil)
	if err != nil {
		t.Fatal(err)
	}
	resp, err := webHTTP().Do(req)
	if err != nil {
		return nil, "", err
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(resp.Body)
	return resp, string(body), nil
}

func checkHeaders(t *testing.T, what string, resp *http.Response) {
	t.Helper()
	h := resp.Header
	if h.Get("Content-Security-Policy") != wantCSP || h.Get("X-Content-Type-Options") != "nosniff" || h.Get("Referrer-Policy") != "no-referrer" || h.Get("Strict-Transport-Security") != "max-age=2592000" {
		t.Fatalf("%s: headers %v", what, h)
	}
}

func TestParseOrigin(t *testing.T) {
	for _, ok := range []string{"https://relay.test", "https://relay.test:8443"} {
		if got, err := parseOrigin(ok); err != nil || got != ok {
			t.Fatalf("%q: %q %v", ok, got, err)
		}
	}
	for _, bad := range []string{"http://relay.test", "https://relay.test/", "https://relay.test/x", "https://u@relay.test", "https://relay.test?a", "https://relay.test#f", "relay.test", "https://", ""} {
		if _, err := parseOrigin(bad); err == nil {
			t.Fatalf("%q accepted", bad)
		}
	}
}

func TestWebServesFilesWithHeaders(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	resp, body, err := get(t, "GET", "https://"+env.web+"/")
	if err != nil || resp.StatusCode != 200 || body != "<!doctype html>index" {
		t.Fatalf("index: %v %v %q", err, resp, body)
	}
	checkHeaders(t, "index", resp)
	resp, body, err = get(t, "GET", "https://"+env.web+"/app.js")
	if err != nil || resp.StatusCode != 200 || body != "app()" {
		t.Fatalf("app.js: %v %q", err, body)
	}
	checkHeaders(t, "app.js", resp)
	if resp, _, err := get(t, "HEAD", "https://"+env.web+"/app.js"); err != nil || resp.StatusCode != 200 {
		t.Fatalf("head: %v", err)
	}
}

func TestWebNoListingNoTraversal(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	for _, path := range []string{"/sub/", "/sub", "/missing", "/../relay.key", "/%2e%2e/relay.key", "/sub/../../relay.key"} {
		resp, body, err := get(t, "GET", "https://"+env.web+path)
		if err != nil || resp.StatusCode != 404 || strings.Contains(body, "secret") {
			t.Fatalf("%s: %v %v %q", path, err, resp, body)
		}
		checkHeaders(t, path, resp)
	}
}

func TestWebMethods(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	resp, _, err := get(t, "POST", "https://"+env.web+"/")
	if err != nil || resp.StatusCode != 405 {
		t.Fatalf("post: %v %v", err, resp)
	}
	checkHeaders(t, "post", resp)
}

func TestWebSharesConnLimits(t *testing.T) {
	lim := fastLimits()
	lim.MaxPerIP = 1
	env := startWeb(t, lim, nil)
	c := joined(t, env.tcp, env.pin, id(1))
	if _, _, err := get(t, "GET", "https://"+env.web+"/"); err == nil {
		t.Fatal("web connection accepted past the per-IP cap")
	}
	_ = c.conn.Close()
	deadline := time.Now().Add(3 * time.Second)
	for {
		resp, _, err := get(t, "GET", "https://"+env.web+"/")
		if err == nil && resp.StatusCode == 200 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("slot never freed: %v", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func TestRunWebFlags(t *testing.T) {
	certPath, keyPath, _ := writePEM(t)
	root := webRoot(t)
	web := []string{"-web", "127.0.0.1:0", "-web-cert", certPath, "-web-key", keyPath, "-web-root", root, "-web-origin", testOrigin}
	without := func(flag string) []string {
		var out []string
		for i := 0; i < len(web); i += 2 {
			if web[i] != flag {
				out = append(out, web[i], web[i+1])
			}
		}
		return out
	}
	base := []string{"-cert", certPath, "-key", keyPath}
	cases := map[string]struct {
		args []string
		want string
	}{
		"no web-cert":     {without("-web-cert"), "-web-cert"},
		"no web-key":      {without("-web-key"), "-web-key"},
		"no web-root":     {without("-web-root"), "-web-root"},
		"no web-origin":   {without("-web-origin"), "-web-origin"},
		"web-root alone":  {[]string{"-web-root", root}, "-web"},
		"bad origin":      {append(without("-web-origin"), "-web-origin", "http://relay.test"), "-web-origin"},
		"root not a dir":  {append(without("-web-root"), "-web-root", certPath), "-web-root"},
		"bad web key":     {append(without("-web-key"), "-web-key", certPath), "web"},
		"bad web address": {append(without("-web"), "-web", "127.0.0.1:99999"), "99999"},
	}
	for name, c := range cases {
		var errOut bytes.Buffer
		if code := run(append(append([]string{"-addr", "127.0.0.1:0"}, base...), c.args...), &errOut, nil); code != 2 {
			t.Fatalf("%s: exit %d (%s)", name, code, errOut.String())
		}
		if !strings.Contains(errOut.String(), c.want) {
			t.Fatalf("%s: message %q lacks %q", name, errOut.String(), c.want)
		}
	}
	live, err := os.MkdirTemp("", "relay-web-run")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(live) })
	if err := os.WriteFile(filepath.Join(live, "index.html"), []byte("<!doctype html>index"), 0o600); err != nil {
		t.Fatal(err)
	}
	addr := freeAddr(t)
	startRun(t, "-web", addr, "-web-cert", certPath, "-web-key", keyPath, "-web-root", live, "-web-origin", testOrigin)
	deadline := time.Now().Add(3 * time.Second)
	for {
		resp, body, err := get(t, "GET", "https://"+addr+"/")
		if err == nil && resp.StatusCode == 200 && body == "<!doctype html>index" {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("run did not serve the web root: %v", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func keepAliveClient() *http.Client {
	return &http.Client{
		Timeout:   3 * time.Second,
		Transport: &http.Transport{TLSClientConfig: &tls.Config{InsecureSkipVerify: true, MinVersion: tls.VersionTLS13}},
	}
}

func TestCloseWithOpenWebConnection(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	resp, err := keepAliveClient().Get("https://" + env.web + "/")
	if err != nil {
		t.Fatal(err)
	}
	_, _ = io.ReadAll(resp.Body)
	_ = resp.Body.Close()
	done := make(chan struct{})
	go func() {
		_ = env.srv.Close()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(3 * time.Second):
		t.Fatal("Server.Close deadlocked with an open web connection")
	}
}

func TestWebIdleConnectionFreesSlot(t *testing.T) {
	lim := fastLimits()
	lim.MaxPerIP = 1
	lim.Idle = 300 * time.Millisecond
	env := startWeb(t, lim, nil)
	resp, err := keepAliveClient().Get("https://" + env.web + "/")
	if err != nil {
		t.Fatal(err)
	}
	_, _ = io.ReadAll(resp.Body)
	_ = resp.Body.Close()
	deadline := time.Now().Add(3 * time.Second)
	for {
		resp, _, err := get(t, "GET", "https://"+env.web+"/")
		if err == nil && resp.StatusCode == 200 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("idle keep-alive connection held the per-IP slot: %v", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func TestWebErrorsStayOutOfStandardLog(t *testing.T) {
	var std syncBuffer
	log.SetOutput(&std)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	env := startWeb(t, DefaultLimits(), nil)
	c, err := net.Dial("tcp", env.web)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = c.Write([]byte("not a tls client hello\r\n\r\n"))
	_ = c.SetReadDeadline(time.Now().Add(2 * time.Second))
	_, _ = io.ReadAll(c)
	_ = c.Close()
	time.Sleep(100 * time.Millisecond)
	if got := std.Bytes(); len(got) != 0 {
		t.Fatalf("web listener wrote to the standard log: %q", got)
	}
}

func TestWebHidesDotfiles(t *testing.T) {
	env := startWeb(t, DefaultLimits(), nil)
	for _, name := range []string{".env", filepath.Join("sub", ".env"), filepath.Join(".git", "config")} {
		p := filepath.Join(env.root, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("secret"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	for _, path := range []string{"/.env", "/sub/.env", "/.git/config", "/%2eenv"} {
		resp, body, err := get(t, "GET", "https://"+env.web+path)
		if err != nil || resp.StatusCode != 404 || strings.Contains(body, "secret") {
			t.Fatalf("%s: %v %v %q", path, err, resp, body)
		}
	}
}

func TestAuthFixtureFromRust(t *testing.T) {
	raw, err := os.ReadFile(filepath.Join("testdata", "rust-auth.json"))
	if err != nil {
		t.Fatal(err)
	}
	var f struct{ Cert, Nonce, Origin, Sig string }
	if err := json.Unmarshal(raw, &f); err != nil {
		t.Fatal(err)
	}
	cert, _ := hex.DecodeString(f.Cert)
	sig, _ := hex.DecodeString(f.Sig)
	n, _ := hex.DecodeString(f.Nonce)
	var nonce [32]byte
	copy(nonce[:], n)
	body := append(append([]byte{kindAuth}, cert...), sig...)
	id, err := verifyAuth(body, nonce, f.Origin)
	if err != nil || id != deviceID(sha256.Sum256(cert)) {
		t.Fatalf("rust signature rejected: %v", err)
	}
	if _, err := verifyAuth(body, nonce, f.Origin+"x"); err != errAuth {
		t.Fatalf("changed origin: got %v", err)
	}
}
