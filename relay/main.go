package main

import (
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net"
	"os"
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
	if err := fs.Parse(args); err != nil {
		return 2
	}
	fail := func(err error) int {
		fmt.Fprintln(stderr, "relay:", err)
		return 2
	}
	switch {
	case fs.NArg() > 0:
		return fail(fmt.Errorf("unexpected argument %q", fs.Arg(0)))
	case *certPath == "":
		return fail(errors.New("-cert is required"))
	case *keyPath == "":
		return fail(errors.New("-key is required"))
	}
	cert, err := tls.LoadX509KeyPair(*certPath, *keyPath)
	if err != nil {
		return fail(err)
	}
	ln, err := net.Listen("tcp", *addr)
	if err != nil {
		return fail(err)
	}
	if ready != nil {
		ready(ln.Addr())
	}
	srv := NewServer(cert, DefaultLimits(), slog.New(slog.NewJSONHandler(stderr, nil)))
	fmt.Fprintln(stderr, "relay: stopped:", srv.Serve(ln))
	return 1
}
