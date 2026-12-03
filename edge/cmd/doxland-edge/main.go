package main

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/redis/go-redis/v9"
	"github.com/redis/go-redis/v9/maintnotifications"

	"doxland/edge/internal/activation"
	"doxland/edge/internal/clientip"
	"doxland/edge/internal/config"
	"doxland/edge/internal/framing"
	"doxland/edge/internal/gateway"
	"doxland/edge/internal/metrics"
	"doxland/edge/internal/ratelimit"
	"doxland/edge/internal/trace"
)

const (
	maxConnections  = 2048
	shutdownTimeout = 20 * time.Second
	memoryEntries   = 131072
)

func main() {
	os.Exit(run())
}

func newLogger(level slog.Level) *slog.Logger {
	h := slog.NewJSONHandler(os.Stderr, &slog.HandlerOptions{
		Level: level,
		ReplaceAttr: func(groups []string, a slog.Attr) slog.Attr {
			if len(groups) > 0 {
				return a
			}
			switch a.Key {
			case slog.TimeKey:
				return slog.String("ts", a.Value.Time().UTC().Format("2006-01-02T15:04:05.000Z07:00"))
			case slog.LevelKey:
				return slog.String("level", strings.ToLower(a.Value.String()))
			}
			return a
		},
	})
	return slog.New(h).With(slog.String("service", "edge"))
}

func run() int {
	cfg, err := config.Load(os.Getenv)
	if err != nil {
		fmt.Fprintln(os.Stderr, "doxland-edge: "+err.Error())
		return 2
	}
	logger := newLogger(cfg.LogLevel)
	resolver := clientip.NewResolver(cfg.TrustedProxies, cfg.OuterProxies, &clientip.Pepper{Now: time.Now, Rand: rand.Reader})
	vopts, err := redis.ParseURL(cfg.ValkeyURL)
	if err != nil {
		logger.Error("invalid configuration variable DOXLAND_EDGE_VALKEY_URL")
		return 2
	}
	vopts.Protocol = 2
	vopts.DisableIdentity = true
	vopts.MaintNotificationsConfig = &maintnotifications.Config{Mode: maintnotifications.ModeDisabled}
	vopts.DialTimeout = 250 * time.Millisecond
	vopts.ReadTimeout = 200 * time.Millisecond
	vopts.WriteTimeout = 200 * time.Millisecond
	vopts.MaxRetries = -1
	vopts.DialerRetries = 1
	vopts.PoolSize = 64
	vopts.ContextTimeoutEnabled = true
	vk := redis.NewClient(vopts)
	defer vk.Close()

	reg := metrics.NewRegistry()
	m := gateway.NewMetrics(reg)
	memory := ratelimit.NewMemory(memoryEntries, time.Now)
	reg.NewGaugeFunc("doxland_edge_ratelimit_memory_subjects", "Subjects held by the in-process rate limiter.", func() float64 { return float64(memory.Len()) })
	reg.NewCounterFunc("doxland_edge_ratelimit_memory_refusals_total", "New subjects refused because an in-process limiter shard was full.", memory.Refusals)
	limiter := ratelimit.NewFallback(
		ratelimit.NewValkey(vk, "doxland:edge:rl:"),
		memory,
		ratelimit.FallbackOptions{
			Timeout:  300 * time.Millisecond,
			Cooldown: 5 * time.Second,
			OnError:  func(kind string) { m.RateLimitErrors.Inc(kind) },
			OnChange: func(active bool, kind string) {
				if active {
					m.FallbackActive.Set(1)
					logger.Warn("valkey unavailable, in-process rate limiter active", slog.String("error_kind", kind))
					return
				}
				m.FallbackActive.Set(0)
				logger.Info("valkey rate limiter restored")
			},
		},
	)
	sampler, err := trace.NewSampler(cfg.SampleRatio)
	if err != nil {
		logger.Error("invalid configuration variable DOXLAND_TRACE_SAMPLE_RATIO")
		return 2
	}
	var exporter *trace.Exporter
	if cfg.OTLPEndpoint != nil {
		exporter, err = trace.NewExporter(trace.ExporterOptions{Endpoint: cfg.OTLPEndpoint, Service: "doxland-edge", Metrics: m.ExportMetrics()})
		if err != nil {
			logger.Error("invalid configuration variable DOXLAND_OTLP_ENDPOINT")
			return 2
		}
		go exporter.Run()
	}
	gw := gateway.New(gateway.Options{Config: cfg, Resolver: resolver, Limiter: limiter, Metrics: m, Logger: logger, Tracer: trace.NewTracer(sampler), Exporter: exporter})

	inherited, err := activation.Inherited(activation.Env{Getenv: os.Getenv, Unsetenv: os.Unsetenv, Pid: os.Getpid()})
	if err != nil {
		logger.Error("invalid socket activation environment")
		return 2
	}
	ln, err := activation.Listen(inherited, "public", cfg.Addr)
	if err != nil {
		activation.CloseUnused(inherited)
		logger.Error("listen failed", slog.String("listener", "public"))
		return 1
	}
	guarded := framing.NewListener(ln, framing.Options{
		Limits:         gateway.FramingLimits,
		MaxConnections: maxConnections,
		OnReject:       gw.FramingRejected,
		OnOverflow:     gw.ConnectionRefused,
	})
	mln, err := activation.Listen(inherited, "metrics", cfg.MetricsAddr)
	activation.CloseUnused(inherited)
	if err != nil {
		_ = ln.Close()
		logger.Error("listen failed", slog.String("listener", "metrics"))
		return 1
	}

	srv := gateway.NewServer(gw, logger)
	msrv := gateway.NewMetricsServer(reg, logger)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()
	errs := make(chan error, 2)
	go func() { errs <- srv.Serve(guarded) }()
	go func() { errs <- msrv.Serve(mln) }()
	logger.Info("listening", slog.String("addr", cfg.Addr), slog.String("metrics_addr", cfg.MetricsAddr),
		slog.Bool("onion", cfg.OnionHost != ""), slog.Float64("trace_sample_ratio", cfg.SampleRatio), slog.Bool("otlp_export", exporter != nil))

	code := 0
	select {
	case <-ctx.Done():
		logger.Info("shutting down")
	case err := <-errs:
		if !errors.Is(err, http.ErrServerClosed) {
			logger.Error("server stopped unexpectedly")
			code = 1
		}
	}
	sctx, cancel := context.WithTimeout(context.Background(), shutdownTimeout)
	defer cancel()
	gw.StopStreams()
	if err := srv.Shutdown(sctx); err != nil {
		logger.Warn("graceful shutdown incomplete")
		code = 1
	}
	exporter.Shutdown(sctx)
	if err := msrv.Shutdown(sctx); err != nil {
		logger.Warn("metrics listener shutdown incomplete")
	}
	logger.Info("stopped")
	return code
}
