package main

import (
	"context"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"sync"
	"syscall"
	"time"

	"doxland/cards/internal/config"
	"doxland/cards/internal/core"
	"doxland/cards/internal/draw"
	"doxland/cards/internal/fonts"
	"doxland/cards/internal/metrics"
	"doxland/cards/internal/server"
)

func main() {
	os.Exit(run())
}

func newServer(addr string, h http.Handler) *http.Server {
	return &http.Server{Addr: addr, Handler: h, ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 5 * time.Second,
		WriteTimeout: 10 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 16 << 10}
}

func run() int {
	cfg, err := config.Load(os.Getenv)
	log := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: slog.LevelInfo})).With("service", "doxland-cards")
	if err != nil {
		log.Error("config_invalid", "code", "config_invalid", "error", err.Error())
		return 1
	}
	log = slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: cfg.LogLevel})).With("service", "doxland-cards")
	set, err := fonts.Embedded()
	if err != nil {
		log.Error("fonts_invalid", "code", "fonts_invalid")
		return 1
	}
	renderer, err := draw.New(set)
	if err != nil {
		log.Error("renderer_failed", "code", "renderer_failed")
		return 1
	}
	reg := metrics.New()
	cards := &server.Server{Draw: renderer, Metrics: reg, Log: log, Now: time.Now,
		Core: &core.Client{Base: cfg.CoreURL, KeyID: cfg.KeyID, Key: cfg.Key, Now: time.Now, HTTP: core.NewHTTP()}}
	servers := []*http.Server{newServer(cfg.Addr, cards), newServer(cfg.MetricsAddr, &server.Health{Metrics: reg})}
	var lc net.ListenConfig
	listeners := make([]net.Listener, 0, len(servers))
	for _, s := range servers {
		l, err := lc.Listen(context.Background(), "tcp", s.Addr)
		if err != nil {
			log.Error("listen_failed", "code", "listen_failed", "addr", s.Addr)
			for _, open := range listeners {
				_ = open.Close()
			}
			return 1
		}
		listeners = append(listeners, l)
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	var wg sync.WaitGroup
	for i, s := range servers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := s.Serve(listeners[i]); err != nil && !errors.Is(err, http.ErrServerClosed) {
				log.Error("server_failed", "code", "server_failed", "addr", s.Addr)
			}
		}()
	}
	log.Info("started", "code", "started")
	<-ctx.Done()
	log.Info("stopping", "code", "stopping")
	shutdown, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	for _, s := range servers {
		_ = s.Shutdown(shutdown)
	}
	wg.Wait()
	return 0
}
