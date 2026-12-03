package gateway

import (
	"bytes"
	"compress/gzip"
	"context"
	"io"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/andybalholm/brotli"

	"doxland/edge/internal/ratelimit"
)

const sampleEnvelope = `{"v":1,"status":200,"url":"/browse","title":"browse - doxland","main":"<div class=\"page\">`

func envelopeBody() string {
	return sampleEnvelope + strings.Repeat("<p>doxland paste board</p>", 60) + `</div>"}`
}

type navUpstream struct {
	hits   atomic.Int64
	seen   *seen
	header http.Header
	body   string
	status int
}

func (u *navUpstream) handler(w http.ResponseWriter, r *http.Request) {
	u.seen.record(r)
	if r.URL.Path == "/up" {
		w.WriteHeader(http.StatusOK)
		return
	}
	u.hits.Add(1)
	if r.Header.Get("X-Doxland-Nav") != "1" {
		w.Header().Set("Content-Type", "text/html; charset=UTF-8")
		_, _ = io.WriteString(w, bigHTML)
		return
	}
	for k, vs := range u.header {
		w.Header()[k] = vs
	}
	if inm := r.Header.Get("If-None-Match"); inm != "" && inm == u.header.Get("Etag") {
		w.WriteHeader(http.StatusNotModified)
		return
	}
	w.WriteHeader(u.status)
	_, _ = io.WriteString(w, u.body)
}

func publicEnvelope() http.Header {
	return http.Header{
		"Content-Type":            {navType + "; charset=utf-8"},
		"Cache-Control":           {"public, max-age=0, s-maxage=5"},
		"Etag":                    {`W/"f1-abc"`},
		"Vary":                    {"X-Doxland-Nav, Accept-Encoding"},
		"X-Doxland-Nav":           {"1"},
		"X-Content-Type-Options":  {"nosniff"},
		"Content-Security-Policy": {"default-src 'none'; frame-ancestors 'none'"},
	}
}

func newNavHarness(t *testing.T, header http.Header, body string, o harnessOpts) (*harness, *navUpstream) {
	t.Helper()
	u := &navUpstream{seen: &seen{}, header: header, body: body, status: http.StatusOK}
	o.webHandler = u.handler
	if o.navBytes == 0 {
		o.navBytes, o.navEntries = 1<<20, 64
	}
	h := newHarness(t, o)
	return h, u
}

func navRequest(extra map[string]string) map[string]string {
	hdr := map[string]string{
		"X-Doxland-Nav":         "1",
		"X-Doxland-Nav-Purpose": "navigate",
		"Sec-Fetch-Dest":        "empty",
		"Accept":                navType,
		"Accept-Encoding":       "br, gzip",
		"Accept-Language":       "en-US,en;q=0.9",
	}
	for k, v := range extra {
		if v == "" {
			delete(hdr, k)
			continue
		}
		hdr[k] = v
	}
	return hdr
}

func decodeBody(t *testing.T, resp *http.Response) string {
	t.Helper()
	raw, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatal(err)
	}
	switch resp.Header.Get("Content-Encoding") {
	case "br":
		out, err := io.ReadAll(brotli.NewReader(bytes.NewReader(raw)))
		if err != nil {
			t.Fatal(err)
		}
		return string(out)
	case "gzip":
		zr, err := gzip.NewReader(bytes.NewReader(raw))
		if err != nil {
			t.Fatal(err)
		}
		out, err := io.ReadAll(zr)
		if err != nil {
			t.Fatal(err)
		}
		return string(out)
	}
	return string(raw)
}

func TestNavHeadersReachOnlyWebWithExactValues(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	cases := []struct {
		marker, purpose string
		want            bool
	}{
		{"1", "navigate", true},
		{"1", "prefetch", true},
		{"2", "navigate", false},
		{"1", "preload", false},
		{"1", "", false},
		{"", "navigate", false},
	}
	for _, c := range cases {
		h.do(t, "GET", "/browse", nil, map[string]string{"X-Doxland-Nav": c.marker, "X-Doxland-Nav-Purpose": c.purpose})
		r, _ := h.webSeen.last(t)
		got := r.Header.Get("X-Doxland-Nav") == "1" && r.Header.Get("X-Doxland-Nav-Purpose") == c.purpose
		if got != c.want || (!c.want && (len(r.Header.Values("X-Doxland-Nav")) > 0 || len(r.Header.Values("X-Doxland-Nav-Purpose")) > 0)) {
			t.Errorf("marker %q purpose %q: forwarded %v, want %v (%v)", c.marker, c.purpose, got, c.want, r.Header)
		}
	}
	h.do(t, "GET", "/api/v1/health", nil, map[string]string{"X-Doxland-Nav": "1", "X-Doxland-Nav-Purpose": "navigate"})
	if r, _ := h.coreSeen.last(t); len(r.Header.Values("X-Doxland-Nav")) > 0 || len(r.Header.Values("X-Doxland-Nav-Purpose")) > 0 {
		t.Fatalf("core received navigation headers: %v", r.Header)
	}
}

func TestRepeatedNavMarkersAreDropped(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	resp := h.raw(t, "GET /browse HTTP/1.1\r\nHost: paste.test\r\nX-Doxland-Nav: 1\r\nX-Doxland-Nav: 1\r\n"+
		"X-Doxland-Nav-Purpose: navigate\r\nConnection: close\r\n\r\n")
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status %d", resp.StatusCode)
	}
	if r, _ := h.webSeen.last(t); len(r.Header.Values("X-Doxland-Nav")) > 0 {
		t.Fatalf("a repeated marker was forwarded: %v", r.Header)
	}
}

func TestNavResponseHeadersPassOnlyFromWebWithExactValues(t *testing.T) {
	var webHeader atomic.Value
	webHeader.Store(http.Header{})
	h := newHarness(t, harnessOpts{
		webHandler: func(w http.ResponseWriter, r *http.Request) {
			for k, vs := range webHeader.Load().(http.Header) {
				w.Header()[k] = vs
			}
			w.WriteHeader(http.StatusNoContent)
		},
		coreHandler: func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("X-Doxland-Nav", "1")
			w.Header().Set("X-Doxland-Nav-Prefetch", "refused")
			w.Header().Set("Content-Type", "application/json")
			_, _ = io.WriteString(w, "{}")
		},
	})
	webHeader.Store(http.Header{"X-Doxland-Nav": {"1"}, "X-Doxland-Nav-Prefetch": {"refused"}, "X-Doxland-Compress": {"no"},
		"X-Doxland-Page": {"abc"}})
	resp := h.do(t, "GET", "/browse", nil, nil)
	if resp.Header.Get("X-Doxland-Nav") != "1" || resp.Header.Get("X-Doxland-Nav-Prefetch") != "refused" {
		t.Fatalf("navigation headers missing: %v", resp.Header)
	}
	if resp.Header.Get("X-Doxland-Compress") != "" || resp.Header.Get("X-Doxland-Page") != "" {
		t.Fatalf("internal headers leaked: %v", resp.Header)
	}
	webHeader.Store(http.Header{"X-Doxland-Nav": {"2"}, "X-Doxland-Nav-Prefetch": {"maybe"}})
	resp = h.do(t, "GET", "/browse", nil, nil)
	if resp.Header.Get("X-Doxland-Nav") != "" || resp.Header.Get("X-Doxland-Nav-Prefetch") != "" {
		t.Fatalf("unexpected values passed: %v", resp.Header)
	}
	resp = h.do(t, "GET", "/api/v1/health", nil, nil)
	if resp.Header.Get("X-Doxland-Nav") != "" || resp.Header.Get("X-Doxland-Nav-Prefetch") != "" {
		t.Fatalf("core navigation headers passed: %v", resp.Header)
	}
}

func TestEnvelopesAreCompressedUnlessSecret(t *testing.T) {
	hdr := publicEnvelope()
	hdr.Set("Cache-Control", "no-store, private")
	h, _ := newNavHarness(t, hdr, envelopeBody(), harnessOpts{navBytes: -1})
	resp := h.do(t, "GET", "/account", nil, navRequest(nil))
	if resp.Header.Get("Content-Encoding") != "br" || decodeBody(t, resp) != envelopeBody() {
		t.Fatalf("envelope not compressed intact: %v", resp.Header)
	}
	if h.m.Compression.Value("br", "nav", "compressed") != 1 {
		t.Fatal("compression not counted under the nav class")
	}
	secret := publicEnvelope()
	secret.Set("Cache-Control", "no-store, private")
	secret.Set("X-Doxland-Compress", "no")
	h2, _ := newNavHarness(t, secret, envelopeBody(), harnessOpts{})
	resp = h2.do(t, "GET", "/account/2fa", nil, navRequest(nil))
	if resp.Header.Get("Content-Encoding") != "" || resp.Header.Get("Etag") != "" || readAll(t, resp) != envelopeBody() {
		t.Fatalf("secret envelope compressed or tagged: %v", resp.Header)
	}
	if h2.m.Compression.Value("identity", "nav", "secret") != 1 {
		t.Fatal("secret envelope not counted")
	}
}

func TestPublicEnvelopesAreServedFromTheMicroCache(t *testing.T) {
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{})
	first := h.do(t, "GET", "/browse", nil, navRequest(nil))
	if decodeBody(t, first) != envelopeBody() || u.hits.Load() != 1 {
		t.Fatalf("first answer wrong")
	}
	h.settle(t)
	second := h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"X-Doxland-Nav-Purpose": "prefetch"}))
	if got := decodeBody(t, second); got != envelopeBody() {
		t.Fatalf("cached body differs: %q", got)
	}
	if u.hits.Load() != 1 {
		t.Fatalf("upstream reached %d times", u.hits.Load())
	}
	for _, resp := range []*http.Response{first, second} {
		hd := resp.Header
		if hd.Get("Cache-Control") != "private, no-cache" || hd.Get("Etag") != `W/"f1-abc"` || hd.Get("Content-Encoding") != "br" ||
			!strings.Contains(strings.Join(hd.Values("Vary"), ","), "X-Doxland-Nav") || hd.Get("X-Doxland-Nav") != "1" ||
			hd.Get("X-Request-Id") == "" || hd.Get("X-Content-Type-Options") != "nosniff" {
			t.Fatalf("browser-facing headers wrong: %v", hd)
		}
	}
	if first.Header.Get("X-Request-Id") == second.Header.Get("X-Request-Id") {
		t.Fatal("a cached answer reused a request id")
	}
	if h.m.NavCache.Value(navResultMiss) != 1 || h.m.NavCache.Value(navResultStore) != 1 || h.m.NavCache.Value(navResultHit) != 1 {
		t.Fatal("cache results not counted")
	}
	if h.m.NavCacheBytes.Value() <= 0 {
		t.Fatal("cache bytes not reported")
	}
	notModified := h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"If-None-Match": `W/"f1-abc"`}))
	if notModified.StatusCode != http.StatusNotModified || readAll(t, notModified) != "" || notModified.Header.Get("Etag") != `W/"f1-abc"` ||
		notModified.Header.Get("Cache-Control") != "private, no-cache" {
		t.Fatalf("revalidation: %d %v", notModified.StatusCode, notModified.Header)
	}
	if u.hits.Load() != 1 {
		t.Fatal("revalidation reached web")
	}
}

func TestMicroCacheKeysEveryRenderingInput(t *testing.T) {
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{})
	variants := []map[string]string{
		nil,
		{"Accept-Encoding": "gzip"},
		{"Accept-Encoding": ""},
		{"Accept-Language": "tr-TR,tr;q=0.9"},
		{"Cookie": "doxland_locale=tr"},
		{"Cookie": "doxland_locale=tr; doxland_theme=amber"},
		{"Cookie": "doxland_keys=0"},
		{"Cookie": "doxland_code=w1n0"},
	}
	for i, v := range variants {
		resp := h.do(t, "GET", "/browse", nil, navRequest(v))
		if decodeBody(t, resp) != envelopeBody() {
			t.Fatalf("variant %d body", i)
		}
		h.settle(t)
		if got := u.hits.Load(); got != int64(i+1) {
			t.Fatalf("variant %d shared an entry (%d upstream hits)", i, got)
		}
	}
	for i, v := range variants {
		h.do(t, "GET", "/browse", nil, navRequest(v))
		if got := u.hits.Load(); got != int64(len(variants)) {
			t.Fatalf("variant %d missed its entry (%d upstream hits)", i, got)
		}
	}
	h.do(t, "GET", "/browse/after/"+sampleCursor, nil, navRequest(nil))
	if u.hits.Load() != int64(len(variants))+1 {
		t.Fatal("another path shared an entry")
	}
}

func TestMicroCacheBypassesEverythingOutsideTheContract(t *testing.T) {
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{})
	bypass := []map[string]string{
		{"Cookie": "doxland_session=abc"},
		{"Cookie": "doxland_locale=en; doxland_session=abc"},
		{"Cookie": "doxland_locale=en; doxland_locale=tr"},
		{"Cookie": "doxland_locale=" + strings.Repeat("e", 65)},
		{"Cookie": `doxland_theme="amber"`},
		{"Cookie": "__Host-doxland_locale=en"},
		{"Authorization": "Bearer " + strings.Repeat("a", 43)},
		{"Sec-Fetch-Dest": "document"},
		{"Sec-Fetch-Dest": ""},
		{"Range": "bytes=0-10"},
		{"Accept-Language": strings.Repeat("en-US,", 11)},
		{"X-Doxland-Nav-Purpose": "other"},
		{"X-Doxland-Nav": ""},
	}
	for i, v := range bypass {
		for range 2 {
			h.do(t, "GET", "/browse", nil, navRequest(v))
			h.settle(t)
		}
		if got := u.hits.Load(); got != int64(2*(i+1)) {
			t.Fatalf("case %d (%v) was answered from the cache (%d upstream hits)", i, v, got)
		}
	}
	if h.m.NavCache.Value(navResultStore) != 0 || h.m.NavCache.Value(navResultHit) != 0 {
		t.Fatal("an ineligible request touched the cache")
	}
	if h.m.NavCache.Value(navResultBypass) < uint64(2*(len(bypass)-2)) {
		t.Fatalf("bypasses not counted: %d", h.m.NavCache.Value(navResultBypass))
	}
}

func TestMicroCacheNeverKeysAPathWithAQuery(t *testing.T) {
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{})
	for _, target := range []string{"/browse?page=2", "/browse?", "/browse?page=2"} {
		h.do(t, "GET", target, nil, navRequest(nil))
		h.settle(t)
	}
	if u.hits.Load() != 3 || h.m.NavCache.Value(navResultStore) != 0 {
		t.Fatalf("a query was cached: %d upstream hits, %d stores", u.hits.Load(), h.m.NavCache.Value(navResultStore))
	}
	h.do(t, "GET", "/browse", nil, navRequest(nil))
	h.settle(t)
	h.do(t, "GET", "/browse?page=2", nil, navRequest(nil))
	if u.hits.Load() != 5 {
		t.Fatalf("a query was answered from the plain path's entry (%d upstream hits)", u.hits.Load())
	}
}

func TestMicroCacheStoresOnlyShareableEnvelopes(t *testing.T) {
	cases := map[string]func(http.Header){
		"private":     func(h http.Header) { h.Set("Cache-Control", "private, no-store") },
		"no public":   func(h http.Header) { h.Set("Cache-Control", "max-age=0, s-maxage=5") },
		"no s-maxage": func(h http.Header) { h.Set("Cache-Control", "public, max-age=0") },
		"s-maxage too long": func(h http.Header) {
			h.Set("Cache-Control", "public, max-age=0, s-maxage=61")
		},
		"s-maxage zero":     func(h http.Header) { h.Set("Cache-Control", "public, max-age=0, s-maxage=0") },
		"s-maxage repeated": func(h http.Header) { h.Set("Cache-Control", "public, s-maxage=5, s-maxage=5") },
		"set-cookie":        func(h http.Header) { h.Set("Set-Cookie", "doxland_session=x; HttpOnly") },
		"secret":            func(h http.Header) { h.Set("X-Doxland-Compress", "no") },
		"html":              func(h http.Header) { h.Set("Content-Type", "text/html; charset=utf-8") },
	}
	for name, mutate := range cases {
		t.Run(name, func(t *testing.T) {
			hdr := publicEnvelope()
			mutate(hdr)
			h, u := newNavHarness(t, hdr, envelopeBody(), harnessOpts{})
			for range 2 {
				h.do(t, "GET", "/browse", nil, navRequest(nil))
				h.settle(t)
			}
			if u.hits.Load() != 2 || h.m.NavCache.Value(navResultStore) != 0 {
				t.Fatalf("stored (%d upstream hits)", u.hits.Load())
			}
		})
	}
}

func TestPublicEnvelopesNeverReachBrowsersAsShareable(t *testing.T) {
	h, _ := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{navBytes: -1})
	resp := h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"Cookie": "doxland_session=abc"}))
	if resp.Header.Get("Cache-Control") != "private, no-cache" {
		t.Fatalf("browser-facing cache policy: %q", resp.Header.Get("Cache-Control"))
	}
}

func TestEnvelopesWithAFormTokenAreNeverStored(t *testing.T) {
	body := sampleEnvelope + strings.Repeat("x", 500) + `<input type=\"hidden\" name=\"_token\" value=\"abc\">` + `</div>"}`
	h, u := newNavHarness(t, publicEnvelope(), body, harnessOpts{})
	for range 2 {
		h.do(t, "GET", "/browse", nil, navRequest(nil))
		h.settle(t)
	}
	if u.hits.Load() != 2 {
		t.Fatal("an envelope with a form token was stored")
	}
}

func TestOversizedEnvelopesAreNotStored(t *testing.T) {
	big := sampleEnvelope
	var b strings.Builder
	for b.Len() < maxNavEntryBytes+1024 {
		b.WriteString(newRequestID())
	}
	big += b.String() + `"}`
	h, u := newNavHarness(t, publicEnvelope(), big, harnessOpts{})
	for range 2 {
		resp := h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"Accept-Encoding": ""}))
		if readAll(t, resp) != big {
			t.Fatal("oversized envelope altered")
		}
		h.settle(t)
	}
	if u.hits.Load() != 2 {
		t.Fatal("an over the limit envelope was stored")
	}
}

type refuseAfter struct {
	left atomic.Int64
	m    *ratelimit.Memory
}

func (l *refuseAfter) Allow(ctx context.Context, c []ratelimit.Class, s string) ratelimit.Decision {
	if l.left.Add(-1) < 0 {
		return ratelimit.Decision{Allowed: false, Class: "all", RetryAfter: time.Second}
	}
	return l.m.Allow(c, s)
}

func TestMicroCacheHitsComeBeforeTheRateLimit(t *testing.T) {
	limiter := &refuseAfter{m: ratelimit.NewMemory(64, time.Now)}
	limiter.left.Store(1)
	h, u := newNavHarness(t, publicEnvelope(), envelopeBody(), harnessOpts{limiter: limiter})
	h.do(t, "GET", "/browse", nil, navRequest(nil))
	h.settle(t)
	if resp := h.do(t, "GET", "/browse", nil, navRequest(nil)); resp.StatusCode != http.StatusOK {
		t.Fatalf("hit refused: %d", resp.StatusCode)
	}
	if resp := h.do(t, "GET", "/archive", nil, navRequest(nil)); resp.StatusCode != http.StatusTooManyRequests {
		t.Fatalf("miss not limited: %d", resp.StatusCode)
	}
	if u.hits.Load() != 1 {
		t.Fatalf("upstream hits %d", u.hits.Load())
	}
}

func TestNavCacheEvictsByEntriesBytesAndAge(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	var evicted int
	var size int64
	c := newNavCache(4096, 2, func() time.Time { return now }, func(r string) {
		if r == navResultEvict {
			evicted++
		}
	}, func(n int64) { size = n })
	entry := func(key string, body int, ttl time.Duration) *navEntry {
		e := &navEntry{key: key, header: http.Header{"Etag": {`W/"x"`}}, body: make([]byte, body), etag: `W/"x"`, expires: now.Add(ttl)}
		e.size = int64(body+len(key)+navEntryOverhead) + headerBytes(e.header)
		return e
	}
	if !c.put(entry("a", 100, time.Minute)) || !c.put(entry("b", 100, time.Minute)) {
		t.Fatal("put refused")
	}
	if c.get("a") == nil {
		t.Fatal("a missing")
	}
	c.put(entry("c", 100, time.Minute))
	if c.get("b") != nil || c.get("a") == nil || c.get("c") == nil || evicted != 1 {
		t.Fatalf("least recently used entry not evicted first (evicted %d)", evicted)
	}
	if c.put(entry("huge", 8192, time.Minute)) {
		t.Fatal("an entry over the byte limit was stored")
	}
	c.put(entry("d", 3500, time.Minute))
	if c.len() != 1 || c.get("d") == nil || size != c.bytes {
		t.Fatalf("byte limit not enforced: %d entries, %d bytes", c.len(), c.bytes)
	}
	c.put(entry("e", 10, time.Second))
	now = now.Add(time.Second)
	if c.get("e") != nil {
		t.Fatal("an expired entry was served")
	}
	if newNavCache(0, 10, time.Now, func(string) {}, func(int64) {}) != nil || newNavCache(10, 0, time.Now, func(string) {}, func(int64) {}) != nil {
		t.Fatal("a zero limit must disable the cache")
	}
}

func TestEtagMatching(t *testing.T) {
	for _, c := range []struct {
		values []string
		want   bool
	}{
		{[]string{`W/"f1-abc"`}, true},
		{[]string{`"f1-abc"`}, true},
		{[]string{`W/"x", W/"f1-abc"`}, true},
		{[]string{"*"}, true},
		{[]string{`W/"f1-abd"`}, false},
		{nil, false},
	} {
		if got := etagMatches(c.values, `W/"f1-abc"`); got != c.want {
			t.Errorf("%v: %v", c.values, got)
		}
	}
}

func TestHTMLPagesVaryOnTheNavMarker(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	resp := h.do(t, "GET", "/browse", nil, map[string]string{"Accept-Encoding": "gzip"})
	vary := strings.Join(resp.Header.Values("Vary"), ",")
	if !strings.Contains(vary, "X-Doxland-Nav") || !strings.Contains(vary, "Accept-Encoding") {
		t.Fatalf("vary: %q", vary)
	}
}

func siblingWeb(s *seen, hasSibling bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		switch {
		case strings.HasSuffix(r.URL.Path, ".br") && hasSibling:
			w.Header().Set("Content-Type", "application/octet-stream")
			w.Header().Set("Content-Length", "11")
			w.Header().Set("Accept-Ranges", "bytes")
			_, _ = io.WriteString(w, "br-sibling!")
		case strings.HasSuffix(r.URL.Path, ".br"):
			http.NotFound(w, r)
		default:
			w.Header().Set("Content-Type", "text/javascript")
			_, _ = io.WriteString(w, strings.Repeat("console.log(1);", 100))
		}
	}
}

func TestPrecompressedSiblingsAreServedWhenAccepted(t *testing.T) {
	s := &seen{}
	h := newHarness(t, harnessOpts{webHandler: siblingWeb(s, true)})
	resp := h.do(t, "GET", "/build/assets/common-Ab12.js", nil, map[string]string{"Accept-Encoding": "gzip, br"})
	if resp.StatusCode != 200 || resp.Header.Get("Content-Encoding") != "br" || readAll(t, resp) != "br-sibling!" {
		t.Fatalf("sibling not served: %d %v", resp.StatusCode, resp.Header)
	}
	if r, _ := s.last(t); r.URL.Path != "/build/assets/common-Ab12.js.br" {
		t.Fatalf("upstream path %q", r.URL.Path)
	}
	hd := resp.Header
	if hd.Get("Content-Type") != "text/javascript; charset=utf-8" || hd.Get("Cache-Control") != immutableCache ||
		!strings.Contains(strings.Join(hd.Values("Vary"), ","), "Accept-Encoding") || hd.Get("Accept-Ranges") != "" {
		t.Fatalf("sibling headers: %v", hd)
	}
	if h.m.Precompressed.Value("served") != 1 {
		t.Fatal("sibling not counted")
	}
	for _, c := range []struct {
		path, encoding, rng string
	}{
		{"/build/assets/common-Ab12.js", "gzip", ""},
		{"/build/assets/common-Ab12.js", "br", "bytes=0-1"},
		{"/build/assets/font-Ab12.woff2", "br", ""},
	} {
		before := s.count()
		hdr := map[string]string{"Accept-Encoding": c.encoding}
		if c.rng != "" {
			hdr["Range"] = c.rng
		}
		h.do(t, "GET", c.path, nil, hdr)
		if r, _ := s.last(t); s.count() != before+1 || strings.HasSuffix(r.URL.Path, ".br") {
			t.Errorf("%v asked for a sibling", c)
		}
	}
	if resp := h.do(t, "GET", "/build/assets/common-Ab12.js.br", nil, nil); resp.StatusCode != http.StatusNotFound {
		t.Fatalf("direct sibling request: %d", resp.StatusCode)
	}
}

func TestMissingSiblingsFallBackToTheAsset(t *testing.T) {
	s := &seen{}
	h := newHarness(t, harnessOpts{webHandler: siblingWeb(s, false)})
	resp := h.do(t, "GET", "/build/assets/app-Ab12.css", nil, map[string]string{"Accept-Encoding": "br"})
	if resp.StatusCode != 200 || resp.Header.Get("Content-Encoding") != "br" ||
		decodeBody(t, resp) != strings.Repeat("console.log(1);", 100) {
		t.Fatalf("fallback: %d %v", resp.StatusCode, resp.Header)
	}
	if s.count() != 2 || h.m.Precompressed.Value("missing") != 1 {
		t.Fatalf("fallback path: %d requests", s.count())
	}
	if r, _ := s.last(t); r.URL.Path != "/build/assets/app-Ab12.css" {
		t.Fatalf("fallback asked for %q", r.URL.Path)
	}
}

func TestEnvelopesWithoutAnEtagAreStoredButNeverRevalidated(t *testing.T) {
	hdr := publicEnvelope()
	hdr.Del("Etag")
	h, u := newNavHarness(t, hdr, envelopeBody(), harnessOpts{})
	h.do(t, "GET", "/browse", nil, navRequest(nil))
	h.settle(t)
	resp := h.do(t, "GET", "/browse", nil, navRequest(map[string]string{"If-None-Match": "*"}))
	if resp.StatusCode != http.StatusOK || decodeBody(t, resp) != envelopeBody() || u.hits.Load() != 1 {
		t.Fatalf("status %d, upstream hits %d", resp.StatusCode, u.hits.Load())
	}
}
