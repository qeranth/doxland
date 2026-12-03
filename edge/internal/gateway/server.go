package gateway

import (
	"log"
	"log/slog"
	"net/http"
	"time"

	"doxland/edge/internal/framing"
	"doxland/edge/internal/metrics"
)

var FramingLimits = framing.Limits{MaxRequestLine: maxURLBytes + 64, MaxHeaderBytes: maxHeaderBytes, MaxHeaders: maxHeaderCount}

const serverWriteTimeout = 60 * time.Second

func http1Only() *http.Protocols {
	var p http.Protocols
	p.SetHTTP1(true)
	return &p
}

func NewServer(h http.Handler, logger *slog.Logger) *http.Server {
	return &http.Server{
		Handler:                      h,
		ReadHeaderTimeout:            5 * time.Second,
		ReadTimeout:                  30 * time.Second,
		WriteTimeout:                 serverWriteTimeout,
		IdleTimeout:                  120 * time.Second,
		MaxHeaderBytes:               64 << 10,
		DisableGeneralOptionsHandler: true,
		Protocols:                    http1Only(),
		ConnContext:                  framing.ConnContext,
		ErrorLog:                     log.New(FixedLogWriter{Logger: logger, Message: "http server error"}, "", 0),
	}
}

func NewMetricsServer(reg *metrics.Registry, logger *slog.Logger) *http.Server {
	return &http.Server{
		Handler:                      MetricsHandler(reg),
		ReadHeaderTimeout:            5 * time.Second,
		ReadTimeout:                  10 * time.Second,
		WriteTimeout:                 10 * time.Second,
		IdleTimeout:                  60 * time.Second,
		MaxHeaderBytes:               16 << 10,
		DisableGeneralOptionsHandler: true,
		Protocols:                    http1Only(),
		ErrorLog:                     log.New(FixedLogWriter{Logger: logger, Message: "metrics server error"}, "", 0),
	}
}

func MetricsHandler(reg *metrics.Registry) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("Cache-Control", "no-store")
		h.Set("X-Content-Type-Options", "nosniff")
		if r.URL.Path != "/metrics" || r.URL.RawQuery != "" {
			http.NotFound(w, r)
			return
		}
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			h.Set("Allow", "GET, HEAD")
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		h.Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
		if r.Method == http.MethodHead {
			return
		}
		_, _ = reg.WriteTo(w)
	})
}
