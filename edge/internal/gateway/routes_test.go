package gateway

import (
	"bytes"
	"context"
	"io"
	"net"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const embedCSP = "default-src 'none'; style-src 'self'; img-src 'none'; script-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'; frame-ancestors *"

func TestRouteTable(t *testing.T) {
	cases := []struct {
		path     string
		label    string
		class    string
		readOnly bool
		upload   int64
		embed    bool
		asset    bool
		encoding bool
	}{
		{path: "/", label: "/*"},
		{path: "/new", label: "/new", upload: limitWebUpload},
		{path: "/p/Ab3dE5gH9jK1", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/edit", label: "/p/*/edit", upload: limitWebUpload},
		{path: "/p/short/edit", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/embed", label: "/p/*/embed", class: "embed", readOnly: true, embed: true},
		{path: "/p/Ab3dE5gH9jK1/embed/", label: "/*"},
		{path: "/p/Ab3dE5gH9jK!/embed", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/qr", label: "/p/*/qr", class: "qr", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/qr.svg", label: "/p/*/qr.svg", class: "qr", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/download", label: "/p/*/download"},
		{path: "/feed/recent.atom", label: "/feed/recent.atom", class: "feed", readOnly: true},
		{path: "/u/alice/feed.atom", label: "/u/*/feed.atom", class: "feed", readOnly: true},
		{path: "/u//feed.atom", label: "/*"},
		{path: "/c/Ab3dE5gH9jK1/feed.atom", label: "/c/*/feed.atom", class: "feed", readOnly: true},
		{path: "/c/nope/feed.atom", label: "/*"},
		{path: "/stats", label: "/stats", readOnly: true},
		{path: "/verify", label: "/verify", readOnly: true},
		{path: "/trending", label: "/trending", readOnly: true},
		{path: "/build/assets/e2e-1a2b3c.wasm", label: "/build/assets/*", readOnly: true, asset: true},
		{path: "/build/integrity.json", label: "/build/integrity.json", readOnly: true},
		{path: "/api/v1/pastes", label: "/api/v1/*", class: "api", upload: limitAPIUpload},
		{path: "/api/v1/pastes/Ab3dE5gH9jK1", label: "/api/v1/*", class: "api", encoding: true},
		{path: "/api/v1/pastes/Ab3dE5gH9jK1/revisions", label: "/api/v1/*", class: "api", upload: limitAPIUpload},
		{path: "/api/v1/pastes/Ab3dE5gH9jK1/revisions/2", label: "/api/v1/*", class: "api"},
		{path: "/api/v1/pastes/short/revisions", label: "/api/v1/*", class: "api"},
		{path: "/api/v1/trending", label: "/api/v1/*", class: "api"},
		{path: "/api/v1/stats", label: "/api/v1/*", class: "api"},
		{path: "/raw/Ab3dE5gH9jK1", label: "/raw/*", class: "raw", encoding: true},
		{path: "/raw/Ab3dE5gH9jK1/rev/3", label: "/raw/*/rev/*", class: "raw", encoding: true},
		{path: "/p/Ab3dE5gH9jK1/as/text", label: "/p/*/as/*", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/as/code", label: "/p/*/as/*", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/as/auto", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/as/", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/as", label: "/*"},
		{path: "/p/Ab3dE5gH9jK!/as/text", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/x/as/text", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/rev/1/as/text", label: "/p/*/rev/*/as/*", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/rev/42/as/code", label: "/p/*/rev/*/as/*", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/rev/100/as/code", label: "/p/*/rev/*/as/*", readOnly: true},
		{path: "/p/Ab3dE5gH9jK1/rev/101/as/code", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/rev/0/as/text", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/rev/07/as/text", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/rev/2/as/plain", label: "/*"},
		{path: "/p/Ab3dE5gH9jK1/rev/2/at/text", label: "/*"},
		{path: "/archive/kind/text", label: "/archive/kind/*", readOnly: true},
		{path: "/archive/kind/markdown", label: "/archive/kind/*", readOnly: true},
		{path: "/archive/kind/art/after/AbCdEfGhIjKlMnOp_-", label: "/archive/kind/*/after/*", readOnly: true},
		{path: "/archive/kind/person", label: "/*"},
		{path: "/archive/kind/", label: "/*"},
		{path: "/archive/kind/text/after/short", label: "/*"},
		{path: "/archive/kind/text/after/AbCdEfGhIjKlMnOp!", label: "/*"},
		{path: "/archive/kind/text/before/AbCdEfGhIjKlMnOp", label: "/*"},
		{path: "/archive/kind/text/after/AbCdEfGhIjKlMnOp/x", label: "/*"},
		{path: "/archive", label: "/*"},
		{path: "/search/garden notes/kind/text", label: "/search/*/kind/*", readOnly: true},
		{path: "/search/çay/kind/log/after/AbCdEfGhIjKlMnOp", label: "/search/*/kind/*/after/*", readOnly: true},
		{path: "/search//kind/text", label: "/*"},
		{path: "/search/" + strings.Repeat("é", 300) + "/kind/text", label: "/search/*/kind/*", readOnly: true},
		{path: "/search/" + strings.Repeat("é", 301) + "/kind/text", label: "/*"},
		{path: "/search/q/kind/profile", label: "/*"},
		{path: "/search/q/kinds/text", label: "/*"},
		{path: "/search/q", label: "/*"},
		{path: "/prefs/code", label: "/prefs/code"},
		{path: "/prefs/code/", label: "/*"},
	}
	for _, c := range cases {
		rt := classify(c.path)
		if rt.label != c.label || rt.class.Name != c.class || rt.readOnly != c.readOnly || rt.upload != c.upload ||
			rt.embed != c.embed || rt.asset != c.asset || rt.encoding != c.encoding {
			t.Errorf("%s: %+v", c.path, rt)
		}
	}
}

func TestReadOnlyRoutesRefuseWritesAtTheEdge(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	for _, p := range []string{
		"/feed/recent.atom", "/u/alice/feed.atom", "/c/Ab3dE5gH9jK1/feed.atom", "/p/Ab3dE5gH9jK1/embed",
		"/p/Ab3dE5gH9jK1/qr", "/p/Ab3dE5gH9jK1/qr.svg", "/stats", "/verify", "/trending", "/build/assets/app-1a2b.js",
		"/build/integrity.json", "/p/Ab3dE5gH9jK1/as/text", "/p/Ab3dE5gH9jK1/rev/2/as/code", "/archive/kind/text",
		"/archive/kind/diff/after/AbCdEfGhIjKlMnOp", "/search/notes/kind/markdown", "/search/notes/kind/data/after/AbCdEfGhIjKlMnOp",
	} {
		r := h.do(t, "POST", p, strings.NewReader("x"), nil)
		if r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "GET, HEAD" {
			t.Errorf("POST %s: %d %q", p, r.StatusCode, r.Header.Get("Allow"))
		}
		if r := h.do(t, "GET", p, nil, nil); r.StatusCode != http.StatusOK {
			t.Errorf("GET %s: %d", p, r.StatusCode)
		}
	}
	if h.webSeen.count() != 17 {
		t.Fatalf("web saw %d requests, want only the 17 reads", h.webSeen.count())
	}
	if r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/edit", strings.NewReader("x"), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("edit post refused: %d", r.StatusCode)
	}
}

func TestCodePreferencesSpendTheWriteBudget(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	allowed := 0
	var last *http.Response
	for range 35 {
		last = h.do(t, "POST", "/prefs/code", strings.NewReader("wrap=1&numbers=1&return_to=%2F"), nil)
		if last.StatusCode == http.StatusTooManyRequests {
			break
		}
		allowed++
	}
	if allowed != 30 || h.m.RateLimited.Value("write") != 1 || last.Header.Get("Retry-After") == "" {
		t.Fatalf("allowed %d preference posts, write limited %d", allowed, h.m.RateLimited.Value("write"))
	}
	if r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/as/code", nil, nil); r.StatusCode != http.StatusOK {
		t.Fatalf("a view switch shares the write budget: %d", r.StatusCode)
	}
	h.settle(t)
	if h.m.RouteRequests.Value("/prefs/code", "2xx") != 30 || h.m.RouteRequests.Value("/p/*/as/*", "2xx") != 1 {
		t.Fatalf("route templates not counted: prefs %d, view %d",
			h.m.RouteRequests.Value("/prefs/code", "2xx"), h.m.RouteRequests.Value("/p/*/as/*", "2xx"))
	}
}

func TestNewRouteClassesAreLimitedSeparately(t *testing.T) {
	for _, c := range []struct {
		path  string
		class string
		burst int
	}{
		{"/feed/recent.atom", "feed", 20},
		{"/p/Ab3dE5gH9jK1/qr.svg", "qr", 20},
		{"/p/Ab3dE5gH9jK1/embed", "embed", 60},
	} {
		t.Run(c.class, func(t *testing.T) {
			h := newHarness(t, harnessOpts{})
			allowed := 0
			var last *http.Response
			for range c.burst + 5 {
				last = h.do(t, "GET", c.path, nil, nil)
				if last.StatusCode == http.StatusTooManyRequests {
					break
				}
				allowed++
			}
			if allowed != c.burst || h.m.RateLimited.Value(c.class) != 1 || last.Header.Get("Retry-After") == "" {
				t.Fatalf("allowed %d of burst %d, limited %d", allowed, c.burst, h.m.RateLimited.Value(c.class))
			}
			if r := h.do(t, "GET", "/p/Ab3dE5gH9jK1", nil, nil); r.StatusCode != http.StatusOK {
				t.Fatalf("an ordinary page shares the %s budget: %d", c.class, r.StatusCode)
			}
		})
	}
}

func TestEditAndRevisionUploads(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	if r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/edit", bytes.NewReader(make([]byte, 7<<20)), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("edit at the cap: %d", r.StatusCode)
	}
	if _, b := h.webSeen.last(t); len(b) != 7<<20 {
		t.Fatalf("edit body truncated to %d", len(b))
	}
	if r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/edit", bytes.NewReader(make([]byte, 7<<20+1)), nil); r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("edit over the cap: %d", r.StatusCode)
	}
	if r := h.do(t, "POST", "/api/v1/pastes/Ab3dE5gH9jK1/revisions", bytes.NewReader(make([]byte, 13<<20+1)), nil); r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("revision over the cap: %d", r.StatusCode)
	}
	if r := h.do(t, "POST", "/api/v1/pastes/Ab3dE5gH9jK1/revisions", bytes.NewReader(make([]byte, 1<<20)), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("revision under the cap: %d", r.StatusCode)
	}
	if r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/comments", bytes.NewReader(make([]byte, 64<<10+1)), nil); r.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("comment over the default cap: %d", r.StatusCode)
	}
	for _, c := range []struct {
		method, path string
		core         bool
		want         time.Duration
	}{
		{"POST", "/p/Ab3dE5gH9jK1/edit", false, 60 * time.Second},
		{"GET", "/p/Ab3dE5gH9jK1/edit", false, 30 * time.Second},
		{"POST", "/api/v1/pastes/Ab3dE5gH9jK1/revisions", true, 60 * time.Second},
		{"POST", "/api/v1/pastes/Ab3dE5gH9jK1/revisions/2/remove", true, 30 * time.Second},
	} {
		h.do(t, c.method, c.path, strings.NewReader("x"), nil)
		seen := h.webSeen
		if c.core {
			seen = h.coreSeen
		}
		req, _ := seen.last(t)
		if got := deadlineOf(t, req); got < c.want-3*time.Second || got > c.want {
			t.Errorf("%s %s: deadline in %v, want about %v", c.method, c.path, got, c.want)
		}
	}
}

func embedWeb(policy func(r *http.Request, h http.Header)) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=UTF-8")
		policy(r, w.Header())
		_, _ = io.WriteString(w, bigHTML)
	}
}

func TestEmbedFramingNeedsTheUpstreamPolicy(t *testing.T) {
	cases := []struct {
		name     string
		path     string
		set      func(http.Header)
		framable bool
	}{
		{"embed policy", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP)
			h.Set("Cross-Origin-Resource-Policy", "cross-origin")
		}, true},
		{"embed policy without corp", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP)
		}, true},
		{"no policy", "/p/Ab3dE5gH9jK1/embed", func(http.Header) {}, false},
		{"scripts allowed", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", strings.Replace(embedCSP, "script-src 'none'", "script-src 'self'", 1))
		}, false},
		{"forms allowed", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", strings.Replace(embedCSP, "form-action 'none'", "form-action 'self'", 1))
		}, false},
		{"no frame-ancestors", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", strings.TrimSuffix(embedCSP, "; frame-ancestors *"))
		}, false},
		{"duplicate directive", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP+"; script-src 'none'")
		}, false},
		{"two policies", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Add("Content-Security-Policy", embedCSP)
			h.Add("Content-Security-Policy", "default-src 'none'")
		}, false},
		{"sets a cookie", "/p/Ab3dE5gH9jK1/embed", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP)
			h.Set("Set-Cookie", "doxland_session=x; HttpOnly")
		}, false},
		{"other route", "/p/Ab3dE5gH9jK1", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP)
		}, false},
		{"trailing slash", "/p/Ab3dE5gH9jK1/embed/", func(h http.Header) {
			h.Set("Content-Security-Policy", embedCSP)
		}, false},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			h := newHarness(t, harnessOpts{hsts: true, webHandler: embedWeb(func(_ *http.Request, h http.Header) { c.set(h) })})
			r := h.do(t, "GET", c.path, nil, nil)
			xfo, corp := r.Header.Get("X-Frame-Options"), r.Header.Get("Cross-Origin-Resource-Policy")
			if c.framable {
				if xfo != "" || corp == "same-origin" {
					t.Fatalf("embed framing blocked by the edge: xfo %q corp %q", xfo, corp)
				}
			} else if xfo != "DENY" || corp != "same-origin" {
				t.Fatalf("framing allowed without the embed policy: xfo %q corp %q", xfo, corp)
			}
			for k, v := range map[string]string{"X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer", "Cross-Origin-Opener-Policy": "same-origin", "Strict-Transport-Security": hstsValue} {
				if r.Header.Get(k) != v {
					t.Errorf("%s = %q", k, r.Header.Get(k))
				}
			}
			if !strings.HasPrefix(c.path, "/p/Ab3dE5gH9jK1/embed") || strings.HasSuffix(c.path, "/") {
				return
			}
			result := "denied"
			if c.framable {
				result = "allowed"
			}
			if h.m.EmbedFraming.Value(result) != 1 {
				t.Fatalf("embed framing %s not counted", result)
			}
		})
	}
}

func TestEdgeErrorsOnTheEmbedRouteStayUnframable(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: embedWeb(func(_ *http.Request, h http.Header) { h.Set("Content-Security-Policy", embedCSP) })})
	h.web.Close()
	r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/embed", nil, nil)
	if r.StatusCode != http.StatusServiceUnavailable || r.Header.Get("Retry-After") != "5" || r.Header.Get("X-Frame-Options") != "DENY" ||
		r.Header.Get("Content-Security-Policy") != "default-src 'none'; frame-ancestors 'none'" {
		t.Fatalf("edge error on the embed route: %d %v", r.StatusCode, r.Header)
	}
}

func assetWeb(status int, contentType string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if contentType != "" {
			w.Header().Set("Content-Type", contentType)
		}
		w.Header().Set("Cache-Control", "max-age=60")
		w.Header().Set("Cross-Origin-Resource-Policy", "cross-origin")
		w.WriteHeader(status)
		if status != http.StatusNotModified {
			_, _ = w.Write(bytes.Repeat([]byte{0, 'a', 's', 'm'}, 512))
		}
	}
}

func TestAssetHeaders(t *testing.T) {
	cases := []struct {
		path, upstreamType string
		status             int
		cache, wantType    string
	}{
		{"/build/assets/doxland_e2e_bg-1a2b3c.wasm", "application/octet-stream", 200, immutableCache, "application/wasm"},
		{"/build/assets/doxland_e2e_bg-1a2b3c.WASM", "", 200, immutableCache, "application/wasm"},
		{"/build/assets/e2e-1a2b3c.js", "application/javascript", 200, immutableCache, "text/javascript; charset=utf-8"},
		{"/build/assets/doxland-1a2b3c.css", "text/plain", 200, immutableCache, "text/css; charset=utf-8"},
		{"/build/assets/logo-1a2b3c.png", "image/png", 200, immutableCache, "image/png"},
		{"/build/assets/e2e-1a2b3c.js", "", 304, immutableCache, ""},
		{"/build/assets/missing-1a2b3c.js", "text/html; charset=UTF-8", 404, "no-store", "text/html; charset=UTF-8"},
		{"/build/assets/e2e-1a2b3c.js", "text/plain", 500, "no-store", "text/plain"},
	}
	for _, c := range cases {
		h := newHarness(t, harnessOpts{webHandler: assetWeb(c.status, c.upstreamType)})
		r := h.do(t, "GET", c.path, nil, map[string]string{"Cookie": "doxland_session=x"})
		if r.StatusCode != c.status || r.Header.Get("Cache-Control") != c.cache || r.Header.Get("Content-Type") != c.wantType {
			t.Errorf("%s %d: status %d cache %q type %q", c.path, c.status, r.StatusCode, r.Header.Get("Cache-Control"), r.Header.Get("Content-Type"))
		}
		if r.Header.Get("X-Content-Type-Options") != "nosniff" || r.Header.Get("Cross-Origin-Resource-Policy") != "same-origin" {
			t.Errorf("%s: asset policy headers %v", c.path, r.Header)
		}
	}
}

func TestWasmAssetsAreCompressedWithIntactBytes(t *testing.T) {
	body := bytes.Repeat([]byte{0, 'a', 's', 'm'}, 512)
	h := newHarness(t, harnessOpts{webHandler: assetWeb(200, "application/wasm")})
	r := h.do(t, "GET", "/build/assets/doxland_e2e_bg-1a2b3c.wasm", nil, map[string]string{"Accept-Encoding": "gzip", "Cookie": "doxland_session=x"})
	if r.Header.Get("Content-Encoding") != "gzip" || gunzip(t, r) != string(body) {
		t.Fatalf("wasm asset coding %v", r.Header)
	}
}

func TestIntegrityManifestIsRevalidated(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
		_, _ = io.WriteString(w, `{"version":"1","assets":[]}`)
	}})
	r := h.do(t, "GET", "/build/integrity.json", nil, nil)
	if r.Header.Get("Cache-Control") != "no-cache" {
		t.Fatalf("integrity manifest cache %q", r.Header.Get("Cache-Control"))
	}
}

func TestCookieResponsesAreNeverSharedCacheable(t *testing.T) {
	policies := map[string]string{
		"public, max-age=300":                 "no-store, private",
		"max-age=60":                          "no-store, private",
		"":                                    "no-store, private",
		"private, s-maxage=60":                "no-store, private",
		"no-store, private":                   "no-store, private",
		"private, max-age=0, must-revalidate": "private, max-age=0, must-revalidate",
	}
	for in, want := range policies {
		h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
			if in != "" {
				w.Header().Set("Cache-Control", in)
			}
			w.Header().Set("Set-Cookie", "doxland_session=x; HttpOnly")
			w.Header().Set("Content-Type", "text/plain")
		}})
		r := h.do(t, "GET", "/p/Ab3dE5gH9jK1", nil, nil)
		if r.Header.Get("Cache-Control") != want {
			t.Errorf("%q became %q", in, r.Header.Get("Cache-Control"))
		}
		fixed := uint64(0)
		if want != in {
			fixed = 1
		}
		if h.m.SharedCacheFixes.Value("web") != fixed {
			t.Errorf("%q: fixes counted %d", in, h.m.SharedCacheFixes.Value("web"))
		}
	}
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "public, max-age=300")
		w.Header().Set("Content-Type", "application/atom+xml; charset=utf-8")
	}})
	if r := h.do(t, "GET", "/feed/recent.atom", nil, nil); r.Header.Get("Cache-Control") != "public, max-age=300" {
		t.Fatalf("cookie-free feed cache policy changed: %q", r.Header.Get("Cache-Control"))
	}
}

func feedWeb(seen *seen) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		seen.record(r)
		h := w.Header()
		h.Set("Cache-Control", "public, max-age=300")
		h.Set("Vary", "Accept-Language")
		h.Set("Etag", `"q1w2e3r4t5y6u7i8o9p0aA"`)
		h.Set("Last-Modified", "Sun, 01 Nov 2026 10:00:00 GMT")
		h.Set("Content-Language", "en")
		if r.Header.Get("If-None-Match") != "" {
			w.WriteHeader(http.StatusNotModified)
			return
		}
		h.Set("Content-Type", "application/atom+xml; charset=utf-8")
		_, _ = io.WriteString(w, `<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom">`+strings.Repeat("<entry/>", 200)+`</feed>`)
	}
}

func TestFeedCacheHeadersPassThrough(t *testing.T) {
	s := &seen{}
	h := newHarness(t, harnessOpts{webHandler: feedWeb(s)})
	r := h.do(t, "GET", "/feed/recent.atom", nil, map[string]string{"Accept-Encoding": "gzip", "Accept-Language": "tr"})
	if r.Header.Get("Content-Encoding") != "gzip" || r.Header.Get("Etag") != `W/"q1w2e3r4t5y6u7i8o9p0aA"` {
		t.Fatalf("anonymous feed not compressed with a weak tag: %v", r.Header)
	}
	_ = gunzip(t, r)
	vary := strings.ToLower(strings.Join(r.Header.Values("Vary"), ","))
	if !strings.Contains(vary, "accept-language") || !strings.Contains(vary, "accept-encoding") || strings.Contains(vary, "cookie") {
		t.Fatalf("feed vary %q", vary)
	}
	for k, v := range map[string]string{"Cache-Control": "public, max-age=300", "Last-Modified": "Sun, 01 Nov 2026 10:00:00 GMT", "Content-Language": "en"} {
		if r.Header.Get(k) != v {
			t.Errorf("%s = %q", k, r.Header.Get(k))
		}
	}
	cond := map[string]string{"If-None-Match": `W/"q1w2e3r4t5y6u7i8o9p0aA"`, "If-Modified-Since": "Sun, 01 Nov 2026 10:00:00 GMT", "Accept-Encoding": "gzip", "Accept-Language": "tr"}
	r = h.do(t, "GET", "/feed/recent.atom", nil, cond)
	if r.StatusCode != http.StatusNotModified || r.Header.Get("Content-Encoding") != "" || r.Header.Get("Cache-Control") != "public, max-age=300" {
		t.Fatalf("feed 304: %d %v", r.StatusCode, r.Header)
	}
	req, _ := s.last(t)
	if req.Header.Get("If-None-Match") != cond["If-None-Match"] || req.Header.Get("If-Modified-Since") != cond["If-Modified-Since"] || req.Header.Get("Accept-Language") != "tr" {
		t.Fatalf("conditional headers not forwarded: %v", req.Header)
	}
	r = h.do(t, "GET", "/feed/recent.atom", nil, map[string]string{"Accept-Encoding": "gzip", "Cookie": "doxland_session=x"})
	if r.Header.Get("Content-Encoding") != "gzip" || r.Header.Get("Etag") != `W/"q1w2e3r4t5y6u7i8o9p0aA"` {
		t.Fatalf("feed next to a session cookie: %v", r.Header)
	}
	_ = gunzip(t, r)
}

func TestRawRevisionsKeepCoreCoding(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	r := h.do(t, "GET", "/raw/Ab3dE5gH9jK1/rev/2", nil, map[string]string{"Accept-Encoding": "br, zstd, gzip"})
	if r.Header.Get("Content-Encoding") != "" {
		t.Fatal("raw revision compressed by the edge")
	}
	req, _ := h.coreSeen.last(t)
	if got := req.Header.Get("Accept-Encoding"); got != "zstd, gzip" {
		t.Fatalf("raw revision accept-encoding %q", got)
	}
	if h.m.RouteRequests.Value("/raw/*/rev/*", "2xx") != 1 {
		t.Fatal("raw revision route not counted")
	}
}

func TestWriteDeadline(t *testing.T) {
	start := time.Unix(1_800_000_000, 0)
	if got := writeDeadline(start.Add(time.Second), start, 30*time.Second); !got.Equal(start.Add(31 * time.Second)) {
		t.Fatalf("early response deadline %v", got.Sub(start))
	}
	if got := writeDeadline(start.Add(50*time.Second), start, 30*time.Second); !got.Equal(start.Add(serverWriteTimeout)) {
		t.Fatalf("late response deadline %v", got.Sub(start))
	}
}

func streamingHandler(done chan<- error) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/octet-stream")
		chunk := bytes.Repeat([]byte("x"), 64<<10)
		var err error
		for range 2048 {
			if _, err = w.Write(chunk); err != nil {
				break
			}
		}
		done <- err
	}
}

func stalledClient(t *testing.T, h *harness, path string) net.Conn {
	t.Helper()
	c, err := net.Dial("tcp", h.addr)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = c.Close() })
	if tc, ok := c.(*net.TCPConn); ok {
		_ = tc.SetReadBuffer(4096)
	}
	if _, err := io.WriteString(c, "GET "+path+" HTTP/1.1\r\nHost: a\r\n\r\n"); err != nil {
		t.Fatal(err)
	}
	return c
}

func TestSlowClientsCannotHoldCoreResponses(t *testing.T) {
	coreDone, webDone := make(chan error, 1), make(chan error, 1)
	h := newHarness(t, harnessOpts{
		coreWrite:   300 * time.Millisecond,
		coreHandler: streamingHandler(coreDone),
		webHandler:  streamingHandler(webDone),
	})
	stalledClient(t, h, "/raw/Ab3dE5gH9jK1")
	select {
	case err := <-coreDone:
		if err == nil {
			t.Fatal("core response finished although the client never read it")
		}
	case <-time.After(10 * time.Second):
		t.Fatal("a stalled client held a core response past the write deadline")
	}
	waitFor(t, func() bool { return h.m.ClientAborts.Value("core") == 1 })
	waitFor(t, func() bool { return strings.Contains(h.logs.String(), `"error_kind":"client_timeout"`) })
	if h.m.UpstreamErrors.Value("core", "aborted") != 0 {
		t.Fatal("a slow client was counted as an upstream failure")
	}
	web := stalledClient(t, h, "/p/Ab3dE5gH9jK1/download")
	select {
	case err := <-webDone:
		t.Fatalf("web response cut by the core write deadline: %v", err)
	case <-time.After(time.Second):
	}
	_ = web.Close()
	select {
	case <-webDone:
	case <-time.After(10 * time.Second):
		t.Fatal("web handler did not finish after the client left")
	}
}

func TestRouteMetricUsesTemplatesOnly(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	h.do(t, "GET", "/u/alice/feed.atom", nil, nil)
	h.do(t, "GET", "/p/Ab3dE5gH9jK1/embed", nil, nil)
	h.do(t, "POST", "/stats", nil, nil)
	if h.m.RouteRequests.Value("/u/*/feed.atom", "2xx") != 1 || h.m.RouteRequests.Value("/p/*/embed", "2xx") != 1 || h.m.RouteRequests.Value("/stats", "4xx") != 1 {
		t.Fatal("route requests not counted by template")
	}
	for _, leak := range []string{"alice", "Ab3dE5gH9jK1"} {
		if strings.Contains(h.logs.String(), leak) {
			t.Errorf("logs contain %q", leak)
		}
	}
}

func TestClientWriteErrorsAreClientFaults(t *testing.T) {
	var aborted atomic.Bool
	h := newHarness(t, harnessOpts{coreHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/octet-stream")
		for range 4096 {
			if _, err := w.Write(bytes.Repeat([]byte("y"), 32<<10)); err != nil {
				aborted.Store(true)
				return
			}
		}
	}})
	ctx, cancel := context.WithCancel(context.Background())
	req, _ := http.NewRequestWithContext(ctx, "GET", h.url+"/raw/Ab3dE5gH9jK1", nil)
	resp, err := client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.ReadFull(resp.Body, make([]byte, 1<<20)); err != nil {
		t.Fatal(err)
	}
	cancel()
	_ = resp.Body.Close()
	waitFor(t, func() bool { return h.m.ClientAborts.Value("core") == 1 })
	if h.m.UpstreamErrors.Value("core", "aborted") != 0 {
		t.Fatal("client departure counted as an upstream abort")
	}
	waitFor(t, aborted.Load)
}

func FuzzEmbeddable(f *testing.F) {
	f.Add(embedCSP, "")
	f.Add(embedCSP+"; script-src 'self'", "")
	f.Add("frame-ancestors *", "a=b")
	f.Fuzz(func(t *testing.T, policy, cookie string) {
		h := http.Header{}
		h["Content-Security-Policy"] = []string{policy}
		if cookie != "" {
			h["Set-Cookie"] = []string{cookie}
		}
		if !embeddable(h) {
			return
		}
		if cookie != "" {
			t.Fatal("a cookie-setting response was framable")
		}
		parsed, ok := parsePolicy(policy)
		if !ok {
			t.Fatal("an unparseable policy was framable")
		}
		for name, want := range embedPolicy {
			if got := parsed[name]; len(got) != 1 || got[0] != want {
				t.Fatalf("framable with %s %v", name, got)
			}
		}
		if _, ok := parsed["frame-ancestors"]; !ok {
			t.Fatal("framable without frame-ancestors")
		}
	})
}
