package main

import (
	"context"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/tls"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"
)

func same(a, b []string) bool {
	a, b = slices.Clone(a), slices.Clone(b)
	slices.Sort(a)
	slices.Sort(b)
	return slices.Equal(a, b)
}

func TestTwoDevicesShareAnAccountAndReachTheAllowFile(t *testing.T) {
	r := startRig(t)
	a, b, other := r.phone(t), r.phone(t), r.phone(t)
	if len(r.allowed(t)) != 0 {
		t.Fatal("allow file not empty at start")
	}
	a.signIn("Laptop", "sub-1")
	b.signIn("โทรศัพท์", "sub-1")
	other.signIn("Else", "sub-2")
	for _, p := range []*phone{a, b} {
		if got := p.listed(); !same(got, []string{a.fp, b.fp}) {
			t.Fatalf("listed %v", got)
		}
	}
	if got := other.listed(); !same(got, []string{other.fp}) {
		t.Fatalf("other account sees %v", got)
	}
	if got := r.allowed(t); !same(got, []string{a.fp, b.fp, other.fp}) {
		t.Fatalf("allow file %v", got)
	}
	out := a.want(http.StatusOK, "GET", "/v1/account", "")
	relay := out["relay"].(map[string]any)
	if relay["addr"] != "relay.test:47400" || relay["pin"] != strings.Repeat("ab", 32) {
		t.Fatalf("relay %v", relay)
	}

	a.want(http.StatusNotFound, "DELETE", "/v1/devices/"+other.fp, "")
	if got := other.listed(); len(got) != 1 {
		t.Fatal("a device removed one of another account")
	}
	a.want(http.StatusNoContent, "PUT", "/v1/devices/self", `{"name":"Desk"}`)
	names := fmt.Sprint(b.want(http.StatusOK, "GET", "/v1/account", "")["devices"])
	if !strings.Contains(names, "Desk") || strings.Contains(names, "Laptop") {
		t.Fatalf("names %s", names)
	}
	a.want(http.StatusNoContent, "DELETE", "/v1/devices/"+b.fp, "")
	b.want(http.StatusNotFound, "GET", "/v1/account", "")
	if got := r.allowed(t); !same(got, []string{a.fp, other.fp}) {
		t.Fatalf("allow file after removal %v", got)
	}
}

func TestDeletingTheAccountOrItsLastDeviceLeavesNothing(t *testing.T) {
	r := startRig(t)
	a, b := r.phone(t), r.phone(t)
	a.signIn("A", "sub-1")
	b.signIn("B", "sub-1")
	a.want(http.StatusNoContent, "DELETE", "/v1/account", "")
	b.want(http.StatusNotFound, "GET", "/v1/account", "")
	a.want(http.StatusNotFound, "DELETE", "/v1/account", "")
	a.signIn("A", "sub-1")
	a.want(http.StatusNoContent, "DELETE", "/v1/devices/"+a.fp, "")
	if len(r.allowed(t)) != 0 {
		t.Fatal("allow file kept a device")
	}
	for _, table := range []string{"accounts", "devices", "logins"} {
		var n int
		if err := r.s.st.db.QueryRow("SELECT count(*) FROM " + table).Scan(&n); err != nil || n != 0 {
			t.Fatalf("%s holds %d rows, %v", table, n, err)
		}
	}
}

func TestOnlyTheDeviceThatStartedALoginIsBound(t *testing.T) {
	r := startRig(t)
	a, b := r.phone(t), r.phone(t)
	id, link := a.begin("A")
	b.want(http.StatusNotFound, "GET", "/v1/login/"+id, "")
	if out := a.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["status"] != "pending" {
		t.Fatalf("login %v", out)
	}
	if code, body, _ := visit(t, r.browser(t), link); code != http.StatusOK || !strings.Contains(body, "<p>A</p>") {
		t.Fatalf("browser: %d %s", code, body)
	}
	b.want(http.StatusNotFound, "GET", "/v1/account", "")
	if got := a.listed(); !same(got, []string{a.fp}) {
		t.Fatalf("listed %v", got)
	}
	if out := a.want(http.StatusConflict, "POST", "/v1/login", `{"name":"A"}`); out["error"] != "already-signed-in" {
		t.Fatalf("second login %v", out)
	}
}

func TestDeviceNameIsEscapedOnThePage(t *testing.T) {
	r := startRig(t)
	_, link := r.phone(t).begin("<script>x</script>")
	if _, body, _ := visit(t, r.browser(t), link); strings.Contains(body, "<script>") || !strings.Contains(body, "&lt;script&gt;") {
		t.Fatalf("page %s", body)
	}
}

func callback(t *testing.T, r *rig, c *http.Client, link string) string {
	t.Helper()
	var back string
	c.CheckRedirect = func(req *http.Request, _ []*http.Request) error {
		if req.URL.Path == callbackPath {
			back = req.URL.String()
			return http.ErrUseLastResponse
		}
		return nil
	}
	defer func() { c.CheckRedirect = nil }()
	visit(t, c, link)
	if back == "" {
		t.Fatal("no callback")
	}
	return back
}

func TestCallbackNeedsTheSameBrowserAndWorksOnce(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	id, link := a.begin("A")
	mine := r.browser(t)
	back := callback(t, r, mine, link)
	if code, _, _ := visit(t, r.browser(t), back); code != http.StatusNotFound {
		t.Fatalf("another browser finished the login: %d", code)
	}
	forged := strings.Replace(back, "state=", "state=x", 1)
	if code, _, _ := visit(t, mine, forged); code != http.StatusNotFound {
		t.Fatalf("forged state: %d", code)
	}
	if r.google.calls != 0 {
		t.Fatal("a refused callback reached Google")
	}
	cookies := mine.Jar.Cookies(mustURL(t, "https://accounts.test/"))
	if code, _, _ := visit(t, mine, back); code != http.StatusOK {
		t.Fatalf("callback: %d", code)
	}
	mine.Jar.SetCookies(mustURL(t, "https://accounts.test/"), []*http.Cookie{{Name: stateCookie, Value: cookies[0].Value, Path: "/", Secure: true}})
	if code, _, _ := visit(t, mine, back); code != http.StatusNotFound {
		t.Fatalf("replayed callback: %d", code)
	}
	if code, _, _ := visit(t, mine, link); code != http.StatusNotFound {
		t.Fatalf("used link: %d", code)
	}
	if out := a.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["status"] != "done" {
		t.Fatalf("login %v", out)
	}
}

func mustURL(t *testing.T, raw string) *url.URL {
	t.Helper()
	u, err := url.Parse(raw)
	if err != nil {
		t.Fatal(err)
	}
	return u
}

func TestBadGoogleAnswersBindNothing(t *testing.T) {
	r := startRig(t)
	cases := map[string]func(map[string]any){
		"issuer":   func(c map[string]any) { c["iss"] = "https://evil.test" },
		"audience": func(c map[string]any) { c["aud"] = "client-2" },
		"expired":  func(c map[string]any) { c["exp"] = time.Now().Add(-time.Second).Unix() },
		"nonce":    func(c map[string]any) { c["nonce"] = "other" },
		"no sub":   func(c map[string]any) { c["sub"] = "" },
		"long sub": func(c map[string]any) { c["sub"] = strings.Repeat("s", 256) },
		"shape":    func(c map[string]any) { c["aud"] = 7 },
	}
	r.s.logins.burst = 100
	for name, change := range cases {
		r.google.mu.Lock()
		r.google.claims = change
		r.google.mu.Unlock()
		a := r.phone(t)
		id, link := a.begin("A")
		if code, _, _ := visit(t, r.browser(t), link); code != http.StatusForbidden {
			t.Fatalf("%s: %d", name, code)
		}
		if out := a.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["status"] != "failed" || out["reason"] != "google" {
			t.Fatalf("%s: %v", name, out)
		}
		a.want(http.StatusNotFound, "GET", "/v1/account", "")
	}
	for _, token := range []string{"", "a.b", "a.!.c"} {
		if _, err := r.s.google.check(token, "n"); err == nil {
			t.Fatalf("token %q accepted", token)
		}
	}
	if len(r.allowed(t)) != 0 {
		t.Fatal("allow file grew")
	}
}

func TestRefusalAndOutageAtGoogleFailTheLogin(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	id, link := a.begin("A")
	c := r.browser(t)
	back := callback(t, r, c, link)
	denied := regexp.MustCompile(`code=[^&]*`).ReplaceAllString(back, "error=access_denied")
	if code, _, _ := visit(t, c, denied); code != http.StatusForbidden {
		t.Fatalf("denied: %d", code)
	}
	if out := a.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["reason"] != "denied" {
		t.Fatalf("denied: %v", out)
	}
	for _, token := range []string{"http://127.0.0.1:1/token", r.google.URL + "/absent", "::"} {
		id, link = a.begin("A")
		r.s.google.token = token
		visit(t, r.browser(t), link)
		if out := a.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["reason"] != "google" {
			t.Fatalf("%s: %v", token, out)
		}
	}
}

func TestLoginExpiresAndIsPurged(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	id, link := a.begin("A")
	c := r.browser(t)
	back := callback(t, r, c, link)
	r.s.st.now = func() time.Time { return time.Now().Add(6 * time.Minute) }
	a.want(http.StatusNotFound, "GET", "/v1/login/"+id, "")
	for _, u := range []string{link, back} {
		if code, _, _ := visit(t, c, u); code != http.StatusNotFound {
			t.Fatalf("%s: %d after expiry", u, code)
		}
	}
	r.s.tend(context.Background())
	var n int
	if err := r.s.st.db.QueryRow("SELECT count(*) FROM logins").Scan(&n); err != nil || n != 0 {
		t.Fatalf("%d logins kept, %v", n, err)
	}
}

func TestAccountHoldsSixteenDevices(t *testing.T) {
	r := startRig(t)
	r.s.logins.burst = 100
	for range 16 {
		r.phone(t).signIn("D", "sub-1")
	}
	late := r.phone(t)
	id, link := late.begin("Late")
	if code, body, _ := visit(t, r.browser(t), link); code != http.StatusForbidden || !strings.Contains(body, "most devices") {
		t.Fatalf("seventeenth: %d %s", code, body)
	}
	if out := late.want(http.StatusOK, "GET", "/v1/login/"+id, ""); out["reason"] != "full" {
		t.Fatalf("seventeenth: %v", out)
	}
	if n := len(r.allowed(t)); n != 16 {
		t.Fatalf("%d devices allowed", n)
	}
}

func TestLoginStartsAreLimited(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	for range defaultLimits().loginBurst {
		a.begin("A")
	}
	if out := a.want(http.StatusTooManyRequests, "POST", "/v1/login", `{"name":"A"}`); out["error"] != "too-many-logins" {
		t.Fatalf("%v", out)
	}
	r.s.logins.burst = 100
	r.s.st.maxLogins = 0
	a.want(http.StatusServiceUnavailable, "POST", "/v1/login", `{"name":"A"}`)
}

func TestStrictRequests(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	a.signIn("A", "sub-1")
	for _, body := range []string{
		``, `[]`, `{"name":""}`, `{"name":"  "}`, `{"name":"a","x":1}`, `{"name":"a"} {}`, `{"name":"a\nb"}`,
		`{"name":"a\u202eb"}`, `{"name":"` + strings.Repeat("ก", 65) + `"}`, `{"name":"` + strings.Repeat("a", 5000) + `"}`,
	} {
		a.want(http.StatusBadRequest, "PUT", "/v1/devices/self", body)
		a.want(http.StatusBadRequest, "POST", "/v1/login", body)
	}
	a.want(http.StatusNoContent, "PUT", "/v1/devices/self", `{"name":"`+strings.Repeat("ก", 64)+`"}`)
	for _, fp := range []string{"x", strings.ToUpper(a.fp), a.fp[:62]} {
		a.want(http.StatusBadRequest, "DELETE", "/v1/devices/"+fp, "")
	}
	b := r.phone(t)
	b.want(http.StatusNotFound, "PUT", "/v1/devices/self", `{"name":"B"}`)
	b.want(http.StatusNotFound, "DELETE", "/v1/devices/"+a.fp, "")
}

func TestApiListenerNeedsOneP256Certificate(t *testing.T) {
	r := startRig(t)
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	double := ecCert(t, elliptic.P256())
	double.Certificate = append(double.Certificate, double.Certificate[0])
	for name, certs := range map[string][]tls.Certificate{
		"none": nil, "rsa": {selfSigned(t, key)}, "p384": {ecCert(t, elliptic.P384())}, "chain": {double},
	} {
		c := dialTo(r.at.api, &tls.Config{InsecureSkipVerify: true, Certificates: certs})
		if resp, err := c.Get("https://accounts.test/v1/account"); err == nil {
			t.Fatalf("%s: answered %d", name, resp.StatusCode)
		}
	}
	if verifyDeviceCert([][]byte{{1}}, nil) == nil {
		t.Fatal("garbage certificate accepted")
	}
}

func TestListenersServeOnlyTheirOwnRoutes(t *testing.T) {
	r := startRig(t)
	c := r.browser(t)
	for _, path := range []string{"/", "/v1/account", "/v1/login/x"} {
		if code, _, _ := visit(t, c, "https://accounts.test"+path); code != http.StatusNotFound {
			t.Fatalf("web listener served %s: %d", path, code)
		}
	}
	code, _, resp := visit(t, c, "https://accounts.test"+callbackPath)
	if code != http.StatusNotFound || resp.Header.Get("Referrer-Policy") != "no-referrer" || resp.Header.Get("Content-Security-Policy") == "" {
		t.Fatalf("callback without a login: %d %v", code, resp.Header)
	}
	a := r.phone(t)
	a.want(http.StatusNotFound, "GET", callbackPath, "")
}

func TestStorageHoldsOnlyWhatTheDesignLists(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	r.google.claims = func(c map[string]any) { c["email"] = "person@example.test" }
	a.signIn("Laptop", "sub-secret-77")
	noon := time.Date(2030, 5, 6, 12, 34, 56, 0, time.UTC)
	r.s.st.now = func() time.Time { return noon }
	a.listed()
	var seen int64
	if err := r.s.st.db.QueryRow("SELECT last_seen FROM devices").Scan(&seen); err != nil || seen != noon.Truncate(24*time.Hour).Unix() {
		t.Fatalf("last_seen %d, %v", seen, err)
	}
	r.stop()
	dir := filepath.Dir(r.allow)
	files, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range files {
		body, err := os.ReadFile(filepath.Join(dir, f.Name()))
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(body), "example.test") || strings.Contains(string(body), "127.0.0.1") {
			t.Fatalf("%s holds an email or address", f.Name())
		}
	}
	checkLogs(t, r.logs.String(), a.fp, "sub-secret-77", "Laptop", "example.test", "hush-hush")
	for _, msg := range []string{"listening", "login-started", "login-done"} {
		if !strings.Contains(r.logs.String(), `"msg":"`+msg+`"`) {
			t.Fatalf("no %s line", msg)
		}
	}
}

var logFields = map[string]*regexp.Regexp{
	"time": regexp.MustCompile(`.`), "level": regexp.MustCompile(`^(INFO|ERROR)$`),
	"msg":    regexp.MustCompile(`^(listening|login-started|login-done|login-failed|device-removed|account-deleted|failed)$`),
	"peer":   regexp.MustCompile(`^[0-9a-f]{8}$`),
	"reason": regexp.MustCompile(`^(denied|google|full|bound|storage|allow-file)$`),
	"web":    regexp.MustCompile(`^127\.0\.0\.1:`), "api": regexp.MustCompile(`^127\.0\.0\.1:`),
}

func checkLine(line string) error {
	var rec map[string]string
	if err := json.Unmarshal([]byte(line), &rec); err != nil {
		return err
	}
	for k, v := range rec {
		if shape := logFields[k]; shape == nil || !shape.MatchString(v) {
			return fmt.Errorf("%s=%q not allowed", k, v)
		}
		if (k == "web" || k == "api") && rec["msg"] != "listening" {
			return errors.New("address outside listening")
		}
	}
	return nil
}

func checkLogs(t *testing.T, logs string, private ...string) {
	t.Helper()
	for _, line := range strings.Split(strings.TrimSpace(logs), "\n") {
		if err := checkLine(line); err != nil {
			t.Fatalf("%v in %s", err, line)
		}
	}
	for _, p := range private {
		if strings.Contains(logs, p) {
			t.Fatalf("%q in logs", p)
		}
	}
}

func TestLogCheckerBites(t *testing.T) {
	for _, line := range []string{
		`x`, `{"msg":"listening","remote":"1.2.3.4"}`, `{"msg":"login-done","peer":"0a0b0c0d0e"}`,
		`{"msg":"login-done","web":"127.0.0.1:1"}`, `{"msg":"other"}`,
	} {
		if checkLine(line) == nil {
			t.Fatalf("checker let %s through", line)
		}
	}
}

func TestDataSurvivesARestart(t *testing.T) {
	r := startRig(t)
	cert := ecCert(t, elliptic.P256())
	r.phoneWith(t, cert).signIn("A", "sub-1")
	if code := r.stop(); code != 0 {
		t.Fatalf("exit %d", code)
	}
	put(t, r.allow, "old\n")
	again := startWith(t, r.allow, r.args)
	a := again.phoneWith(t, cert)
	if got := a.listed(); !same(got, []string{a.fp}) || !same(again.allowed(t), got) {
		t.Fatalf("after restart: %v, allow %v", got, again.allowed(t))
	}
}

func TestAllowFileIsRetriedAfterAFailure(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	good := r.s.feed.path
	r.s.feed.path = filepath.Join(filepath.Dir(good), "absent", "allow.txt")
	a.signIn("A", "sub-1")
	if len(r.allowed(t)) != 0 || !strings.Contains(r.logs.String(), `"reason":"allow-file"`) {
		t.Fatalf("failure not seen: %s", r.logs)
	}
	r.s.feed.path = good
	r.s.tend(context.Background())
	if !same(r.allowed(t), []string{a.fp}) || r.s.feed.behind() {
		t.Fatal("allow file not repaired")
	}
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "allow.txt", "x"), 0o700); err != nil {
		t.Fatal(err)
	}
	if replace(filepath.Join(dir, "allow.txt"), "x") == nil {
		t.Fatal("replaced a directory")
	}
	if left, _ := filepath.Glob(filepath.Join(dir, ".allow-*")); len(left) != 0 {
		t.Fatalf("temporary files left: %v", left)
	}
}

func TestBrokenStorageAnswers500(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	_, link := a.begin("A")
	c := r.browser(t)
	back := callback(t, r, c, link)
	_ = r.s.st.close()
	for _, call := range [][2]string{{"GET", "/v1/account"}, {"POST", "/v1/login"}} {
		if out := a.want(http.StatusInternalServerError, call[0], call[1], `{"name":"A"}`); out["error"] != "internal" {
			t.Fatalf("%v", out)
		}
	}
	if code, _, _ := visit(t, c, back); code != http.StatusNotFound {
		t.Fatalf("callback: %d", code)
	}
	r.s.tend(context.Background())
	r.s.publish()
	ctx := context.Background()
	if got := r.s.finish(ctx, login{}, ""); got != "denied" {
		t.Fatal(got)
	}
	for name, err := range map[string]error{
		"bind": r.s.st.bind(ctx, login{}, "s"), "remove": r.s.st.removeDevice(ctx, "a", "b"),
		"delete": r.s.st.deleteAccount(ctx, "a"), "rename": r.s.st.rename(ctx, "a", "b"),
	} {
		if err == nil || errors.Is(err, errNoAccount) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	if _, err := r.s.st.devices(ctx, "a"); err == nil || errors.Is(err, errNoAccount) {
		t.Fatal(err)
	}
}

func TestBindRefusesABoundDeviceOrAFinishedLogin(t *testing.T) {
	r := startRig(t)
	a := r.phone(t)
	a.signIn("A", "sub-1")
	ctx := context.Background()
	if err := r.s.st.bind(ctx, login{fp: a.fp}, "sub-2"); !errors.Is(err, errBound) {
		t.Fatalf("bound device: %v", err)
	}
	if err := r.s.st.bind(ctx, login{id: "gone", fp: "new"}, "sub-2"); !errors.Is(err, errNoLogin) {
		t.Fatalf("no login: %v", err)
	}
	var n int
	if err := r.s.st.db.QueryRow("SELECT count(*) FROM accounts").Scan(&n); err != nil || n != 1 {
		t.Fatalf("%d accounts, %v", n, err)
	}
}

func TestRunRefusesBadSetup(t *testing.T) {
	_, good := serverArgs(t)
	with := func(name, value string) []string {
		out := slices.Clone(good)
		out[slices.Index(out, name)+1] = value
		return out
	}
	dir := t.TempDir()
	newer := filepath.Join(dir, "newer.db")
	db, err := sql.Open("sqlite", newer)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec("PRAGMA user_version = 99"); err != nil {
		t.Fatal(err)
	}
	_ = db.Close()
	for name, c := range map[string]struct {
		args []string
		want string
	}{
		"flag":        {[]string{"-nope"}, "nope"},
		"extra":       {append(slices.Clone(good), "more"), "more"},
		"missing":     {good[2:4], "is required"},
		"origin":      {with("-origin", "https://x.test/path"), "-origin"},
		"relay addr":  {with("-relay-addr", "relay.test"), "-relay-addr"},
		"relay pin":   {with("-relay-pin", "AB"), "-relay-pin"},
		"cert":        {with("-cert", "/absent.pem"), "absent.pem"},
		"google":      {with("-google", "/absent.json"), "absent.json"},
		"google file": {with("-google", put(t, filepath.Join(dir, "g.json"), `{"installed":{}}`)), "web client file"},
		"db":          {with("-db", filepath.Join(dir, "no", "x.db")), "x.db"},
		"newer db":    {with("-db", newer), "newer"},
		"allow":       {with("-allow", filepath.Join(dir, "no", "allow.txt")), "no"},
		"address":     {with("-api", "127.0.0.1:99999"), "99999"},
	} {
		logs := &syncBuffer{}
		if code := run(context.Background(), c.args, logs, nil); code != 2 || !strings.Contains(logs.String(), c.want) {
			t.Fatalf("%s: exit %d, %s", name, code, logs)
		}
	}
}

func TestHealthAndProbe(t *testing.T) {
	allow, args := serverArgs(t)
	r := startWith(t, allow, append(args, "-health", "127.0.0.1:47479"))
	link := "http://127.0.0.1:47479/healthz"
	probeOnce := func(u string) int { return run(context.Background(), []string{"-probe", u}, &syncBuffer{}, nil) }
	if probeOnce(link) != 0 || probeOnce("http://127.0.0.1:47479/x") != 1 || probeOnce("http://127.0.0.1:1/") != 1 {
		t.Fatal("probe")
	}
	_ = r.s.st.close()
	if probeOnce(link) != 1 {
		t.Fatal("healthy without a database")
	}
}

func TestSourceGroupsIPv6(t *testing.T) {
	for in, want := range map[string]string{
		"1.2.3.4:5": "1.2.3.4", "[::ffff:1.2.3.4]:5": "1.2.3.4", "[2001:db8::1%eth0]:5": "2001:db8::/64", "x": "x", "host:1": "host",
	} {
		if got := source(in); got != want {
			t.Fatalf("%s: %s", in, got)
		}
	}
}

func TestRateRefillsAndForgets(t *testing.T) {
	now := time.Unix(1000, 0)
	r := newRate(2, time.Second, func() time.Time { return now })
	if !r.allow("a") || !r.allow("a") || r.allow("a") || !r.allow("b") {
		t.Fatal("burst")
	}
	now = now.Add(time.Second)
	if !r.allow("a") || r.allow("a") {
		t.Fatal("refill")
	}
	now = now.Add(time.Hour)
	r.allow("c")
	if len(r.full) != 1 {
		t.Fatalf("%d sources kept", len(r.full))
	}
}

func TestGateLimitsConnectionsPerSource(t *testing.T) {
	r := startRig(t)
	g := newGate(3, 2)
	if !g.enter("a") || !g.enter("a") || g.enter("a") || !g.enter("b") || g.enter("c") {
		t.Fatal("gate")
	}
	g.leave("a")
	if !g.enter("c") {
		t.Fatal("slot not freed")
	}
	var held []*tls.Conn
	for range defaultLimits().maxPerIP {
		conn, err := tls.Dial("tcp", r.at.web.String(), &tls.Config{InsecureSkipVerify: true})
		if err != nil {
			t.Fatal(err)
		}
		held = append(held, conn)
	}
	if conn, err := tls.Dial("tcp", r.at.web.String(), &tls.Config{InsecureSkipVerify: true}); err == nil {
		_ = conn.Close()
		t.Fatal("connection above the cap")
	}
	for _, conn := range held {
		_ = conn.Close()
	}
	time.Sleep(100 * time.Millisecond)
	r.phone(t).begin("A")
}

func TestRunRefusesABusyPort(t *testing.T) {
	_, args := serverArgs(t)
	logs := &syncBuffer{}
	_, second := serverArgs(t)
	r := startWith(t, second[slices.Index(second, "-allow")+1], second)
	busy := slices.Clone(args)
	busy[slices.Index(busy, "-web")+1] = r.at.web.String()
	if code := run(context.Background(), busy, logs, nil); code != 2 {
		t.Fatalf("exit %d with a busy port: %s", code, logs)
	}
}
