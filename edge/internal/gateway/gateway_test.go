package gateway

import (
	"bufio"
	"bytes"
	"cmp"
	"compress/gzip"
	"context"
	"crypto/rand"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/edge/internal/clientip"
	"doxland/edge/internal/config"
	"doxland/edge/internal/framing"
	"doxland/edge/internal/metrics"
	"doxland/edge/internal/ratelimit"
	"doxland/edge/internal/trace"
)

type seen struct {
	mu   sync.Mutex
	reqs []*http.Request
	body [][]byte
}

func (s *seen) record(r *http.Request) {
	b, _ := io.ReadAll(r.Body)
	s.mu.Lock()
	s.reqs = append(s.reqs, r.Clone(context.Background()))
	s.body = append(s.body, b)
	s.mu.Unlock()
}

func (s *seen) last(t *testing.T) (*http.Request, []byte) {
	t.Helper()
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.reqs) == 0 {
		t.Fatal("upstream not reached")
	}
	return s.reqs[len(s.reqs)-1], s.body[len(s.body)-1]
}

func (s *seen) maxBody() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	n := 0
	for _, b := range s.body {
		n = max(n, len(b))
	}
	return n
}

func (s *seen) count() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return len(s.reqs)
}

type memLimiter struct{ m *ratelimit.Memory }

func (l memLimiter) Allow(_ context.Context, c []ratelimit.Class, s string) ratelimit.Decision {
	return l.m.Allow(c, s)
}

type harness struct {
	url      string
	addr     string
	webSeen  *seen
	coreSeen *seen
	web      *httptest.Server
	core     *httptest.Server
	logs     *syncBuffer
	m        *Metrics
	cfg      *config.Config
	gw       *Gateway
}

type syncBuffer struct {
	mu sync.Mutex
	b  bytes.Buffer
}

func (s *syncBuffer) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.b.Write(p)
}

func (s *syncBuffer) String() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.b.String()
}

type harnessOpts struct {
	trusted     string
	outer       string
	hsts        bool
	webHandler  http.HandlerFunc
	coreHandler http.HandlerFunc
	tgHandler   http.HandlerFunc
	cardHandler http.HandlerFunc
	timeout     time.Duration
	header      time.Duration
	coreWrite   time.Duration
	tracer      *trace.Tracer
	exporter    *trace.Exporter
	navBytes    int64
	navEntries  int
	limiter     Limiter
	onion       string
}

var bigHTML = "<!doctype html><title>x</title>" + strings.Repeat("<p>doxland paste board</p>", 100)

func defaultWeb(s *seen) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		switch {
		case r.URL.Path == "/up":
			w.WriteHeader(http.StatusOK)
		case strings.HasSuffix(r.URL.Path, ".br"):
			http.NotFound(w, r)
		case strings.HasPrefix(r.URL.Path, "/build/assets/"):
			w.Header().Set("Content-Type", "text/javascript")
			w.Header().Set("Cache-Control", "no-cache")
			_, _ = io.WriteString(w, strings.Repeat("console.log(1);", 100))
		default:
			w.Header().Set("Content-Type", "text/html; charset=UTF-8")
			w.Header().Set("Server", "php")
			w.Header().Set("X-Powered-By", "PHP/8.3")
			w.Header().Set("Host", "127.0.0.1:21081")
			w.Header().Set("X-Doxland-Internal", "secret")
			w.Header().Set("X-Frame-Options", "SAMEORIGIN")
			w.Header().Set("Set-Cookie", "doxland_session=abc; HttpOnly")
			_, _ = io.WriteString(w, bigHTML)
		}
	}
}

func defaultCore(s *seen) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Credentials", "true")
		if strings.HasPrefix(r.URL.Path, "/raw/") {
			w.Header().Set("Content-Type", "text/plain; charset=utf-8")
			w.Header().Set("Set-Cookie", "evil=1")
			_, _ = io.WriteString(w, strings.Repeat("raw content line\n", 100))
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = io.WriteString(w, `{"status":"ok","pad":"`+strings.Repeat("x", 600)+`"}`)
	}
}

func newHarness(t *testing.T, o harnessOpts) *harness {
	t.Helper()
	h := &harness{webSeen: &seen{}, coreSeen: &seen{}, logs: &syncBuffer{}}
	wh := o.webHandler
	if wh == nil {
		wh = defaultWeb(h.webSeen)
	}
	ch := o.coreHandler
	if ch == nil {
		ch = defaultCore(h.coreSeen)
	}
	h.web = httptest.NewServer(wh)
	h.core = httptest.NewServer(ch)
	t.Cleanup(h.web.Close)
	t.Cleanup(h.core.Close)
	webURL, _ := url.Parse(h.web.URL)
	coreURL, _ := url.Parse(h.core.URL)
	trusted, err := clientip.ParseCIDRList(o.trusted)
	if err != nil {
		t.Fatal(err)
	}
	outer, err := clientip.ParseCIDRLines(strings.NewReader(o.outer))
	if err != nil {
		t.Fatal(err)
	}
	scheme := "http"
	if o.hsts {
		scheme = "https"
	}
	h.cfg = &config.Config{
		Env:             "qa",
		WebUpstream:     webURL,
		CoreUpstream:    coreURL,
		TrustedProxies:  trusted,
		OuterProxies:    outer,
		PublicHost:      "paste.test",
		PublicPort:      "80",
		PublicScheme:    scheme,
		HSTS:            o.hsts,
		OnionHost:       o.onion,
		NavCacheBytes:   o.navBytes,
		NavCacheEntries: o.navEntries,
	}
	if o.tgHandler != nil {
		tg := httptest.NewServer(o.tgHandler)
		t.Cleanup(tg.Close)
		h.cfg.TgUpstream, _ = url.Parse(tg.URL)
	}
	if o.cardHandler != nil {
		cards := httptest.NewServer(o.cardHandler)
		t.Cleanup(cards.Close)
		h.cfg.CardsUpstream, _ = url.Parse(cards.URL)
	}
	resolver := clientip.NewResolver(trusted, outer, &clientip.Pepper{Now: time.Now, Rand: rand.Reader})
	reg := metrics.NewRegistry()
	h.m = NewMetrics(reg)
	logger := slog.New(slog.NewJSONHandler(h.logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	var limiter Limiter = memLimiter{ratelimit.NewMemory(4096, time.Now)}
	if o.limiter != nil {
		limiter = o.limiter
	}
	gw := New(Options{
		Config:                h.cfg,
		Resolver:              resolver,
		Limiter:               limiter,
		Metrics:               h.m,
		Logger:                logger,
		Tracer:                o.tracer,
		Exporter:              o.exporter,
		UpstreamTimeout:       o.timeout,
		ResponseHeaderTimeout: cmp.Or(o.header, o.timeout),
		CoreWriteTimeout:      o.coreWrite,
	})
	h.gw = gw
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	guarded := framing.NewListener(ln, framing.Options{Limits: FramingLimits, MaxConnections: 64, OnReject: gw.FramingRejected})
	srv := NewServer(gw, logger)
	go func() { _ = srv.Serve(guarded) }()
	t.Cleanup(func() { _ = srv.Close() })
	h.addr = ln.Addr().String()
	h.url = "http://" + h.addr
	return h
}

var client = &http.Client{
	Transport: &http.Transport{DisableCompression: true, Proxy: nil},
	CheckRedirect: func(*http.Request, []*http.Request) error {
		return http.ErrUseLastResponse
	},
	Timeout: 10 * time.Second,
}

func (h *harness) do(t *testing.T, method, path string, body io.Reader, hdr map[string]string) *http.Response {
	t.Helper()
	req, err := http.NewRequest(method, h.url+path, body)
	if err != nil {
		t.Fatal(err)
	}
	for k, v := range hdr {
		if k == "Host" {
			req.Host = v
			continue
		}
		req.Header.Set(k, v)
	}
	resp, err := client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = resp.Body.Close() })
	return resp
}

func (h *harness) settle(t *testing.T) {
	t.Helper()
	deadline := time.Now().Add(2 * time.Second)
	for h.m.Inflight.Value() != 0 {
		if time.Now().After(deadline) {
			t.Fatal("requests still in flight")
		}
		time.Sleep(time.Millisecond)
	}
}

func (h *harness) raw(t *testing.T, raw string) *http.Response {
	t.Helper()
	c, err := net.Dial("tcp", h.addr)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = c.Close() })
	_ = c.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := io.WriteString(c, raw); err != nil {
		t.Fatal(err)
	}
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatalf("read response: %v", err)
	}
	t.Cleanup(func() { _ = resp.Body.Close() })
	return resp
}

func readAll(t *testing.T, r *http.Response) string {
	t.Helper()
	b, err := io.ReadAll(r.Body)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestRouting(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	if r := h.do(t, "GET", "/", nil, nil); r.StatusCode != 200 || h.webSeen.count() != 1 {
		t.Fatalf("home: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/api/v1/health", nil, nil); r.StatusCode != 200 || h.coreSeen.count() != 1 {
		t.Fatalf("api: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/raw/Ab3dE5gH9jK1", nil, nil); r.StatusCode != 200 || h.coreSeen.count() != 2 {
		t.Fatalf("raw: %d", r.StatusCode)
	}
	for _, p := range []string{"/up", "/_internal/metrics", "/_internal"} {
		r := h.do(t, "GET", p, nil, nil)
		if r.StatusCode != http.StatusNotFound {
			t.Errorf("%s: %d", p, r.StatusCode)
		}
	}
	for _, p := range []string{
		"/up/", "/_internal/", "/index.php", "/index.php/", "/index.php/up", "/index.php/_internal/metrics",
		"/p/index.php/up", "/search/x/index.php/up", "/INDEX.PHP/up", "/Index.Php/new",
		"/%69ndex.php/up", "/index%2ephp/up", "/%2Findex.php/up",
	} {
		r := h.raw(t, "GET "+p+" HTTP/1.1\r\nHost: a\r\n\r\n")
		if r.StatusCode != http.StatusNotFound && r.StatusCode != http.StatusBadRequest {
			t.Errorf("%s: %d", p, r.StatusCode)
		}
	}
	if h.webSeen.count() != 1 {
		t.Fatalf("hidden paths reached web: %d", h.webSeen.count())
	}
	if r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/index", nil, nil); r.StatusCode != 200 || h.webSeen.count() != 2 {
		t.Fatalf("ordinary path refused: %d", r.StatusCode)
	}
	r := h.do(t, "GET", "/healthz", nil, nil)
	if r.StatusCode != 200 || r.Header.Get("Content-Type") != "application/json" || readAll(t, r) != `{"status":"ok"}` {
		t.Fatalf("healthz: %d", r.StatusCode)
	}
	if r := h.do(t, "POST", "/healthz", nil, nil); r.StatusCode != http.StatusMethodNotAllowed {
		t.Fatalf("post healthz: %d", r.StatusCode)
	}
}

func TestRequestHeaderSanitizing(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	h.do(t, "GET", "/p/Ab3dE5gH9jK1", nil, map[string]string{
		"X-Forwarded-For":        "203.0.113.66",
		"X-Forwarded-Host":       "evil.test",
		"X-Forwarded-Proto":      "https",
		"X-Forwarded-Prefix":     "/admin",
		"Forwarded":              "for=203.0.113.66",
		"X-Real-Ip":              "203.0.113.66",
		"X-Client-Ip":            "203.0.113.66",
		"True-Client-Ip":         "203.0.113.66",
		"Cf-Connecting-Ip":       "203.0.113.66",
		"X-Original-Url":         "/admin",
		"X-Rewrite-Url":          "/admin",
		"X-Http-Method-Override": "DELETE",
		"X-Method-Override":      "DELETE",
		"X-Doxland-Actor":        "user:00000000-0000-7000-8000-000000000000:admin",
		"X-Doxland-Signature":    strings.Repeat("0", 64),
		"X-Doxland-Deadline":     "99999999999999",
		"Traceparent":            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
		"Tracestate":             "attacker=1",
		"Proxy":                  "http://evil.test",
		"Connection":             "X-Secret-Hop, keep-alive",
		"X-Secret-Hop":           "1",
		"Authorization":          "Bearer doxland_x",
		"Cookie":                 "doxland_session=abc",
		"X-Request-Id":           "attacker-chosen-id",
		"Host":                   "evil.test",
		"Accept-Encoding":        "gzip",
	})
	req, _ := h.webSeen.last(t)
	for name := range req.Header {
		lower := strings.ToLower(name)
		for _, bad := range []string{"forwarded", "real-ip", "client-ip", "connecting-ip", "original-url", "rewrite-url", "override", "x-doxland-", "proxy", "x-secret-hop", "authorization", "accept-encoding", "tracestate"} {
			if strings.Contains(lower, bad) && !strings.HasPrefix(name, "X-Forwarded-") && name != "X-Doxland-Deadline" {
				t.Errorf("header %s reached web", name)
			}
		}
	}
	if got := req.Header.Values("X-Doxland-Deadline"); len(got) != 1 || got[0] == "99999999999999" {
		t.Errorf("client deadline forwarded: %v", got)
	}
	if got := req.Header.Values("Traceparent"); len(got) != 1 || strings.Contains(got[0], "4bf92f3577b34da6a3ce929d0e0e4736") {
		t.Errorf("untrusted traceparent continued: %v", got)
	}
	if got := req.Header.Values("X-Forwarded-For"); len(got) != 1 || got[0] != "127.0.0.1" {
		t.Errorf("x-forwarded-for %v", got)
	}
	if req.Header.Get("X-Forwarded-Host") != "paste.test" || req.Header.Get("X-Forwarded-Proto") != "http" || req.Header.Get("X-Forwarded-Port") != "80" {
		t.Errorf("forwarded headers %v", req.Header)
	}
	if _, ok := req.Header["X-Forwarded-Prefix"]; ok {
		t.Error("x-forwarded-prefix passed")
	}
	if req.Host != "paste.test" {
		t.Errorf("host %q", req.Host)
	}
	if req.Header.Get("Cookie") != "doxland_session=abc" {
		t.Error("cookie not passed to web")
	}
	id := req.Header.Get("X-Request-Id")
	if len(id) != 32 || id == "attacker-chosen-id" {
		t.Errorf("request id %q", id)
	}
}

func TestCoreDropsCookieKeepsAuthorization(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	h.do(t, "GET", "/api/v1/me/pastes?limit=5", nil, map[string]string{"Cookie": "doxland_session=abc", "Authorization": "Bearer doxland_x"})
	req, _ := h.coreSeen.last(t)
	if req.Header.Get("Cookie") != "" {
		t.Error("cookie reached core")
	}
	if req.Header.Get("Authorization") != "Bearer doxland_x" {
		t.Error("authorization not passed to core")
	}
	if req.URL.RawQuery != "limit=5" {
		t.Errorf("query %q", req.URL.RawQuery)
	}
}

func TestResponseHeaders(t *testing.T) {
	h := newHarness(t, harnessOpts{hsts: true})
	r := h.do(t, "GET", "/", nil, map[string]string{"Cookie": "a=b"})
	for _, name := range []string{"Server", "X-Powered-By", "X-Doxland-Internal", "Host"} {
		if r.Header.Get(name) != "" {
			t.Errorf("%s leaked", name)
		}
	}
	if r.Header.Get("X-Frame-Options") != "SAMEORIGIN" {
		t.Error("upstream header overridden")
	}
	want := map[string]string{
		"X-Content-Type-Options":       "nosniff",
		"Referrer-Policy":              "no-referrer",
		"Cross-Origin-Opener-Policy":   "same-origin",
		"Cross-Origin-Resource-Policy": "same-origin",
		"Strict-Transport-Security":    hstsValue,
	}
	for k, v := range want {
		if r.Header.Get(k) != v {
			t.Errorf("%s = %q", k, r.Header.Get(k))
		}
	}
	if !strings.HasPrefix(r.Header.Get("Permissions-Policy"), "accelerometer=()") {
		t.Error("permissions policy missing")
	}
	if len(r.Header.Get("X-Request-Id")) != 32 {
		t.Error("request id not echoed")
	}
	if r.Header.Get("Set-Cookie") == "" {
		t.Error("web cookie dropped")
	}
	raw := h.do(t, "GET", "/raw/Ab3dE5gH9jK1", nil, nil)
	if raw.Header.Get("Set-Cookie") != "" {
		t.Error("core set a cookie")
	}
	api := h.do(t, "GET", "/api/v1/health", nil, map[string]string{"Origin": "https://evil.test"})
	for _, resp := range []*http.Response{raw, api} {
		for name := range resp.Header {
			if strings.HasPrefix(strings.ToLower(name), "access-control-") {
				t.Errorf("CORS header %s passed the edge", name)
			}
		}
	}
	edge := h.do(t, "GET", "/up", nil, nil)
	if edge.Header.Get("Content-Security-Policy") != "default-src 'none'; frame-ancestors 'none'" || edge.Header.Get("Cache-Control") != "no-store" || edge.Header.Get("X-Frame-Options") != "DENY" {
		t.Errorf("edge headers %v", edge.Header)
	}
}

func TestPathValidation(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	bad := []string{
		"/p/a%2Fb", "/p/a%2fb", "/p/a%5Cb", "/p/a%00", "/a/../b", "/a/./b", "/a//b", "/a/%2e%2e/b",
		"/%2e", "/a/..", "/%ff", "/%c2%85", "/%0a", "/%7f", "/search?a=1;b=2", "/a%5c..%5cb",
	}
	for _, p := range bad {
		r := h.raw(t, "GET "+p+" HTTP/1.1\r\nHost: a\r\n\r\n")
		if r.StatusCode != http.StatusBadRequest || readAll(t, r) != "bad request\n" {
			t.Errorf("%s: %d", p, r.StatusCode)
		}
	}
	for _, p := range []string{"/p/%zz", "/p/%4", "/p/%"} {
		if r := h.raw(t, "GET "+p+" HTTP/1.1\r\nHost: a\r\n\r\n"); r.StatusCode != http.StatusBadRequest {
			t.Errorf("%s: %d", p, r.StatusCode)
		}
	}
	for _, target := range []string{"http://evil.test/", "*", "evil.test:443", "/a#frag", "/" + strings.Repeat("a", 4096)} {
		r := h.raw(t, "GET "+target+" HTTP/1.1\r\nHost: a\r\n\r\n")
		if r.StatusCode != http.StatusBadRequest {
			t.Errorf("target %.40s: %d", target, r.StatusCode)
		}
	}
	if h.webSeen.count() != 0 || h.coreSeen.count() != 0 {
		t.Fatal("invalid request reached an upstream")
	}
	ok := h.raw(t, "GET /search/caf%C3%A9%20ok HTTP/1.1\r\nHost: a\r\n\r\n")
	if ok.StatusCode != 200 {
		t.Fatalf("valid encoded path: %d", ok.StatusCode)
	}
	req, _ := h.webSeen.last(t)
	if req.URL.EscapedPath() != "/search/caf%C3%A9%20ok" {
		t.Fatalf("path rewritten: %s", req.URL.EscapedPath())
	}
}

func TestMethods(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	for _, m := range []string{"PUT", "PATCH", "OPTIONS", "TRACE", "CONNECT", "PROPFIND"} {
		r := h.raw(t, m+" /p/x HTTP/1.1\r\nHost: a\r\n\r\n")
		if r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "GET, HEAD, POST" {
			t.Errorf("%s: %d %q", m, r.StatusCode, r.Header.Get("Allow"))
		}
	}
	if r := h.raw(t, "OPTIONS * HTTP/1.1\r\nHost: a\r\n\r\n"); r.StatusCode != http.StatusBadRequest {
		t.Errorf("OPTIONS *: %d", r.StatusCode)
	}
	if r := h.do(t, "DELETE", "/p/Ab3dE5gH9jK1", nil, nil); r.StatusCode != http.StatusMethodNotAllowed {
		t.Errorf("DELETE web: %d", r.StatusCode)
	}
	if r := h.do(t, "DELETE", "/api/v1/pastes/Ab3dE5gH9jK1", nil, nil); r.StatusCode != 200 {
		t.Errorf("DELETE api: %d", r.StatusCode)
	}
	if h.webSeen.count() != 0 {
		t.Fatal("refused method reached web")
	}
}

func TestBodyLimits(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/report", bytes.NewReader(make([]byte, 64<<10+1)), nil)
	if r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("report: %d", r.StatusCode)
	}
	r = h.do(t, "POST", "/new", bytes.NewReader(make([]byte, 7<<20+1)), nil)
	if r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("new: %d", r.StatusCode)
	}
	if h.webSeen.count() != 0 {
		t.Fatal("oversized body reached web")
	}
	r = h.do(t, "POST", "/new", bytes.NewReader(make([]byte, 7<<20)), nil)
	if r.StatusCode != 200 {
		t.Fatalf("new at limit: %d", r.StatusCode)
	}
	if _, b := h.webSeen.last(t); len(b) != 7<<20 {
		t.Fatalf("body truncated to %d", len(b))
	}
	r = h.do(t, "POST", "/api/v1/pastes", bytes.NewReader(make([]byte, 13<<20+1)), nil)
	if r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("api: %d", r.StatusCode)
	}
	chunked := h.do(t, "POST", "/p/Ab3dE5gH9jK1/report", io.MultiReader(strings.NewReader(strings.Repeat("a", 70<<10))), nil)
	if chunked.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("chunked over limit: %d", chunked.StatusCode)
	}
	if h.webSeen.maxBody() > 7<<20 {
		t.Fatal("oversized body delivered")
	}
	if h.m.Rejected.Value(reasonBody) < 4 {
		t.Fatalf("body rejections counted %d", h.m.Rejected.Value(reasonBody))
	}
}

func TestFramingRejectionThroughGateway(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	r := h.raw(t, "POST /new HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
	if r.StatusCode != http.StatusBadRequest || !r.Close || r.Header.Get("X-Content-Type-Options") != "nosniff" {
		t.Fatalf("status %d", r.StatusCode)
	}
	if h.webSeen.count() != 0 {
		t.Fatal("smuggling attempt reached web")
	}
	if h.m.Rejected.Value(reasonFraming) != 1 {
		t.Fatal("framing rejection not counted")
	}
}

func TestRateLimit(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	allowed := 0
	var last *http.Response
	for range 35 {
		last = h.do(t, "POST", "/search", strings.NewReader("q=abc"), map[string]string{"Content-Type": "application/x-www-form-urlencoded"})
		if last.StatusCode == http.StatusTooManyRequests {
			break
		}
		allowed++
	}
	if allowed != 30 || last.StatusCode != http.StatusTooManyRequests {
		t.Fatalf("allowed %d, last %d", allowed, last.StatusCode)
	}
	if last.Header.Get("Retry-After") != "1" || readAll(t, last) != "too many requests\n" {
		t.Fatalf("retry-after %q", last.Header.Get("Retry-After"))
	}
	if h.m.RateLimited.Value("write") != 1 {
		t.Fatal("rate limit not counted")
	}
	if r := h.do(t, "GET", "/", nil, nil); r.StatusCode != 200 {
		t.Fatalf("reads limited by write class: %d", r.StatusCode)
	}
}

func gunzip(t *testing.T, r *http.Response) string {
	t.Helper()
	zr, err := gzip.NewReader(r.Body)
	if err != nil {
		t.Fatal(err)
	}
	b, err := io.ReadAll(zr)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestCompression(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	ae := map[string]string{"Accept-Encoding": "gzip"}
	r := h.do(t, "GET", "/", nil, ae)
	if r.Header.Get("Content-Encoding") != "gzip" || gunzip(t, r) != bigHTML || strings.Join(r.Header.Values("Vary"), ", ") != "X-Doxland-Nav, Accept-Encoding" {
		t.Fatalf("anonymous html not compressed: %v", r.Header)
	}
	r = h.do(t, "GET", "/", nil, map[string]string{"Accept-Encoding": "gzip", "Cookie": "doxland_session=x"})
	if r.Header.Get("Content-Encoding") != "gzip" || gunzip(t, r) != bigHTML {
		t.Fatal("html with a session cookie was not compressed")
	}
	r = h.do(t, "GET", "/", nil, map[string]string{"Accept-Encoding": "gzip, deflate, br, zstd", "Cookie": "doxland_session=x"})
	if r.Header.Get("Content-Encoding") != "br" || unbrotli(t, r) != bigHTML {
		t.Fatal("brotli is not preferred when offered")
	}
	r = h.do(t, "GET", "/", nil, map[string]string{"Accept-Encoding": "br;q=0.5, gzip"})
	if r.Header.Get("Content-Encoding") != "gzip" {
		t.Fatal("the higher quality coding was not chosen")
	}
	r = h.do(t, "GET", "/raw/Ab3dE5gH9jK1", nil, ae)
	if r.Header.Get("Content-Encoding") != "" {
		t.Fatal("raw compressed")
	}
	r = h.do(t, "GET", "/build/assets/app-1a2b3c.js", nil, map[string]string{"Accept-Encoding": "br, gzip;q=0.5", "Cookie": "doxland_session=x"})
	if r.Header.Get("Content-Encoding") != "br" || r.Header.Get("Cache-Control") != "public, max-age=31536000, immutable" {
		t.Fatalf("asset headers %v", r.Header)
	}
	_ = unbrotli(t, r)
	r = h.do(t, "GET", "/api/v1/health", nil, ae)
	if r.Header.Get("Content-Encoding") != "gzip" {
		t.Fatal("json not compressed")
	}
	r = h.do(t, "GET", "/", nil, map[string]string{"Accept-Encoding": "gzip;q=0, *"})
	if r.Header.Get("Content-Encoding") != "br" {
		t.Fatal("gzip;q=0 with a wildcard must fall to brotli")
	}
	r = h.do(t, "GET", "/", nil, map[string]string{"Accept-Encoding": "gzip;q=0, br;q=0, *;q=0.5"})
	if r.Header.Get("Content-Encoding") != "" {
		t.Fatal("refused codings ignored")
	}
	r = h.do(t, "HEAD", "/", nil, ae)
	if r.Header.Get("Content-Encoding") != "" {
		t.Fatal("HEAD compressed")
	}
}

func TestAcceptsGzip(t *testing.T) {
	cases := map[string]bool{
		"":                    false,
		"gzip":                true,
		"GZIP":                true,
		"br":                  false,
		"br, gzip;q=0.1":      true,
		"gzip;q=0":            false,
		"*":                   true,
		"*;q=0":               false,
		"gzip;q=0, *":         false,
		"gzip;q=abc":          false,
		"deflate, x-gzip":     true,
		"gzip; q=1.0":         true,
		"identity;q=1, *;q=0": false,
	}
	for in, want := range cases {
		h := http.Header{}
		if in != "" {
			h.Set("Accept-Encoding", in)
		}
		if got := acceptsGzip(h); got != want {
			t.Errorf("%q: %v", in, got)
		}
	}
}

func TestTrustedProxy(t *testing.T) {
	h := newHarness(t, harnessOpts{trusted: "127.0.0.1/32"})
	h.do(t, "GET", "/", nil, map[string]string{
		"X-Forwarded-For":   "198.51.100.4, 203.0.113.9",
		"X-Forwarded-Proto": "https",
		"X-Request-Id":      "abcdef12-3456",
	})
	req, _ := h.webSeen.last(t)
	if req.Header.Get("X-Forwarded-For") != "203.0.113.9" || req.Header.Get("X-Forwarded-Proto") != "https" || req.Header.Get("X-Request-Id") != "abcdef12-3456" {
		t.Fatalf("trusted proxy values not used: %v", req.Header)
	}
	h.do(t, "GET", "/", nil, map[string]string{"X-Forwarded-For": "garbage", "X-Forwarded-Proto": "gopher", "X-Request-Id": "bad id!"})
	req, _ = h.webSeen.last(t)
	if req.Header.Get("X-Forwarded-For") != "127.0.0.1" || req.Header.Get("X-Forwarded-Proto") != "http" || req.Header.Get("X-Request-Id") == "bad id!" {
		t.Fatalf("malformed trusted values used: %v", req.Header)
	}
}

func TestCloudflareChainCannotSpoofClient(t *testing.T) {
	h := newHarness(t, harnessOpts{trusted: "127.0.0.1/32", outer: "173.245.48.0/20\n2a06:98c0::/29\n"})
	cases := map[string]string{
		"198.51.100.4, 203.0.113.9, 173.245.48.1":         "203.0.113.9",
		"198.51.100.4, 2a06:98c0:3600::103, 173.245.48.1": "2a06:98c0:3600::103",
		"not-an-ip, 203.0.113.9, 173.245.48.1":            "203.0.113.9",
	}
	for xff, want := range cases {
		h.do(t, "GET", "/", nil, map[string]string{"X-Forwarded-For": xff})
		req, _ := h.webSeen.last(t)
		if got := req.Header.Values("X-Forwarded-For"); len(got) != 1 || got[0] != want {
			t.Errorf("%q forwarded as %v, want %s", xff, got, want)
		}
	}
}

func TestReadiness(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	r := h.do(t, "GET", "/readyz", nil, nil)
	if r.StatusCode != 200 || readAll(t, r) != `{"status":"ready"}` {
		t.Fatalf("ready: %d", r.StatusCode)
	}
	if probe, _ := h.webSeen.last(t); probe.URL.Path != "/up" || probe.Host != "paste.test" {
		t.Fatalf("web readiness probe %s sent Host %q, want the public host", probe.URL.Path, probe.Host)
	}
	if r := h.do(t, "GET", "/readyz", nil, map[string]string{"X-Forwarded-For": "203.0.113.1"}); r.StatusCode != http.StatusNotFound {
		t.Fatalf("forwarded readyz: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/readyz", nil, map[string]string{"Forwarded": "for=1.2.3.4"}); r.StatusCode != http.StatusNotFound {
		t.Fatalf("forwarded readyz: %d", r.StatusCode)
	}
	h.core.Close()
	if r := h.do(t, "GET", "/readyz", nil, nil); r.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("readyz with core down: %d", r.StatusCode)
	}
}

func TestUpstreamFailures(t *testing.T) {
	block := make(chan struct{})
	h := newHarness(t, harnessOpts{
		timeout: 300 * time.Millisecond,
		webHandler: func(w http.ResponseWriter, r *http.Request) {
			<-block
		},
	})
	defer close(block)
	r := h.do(t, "GET", "/slow", nil, nil)
	if r.StatusCode != http.StatusGatewayTimeout || readAll(t, r) != "gateway timeout\n" {
		t.Fatalf("slow upstream: %d", r.StatusCode)
	}
	h.core.Close()
	r = h.do(t, "GET", "/api/v1/health", nil, nil)
	want := `{"error":{"code":"service_unavailable","message":"service unavailable","request_id":"` + r.Header.Get("X-Request-Id") + `","retry_after":5}}`
	if r.StatusCode != http.StatusServiceUnavailable || r.Header.Get("Retry-After") != "5" || r.Header.Get("Content-Type") != "application/json" ||
		readAll(t, r) != want || !strings.HasPrefix(r.Header.Get("RateLimit-Policy"), `"api";q=1200;w=60`) {
		t.Fatalf("dead upstream: %d %v", r.StatusCode, r.Header)
	}
	if h.m.UpstreamErrors.Value("web", "timeout") != 1 || h.m.UpstreamErrors.Value("core", "connect") != 1 {
		t.Fatal("upstream errors not counted")
	}
}

func TestLogsNeverContainPathQueryOrSecrets(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	h.do(t, "GET", "/search/supersecretterm?token=hunter2", nil, map[string]string{"Authorization": "Bearer doxland_topsecret", "Cookie": "doxland_session=cookievalue"})
	h.raw(t, "GET /p/%2Fsecretpath HTTP/1.1\r\nHost: a\r\n\r\n")
	logs := h.logs.String()
	for _, leak := range []string{"supersecretterm", "hunter2", "topsecret", "cookievalue", "secretpath", "127.0.0.1"} {
		if strings.Contains(logs, leak) {
			t.Errorf("log contains %q", leak)
		}
	}
	if !strings.Contains(logs, `"route":"/*"`) || strings.Contains(logs, `"ip"`) {
		t.Errorf("request log must name the route and never an address or its tag: %s", logs)
	}
}

func FuzzSanitizeRequestHeaders(f *testing.F) {
	f.Add("X-Forwarded-For", "1.2.3.4", "keep-alive, X-Foo")
	f.Add("x-doxland-actor", "anon", "close")
	f.Add("X-FORWARDED-HOST", "evil", "")
	f.Add("Te", "trailers", "Te")
	f.Fuzz(func(t *testing.T, name, value, conn string) {
		in := http.Header{}
		in[name] = []string{value}
		in.Set("Connection", conn)
		out := in.Clone()
		for _, kind := range []upstreamKind{upstreamWeb, upstreamCore} {
			o := out.Clone()
			sanitizeRequestHeaders(in, o, kind)
			hop := connectionTokens(in)
			for k := range o {
				lower := strings.ToLower(k)
				if strings.HasPrefix(lower, "x-forwarded-") || strings.HasPrefix(lower, "x-doxland-") || strippedRequestHeaders[lower] || hop[lower] {
					t.Fatalf("%q survived", k)
				}
				if (kind == upstreamCore && lower == "cookie") || (kind == upstreamWeb && lower == "authorization") {
					t.Fatalf("%q survived for %s", k, kind.label())
				}
			}
		}
	})
}

func FuzzValidateRequest(f *testing.F) {
	for _, s := range []string{"/", "/p/Ab3dE5gH9jK1", "/a/%2e%2e/b", "/search/caf%C3%A9", "/x?y=1", "/%2F", "/a//b"} {
		f.Add(s)
	}
	f.Fuzz(func(t *testing.T, target string) {
		raw := "GET " + target + " HTTP/1.1\r\nHost: a\r\n\r\n"
		req, err := http.ReadRequest(bufio.NewReader(strings.NewReader(raw)))
		if err != nil {
			return
		}
		path, reason := validateRequest(req)
		if reason != "" {
			return
		}
		if strings.Contains(path, "//") || strings.ContainsRune(path, '\\') || !strings.HasPrefix(path, "/") {
			t.Fatalf("accepted %q", path)
		}
		for seg := range strings.SplitSeq(path, "/") {
			if seg == "." || seg == ".." {
				t.Fatalf("dot segment in %q", path)
			}
		}
		for _, r := range path {
			if r < 0x20 || (r >= 0x7f && r <= 0x9f) {
				t.Fatalf("control character in %q", path)
			}
		}
		lower := strings.ToLower(req.RequestURI)
		if strings.Contains(strings.SplitN(lower, "?", 2)[0], "%2f") || len(req.RequestURI) > maxURLBytes {
			t.Fatalf("accepted target %q", req.RequestURI)
		}
		if classify(path).kind == routeWeb && (strings.HasPrefix(path, "/api/v1/") || strings.HasPrefix(path, "/raw/") ||
			strings.TrimSuffix(path, "/") == "/up" || strings.Contains(strings.ToLower(path), "/index.php")) {
			t.Fatalf("misrouted %q", path)
		}
	})
}
