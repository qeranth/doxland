package gateway

import (
	"bufio"
	"bytes"
	"io"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/andybalholm/brotli"
)

const (
	sampleServe  = "AbCdEfGhIjKlMnOpQrSt_-"
	sampleCap    = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCdEfGhIjKlMnOpQrStUvWxYz01234567"
	sampleBearer = "Bearer AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCdE"
	uploadPath   = "/up/" + sampleUUID
)

func unbrotli(t *testing.T, r *http.Response) string {
	t.Helper()
	b, err := io.ReadAll(brotli.NewReader(r.Body))
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func photoCore(s *seen, contentType string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s.record(r)
		h := w.Header()
		h.Set("Content-Type", contentType)
		h.Set("Set-Cookie", "x=1")
		h.Set("Cache-Control", "public, max-age=31536000, immutable, s-maxage=300")
		h.Set("ETag", `"0123456789abcdef"`)
		_, _ = io.WriteString(w, strings.Repeat("\xff\xd8 synthetic pixels ", 100))
	}
}

func TestPhotoRoutesStripCredentialsAndPinHeaders(t *testing.T) {
	core := &seen{}
	h := newHarness(t, harnessOpts{coreHandler: photoCore(core, "image/jpeg")})
	creds := map[string]string{"Cookie": "doxland_session=secret", "Authorization": sampleBearer, "Accept-Encoding": "br, gzip"}
	for _, variant := range []string{"thumb", "medium", "display", "full"} {
		r := h.do(t, "GET", "/i/"+sampleServe+"/"+variant, nil, creds)
		hd := r.Header
		if r.StatusCode != http.StatusOK || hd.Get("Content-Type") != "image/jpeg" || hd.Get("Content-Encoding") != "" ||
			hd.Get("Set-Cookie") != "" || hd.Get("X-Content-Type-Options") != "nosniff" ||
			hd.Get("Content-Security-Policy") != "default-src 'none'; sandbox" || hd.Get("Cross-Origin-Resource-Policy") != "same-origin" ||
			hd.Get("Referrer-Policy") != "no-referrer" || hd.Get("Content-Disposition") != "inline" ||
			hd.Get("Cache-Control") != "public, max-age=31536000, immutable, s-maxage=300" || hd.Get("Etag") != `"0123456789abcdef"` {
			t.Fatalf("%s: %d %v", variant, r.StatusCode, hd)
		}
		req, _ := core.last(t)
		if req.Header.Get("Cookie") != "" || req.Header.Get("Authorization") != "" || req.URL.Path != "/i/"+sampleServe+"/"+variant {
			t.Fatalf("%s: credentials reached core: %v", variant, req.Header)
		}
	}
	h.settle(t)
	if h.m.RouteRequests.Value("/i/*/display", "2xx") != 1 || h.m.RouteDuration.Count("/i/*/thumb") != 1 {
		t.Fatal("photo routes not counted by template")
	}
	for _, path := range []string{"/i/" + sampleServe + "/original", "/i/short/thumb", "/i/" + sampleServe, "/i/" + sampleServe + "/thumb/x",
		"/e/" + sampleCap[:71], "/e/" + sampleCap + "x", "/e/" + strings.Replace(sampleCap, "A", "+", 1), "/i/", "/e/"} {
		if r := h.do(t, "GET", path, nil, nil); r.StatusCode != http.StatusNotFound {
			t.Errorf("%s: %d", path, r.StatusCode)
		}
	}
	if r := h.do(t, "POST", "/i/"+sampleServe+"/thumb", strings.NewReader("x"), nil); r.StatusCode != http.StatusMethodNotAllowed {
		t.Fatalf("post: %d", r.StatusCode)
	}
}

func TestPhotoRoutesRefuseUnexpectedContentTypes(t *testing.T) {
	core := &seen{}
	h := newHarness(t, harnessOpts{coreHandler: photoCore(core, "text/html")})
	r := h.do(t, "GET", "/i/"+sampleServe+"/thumb", nil, nil)
	if r.StatusCode != http.StatusBadGateway || strings.Contains(readAll(t, r), "synthetic") {
		t.Fatalf("html on a photo route: %d", r.StatusCode)
	}
	h2 := newHarness(t, harnessOpts{coreHandler: photoCore(&seen{}, "image/jpeg")})
	r = h2.do(t, "GET", "/e/"+sampleCap, nil, nil)
	if r.StatusCode != http.StatusBadGateway {
		t.Fatalf("an image on the ciphertext route: %d", r.StatusCode)
	}
	h3 := newHarness(t, harnessOpts{coreHandler: photoCore(&seen{}, "application/octet-stream")})
	r = h3.do(t, "GET", "/e/"+sampleCap, nil, map[string]string{"Accept-Encoding": "gzip"})
	if r.StatusCode != http.StatusOK || r.Header.Get("Content-Type") != "application/octet-stream" || r.Header.Get("Content-Encoding") != "" {
		t.Fatalf("ciphertext: %d %v", r.StatusCode, r.Header)
	}
	if h.m.MediaRefused.Value("content_type") != 1 || h2.m.MediaRefused.Value("content_type") != 1 {
		t.Fatal("refused photo responses not counted")
	}
}

func TestUploadChunksNeedTheirTokenAndRange(t *testing.T) {
	core := &seen{}
	h := newHarness(t, harnessOpts{coreHandler: func(w http.ResponseWriter, r *http.Request) {
		core.record(r)
		w.Header().Set("Content-Type", "application/json")
		_, _ = io.WriteString(w, `{"received":[[0,1048575]],"pad":"`+strings.Repeat("x", 600)+`"}`)
	}})
	chunk := bytes.Repeat([]byte{0x5a}, limitChunk)
	good := map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-1048575/3000000", "Cookie": "doxland_session=s",
		"Accept-Encoding": "gzip"}
	r := h.do(t, "PUT", uploadPath, bytes.NewReader(chunk), good)
	if r.StatusCode != http.StatusOK || r.Header.Get("Content-Encoding") != "" {
		t.Fatalf("chunk: %d %v", r.StatusCode, r.Header)
	}
	req, body := core.last(t)
	if len(body) != limitChunk || req.Header.Get("Authorization") != sampleBearer || req.Header.Get("Cookie") != "" ||
		req.Header.Get("Content-Range") != "bytes 0-1048575/3000000" {
		t.Fatalf("core saw %d bytes and %v", len(body), req.Header)
	}
	r = h.do(t, "GET", uploadPath, nil, map[string]string{"Authorization": sampleBearer})
	if r.StatusCode != http.StatusOK {
		t.Fatalf("received ranges: %d", r.StatusCode)
	}
	cases := []struct {
		name   string
		hdr    map[string]string
		body   []byte
		status int
	}{
		{"no token", map[string]string{"Content-Range": "bytes 0-9/10"}, make([]byte, 10), http.StatusUnauthorized},
		{"short token", map[string]string{"Authorization": "Bearer abc", "Content-Range": "bytes 0-9/10"}, make([]byte, 10), http.StatusUnauthorized},
		{"basic", map[string]string{"Authorization": "Basic " + sampleBearer[7:], "Content-Range": "bytes 0-9/10"}, make([]byte, 10), http.StatusUnauthorized},
		{"no range", map[string]string{"Authorization": sampleBearer}, make([]byte, 10), http.StatusBadRequest},
		{"length mismatch", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-9/10"}, make([]byte, 9), http.StatusBadRequest},
		{"over the chunk limit", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-1048576/3000000"},
			make([]byte, limitChunk+1), http.StatusBadRequest},
		{"over the total", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-9/" + strconv.Itoa(maxUploadTotal+1)},
			make([]byte, 10), http.StatusBadRequest},
		{"end past total", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-10/10"}, make([]byte, 11), http.StatusBadRequest},
		{"leading zero", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 00-9/10"}, make([]byte, 10), http.StatusBadRequest},
		{"unit", map[string]string{"Authorization": sampleBearer, "Content-Range": "items 0-9/10"}, make([]byte, 10), http.StatusBadRequest},
		{"unknown total", map[string]string{"Authorization": sampleBearer, "Content-Range": "bytes 0-9/*"}, make([]byte, 10), http.StatusBadRequest},
	}
	before := core.count()
	for _, c := range cases {
		r := h.do(t, "PUT", uploadPath, bytes.NewReader(c.body), c.hdr)
		if r.StatusCode != c.status || r.Header.Get("Content-Type") != "application/json" {
			t.Errorf("%s: %d %v", c.name, r.StatusCode, r.Header)
		}
	}
	if core.count() != before {
		t.Fatal("a refused chunk reached core")
	}
	for _, c := range []struct{ method, path string }{{"POST", uploadPath}, {"DELETE", uploadPath}} {
		r := h.do(t, c.method, c.path, nil, map[string]string{"Authorization": sampleBearer})
		if r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "GET, HEAD, PUT" {
			t.Errorf("%s %s: %d %q", c.method, c.path, r.StatusCode, r.Header.Get("Allow"))
		}
	}
	if r := h.do(t, "GET", "/up/not-a-uuid", nil, map[string]string{"Authorization": sampleBearer}); r.StatusCode != http.StatusNotFound {
		t.Fatalf("bad id: %d", r.StatusCode)
	}
	if r := h.do(t, "GET", "/up/", nil, nil); r.StatusCode != http.StatusNotFound {
		t.Fatalf("/up/: %d", r.StatusCode)
	}
	if h.m.Rejected.Value(reasonBearer) != 3 || h.m.Rejected.Value(reasonRange) != 8 {
		t.Fatalf("refusals not counted: %d %d", h.m.Rejected.Value(reasonBearer), h.m.Rejected.Value(reasonRange))
	}
}

func TestSecretResponsesAreNeverCompressed(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		hd := w.Header()
		hd.Set("Content-Type", "text/html; charset=UTF-8")
		hd.Set("ETag", `W/"page"`)
		if strings.HasSuffix(r.URL.Path, "/token") {
			hd.Set(compressHeader, "no")
			hd.Set("Cache-Control", "no-store, private")
		}
		_, _ = io.WriteString(w, bigHTML)
	}})
	ae := map[string]string{"Accept-Encoding": "br, gzip", "Cookie": "doxland_session=x"}
	r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/token", nil, ae)
	if r.Header.Get("Content-Encoding") != "" || r.Header.Get(compressHeader) != "" || r.Header.Get("Etag") != "" || readAll(t, r) != bigHTML {
		t.Fatalf("secret page: %v", r.Header)
	}
	if got := r.Header.Values("Cache-Control"); len(got) != 1 || got[0] != "no-store, private, no-transform" {
		t.Fatalf("secret page cache policy: %q", got)
	}
	r = h.do(t, "GET", "/p/Ab3dE5gH9jK1", nil, ae)
	if r.Header.Get("Content-Encoding") != "br" || r.Header.Get("Etag") != `W/"page"` || unbrotli(t, r) != bigHTML {
		t.Fatalf("ordinary page: %v", r.Header)
	}
	if cacheDirectives(r.Header.Values("Cache-Control"))["no-transform"] {
		t.Fatalf("ordinary page forbids transforms: %v", r.Header)
	}
	h.settle(t)
	if h.m.Compression.Value(codingIdentity, "html", "secret") != 1 || h.m.Compression.Value(codingBr, "html", "compressed") != 1 {
		t.Fatal("compression decisions not counted")
	}
}

func TestMessageProxyRoutes(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	for _, method := range []string{"GET", "POST", "PUT", "DELETE"} {
		r := h.do(t, method, "/j/dm/devices/"+sampleUUID+"/keys", strings.NewReader("{}"), map[string]string{"Cookie": "doxland_session=s"})
		if r.StatusCode != http.StatusOK {
			t.Errorf("%s: %d", method, r.StatusCode)
		}
		req, _ := h.webSeen.last(t)
		if req.Header.Get("Cookie") != "doxland_session=s" {
			t.Errorf("%s: the session did not reach web", method)
		}
	}
	if r := h.do(t, "POST", "/j/dm/send", bytes.NewReader(make([]byte, limitDM)), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("a full message: %d", r.StatusCode)
	}
	if r := h.do(t, "POST", "/j/dm/send", bytes.NewReader(make([]byte, limitDM+1)), nil); r.StatusCode != http.StatusRequestEntityTooLarge ||
		r.Header.Get("Content-Type") != "application/json" {
		t.Fatalf("an oversized message: %d", r.StatusCode)
	}
	for _, path := range []string{"/j/dm/a/b/c/d/e/f/g", "/j/dm/a%20b", "/j/dm/" + strings.Repeat("a", 65), "/j/dm/a.b"} {
		if r := h.do(t, "GET", path, nil, nil); r.StatusCode != http.StatusNotFound {
			t.Errorf("%s: %d", path, r.StatusCode)
		}
	}
	if r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/vault-entry", nil, nil); r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "PUT" {
		t.Fatalf("vault entry read: %d %q", r.StatusCode, r.Header.Get("Allow"))
	}
	if r := h.do(t, "PUT", "/p/Ab3dE5gH9jK1/vault-entry", strings.NewReader(`{"entry":"x","version":1}`), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("vault entry write: %d", r.StatusCode)
	}
	h.settle(t)
	if h.m.RouteRequests.Value("/j/dm/*", "2xx") != 5 || h.m.RouteRequests.Value("/p/*/vault-entry", "2xx") != 1 {
		t.Fatal("message routes not counted")
	}
}

func TestIconsAreStaticWithLongCaching(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/plain")
		w.Header().Set("Cache-Control", "no-cache")
		_, _ = io.WriteString(w, strings.Repeat("icon ", 100))
	}})
	for path, want := range map[string]string{
		"/favicon.svg":                 "image/svg+xml",
		"/favicon.ico":                 "image/x-icon",
		"/icons/icon-192.png":          "image/png",
		"/icons/icon-maskable-512.png": "image/png",
		"/manifest/amber.webmanifest":  "application/manifest+json",
	} {
		r := h.do(t, "GET", path, nil, map[string]string{"Accept-Encoding": "gzip"})
		if r.StatusCode != http.StatusOK || r.Header.Get("Content-Type") != want || r.Header.Get("Cache-Control") != iconCache ||
			r.Header.Get("X-Content-Type-Options") != "nosniff" {
			t.Errorf("%s: %d %v", path, r.StatusCode, r.Header)
		}
	}
	for _, path := range []string{"/icons/../x.png", "/icons/Icon.png", "/icons/icon.svg", "/manifest/pink.webmanifest", "/manifest/amber.json"} {
		if r := h.do(t, "GET", path, nil, nil); r.StatusCode != http.StatusNotFound && r.StatusCode != http.StatusBadRequest {
			t.Errorf("%s: %d", path, r.StatusCode)
		}
	}
	if r := h.do(t, "POST", "/favicon.svg", strings.NewReader("x"), nil); r.StatusCode != http.StatusMethodNotAllowed {
		t.Fatalf("post icon: %d", r.StatusCode)
	}
}

func TestDefaultCardFallsBackToTheEdgeCopy(t *testing.T) {
	failing := true
	var mu sync.Mutex
	h := newHarness(t, harnessOpts{cardHandler: func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		if failing {
			w.WriteHeader(http.StatusInternalServerError)
			return
		}
		cardUpstream(&seen{})(w, r)
	}})
	for _, path := range []string{"/og/default.png", "/og/p/Ab3dE5gH9jK1.png"} {
		r := h.do(t, "GET", path, nil, nil)
		if r.StatusCode != http.StatusOK || r.Header.Get("Content-Type") != "image/png" || r.Header.Get("Cache-Control") != ogFallbackCache ||
			readAll(t, r) != string(ogDefault) {
			t.Fatalf("%s: %d %v", path, r.StatusCode, r.Header)
		}
	}
	mu.Lock()
	failing = false
	mu.Unlock()
	if r := h.do(t, "GET", "/og/default.png", nil, nil); r.StatusCode != http.StatusOK || r.Header.Get("Cache-Control") != "public, max-age=300" {
		t.Fatalf("cards back: %d %v", r.StatusCode, r.Header)
	}
	h.settle(t)
	if h.m.OGFallback.Value("status") != 2 || h.m.RouteRequests.Value("/og/default.png", "2xx") != 2 {
		t.Fatal("fallbacks not counted")
	}
	h2 := newHarness(t, harnessOpts{cardHandler: cardUpstream(&seen{})})
	h2.cfg.CardsUpstream.Host = "127.0.0.1:1"
	if r := h2.do(t, "HEAD", "/og/u/zoe_writes.png", nil, nil); r.StatusCode != http.StatusOK || r.Header.Get("Content-Length") != strconv.Itoa(len(ogDefault)) {
		t.Fatalf("cards down: %d %v", r.StatusCode, r.Header)
	}
	if len(ogDefault) < 1000 || !bytes.HasPrefix(ogDefault, []byte("\x89PNG\r\n\x1a\n")) {
		t.Fatal("the embedded default card is not a PNG")
	}
}

func liveCore(started chan<- struct{}, release <-chan struct{}) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(http.StatusOK)
		_, _ = io.WriteString(w, "event: ready\ndata: {}\n\n")
		http.NewResponseController(w).Flush()
		started <- struct{}{}
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}
}

func TestLiveStreamsAreFlushedCappedAndStoppable(t *testing.T) {
	started, release := make(chan struct{}, 8), make(chan struct{})
	h := newHarness(t, harnessOpts{coreHandler: liveCore(started, release)})
	defer close(release)
	if r := h.do(t, "GET", livePath, nil, nil); r.StatusCode != http.StatusUnauthorized {
		t.Fatalf("live without a token: %d", r.StatusCode)
	}
	var open []*http.Response
	for range maxStreamsPerSubject {
		req, _ := http.NewRequest("GET", h.url+livePath, nil)
		req.Header.Set("Authorization", sampleBearer)
		req.Header.Set("Accept-Encoding", "gzip")
		resp, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = resp.Body.Close() })
		select {
		case <-started:
		case <-time.After(5 * time.Second):
			t.Fatal("stream not opened at core")
		}
		line, err := bufio.NewReader(resp.Body).ReadString('\n')
		if err != nil || line != "event: ready\n" || resp.Header.Get("Content-Encoding") != "" {
			t.Fatalf("stream not flushed: %q %v %v", line, err, resp.Header)
		}
		open = append(open, resp)
	}
	if h.m.LiveStreams.Value() != maxStreamsPerSubject {
		t.Fatalf("open streams %d", h.m.LiveStreams.Value())
	}
	if r := h.do(t, "GET", livePath, nil, map[string]string{"Authorization": sampleBearer}); r.StatusCode != http.StatusTooManyRequests ||
		r.Header.Get("Retry-After") != "30" {
		t.Fatalf("fifth stream: %d", r.StatusCode)
	}
	h.gw.StopStreams()
	for _, resp := range open {
		done := make(chan struct{})
		go func() {
			_, _ = io.Copy(io.Discard, resp.Body)
			close(done)
		}()
		select {
		case <-done:
		case <-time.After(5 * time.Second):
			t.Fatal("stream not stopped")
		}
	}
	h.settle(t)
	if r := h.do(t, "GET", livePath, nil, map[string]string{"Authorization": sampleBearer}); r.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("stream after stop: %d", r.StatusCode)
	}
}

func TestLiveStreamsOutliveTheCoreWriteBudget(t *testing.T) {
	started, release := make(chan struct{}, 2), make(chan struct{})
	h := newHarness(t, harnessOpts{coreHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(http.StatusOK)
		_, _ = io.WriteString(w, "event: ready\ndata: {}\n\n")
		http.NewResponseController(w).Flush()
		started <- struct{}{}
		select {
		case <-time.After(400 * time.Millisecond):
			_, _ = io.WriteString(w, "event: wake\ndata: {}\n\n")
			http.NewResponseController(w).Flush()
		case <-r.Context().Done():
			return
		}
		<-release
	}, coreWrite: 150 * time.Millisecond})
	defer close(release)
	req, _ := http.NewRequest("GET", h.url+livePath, nil)
	req.Header.Set("Authorization", sampleBearer)
	resp, err := client.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = resp.Body.Close() }()
	<-started
	reader := bufio.NewReader(resp.Body)
	for _, want := range []string{"event: ready\n", "data: {}\n", "\n", "event: wake\n"} {
		line, err := reader.ReadString('\n')
		if err != nil || line != want {
			t.Fatalf("stream cut before %q: %q %v", want, line, err)
		}
	}
}
