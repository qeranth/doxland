package httpapi

import (
	"context"
	"crypto/subtle"
	"errors"
	"io"
	"log/slog"
	"mime"
	"net/http"
	"strconv"

	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/updates"
)

const SecretHeader = "X-Telegram-Bot-Api-Secret-Token"

type Webhook struct {
	Secret  string
	Intake  func(ctx context.Context, body []byte) error
	Metrics *metrics.Registry
	Log     *slog.Logger

	slots chan struct{}
}

func NewWebhook(secret string, intake func(ctx context.Context, body []byte) error, reg *metrics.Registry, log *slog.Logger) *Webhook {
	return &Webhook{Secret: secret, Intake: intake, Metrics: reg, Log: log, slots: make(chan struct{}, maxInFlight)}
}

func (h *Webhook) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	status := http.StatusServiceUnavailable
	select {
	case h.slots <- struct{}{}:
		status = h.serve(w, r)
		<-h.slots
	default:
		w.Header().Set("Retry-After", "1")
		w.WriteHeader(status)
	}
	h.Metrics.Inc("doxland_tg_http_requests_total", "webhook", strconv.Itoa(status))
}

func (h *Webhook) serve(w http.ResponseWriter, r *http.Request) int {
	w.Header().Set("Cache-Control", "no-store")
	if r.URL.EscapedPath() != "/tg/hook" || r.URL.RawQuery != "" {
		w.WriteHeader(http.StatusNotFound)
		return http.StatusNotFound
	}
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return http.StatusMethodNotAllowed
	}
	values := r.Header.Values(SecretHeader)
	ok := len(values) == 1 && len(values[0]) == len(h.Secret)
	if len(values) == 1 {
		ok = subtle.ConstantTimeCompare([]byte(values[0]), []byte(h.Secret)) == 1 && ok
	}
	if !ok {
		h.Metrics.Inc("doxland_tg_webhook_auth_failures_total")
		w.WriteHeader(http.StatusUnauthorized)
		return http.StatusUnauthorized
	}
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
		w.WriteHeader(http.StatusUnsupportedMediaType)
		return http.StatusUnsupportedMediaType
	}
	if r.ContentLength > updates.MaxUpdateBytes {
		w.WriteHeader(http.StatusRequestEntityTooLarge)
		return http.StatusRequestEntityTooLarge
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, updates.MaxUpdateBytes+1))
	if err != nil {
		w.WriteHeader(http.StatusBadRequest)
		return http.StatusBadRequest
	}
	if len(body) > updates.MaxUpdateBytes {
		w.WriteHeader(http.StatusRequestEntityTooLarge)
		return http.StatusRequestEntityTooLarge
	}
	if err := h.Intake(r.Context(), body); err != nil {
		if errors.Is(err, updates.ErrMalformed) || errors.Is(err, updates.ErrTooLarge) {
			w.WriteHeader(http.StatusBadRequest)
			return http.StatusBadRequest
		}
		h.Log.Warn("webhook_store_failed", "code", "webhook_store_failed")
		w.WriteHeader(http.StatusServiceUnavailable)
		return http.StatusServiceUnavailable
	}
	w.WriteHeader(http.StatusOK)
	return http.StatusOK
}

type Health struct {
	Metrics *metrics.Registry
	Ready   func(ctx context.Context) bool
}

func (h *Health) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	switch r.URL.EscapedPath() {
	case "/metrics":
		w.Header().Set("Content-Type", "text/plain; version=0.0.4")
		_, _ = h.Metrics.WriteTo(w)
	case "/healthz":
		w.Header().Set("Content-Type", "text/plain")
		_, _ = w.Write([]byte("ok\n"))
	case "/readyz":
		w.Header().Set("Content-Type", "text/plain")
		if !h.Ready(r.Context()) {
			w.WriteHeader(http.StatusServiceUnavailable)
			_, _ = w.Write([]byte("not ready\n"))
			return
		}
		_, _ = w.Write([]byte("ok\n"))
	default:
		w.WriteHeader(http.StatusNotFound)
	}
}
