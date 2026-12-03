package main

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"regexp"
	"syscall"
	"time"

	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/fakeapi"
)

var (
	tokenPattern   = regexp.MustCompile(`^[0-9]{5,12}:[A-Za-z0-9_-]{30,64}$`)
	controlPattern = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

func main() {
	os.Exit(run())
}

func run() int {
	log := slog.New(slog.NewJSONHandler(os.Stdout, nil)).With("service", "doxland-tg-fakeapi")
	if len(os.Args) != 1 {
		log.Error("usage", "code", "usage")
		return 2
	}
	if os.Getenv("DOXLAND_ENV") != config.EnvQA {
		log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_ENV")
		return 1
	}
	addr, err := config.LoopbackAddr(os.Getenv("DOXLAND_FAKEBOT_ADDR"))
	if err != nil {
		log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKEBOT_ADDR")
		return 1
	}
	controlAddr, err := config.LoopbackAddr(os.Getenv("DOXLAND_FAKEBOT_CONTROL_ADDR"))
	if err != nil || controlAddr == addr {
		log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKEBOT_CONTROL_ADDR")
		return 1
	}
	token := os.Getenv("DOXLAND_FAKEBOT_TOKEN")
	if !tokenPattern.MatchString(token) {
		log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKEBOT_TOKEN")
		return 1
	}
	control := os.Getenv("DOXLAND_FAKES_CONTROL_TOKEN")
	if !controlPattern.MatchString(control) {
		log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKES_CONTROL_TOKEN")
		return 1
	}
	hook := os.Getenv("DOXLAND_FAKEBOT_WEBHOOK_URL")
	if raw := hook; raw != "" {
		u, err := url.Parse(raw)
		if err != nil || u.Scheme != "http" || u.User != nil {
			log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKEBOT_WEBHOOK_URL")
			return 1
		}
		if _, err := config.LoopbackAddr(u.Host); err != nil {
			log.Error("config_invalid", "code", "config_invalid", "variable", "DOXLAND_FAKEBOT_WEBHOOK_URL")
			return 1
		}
	}
	fake := fakeapi.NewWithBase(token, time.Now().Unix())
	fake.AllowedWebhook = hook
	client := &http.Client{Timeout: 15 * time.Second, Transport: &http.Transport{Proxy: nil},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	servers := []*http.Server{
		{Addr: addr, Handler: fake, ReadHeaderTimeout: 5 * time.Second},
		{Addr: controlAddr, Handler: &fakeapi.Control{Fake: fake, Token: control, Client: client}, ReadHeaderTimeout: 5 * time.Second},
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	errs := make(chan error, len(servers))
	for _, s := range servers {
		go func() {
			if err := s.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
				errs <- err
			}
		}()
	}
	log.Info("started", "code", "started")
	select {
	case <-ctx.Done():
	case <-errs:
		log.Error("listen_failed", "code", "listen_failed")
		return 1
	}
	shutdown, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	for _, s := range servers {
		_ = s.Shutdown(shutdown)
	}
	return 0
}
