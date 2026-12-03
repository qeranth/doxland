package server

import (
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"doxland/cards/internal/core"
	"doxland/cards/internal/draw"
	"doxland/cards/internal/fonts"
	"doxland/cards/internal/metrics"
)

var key = []byte("cards-test-key-0123456789abcdef0")

type fakeCore struct {
	mu      sync.Mutex
	pastes  map[string]map[string]any
	users   map[string]map[string]any
	calls   atomic.Int64
	bad     atomic.Int64
	down    bool
	garbage bool
}

func (f *fakeCore) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.calls.Add(1)
	h := r.Header
	canonical := core.Canonical(r.Method, r.URL.Path, h.Get("X-Doxland-Timestamp"), h.Get("X-Doxland-Nonce"), h.Get("X-Doxland-Key-Id"), nil)
	if h.Get("X-Doxland-Key-Id") != "cards-1" || h.Get("X-Doxland-Actor") != "service:cards" || h.Get("X-Doxland-Actor-Name") != "-" ||
		h.Get("X-Doxland-Client-Ip") != "-" || h.Get("X-Doxland-Signature") != core.Sign(key, canonical) || r.URL.RawQuery != "" {
		f.bad.Add(1)
		w.WriteHeader(401)
		return
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.down {
		w.WriteHeader(503)
		return
	}
	var body any
	switch {
	case strings.HasPrefix(r.URL.Path, "/internal/v1/cards/pastes/"):
		if p, ok := f.pastes[strings.TrimPrefix(r.URL.Path, "/internal/v1/cards/pastes/")]; ok {
			body = p
		}
	case strings.HasPrefix(r.URL.Path, "/internal/v1/cards/users/"):
		if u, ok := f.users[strings.TrimPrefix(r.URL.Path, "/internal/v1/cards/users/")]; ok {
			body = u
		}
	}
	if body == nil {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(404)
		_, _ = w.Write([]byte(`{"error":{"code":"not_found","message":"none"}}`))
		return
	}
	w.Header().Set("Content-Type", "application/json")
	if f.garbage {
		_, _ = w.Write([]byte(`{"id":"nope"`))
		return
	}
	_ = json.NewEncoder(w).Encode(body)
}

func setup(t *testing.T) (*Server, *fakeCore) {
	t.Helper()
	fc := &fakeCore{
		pastes: map[string]map[string]any{"AAAAAAAAAAA1": {"id": "AAAAAAAAAAA1", "title": "grocery list", "author": "ayla_dev", "rank": nil,
			"kind": "text", "lines": []string{"eggs", "bread"}, "created_at": "2026-11-04T10:00:00Z"}},
		users: map[string]map[string]any{"zoe_writes": {"username": "zoe_writes", "rank": "elite", "banner": nil, "joined": "2026-03-01T00:00:00Z"}},
	}
	srv := httptest.NewServer(fc)
	t.Cleanup(srv.Close)
	u, _ := url.Parse(srv.URL)
	set, err := fonts.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	r, err := draw.New(set)
	if err != nil {
		t.Fatal(err)
	}
	return &Server{Draw: r, Metrics: metrics.New(), Log: slog.New(slog.NewJSONHandler(io.Discard, nil)), Now: time.Now,
		Core: &core.Client{Base: u, KeyID: "cards-1", Key: key, Now: time.Now, HTTP: core.NewHTTP()}}, fc
}

func do(s http.Handler, method, target string, header map[string]string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, target, nil)
	for k, v := range header {
		req.Header.Set(k, v)
	}
	rec := httptest.NewRecorder()
	s.ServeHTTP(rec, req)
	return rec
}

func TestPasteAndProfileCards(t *testing.T) {
	s, fc := setup(t)
	for _, path := range []string{"/og/p/AAAAAAAAAAA1.png", "/og/u/zoe_writes.png"} {
		rec := do(s, "GET", path, nil)
		h := rec.Header()
		if rec.Code != 200 || h.Get("Content-Type") != "image/png" || h.Get("Cache-Control") != "public, max-age=300" ||
			h.Get("X-Content-Type-Options") != "nosniff" || h.Get("Content-Security-Policy") != "default-src 'none'" ||
			!strings.HasPrefix(rec.Body.String(), "\x89PNG") || len(h.Get("ETag")) != 66 {
			t.Fatalf("%s: %d %v", path, rec.Code, h)
		}
		if rec.Body.Len() > draw.MaxImageBytes {
			t.Fatalf("%s: %d bytes", path, rec.Body.Len())
		}
		again := do(s, "GET", path, map[string]string{"If-None-Match": h.Get("ETag")})
		if again.Code != 304 || again.Body.Len() != 0 {
			t.Fatalf("%s: revalidation %d", path, again.Code)
		}
		head := do(s, "HEAD", path, nil)
		if head.Code != 200 || head.Body.Len() != 0 || head.Header().Get("Content-Length") != h.Get("Content-Length") {
			t.Fatalf("%s: head %d", path, head.Code)
		}
	}
	if s.Metrics.Renders("paste", "ok") != 1 || s.Metrics.Renders("paste", "cached") != 2 {
		t.Fatal("a repeated card must come from the cache")
	}
	if fc.bad.Load() != 0 {
		t.Fatal("unsigned or mis-signed core calls")
	}
}

func TestTakedownsAndEditsTakeEffectAtOnce(t *testing.T) {
	s, fc := setup(t)
	first := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil)
	fc.mu.Lock()
	fc.pastes["AAAAAAAAAAA1"]["title"] = "edited"
	fc.mu.Unlock()
	second := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil)
	if second.Code != 200 || second.Header().Get("ETag") == first.Header().Get("ETag") {
		t.Fatal("an edit must produce a new card")
	}
	fc.mu.Lock()
	delete(fc.pastes, "AAAAAAAAAAA1")
	fc.mu.Unlock()
	gone := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil)
	if gone.Code != 404 || gone.Header().Get("Cache-Control") != "no-store" || gone.Header().Get("Content-Type") == "image/png" {
		t.Fatalf("taken down: %d %v", gone.Code, gone.Header())
	}
}

func TestRefusals(t *testing.T) {
	s, fc := setup(t)
	for _, c := range []struct {
		method, path string
		code         int
	}{
		{"POST", "/og/p/AAAAAAAAAAA1.png", 405},
		{"GET", "/og/p/AAAAAAAAAAA1.png?x=1", 404},
		{"GET", "/og/p/AAAAAAAAAAA.png", 404},
		{"GET", "/og/p/AAAAAAAAAAA1.jpg", 404},
		{"GET", "/og/p/AAAAAAAAAAA1%2E.png", 404},
		{"GET", "/og/u/Zoe.png", 404},
		{"GET", "/og/u/ab.png", 404},
		{"GET", "/og/u/zoe_writes/../x.png", 404},
		{"GET", "/og/x/zoe_writes.png", 404},
		{"GET", "/og/p/BBBBBBBBBBB1.png", 404},
		{"GET", "/og/u/nobody_here.png", 404},
	} {
		rec := do(s, c.method, c.path, nil)
		if rec.Code != c.code || rec.Header().Get("Cache-Control") != "no-store" {
			t.Errorf("%s %s: %d", c.method, c.path, rec.Code)
		}
	}
	if do(s, "POST", "/og/p/AAAAAAAAAAA1.png", nil).Header().Get("Allow") != "GET, HEAD" {
		t.Error("405 without Allow")
	}
	before := fc.calls.Load()
	do(s, "GET", "/og/u/Bad-Name.png", nil)
	if fc.calls.Load() != before {
		t.Error("an invalid name reached core")
	}
	fc.mu.Lock()
	fc.down = true
	fc.mu.Unlock()
	if rec := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil); rec.Code != 503 || rec.Header().Get("Retry-After") != "30" {
		t.Fatalf("core down: %d", rec.Code)
	}
	fc.mu.Lock()
	fc.down, fc.garbage = false, true
	fc.mu.Unlock()
	if rec := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil); rec.Code != 503 || s.Metrics.Renders("paste", "core_error") != 2 {
		t.Fatalf("malformed core answer: %d", rec.Code)
	}
}

func TestBusyRendersWaitWithinTheBudget(t *testing.T) {
	s, _ := setup(t)
	s.init()
	for range Parallel {
		s.sem <- struct{}{}
	}
	start := time.Now()
	rec := do(s, "GET", "/og/p/AAAAAAAAAAA1.png", nil)
	if rec.Code != 503 || time.Since(start) < Budget-200*time.Millisecond || s.Metrics.Renders("paste", "busy") != 1 {
		t.Fatalf("busy: %d after %s", rec.Code, time.Since(start))
	}
	for range Parallel {
		<-s.sem
	}
}

func TestCacheIsBoundedByBytesAndTime(t *testing.T) {
	s, _ := setup(t)
	s.init()
	now := time.Now()
	s.Now = func() time.Time { return now }
	big := make([]byte, 20<<20)
	for i := range 4 {
		s.store(&entry{key: string(rune('a' + i)), png: big, expires: now.Add(CacheTTL)})
	}
	if s.size > CacheBytes || s.cached("a", now) != nil || s.cached("d", now) == nil {
		t.Fatalf("size %d", s.size)
	}
	if s.cached("d", now.Add(CacheTTL+time.Second)) != nil {
		t.Fatal("an expired card was served")
	}
}

func TestHealth(t *testing.T) {
	reg := metrics.New()
	reg.Render("paste", "ok")
	h := &Health{Metrics: reg}
	if rec := do(h, "GET", "/healthz", nil); rec.Code != 200 {
		t.Fatal("healthz")
	}
	rec := do(h, "GET", "/metrics", nil)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `doxland_cards_renders_total{kind="paste",result="ok"} 1`) ||
		!strings.Contains(rec.Body.String(), "doxland_cards_cache_bytes 0") || !strings.Contains(rec.Body.String(), "doxland_cards_render_seconds_count 0") {
		t.Fatalf("metrics:\n%s", rec.Body.String())
	}
	if rec := do(h, "GET", "/nope", nil); rec.Code != 404 {
		t.Fatal("unknown path")
	}
}

func TestDefaultCardNeedsNoCore(t *testing.T) {
	s, fc := setup(t)
	s.Core = nil
	rec := do(s, "GET", "/og/default.png", nil)
	h := rec.Header()
	if rec.Code != 200 || h.Get("Content-Type") != "image/png" || h.Get("Cache-Control") != "public, max-age=86400" ||
		!strings.HasPrefix(rec.Body.String(), "\x89PNG") || len(h.Get("ETag")) != 66 {
		t.Fatalf("default card: %d %v", rec.Code, h)
	}
	if again := do(s, "GET", "/og/default.png", map[string]string{"If-None-Match": h.Get("ETag")}); again.Code != 304 {
		t.Fatalf("revalidation: %d", again.Code)
	}
	if head := do(s, "HEAD", "/og/default.png", nil); head.Code != 200 || head.Body.Len() != 0 {
		t.Fatalf("head: %d", head.Code)
	}
	for _, target := range []string{"/og/default.png?x=1", "/og/default.jpg", "/og/default.png/"} {
		if rec := do(s, "GET", target, nil); rec.Code != 404 {
			t.Fatalf("%s: %d", target, rec.Code)
		}
	}
	if s.Metrics.Renders("default", "ok") != 1 || s.Metrics.Renders("default", "cached") != 2 || fc.bad.Load() != 0 {
		t.Fatal("the default card is rendered once")
	}
}
