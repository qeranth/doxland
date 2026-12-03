package gateway

import (
	"context"
	"io"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/edge/internal/ratelimit"
)

const (
	testOnion   = "qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion"
	testCircuit = "fc00:dead:beef:4dad::1:2"
)

type subjectLimiter struct {
	mu       sync.Mutex
	subjects []string
	inner    memLimiter
}

func (l *subjectLimiter) Allow(ctx context.Context, c []ratelimit.Class, s string) ratelimit.Decision {
	l.mu.Lock()
	l.subjects = append(l.subjects, s)
	l.mu.Unlock()
	return l.inner.Allow(ctx, c, s)
}

func (l *subjectLimiter) last() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.subjects[len(l.subjects)-1]
}

func onionHeaders(extra map[string]string) map[string]string {
	hdr := map[string]string{"Host": testOnion, "X-Forwarded-For": testCircuit}
	for k, v := range extra {
		if v == "" {
			delete(hdr, k)
			continue
		}
		hdr[k] = v
	}
	return hdr
}

func onionHarness(t *testing.T, o harnessOpts) *harness {
	t.Helper()
	o.trusted, o.onion = "127.0.0.1/32", testOnion
	return newHarness(t, o)
}

func TestOnionOriginIsChosenByHost(t *testing.T) {
	h := onionHarness(t, harnessOpts{})
	for _, host := range []string{testOnion, testOnion + ":80", strings.ToUpper(testOnion), strings.ToUpper(testOnion) + ":80"} {
		r := h.do(t, "GET", "/p/Ab3dE5gH9jK1?x=1", nil, onionHeaders(map[string]string{"Host": host, "X-Forwarded-Proto": "https"}))
		if r.StatusCode != http.StatusOK {
			t.Fatalf("%s: %d", host, r.StatusCode)
		}
		req, _ := h.webSeen.last(t)
		if req.Host != testOnion || req.Header.Get("X-Forwarded-Host") != testOnion || req.Header.Get("X-Forwarded-Port") != "80" ||
			req.Header.Get("X-Forwarded-Proto") != "http" || req.Header.Get("X-Forwarded-For") != testCircuit {
			t.Errorf("%s: upstream saw host %q and %v", host, req.Host, req.Header)
		}
	}
	h.do(t, "GET", "/api/v1/health", nil, onionHeaders(nil))
	if req, _ := h.coreSeen.last(t); req.Host != testOnion || req.Header.Get("X-Forwarded-For") != testCircuit ||
		req.Header.Get("X-Forwarded-Host") != testOnion {
		t.Errorf("core saw host %q and %v", req.Host, req.Header)
	}
	for _, host := range []string{"paste.test", testOnion + ":8080", testOnion + ".", "www." + testOnion, "127.0.0.1:21080", ""} {
		r := h.raw(t, "GET / HTTP/1.1\r\nHost: "+host+"\r\nX-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Proto: https\r\n\r\n")
		if r.StatusCode != http.StatusOK {
			t.Fatalf("%q: %d", host, r.StatusCode)
		}
		req, _ := h.webSeen.last(t)
		if req.Host != "paste.test" || req.Header.Get("X-Forwarded-Host") != "paste.test" || req.Header.Get("X-Forwarded-Proto") != "https" ||
			req.Header.Get("X-Forwarded-For") != "203.0.113.9" {
			t.Errorf("%q: clearnet upstream saw host %q and %v", host, req.Host, req.Header)
		}
	}
	h.settle(t)
	if h.m.OriginRequests.Value(originOnion) != 5 || h.m.OriginRequests.Value(originClearnet) != 6 {
		t.Errorf("origin counters onion %d clearnet %d", h.m.OriginRequests.Value(originOnion), h.m.OriginRequests.Value(originClearnet))
	}
	if !strings.Contains(h.logs.String(), `"origin":"onion"`) || !strings.Contains(h.logs.String(), `"origin":"clearnet"`) {
		t.Error("request log has no origin")
	}
	if strings.Contains(h.logs.String(), testOnion) {
		t.Error("request log names the onion host")
	}
}

func TestOnionClientIsBoundToTheCircuitRange(t *testing.T) {
	h := onionHarness(t, harnessOpts{})
	bad := []string{
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: " + testCircuit + "\r\nX-Forwarded-For: " + testCircuit + "\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: " + testCircuit + ", " + testCircuit + "\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: 203.0.113.9, " + testCircuit + "\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: 203.0.113.9\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: 127.0.0.1\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: ::ffff:203.0.113.9\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: fc00:dead:beef:4dad:0:1:2:3\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: fc00:dead:beef:4dad::1%eth0\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: fc00:dead:beef:4dad::1/128\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: [fc00:dead:beef:4dad::1]\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: " + testOnion + "\r\nX-Forwarded-For: \r\n\r\n",
		"GET / HTTP/1.1\r\nHost: paste.test\r\nX-Forwarded-For: " + testCircuit + "\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: paste.test\r\nX-Forwarded-For: 203.0.113.9, " + testCircuit + "\r\n\r\n",
		"GET /api/v1/health HTTP/1.1\r\nHost: paste.test\r\nX-Forwarded-For: " + testCircuit + "\r\n\r\n",
	}
	for _, raw := range bad {
		r := h.raw(t, raw)
		if r.StatusCode != http.StatusBadRequest || !r.Close {
			t.Errorf("%q: %d", raw, r.StatusCode)
		}
		if r.Header.Get("Strict-Transport-Security") != "" || r.Header.Get("Onion-Location") != "" {
			t.Errorf("%q: refusal carries %v", raw, r.Header)
		}
	}
	if h.webSeen.count() != 0 || h.coreSeen.count() != 0 {
		t.Fatalf("refused onion requests reached web %d, core %d", h.webSeen.count(), h.coreSeen.count())
	}
	h.settle(t)
	if got := h.m.Rejected.Value(reasonOnionClient); got != uint64(len(bad)) {
		t.Fatalf("onion_client rejections %d, want %d", got, len(bad))
	}
	if r := h.raw(t, "GET / HTTP/1.1\r\nHost: "+testOnion+"\r\nX-Forwarded-For: "+testCircuit+"\r\n\r\n"); r.StatusCode != http.StatusOK {
		t.Fatalf("a well-formed onion request was refused: %d", r.StatusCode)
	}
}

func TestOnionNeedsAnInnerTrustedPeer(t *testing.T) {
	for _, o := range []harnessOpts{{onion: testOnion}, {onion: testOnion, trusted: "10.0.0.0/8", outer: "127.0.0.0/8\n"}} {
		h := newHarness(t, o)
		if r := h.do(t, "GET", "/", nil, onionHeaders(nil)); r.StatusCode != http.StatusBadRequest {
			t.Errorf("%+v: onion request from an untrusted peer answered %d", o, r.StatusCode)
		}
		if h.webSeen.count() != 0 {
			t.Errorf("%+v: reached web", o)
		}
	}
}

func TestCircuitClientsAreRefusedWithoutAnOnion(t *testing.T) {
	h := newHarness(t, harnessOpts{trusted: "127.0.0.1/32"})
	if r := h.do(t, "GET", "/", nil, onionHeaders(nil)); r.StatusCode != http.StatusBadRequest {
		t.Errorf("onion host without an onion configured: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/", nil, map[string]string{"X-Forwarded-For": testCircuit}); r.StatusCode != http.StatusBadRequest {
		t.Errorf("circuit client on the clearnet: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/", nil, map[string]string{"X-Forwarded-For": "fc00:dead:beef:4dad:0:1:2:3"}); r.StatusCode != http.StatusOK {
		t.Errorf("an address next to the circuit range was refused: %d", r.StatusCode)
	}
}

func TestEveryCircuitIsItsOwnRateLimitSubject(t *testing.T) {
	limiter := &subjectLimiter{inner: memLimiter{ratelimit.NewMemory(4096, time.Now)}}
	h := onionHarness(t, harnessOpts{limiter: limiter})
	subject := func(circuit string) string {
		t.Helper()
		if r := h.do(t, "GET", "/browse", nil, onionHeaders(map[string]string{"X-Forwarded-For": circuit})); r.StatusCode != http.StatusOK {
			t.Fatalf("%s: %d", circuit, r.StatusCode)
		}
		return limiter.last()
	}
	a, again, b := subject("fc00:dead:beef:4dad::1:1"), subject("fc00:dead:beef:4dad::1:1"), subject("fc00:dead:beef:4dad::1:2")
	if a != again || a == b {
		t.Fatalf("circuit subjects: %s %s %s", a, again, b)
	}
	if r := h.do(t, "GET", "/browse", nil, map[string]string{"X-Forwarded-For": "2001:db8:1:2::1"}); r.StatusCode != http.StatusOK {
		t.Fatal(r.StatusCode)
	}
	v6 := limiter.last()
	h.do(t, "GET", "/browse", nil, map[string]string{"X-Forwarded-For": "2001:db8:1:2::ffff"})
	if limiter.last() != v6 || v6 == a || v6 == b {
		t.Fatal("clearnet IPv6 clients are no longer grouped by /64")
	}
}

func TestOnionResponsesCarryNoHSTSOrOnionLocation(t *testing.T) {
	web := func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=UTF-8")
		w.Header().Set("Strict-Transport-Security", "max-age=1")
		w.Header().Set("Onion-Location", "http://elsewhere.onion/")
		_, _ = io.WriteString(w, "<!doctype html><title>x</title>")
	}
	h := onionHarness(t, harnessOpts{hsts: true, webHandler: web})
	for _, path := range []string{"/", "/up", "/healthz", "/og/x"} {
		r := h.do(t, "GET", path, nil, onionHeaders(nil))
		if _, ok := r.Header["Strict-Transport-Security"]; ok {
			t.Errorf("onion %s: HSTS %q", path, r.Header.Get("Strict-Transport-Security"))
		}
		if _, ok := r.Header["Onion-Location"]; ok {
			t.Errorf("onion %s: Onion-Location %q", path, r.Header.Get("Onion-Location"))
		}
		if r.Header.Get("X-Content-Type-Options") != "nosniff" || r.Header.Get("Referrer-Policy") != "no-referrer" {
			t.Errorf("onion %s lost the baseline headers: %v", path, r.Header)
		}
		clear := h.do(t, "GET", path, nil, nil)
		if want := map[bool]string{true: "max-age=1", false: hstsValue}[path == "/"]; clear.Header.Get("Strict-Transport-Security") != want {
			t.Errorf("clearnet %s: HSTS %q", path, clear.Header.Get("Strict-Transport-Security"))
		}
	}
	if got := h.do(t, "GET", "/", nil, nil).Header.Values("Onion-Location"); len(got) != 1 || got[0] != "http://"+testOnion+"/" {
		t.Errorf("the upstream Onion-Location was not replaced: %v", got)
	}
}

func TestOnionLocationOnClearnetPages(t *testing.T) {
	web := func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/missing":
			w.Header().Set("Content-Type", "text/html; charset=UTF-8")
			w.WriteHeader(http.StatusNotFound)
		case r.URL.Path == "/feed/recent.atom":
			w.Header().Set("Content-Type", "application/atom+xml")
		case r.URL.Path == "/p/Ab3dE5gH9jK1/embed":
			w.Header().Set("Content-Type", "text/html; charset=UTF-8")
			w.Header().Set("Content-Security-Policy", "default-src 'none'; frame-ancestors *; script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'")
		case r.Header.Get("X-Doxland-Nav") == "1":
			w.Header().Set("Content-Type", "text/html; charset=UTF-8")
		case r.Method == http.MethodPost:
			w.Header().Set("Content-Type", "text/html; charset=UTF-8")
		default:
			w.Header().Set("Content-Type", "TEXT/HTML; charset=UTF-8")
		}
		_, _ = io.WriteString(w, "<!doctype html><title>x</title>")
	}
	h := onionHarness(t, harnessOpts{hsts: true, webHandler: web})
	for target, want := range map[string]string{
		"/":                       "http://" + testOnion + "/",
		"/p/Ab3dE5gH9jK1?x=1&y=":  "http://" + testOnion + "/p/Ab3dE5gH9jK1?x=1&y=",
		"/search/a%20b/kind/code": "http://" + testOnion + "/search/a%20b/kind/code",
		"/onion":                  "http://" + testOnion + "/onion",
	} {
		for _, method := range []string{"GET", "HEAD"} {
			if got := h.do(t, method, target, nil, nil).Header.Values("Onion-Location"); len(got) != 1 || got[0] != want {
				t.Errorf("%s %s: %v, want %s", method, target, got, want)
			}
		}
	}
	none := []struct {
		method, path string
		hdr          map[string]string
	}{
		{"POST", "/new", nil},
		{"GET", "/missing", nil},
		{"GET", "/feed/recent.atom", nil},
		{"GET", "/p/Ab3dE5gH9jK1/embed", nil},
		{"GET", "/browse", navRequest(nil)},
		{"GET", "/api/v1/health", nil},
		{"GET", "/raw/Ab3dE5gH9jK1", nil},
		{"GET", "/healthz", nil},
		{"GET", "/up", nil},
	}
	for _, c := range none {
		if got := h.do(t, c.method, c.path, nil, c.hdr).Header.Values("Onion-Location"); len(got) != 0 {
			t.Errorf("%s %s: %v", c.method, c.path, got)
		}
	}
	off := newHarness(t, harnessOpts{hsts: true, webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html")
		w.Header().Set("Onion-Location", "http://elsewhere.onion/")
	}})
	if got := off.do(t, "GET", "/", nil, nil).Header.Values("Onion-Location"); len(got) != 0 {
		t.Errorf("without an onion host: %v", got)
	}
}

func TestOnionRoute(t *testing.T) {
	rt := classify("/onion")
	if rt.kind != routeWeb || rt.label != "/onion" || !rt.readOnly || !rt.allows(http.MethodGet) || rt.allows(http.MethodPost) {
		t.Fatalf("/onion: %+v", rt)
	}
	if rt := classify("/onion/x"); rt.label != "/*" {
		t.Fatalf("/onion/x: %q", rt.label)
	}
}

func TestNavCacheAndPreferenceCookiesFollowTheOrigin(t *testing.T) {
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{trusted: "127.0.0.1/32", onion: testOnion, hsts: true})
	clear := navRequest(nil)
	onion := navRequest(onionHeaders(nil))
	for i, want := range []int64{1, 1, 2, 2} {
		hdr := clear
		if i >= 2 {
			hdr = onion
		}
		if r := h.do(t, "GET", "/browse", nil, hdr); r.StatusCode != http.StatusOK {
			t.Fatalf("request %d: %d", i, r.StatusCode)
		}
		if got := u.hits.Load(); got != want {
			t.Fatalf("request %d: upstream hits %d, want %d", i, got, want)
		}
	}
	if r := h.do(t, "GET", "/browse", nil, onion); r.Header.Get("Strict-Transport-Security") != "" {
		t.Errorf("cached onion fragment carries HSTS")
	}
	if r := h.do(t, "GET", "/browse", nil, clear); r.Header.Get("Strict-Transport-Security") != hstsValue {
		t.Errorf("cached clearnet fragment lost HSTS: %v", r.Header)
	}
	before := h.m.NavCache.Value(navResultBypass)
	h.do(t, "GET", "/browse", nil, navRequest(onionHeaders(map[string]string{"Cookie": "__Host-doxland_theme=amber"})))
	h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"Cookie": "doxland_theme=amber"}))
	if got := h.m.NavCache.Value(navResultBypass); got != before+2 {
		t.Fatalf("foreign preference cookies were not bypassed: %d", got-before)
	}
	h.do(t, "GET", "/browse", nil, navRequest(onionHeaders(map[string]string{"Cookie": "doxland_theme=amber"})))
	h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"Cookie": "__Host-doxland_theme=amber"}))
	if got := h.m.NavCache.Value(navResultBypass); got != before+2 {
		t.Fatalf("each origin's own preference cookies were bypassed: %d", got-before-2)
	}
}
