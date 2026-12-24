package main

import (
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"time"
)

func main() {
	os.Exit(run(os.Args[1:], os.Stderr, nil))
}

func run(args []string, stderr io.Writer, ready func(net.Addr)) int {
	fs := flag.NewFlagSet("relay", flag.ContinueOnError)
	fs.SetOutput(stderr)
	addr := fs.String("addr", ":47400", "listen address")
	certPath := fs.String("cert", "", "server certificate PEM file")
	keyPath := fs.String("key", "", "server private key PEM file")
	allowPath := fs.String("allow", "", "allow-list file of device ids")
	healthAddr := fs.String("health", "", "address of the HTTP health listener")
	probeURL := fs.String("probe", "", "probe this health URL and exit")
	webAddr := fs.String("web", "", "listen address of the HTTPS web listener")
	webCertPath := fs.String("web-cert", "", "web certificate chain PEM file")
	webKeyPath := fs.String("web-key", "", "web private key PEM file")
	webRootPath := fs.String("web-root", "", "directory of the built web client")
	webOriginRaw := fs.String("web-origin", "", "origin of the web client page")
	lim := DefaultLimits()
	numbers := []struct {
		name  string
		field *int
	}{
		{"max-conns", &lim.MaxConns},
		{"max-per-ip", &lim.MaxPerIP},
		{"rate", &lim.Refill},
		{"burst", &lim.Burst},
	}
	for _, n := range numbers {
		fs.IntVar(n.field, n.name, *n.field, n.name)
	}
	if err := fs.Parse(args); err != nil {
		return 2
	}
	fail := func(err error) int {
		fmt.Fprintln(stderr, "relay:", err)
		return 2
	}
	if *probeURL != "" {
		return probe(*probeURL, stderr)
	}
	switch {
	case fs.NArg() > 0:
		return fail(fmt.Errorf("unexpected argument %q", fs.Arg(0)))
	case *certPath == "":
		return fail(errors.New("-cert is required"))
	case *keyPath == "":
		return fail(errors.New("-key is required"))
	}
	for _, n := range numbers {
		if *n.field <= 0 {
			return fail(fmt.Errorf("-%s must be a positive integer", n.name))
		}
	}
	var allow map[deviceID]struct{}
	list := &allowFile{path: *allowPath}
	if *allowPath != "" {
		var err error
		if allow, _, err = list.next(); err != nil {
			return fail(err)
		}
	}
	web, err := loadWeb(*webAddr, *webCertPath, *webKeyPath, *webRootPath, *webOriginRaw)
	if err != nil {
		return fail(err)
	}
	cert, err := tls.LoadX509KeyPair(*certPath, *keyPath)
	if err != nil {
		return fail(err)
	}
	ln, err := net.Listen("tcp", *addr)
	if err != nil {
		return fail(err)
	}
	var wl net.Listener
	if web != nil {
		if wl, err = net.Listen("tcp", *webAddr); err != nil {
			_ = ln.Close()
			_ = web.cfg.root.Close()
			return fail(err)
		}
	}
	if *healthAddr != "" {
		hl, err := net.Listen("tcp", *healthAddr)
		if err != nil {
			_ = ln.Close()
			if wl != nil {
				_ = wl.Close()
				_ = web.cfg.root.Close()
			}
			return fail(err)
		}
		go func() { _ = (&http.Server{Handler: healthHandler(), ReadHeaderTimeout: 5 * time.Second}).Serve(hl) }()
	}
	if ready != nil {
		ready(ln.Addr())
	}
	srv := NewServer(cert, lim, slog.New(slog.NewJSONHandler(stderr, nil)))
	if allow != nil {
		srv.setAllow(allow)
		go srv.watchAllow(list, allowCheck)
	}
	if web != nil {
		go func() { _ = srv.ServeWeb(wl, web.cert, web.cfg) }()
	}
	fmt.Fprintln(stderr, "relay: stopped:", srv.Serve(ln))
	return 1
}

type webSetup struct {
	cert tls.Certificate
	cfg  webConfig
}

func loadWeb(addr, certPath, keyPath, rootPath, originRaw string) (*webSetup, error) {
	parts := []struct{ name, value string }{
		{"-web-cert", certPath}, {"-web-key", keyPath}, {"-web-root", rootPath}, {"-web-origin", originRaw},
	}
	if addr == "" {
		for _, p := range parts {
			if p.value != "" {
				return nil, fmt.Errorf("%s needs -web", p.name)
			}
		}
		return nil, nil
	}
	for _, p := range parts {
		if p.value == "" {
			return nil, fmt.Errorf("%s is required with -web", p.name)
		}
	}
	origin, err := parseOrigin(originRaw)
	if err != nil {
		return nil, fmt.Errorf("-web-origin: %w", err)
	}
	if st, err := os.Stat(rootPath); err != nil || !st.IsDir() {
		return nil, fmt.Errorf("-web-root %q is not a directory", rootPath)
	}
	root, err := os.OpenRoot(rootPath)
	if err != nil {
		return nil, fmt.Errorf("-web-root: %w", err)
	}
	cert, err := tls.LoadX509KeyPair(certPath, keyPath)
	if err != nil {
		_ = root.Close()
		return nil, fmt.Errorf("web certificate: %w", err)
	}
	return &webSetup{cert: cert, cfg: webConfig{origin: origin, root: root}}, nil
}
