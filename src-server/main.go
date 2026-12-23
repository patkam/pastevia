package main

import (
	"context"
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"os"
	"time"
)

const upkeep = 30 * time.Second

type server struct {
	st     *store
	lim    limits
	log    *slog.Logger
	google *google
	feed   *feed
	relay  relayInfo
	origin string
	logins *rate
}

type addrs struct{ web, api net.Addr }

func main() {
	os.Exit(run(context.Background(), os.Args[1:], os.Stderr, nil))
}

func parseOrigin(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "https" || u.Host == "" || raw != "https://"+u.Host {
		return "", errors.New("-origin must be https://host[:port] with nothing after it")
	}
	return raw, nil
}

func run(ctx context.Context, args []string, stderr io.Writer, ready func(*server, addrs)) int {
	fs := flag.NewFlagSet("server", flag.ContinueOnError)
	fs.SetOutput(stderr)
	webAddr := fs.String("web", ":443", "listen address of the browser listener")
	apiAddr := fs.String("api", ":47402", "listen address of the device listener")
	healthAddr := fs.String("health", "", "address of the HTTP health listener")
	probeURL := fs.String("probe", "", "probe this health URL and exit")
	need := map[string]*string{}
	for _, f := range []struct{ name, usage string }{
		{"origin", "public origin of the browser listener"},
		{"cert", "public certificate chain PEM file"},
		{"key", "private key PEM file"},
		{"google", "web client file downloaded from Google"},
		{"db", "SQLite database file"},
		{"allow", "allow-list file written for the relay"},
		{"relay-addr", "relay address given to devices"},
		{"relay-pin", "relay certificate pin given to devices"},
	} {
		need[f.name] = fs.String(f.name, "", f.usage)
	}
	if err := fs.Parse(args); err != nil {
		return 2
	}
	fail := func(err error) int {
		fmt.Fprintln(stderr, "server:", err)
		return 2
	}
	if *probeURL != "" {
		return probe(*probeURL, stderr)
	}
	if fs.NArg() > 0 {
		return fail(fmt.Errorf("unexpected argument %q", fs.Arg(0)))
	}
	for name, value := range need {
		if *value == "" {
			return fail(fmt.Errorf("-%s is required", name))
		}
	}
	origin, err := parseOrigin(*need["origin"])
	if err != nil {
		return fail(err)
	}
	if _, _, err := net.SplitHostPort(*need["relay-addr"]); err != nil {
		return fail(fmt.Errorf("-relay-addr: %w", err))
	}
	if !validFP(*need["relay-pin"]) {
		return fail(errors.New("-relay-pin must be 64 lowercase hex characters"))
	}
	cert, err := tls.LoadX509KeyPair(*need["cert"], *need["key"])
	if err != nil {
		return fail(err)
	}
	lim := defaultLimits()
	provider, err := loadGoogle(*need["google"], origin, lim.google)
	if err != nil {
		return fail(err)
	}
	st, err := openStore(*need["db"], lim, time.Now)
	if err != nil {
		return fail(err)
	}
	defer st.close()
	s := &server{
		st: st, lim: lim, google: provider, origin: origin,
		log:    slog.New(slog.NewJSONHandler(stderr, nil)),
		feed:   &feed{path: *need["allow"]},
		relay:  relayInfo{Addr: *need["relay-addr"], Pin: *need["relay-pin"]},
		logins: newRate(lim.loginBurst, lim.loginEvery, time.Now),
	}
	if err := s.feed.write(ctx, st); err != nil {
		return fail(err)
	}
	listeners := make([]net.Listener, 0, 3)
	defer func() {
		for _, ln := range listeners {
			_ = ln.Close()
		}
	}()
	addresses := []string{*webAddr, *apiAddr}
	if *healthAddr != "" {
		addresses = append(addresses, *healthAddr)
	}
	for _, addr := range addresses {
		ln, err := net.Listen("tcp", addr)
		if err != nil {
			return fail(err)
		}
		listeners = append(listeners, ln)
	}
	g := newGate(lim.maxConns, lim.maxPerIP)
	stopped := make(chan error, len(listeners))
	serve := func(ln net.Listener, h http.Handler) {
		srv := &http.Server{
			Handler: h, ReadHeaderTimeout: lim.handshake, ReadTimeout: lim.handshake,
			WriteTimeout: lim.write, IdleTimeout: lim.idle, MaxHeaderBytes: 8 << 10,
			ErrorLog: log.New(io.Discard, "", 0),
		}
		go func() { stopped <- srv.Serve(ln) }()
	}
	serve(tls.NewListener(gatedListener{listeners[0], g}, webTLS(cert)), s.webHandler())
	serve(tls.NewListener(gatedListener{listeners[1], g}, apiTLS(cert)), s.apiHandler())
	if *healthAddr != "" {
		serve(listeners[2], healthHandler(st))
	}
	s.log.Info("listening", "web", listeners[0].Addr().String(), "api", listeners[1].Addr().String())
	if ready != nil {
		ready(s, addrs{listeners[0].Addr(), listeners[1].Addr()})
	}
	tick := time.NewTicker(upkeep)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return 0
		case err := <-stopped:
			fmt.Fprintln(stderr, "server: stopped:", err)
			return 1
		case <-tick.C:
			s.tend(ctx)
		}
	}
}

func (s *server) tend(ctx context.Context) {
	if err := s.st.purge(ctx); err != nil {
		s.log.Error("failed", "reason", "storage")
	}
	if s.feed.behind() {
		s.publish()
	}
}
