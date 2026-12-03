package server

import (
	"container/list"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log/slog"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"lukechampine.com/blake3"

	"doxland/cards/internal/core"
	"doxland/cards/internal/draw"
	"doxland/cards/internal/metrics"
)

const (
	Parallel    = 8
	Budget      = 2 * time.Second
	CacheBytes  = 64 << 20
	CacheTTL    = 10 * time.Minute
	cacheHeader = "public, max-age=300"
)

const (
	defaultPath  = "/og/default.png"
	defaultCache = "public, max-age=86400"
)

var (
	pastePath = regexp.MustCompile(`^/og/p/([0-9A-Za-z]{12})\.png$`)
	userPath  = regexp.MustCompile(`^/og/u/([a-z0-9_]{3,24})\.png$`)
)

type entry struct {
	key     string
	png     []byte
	etag    string
	expires time.Time
}

type Server struct {
	Core    *core.Client
	Draw    *draw.Renderer
	Metrics *metrics.Registry
	Log     *slog.Logger
	Now     func() time.Time

	once  sync.Once
	sem   chan struct{}
	mu    sync.Mutex
	order *list.List
	byKey map[string]*list.Element
	size  int64

	defaultMu   sync.Mutex
	defaultCard *entry
}

func (s *Server) init() {
	s.once.Do(func() {
		s.sem = make(chan struct{}, Parallel)
		s.order = list.New()
		s.byKey = map[string]*list.Element{}
	})
}

func (s *Server) cached(key string, now time.Time) *entry {
	s.mu.Lock()
	defer s.mu.Unlock()
	el, ok := s.byKey[key]
	if !ok {
		return nil
	}
	e := el.Value.(*entry)
	if now.After(e.expires) {
		s.drop(el)
		return nil
	}
	s.order.MoveToFront(el)
	return e
}

func (s *Server) drop(el *list.Element) {
	e := el.Value.(*entry)
	s.order.Remove(el)
	delete(s.byKey, e.key)
	s.size -= int64(len(e.png))
	s.Metrics.CacheBytes(s.size)
}

func (s *Server) store(e *entry) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if el, ok := s.byKey[e.key]; ok {
		s.drop(el)
	}
	s.byKey[e.key] = s.order.PushFront(e)
	s.size += int64(len(e.png))
	for s.size > CacheBytes {
		s.drop(s.order.Back())
	}
	s.Metrics.CacheBytes(s.size)
}

func refuse(w http.ResponseWriter, status int) {
	h := w.Header()
	h.Set("Cache-Control", "no-store")
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Content-Security-Policy", "default-src 'none'")
	h.Set("Content-Type", "text/plain; charset=utf-8")
	if status == http.StatusServiceUnavailable {
		h.Set("Retry-After", "30")
	}
	if status == http.StatusMethodNotAllowed {
		h.Set("Allow", "GET, HEAD")
	}
	w.WriteHeader(status)
}

func dataKey(kind string, v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	sum := sha256.Sum256(append([]byte(kind+"\x00"), b...))
	return kind + ":" + hex.EncodeToString(sum[:])
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	s.init()
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		refuse(w, http.StatusMethodNotAllowed)
		return
	}
	if r.URL.Path == defaultPath && r.URL.RawQuery == "" && r.URL.RawPath == "" {
		s.serveDefault(w, r)
		return
	}
	var kind, id string
	if m := pastePath.FindStringSubmatch(r.URL.Path); m != nil {
		kind, id = "paste", m[1]
	} else if m := userPath.FindStringSubmatch(r.URL.Path); m != nil {
		kind, id = "user", m[1]
	}
	if kind == "" || r.URL.RawQuery != "" || r.URL.RawPath != "" {
		refuse(w, http.StatusNotFound)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), Budget)
	defer cancel()
	start := s.Now()
	png, etag, result := s.card(ctx, kind, id)
	s.Metrics.Render(kind, result)
	switch result {
	case "ok":
		s.Metrics.Observe(s.Now().Sub(start).Seconds())
	case "cached":
	case "not_found":
		refuse(w, http.StatusNotFound)
		return
	default:
		s.Log.Warn("card_failed", "code", "card_failed", "kind", kind, "result", result)
		refuse(w, http.StatusServiceUnavailable)
		return
	}
	writePNG(w, r, png, etag, cacheHeader)
}

func writePNG(w http.ResponseWriter, r *http.Request, png []byte, etag, cache string) {
	h := w.Header()
	h.Set("Content-Type", "image/png")
	h.Set("Cache-Control", cache)
	h.Set("ETag", etag)
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Content-Security-Policy", "default-src 'none'")
	if match := r.Header.Get("If-None-Match"); match != "" && strings.Contains(match, etag) {
		w.WriteHeader(http.StatusNotModified)
		return
	}
	h.Set("Content-Length", strconv.Itoa(len(png)))
	w.WriteHeader(http.StatusOK)
	if r.Method == http.MethodGet {
		_, _ = w.Write(png)
	}
}

func (s *Server) serveDefault(w http.ResponseWriter, r *http.Request) {
	card, result := s.defaultPNG(r.Context())
	s.Metrics.Render("default", result)
	if card == nil {
		s.Log.Warn("card_failed", "code", "card_failed", "kind", "default", "result", result)
		refuse(w, http.StatusServiceUnavailable)
		return
	}
	writePNG(w, r, card.png, card.etag, defaultCache)
}

func (s *Server) defaultPNG(ctx context.Context) (*entry, string) {
	s.defaultMu.Lock()
	defer s.defaultMu.Unlock()
	if s.defaultCard != nil {
		return s.defaultCard, "cached"
	}
	ctx, cancel := context.WithTimeout(ctx, Budget)
	defer cancel()
	png, err := s.Draw.Default(ctx)
	switch {
	case errors.Is(err, draw.ErrTooLarge):
		return nil, "too_large"
	case err != nil:
		return nil, "timeout"
	}
	sum := blake3.Sum256(png)
	s.defaultCard = &entry{key: "default", png: png, etag: `"` + hex.EncodeToString(sum[:]) + `"`}
	return s.defaultCard, "ok"
}

func (s *Server) card(ctx context.Context, kind, id string) ([]byte, string, string) {
	var key string
	var render func(context.Context) ([]byte, error)
	var err error
	if kind == "paste" {
		var p *core.Paste
		var created time.Time
		p, created, err = s.Core.Paste(ctx, id)
		if err == nil {
			key = dataKey(kind, p)
			render = func(ctx context.Context) ([]byte, error) {
				return s.Draw.Paste(ctx, draw.Paste{Title: deref(p.Title), Author: deref(p.Author), Rank: deref(p.Rank), Lines: p.Lines,
					Created: created})
			}
		}
	} else {
		var u *core.User
		var joined time.Time
		u, joined, err = s.Core.User(ctx, id)
		if err == nil {
			key = dataKey(kind, u)
			render = func(ctx context.Context) ([]byte, error) {
				return s.Draw.Profile(ctx, draw.Profile{Username: u.Username, Rank: deref(u.Rank), Banner: u.Banner, Joined: joined})
			}
		}
	}
	switch {
	case errors.Is(err, core.ErrNotFound):
		return nil, "", "not_found"
	case errors.Is(ctx.Err(), context.DeadlineExceeded):
		return nil, "", "timeout"
	case err != nil:
		return nil, "", "core_error"
	}
	if e := s.cached(key, s.Now()); e != nil {
		return e.png, e.etag, "cached"
	}
	select {
	case s.sem <- struct{}{}:
	case <-ctx.Done():
		return nil, "", "busy"
	}
	defer func() { <-s.sem }()
	png, err := render(ctx)
	switch {
	case errors.Is(err, draw.ErrTooLarge):
		return nil, "", "too_large"
	case errors.Is(err, draw.ErrInput):
		return nil, "", "core_error"
	case err != nil:
		return nil, "", "timeout"
	}
	sum := blake3.Sum256(png)
	e := &entry{key: key, png: png, etag: `"` + hex.EncodeToString(sum[:]) + `"`, expires: s.Now().Add(CacheTTL)}
	s.store(e)
	return e.png, e.etag, "ok"
}

func deref(s *string) string {
	if s == nil {
		return ""
	}
	return *s
}

type Health struct {
	Metrics *metrics.Registry
}

func (h *Health) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		refuse(w, http.StatusMethodNotAllowed)
		return
	}
	switch r.URL.Path {
	case "/healthz", "/readyz":
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		_, _ = w.Write([]byte("ok\n"))
	case "/metrics":
		w.Header().Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
		_, _ = h.Metrics.WriteTo(w)
	default:
		refuse(w, http.StatusNotFound)
	}
}
