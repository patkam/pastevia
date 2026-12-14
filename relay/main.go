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
	if *allowPath != "" {
		var err error
		if allow, err = loadAllow(*allowPath); err != nil {
			return fail(err)
		}
	}
	cert, err := tls.LoadX509KeyPair(*certPath, *keyPath)
	if err != nil {
		return fail(err)
	}
	ln, err := net.Listen("tcp", *addr)
	if err != nil {
		return fail(err)
	}
	if *healthAddr != "" {
		hl, err := net.Listen("tcp", *healthAddr)
		if err != nil {
			_ = ln.Close()
			return fail(err)
		}
		go func() { _ = (&http.Server{Handler: healthHandler(), ReadHeaderTimeout: 5 * time.Second}).Serve(hl) }()
	}
	if ready != nil {
		ready(ln.Addr())
	}
	srv := NewServer(cert, lim, slog.New(slog.NewJSONHandler(stderr, nil)))
	srv.allow = allow
	fmt.Fprintln(stderr, "relay: stopped:", srv.Serve(ln))
	return 1
}
