package main

import (
	"context"
	"log/slog"
	"net"
	"net/http"
	"net/netip"
	"os"
	"os/signal"
	"regexp"
	"syscall"
	"time"

	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/fakes/price"
	"doxland/pay/internal/registry"
)

var tokenRe = regexp.MustCompile(`^[0-9a-f]{64}$`)

func main() { os.Exit(run()) }

func run() int {
	log := slog.New(slog.NewJSONHandler(os.Stderr, &slog.HandlerOptions{ReplaceAttr: func(groups []string, a slog.Attr) slog.Attr {
		if len(groups) == 0 && a.Key == slog.TimeKey {
			return slog.String("ts", a.Value.Time().UTC().Format("2006-01-02T15:04:05.000Z"))
		}
		return a
	}})).With("service", "pay-fakes")
	if os.Getenv("DOXLAND_ENV") != "qa" {
		log.Error("config_invalid", "var", "DOXLAND_ENV")
		return 1
	}
	token := os.Getenv("DOXLAND_FAKES_CONTROL_TOKEN")
	if !tokenRe.MatchString(token) {
		log.Error("config_invalid", "var", "DOXLAND_FAKES_CONTROL_TOKEN")
		return 1
	}
	addrs := map[string]string{}
	for _, name := range []string{"DOXLAND_FAKES_CHAIN_ADDR", "DOXLAND_FAKES_CHAIN_CONTROL_ADDR", "DOXLAND_FAKES_PRICE_ADDR",
		"DOXLAND_FAKES_PRICE_CONTROL_ADDR"} {
		v := os.Getenv(name)
		ap, err := netip.ParseAddrPort(v)
		if err != nil || !ap.Addr().IsLoopback() {
			log.Error("config_invalid", "var", name)
			return 1
		}
		addrs[name] = v
	}
	reg, err := registry.New("")
	if err != nil {
		log.Error("registry_invalid")
		return 1
	}
	chains := chain.New(reg, time.Now)
	chains.StartSequenceAfter(int(time.Now().UnixMicro()))
	prices := price.New(time.Now)
	handlers := map[string]http.Handler{
		"DOXLAND_FAKES_CHAIN_ADDR":         chains.DataHandler(),
		"DOXLAND_FAKES_CHAIN_CONTROL_ADDR": chains.ControlHandler(token),
		"DOXLAND_FAKES_PRICE_ADDR":         prices.DataHandler(),
		"DOXLAND_FAKES_PRICE_CONTROL_ADDR": prices.ControlHandler(token),
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	var servers []*http.Server
	for name, h := range handlers {
		ln, err := net.Listen("tcp", addrs[name])
		if err != nil {
			log.Error("listen_failed", "var", name)
			return 1
		}
		s := &http.Server{Handler: h, ReadHeaderTimeout: 5 * time.Second, ErrorLog: slog.NewLogLogger(slog.DiscardHandler, slog.LevelError)}
		servers = append(servers, s)
		go func() { _ = s.Serve(ln) }()
	}
	log.Info("started")
	<-ctx.Done()
	shutdown, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	for _, s := range servers {
		_ = s.Shutdown(shutdown)
	}
	return 0
}
