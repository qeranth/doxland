package main

import (
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"log"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"doxland/edge/internal/front"
)

const shutdownTimeout = 10 * time.Second

func main() {
	os.Exit(run())
}

type config struct {
	addr     string
	cert     string
	key      string
	domain   string
	upstream *url.URL
}

func load(getenv func(string) string) (config, error) {
	var c config
	if getenv("DOXLAND_ENV") != "qa" {
		return c, errors.New("DOXLAND_ENV must be qa: the front stands in for the production Apache only on the QA machine")
	}
	host, port, err := net.SplitHostPort(getenv("DOXLAND_FRONT_ADDR"))
	if err != nil || host != "127.0.0.1" || port == "" {
		return c, errors.New("invalid DOXLAND_FRONT_ADDR: a 127.0.0.1 address with a port")
	}
	c.addr = net.JoinHostPort(host, port)
	c.cert, c.key = getenv("DOXLAND_FRONT_CERT"), getenv("DOXLAND_FRONT_KEY")
	info, err := os.Stat(c.key)
	if err != nil || c.cert == "" || info.Mode().Perm()&0o077 != 0 {
		return c, errors.New("DOXLAND_FRONT_CERT and DOXLAND_FRONT_KEY must name the certificate and a key readable by its owner only")
	}
	c.domain = getenv("DOXLAND_FRONT_DOMAIN")
	if c.domain == "" || strings.ContainsAny(c.domain, ":/ ") {
		return c, errors.New("invalid DOXLAND_FRONT_DOMAIN: a bare host name")
	}
	c.upstream, err = url.Parse(getenv("DOXLAND_FRONT_UPSTREAM"))
	if err != nil || c.upstream.Scheme != "http" || c.upstream.Hostname() != "127.0.0.1" || c.upstream.Path != "" {
		return c, errors.New("invalid DOXLAND_FRONT_UPSTREAM: http://127.0.0.1:PORT")
	}
	return c, nil
}

func run() int {
	cfg, err := load(os.Getenv)
	if err != nil {
		fmt.Fprintln(os.Stderr, "doxland-qa-front: "+err.Error())
		return 2
	}
	logger := slog.New(slog.NewJSONHandler(os.Stderr, nil)).With(slog.String("service", "qa-front"))
	_, port, _ := net.SplitHostPort(cfg.addr)
	f, err := front.New(front.Options{Rules: front.Apache, Domain: cfg.domain, PublicPort: port, Upstream: cfg.upstream, Logger: logger})
	if err != nil {
		logger.Error("front setup failed", slog.String("error", err.Error()))
		return 2
	}
	srv := &http.Server{
		Addr:              cfg.addr,
		Handler:           f,
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       5 * time.Second,
		MaxHeaderBytes:    8190 * 100,
		ErrorLog:          log.New(discard{logger}, "", 0),
		TLSConfig: &tls.Config{
			MinVersion: tls.VersionTLS12,
			CipherSuites: []uint16{
				tls.TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, tls.TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
				tls.TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256, tls.TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
				tls.TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, tls.TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
			},
			SessionTicketsDisabled: true,
		},
	}
	ln, err := net.Listen("tcp", cfg.addr)
	if err != nil {
		logger.Error("listen failed", slog.String("error", err.Error()))
		return 1
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()
	done := make(chan error, 1)
	go func() { done <- srv.ServeTLS(ln, cfg.cert, cfg.key) }()
	logger.Info("listening", slog.String("addr", cfg.addr), slog.String("upstream", cfg.upstream.String()))
	select {
	case err := <-done:
		logger.Error("server stopped", slog.String("error", err.Error()))
		return 1
	case <-ctx.Done():
	}
	shutdown, cancel := context.WithTimeout(context.Background(), shutdownTimeout)
	defer cancel()
	if err := srv.Shutdown(shutdown); err != nil {
		return 1
	}
	return 0
}

type discard struct {
	log *slog.Logger
}

func (d discard) Write(p []byte) (int, error) {
	d.log.Warn("http server error")
	return len(p), nil
}
