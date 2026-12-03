package gateway

import (
	"net/http"
	"strings"
	"testing"
)

func cardUpstream(s *seen) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		w.Header().Set("Content-Type", "image/png")
		w.Header().Set("Cache-Control", "public, max-age=300")
		w.Header().Set("Content-Security-Policy", "default-src 'none'")
		w.Header().Set("ETag", `"abc"`)
		w.Header().Set("Set-Cookie", "x=1")
		_, _ = w.Write([]byte("\x89PNG\r\n\x1a\n" + strings.Repeat("\x00", 4096)))
	}
}

func TestCardsAreNotFoundWithoutTheUpstream(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	if r := h.do(t, "GET", "/og/p/Ab3dE5gH9jK1.png", nil, nil); r.StatusCode != http.StatusNotFound {
		t.Fatalf("no cards upstream: %d", r.StatusCode)
	}
	if h.webSeen.count() != 0 || h.coreSeen.count() != 0 {
		t.Fatal("a card request reached web or core")
	}
}

func TestCardsAreProxiedWithoutCredentials(t *testing.T) {
	cards := &seen{}
	h := newHarness(t, harnessOpts{cardHandler: cardUpstream(cards)})
	hdr := map[string]string{"Cookie": "doxland_session=stolen", "Authorization": "Bearer x", "Accept-Encoding": "gzip", "X-Doxland-Actor": "staff"}
	for _, path := range []string{"/og/p/Ab3dE5gH9jK1.png", "/og/u/zoe_writes.png"} {
		r := h.do(t, "GET", path, nil, hdr)
		if r.StatusCode != http.StatusOK || r.Header.Get("Content-Type") != "image/png" || r.Header.Get("Cache-Control") != "public, max-age=300" ||
			r.Header.Get("Content-Encoding") != "" || r.Header.Get("Set-Cookie") != "" {
			t.Fatalf("%s: %d %v", path, r.StatusCode, r.Header)
		}
		if body := readAll(t, r); !strings.HasPrefix(body, "\x89PNG") {
			t.Fatalf("%s: body changed", path)
		}
	}
	cards.mu.Lock()
	reqs := append([]*http.Request(nil), cards.reqs...)
	cards.mu.Unlock()
	for _, req := range reqs {
		for _, name := range []string{"Cookie", "Authorization", "X-Doxland-Actor"} {
			if req.Header.Get(name) != "" {
				t.Errorf("cards received %s", name)
			}
		}
	}
	if r := h.do(t, "HEAD", "/og/p/Ab3dE5gH9jK1.png", nil, nil); r.StatusCode != http.StatusOK {
		t.Fatalf("head: %d", r.StatusCode)
	}
	h.settle(t)
	if h.m.RouteRequests.Value("/og/p/*.png", "2xx") != 2 || h.m.RouteRequests.Value("/og/u/*.png", "2xx") != 1 {
		t.Fatal("card routes not counted under their templates")
	}
}

func TestCardRefusals(t *testing.T) {
	cards := &seen{}
	h := newHarness(t, harnessOpts{cardHandler: cardUpstream(cards)})
	for _, c := range []struct {
		method, path string
		code         int
	}{
		{"POST", "/og/p/Ab3dE5gH9jK1.png", http.StatusMethodNotAllowed},
		{"DELETE", "/og/u/zoe_writes.png", http.StatusMethodNotAllowed},
		{"GET", "/og/p/short.png", http.StatusNotFound},
		{"GET", "/og/p/Ab3dE5gH9jK1.jpg", http.StatusNotFound},
		{"GET", "/og/u/Zoe.png", http.StatusNotFound},
		{"GET", "/og/u/zoe_writes.png/x", http.StatusNotFound},
		{"GET", "/og/x/zoe_writes.png", http.StatusNotFound},
		{"GET", "/og/", http.StatusNotFound},
	} {
		if r := h.do(t, c.method, c.path, nil, nil); r.StatusCode != c.code {
			t.Errorf("%s %s: %d", c.method, c.path, r.StatusCode)
		}
	}
	if cards.count() != 0 {
		t.Fatalf("%d refused requests reached cards", cards.count())
	}
}

func TestCardsHaveTheirOwnRateClass(t *testing.T) {
	cards := &seen{}
	h := newHarness(t, harnessOpts{cardHandler: cardUpstream(cards)})
	allowed := 0
	for range 25 {
		r := h.do(t, "GET", "/og/p/Ab3dE5gH9jK1.png", nil, nil)
		if r.StatusCode == http.StatusTooManyRequests {
			break
		}
		allowed++
	}
	if allowed != 20 || h.m.RateLimited.Value("og") != 1 {
		t.Fatalf("allowed %d card renders before the og limit, limited %d", allowed, h.m.RateLimited.Value("og"))
	}
	if r := h.do(t, "GET", "/browse", nil, nil); r.StatusCode != http.StatusOK {
		t.Fatalf("the og class must not limit pages: %d", r.StatusCode)
	}
}

func TestRoundSixPageMethods(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	for _, c := range []struct {
		method, path string
		code         int
	}{
		{"POST", "/browse", http.StatusMethodNotAllowed},
		{"GET", "/p/Ab3dE5gH9jK1/react", http.StatusMethodNotAllowed},
		{"POST", "/p/Ab3dE5gH9jK1/react", http.StatusOK},
		{"POST", "/p/Ab3dE5gH9jK1/next", http.StatusMethodNotAllowed},
		{"GET", "/u/zoe_writes/follow", http.StatusMethodNotAllowed},
		{"POST", "/u/zoe_writes/block", http.StatusOK},
		{"GET", "/u/zoe_writes/report", http.StatusOK},
		{"POST", "/u/zoe_writes/report", http.StatusOK},
		{"POST", "/inbox/count", http.StatusMethodNotAllowed},
		{"GET", "/inbox/read", http.StatusMethodNotAllowed},
		{"GET", "/prefs/theme", http.StatusMethodNotAllowed},
		{"POST", "/contest/2026-11-02/vote", http.StatusOK},
		{"GET", "/admin/contests/2026-11-02/votes/void", http.StatusMethodNotAllowed},
		{"GET", "/p/Ab3dE5gH9jK1", http.StatusOK},
		{"POST", "/p/Ab3dE5gH9jK1/comments", http.StatusOK},
	} {
		if r := h.do(t, c.method, c.path, strings.NewReader("x"), nil); r.StatusCode != c.code {
			t.Errorf("%s %s: %d", c.method, c.path, r.StatusCode)
		}
	}
	h.settle(t)
	for _, label := range []string{"/p/*/react", "/u/*/block", "/u/*/report", "/contest/*/vote", "/browse"} {
		if h.m.RouteRequests.Value(label, "2xx")+h.m.RouteRequests.Value(label, "4xx") == 0 {
			t.Errorf("%s not counted under its template", label)
		}
	}
}
