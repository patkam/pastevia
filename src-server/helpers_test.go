package main

import (
	"bytes"
	"context"
	"crypto"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"io"
	"math/big"
	"net"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

type syncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *syncBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func selfSigned(t *testing.T, key crypto.Signer) tls.Certificate {
	t.Helper()
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     time.Now().Add(time.Hour),
		DNSNames:     []string{"accounts.test"},
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, key.Public(), key)
	if err != nil {
		t.Fatal(err)
	}
	return tls.Certificate{Certificate: [][]byte{der}, PrivateKey: key}
}

func ecCert(t *testing.T, curve elliptic.Curve) tls.Certificate {
	t.Helper()
	key, err := ecdsa.GenerateKey(curve, rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return selfSigned(t, key)
}

func put(t *testing.T, path, body string) string {
	t.Helper()
	if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

const goodClient = `{"web":{"client_id":"client-1","client_secret":"hush-hush","auth_uri":"https://x","project_id":"p"}}`

type fakeGoogle struct {
	*httptest.Server
	mu     sync.Mutex
	codes  map[string]url.Values
	sub    string
	claims func(map[string]any)
	calls  int
}

func startGoogle(t *testing.T) *fakeGoogle {
	t.Helper()
	f := &fakeGoogle{codes: map[string]url.Values{}, sub: "sub-1"}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /auth", func(w http.ResponseWriter, r *http.Request) {
		f.mu.Lock()
		defer f.mu.Unlock()
		code := secret()
		f.codes[code] = r.URL.Query()
		back := r.URL.Query().Get("redirect_uri") + "?" + url.Values{"state": {r.URL.Query().Get("state")}, "code": {code}}.Encode()
		http.Redirect(w, r, back, http.StatusFound)
	})
	mux.HandleFunc("POST /token", func(w http.ResponseWriter, r *http.Request) {
		f.mu.Lock()
		defer f.mu.Unlock()
		f.calls++
		asked, ok := f.codes[r.FormValue("code")]
		delete(f.codes, r.FormValue("code"))
		challenge := sha256.Sum256([]byte(r.FormValue("code_verifier")))
		if !ok || r.FormValue("client_id") != "client-1" || r.FormValue("client_secret") != "hush-hush" ||
			r.FormValue("grant_type") != "authorization_code" || r.FormValue("redirect_uri") != asked.Get("redirect_uri") ||
			asked.Get("code_challenge_method") != "S256" || asked.Get("scope") != "openid" ||
			base64.RawURLEncoding.EncodeToString(challenge[:]) != asked.Get("code_challenge") {
			http.Error(w, "invalid_grant", http.StatusBadRequest)
			return
		}
		claims := map[string]any{
			"iss": "https://accounts.google.com", "aud": "client-1", "sub": f.sub,
			"nonce": asked.Get("nonce"), "exp": time.Now().Add(time.Hour).Unix(),
		}
		if f.claims != nil {
			f.claims(claims)
		}
		raw, _ := json.Marshal(claims)
		_ = json.NewEncoder(w).Encode(map[string]string{"id_token": "h." + base64.RawURLEncoding.EncodeToString(raw) + ".s"})
	})
	f.Server = httptest.NewServer(mux)
	t.Cleanup(f.Close)
	return f
}

func (f *fakeGoogle) signInAs(sub string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.sub = sub
}

type rig struct {
	s      *server
	at     addrs
	google *fakeGoogle
	logs   *syncBuffer
	allow  string
	args   []string
	stop   func() int
}

func serverArgs(t *testing.T) (string, []string) {
	t.Helper()
	dir := t.TempDir()
	cert := ecCert(t, elliptic.P256())
	key, err := x509.MarshalPKCS8PrivateKey(cert.PrivateKey)
	if err != nil {
		t.Fatal(err)
	}
	at := func(name string) string { return filepath.Join(dir, name) }
	return at("allow.txt"), []string{
		"-web", "127.0.0.1:0", "-api", "127.0.0.1:0", "-origin", "https://accounts.test",
		"-cert", put(t, at("cert.pem"), string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: cert.Certificate[0]}))),
		"-key", put(t, at("key.pem"), string(pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: key}))),
		"-google", put(t, at("google.json"), goodClient),
		"-db", at("server.db"), "-allow", at("allow.txt"),
		"-relay-addr", "relay.test:47400", "-relay-pin", strings.Repeat("ab", 32),
	}
}

func startRig(t *testing.T) *rig {
	t.Helper()
	allow, args := serverArgs(t)
	return startWith(t, allow, args)
}

func startWith(t *testing.T, allow string, args []string) *rig {
	t.Helper()
	r := &rig{google: startGoogle(t), logs: &syncBuffer{}, allow: allow, args: args}
	ctx, cancel := context.WithCancel(context.Background())
	ready, code := make(chan struct{}), make(chan int, 1)
	go func() {
		code <- run(ctx, args, r.logs, func(s *server, at addrs) {
			s.google.auth, s.google.token = r.google.URL+"/auth", r.google.URL+"/token"
			r.s, r.at = s, at
			close(ready)
		})
	}()
	r.stop = sync.OnceValue(func() int { cancel(); return <-code })
	t.Cleanup(func() { r.stop() })
	select {
	case <-ready:
	case <-time.After(5 * time.Second):
		t.Fatalf("server never became ready: %s", r.logs)
	}
	return r
}

type phone struct {
	t    *testing.T
	r    *rig
	fp   string
	http *http.Client
}

func dialTo(addr net.Addr, cfg *tls.Config) *http.Client {
	return &http.Client{
		Timeout: 5 * time.Second,
		Transport: &http.Transport{
			TLSClientConfig: cfg, DisableKeepAlives: true,
			DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
				return (&net.Dialer{}).DialContext(ctx, "tcp", addr.String())
			},
		},
	}
}

func (r *rig) phone(t *testing.T) *phone {
	t.Helper()
	return r.phoneWith(t, ecCert(t, elliptic.P256()))
}

func (r *rig) phoneWith(t *testing.T, cert tls.Certificate) *phone {
	t.Helper()
	sum := sha256.Sum256(cert.Certificate[0])
	return &phone{t: t, r: r, fp: hex.EncodeToString(sum[:]), http: dialTo(r.at.api, &tls.Config{
		InsecureSkipVerify: true, Certificates: []tls.Certificate{cert},
	})}
}

func (p *phone) do(method, path, body string) (int, map[string]any) {
	p.t.Helper()
	req, err := http.NewRequest(method, "https://accounts.test"+path, strings.NewReader(body))
	if err != nil {
		p.t.Fatal(err)
	}
	resp, err := p.http.Do(req)
	if err != nil {
		p.t.Fatalf("%s %s: %v", method, path, err)
	}
	defer resp.Body.Close()
	var out map[string]any
	raw, _ := io.ReadAll(resp.Body)
	_ = json.Unmarshal(raw, &out)
	return resp.StatusCode, out
}

func (p *phone) want(status int, method, path, body string) map[string]any {
	p.t.Helper()
	got, out := p.do(method, path, body)
	if got != status {
		p.t.Fatalf("%s %s: %d %v, want %d", method, path, got, out, status)
	}
	return out
}

func (r *rig) browser(t *testing.T) *http.Client {
	t.Helper()
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	c := dialTo(r.at.web, &tls.Config{InsecureSkipVerify: true})
	own := c.Transport
	c.Transport = tripper(func(req *http.Request) (*http.Response, error) {
		if req.URL.Host == "accounts.test" {
			return own.RoundTrip(req)
		}
		return http.DefaultTransport.RoundTrip(req)
	})
	c.Jar = jar
	return c
}

type tripper func(*http.Request) (*http.Response, error)

func (f tripper) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func visit(t *testing.T, c *http.Client, link string) (int, string, *http.Response) {
	t.Helper()
	resp, err := c.Get(link)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, string(body), resp
}

func (p *phone) begin(name string) (string, string) {
	p.t.Helper()
	body, _ := json.Marshal(map[string]string{"name": name})
	out := p.want(http.StatusOK, "POST", "/v1/login", string(body))
	return out["id"].(string), out["url"].(string)
}

func (p *phone) signIn(name, sub string) {
	p.t.Helper()
	p.r.google.signInAs(sub)
	id, link := p.begin(name)
	if code, body, _ := visit(p.t, p.r.browser(p.t), link); code != http.StatusOK {
		p.t.Fatalf("browser: %d %s", code, body)
	}
	if out := p.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["status"] != "done" {
		p.t.Fatalf("login %v", out)
	}
}

func (p *phone) listed() []string {
	p.t.Helper()
	var out []string
	for _, d := range p.want(http.StatusOK, "GET", "/v1/account", "")["devices"].([]any) {
		out = append(out, d.(map[string]any)["fp"].(string))
	}
	return out
}

func (r *rig) allowed(t *testing.T) []string {
	t.Helper()
	body, err := os.ReadFile(r.allow)
	if err != nil {
		t.Fatal(err)
	}
	return strings.Fields(string(body))
}
