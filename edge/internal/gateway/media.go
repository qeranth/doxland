package gateway

import (
	"context"
	_ "embed"
	"errors"
	"mime"
	"net/http"
	"net/http/httputil"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	maxStreamsPerSubject = 4
	streamLifetime       = 10 * time.Minute
	streamGrace          = 30 * time.Second
	unavailableRetry     = "5"
	iconCache            = "public, max-age=604800"
	ogFallbackCache      = "public, max-age=60"
	mediaPolicy          = "default-src 'none'; sandbox"
)

//go:embed og-default.png
var ogDefault []byte

var errCardsFailed = errors.New("cards answered with a server error")

var mediaTypes = map[media]map[string]bool{
	mediaImage:      {"image/jpeg": true, "image/webp": true},
	mediaCiphertext: {"application/octet-stream": true},
}

func validBearer(values []string) bool {
	if len(values) != 1 {
		return false
	}
	token, ok := strings.CutPrefix(values[0], "Bearer ")
	return ok && isBase64URL(token, bearerChars)
}

func decimal(s string) (int64, bool) {
	if s == "" || len(s) > 9 || (len(s) > 1 && s[0] == '0') {
		return 0, false
	}
	n, err := strconv.ParseInt(s, 10, 64)
	return n, err == nil && n >= 0
}

func validContentRange(values []string, contentLength int64) bool {
	if len(values) != 1 {
		return false
	}
	spec, ok := strings.CutPrefix(values[0], "bytes ")
	if !ok {
		return false
	}
	span, total, ok := strings.Cut(spec, "/")
	if !ok {
		return false
	}
	first, last, ok := strings.Cut(span, "-")
	if !ok {
		return false
	}
	a, okA := decimal(first)
	b, okB := decimal(last)
	t, okT := decimal(total)
	return okA && okB && okT && a <= b && b < t && t <= maxUploadTotal && b-a+1 <= limitChunk && contentLength == b-a+1
}

type streams struct {
	mu    sync.Mutex
	max   int
	count map[string]int
}

func newStreams(max int) *streams {
	return &streams{max: max, count: map[string]int{}}
}

func (s *streams) acquire(subject string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.count[subject] >= s.max {
		return false
	}
	s.count[subject]++
	return true
}

func (s *streams) release(subject string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.count[subject] <= 1 {
		delete(s.count, subject)
		return
	}
	s.count[subject]--
}

func (g *Gateway) StopStreams() {
	g.stopStreams()
}

func (g *Gateway) stream(w http.ResponseWriter, r *http.Request, proxy *httputil.ReverseProxy, rt route) {
	st, ok := g.prepare(w, r, rt)
	if !ok {
		return
	}
	if g.streamCtx.Err() != nil {
		w.Header().Set("Retry-After", unavailableRetry)
		g.refuse(w, r, http.StatusServiceUnavailable, "service_unavailable", "service unavailable")
		return
	}
	counter, gauge, code := g.streams, g.m.LiveStreams, "rate_limited"
	if rt.events {
		counter, gauge, code = g.eventStreams, g.m.EventStreams, "too_many_streams"
	}
	if !counter.acquire(st.ipHash) {
		g.m.Rejected.Inc(reasonStreams)
		w.Header().Set("Retry-After", "30")
		g.refuse(w, r, http.StatusTooManyRequests, code, "too many streams")
		return
	}
	defer counter.release(st.ipHash)
	gauge.Add(1)
	defer gauge.Add(-1)
	ctx, cancel := context.WithTimeout(r.Context(), streamLifetime)
	defer cancel()
	stop := context.AfterFunc(g.streamCtx, cancel)
	defer stop()
	end := time.Now().Add(streamLifetime + streamGrace)
	_ = st.writer.SetWriteDeadline(end)
	proxy.ServeHTTP(w, r.WithContext(ctx))
}

func mediaHeaders(h http.Header, kind media, status int) error {
	h.Del("Set-Cookie")
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Content-Security-Policy", mediaPolicy)
	h.Set("Cross-Origin-Resource-Policy", "same-origin")
	h.Set("Referrer-Policy", "no-referrer")
	if status != http.StatusOK && status != http.StatusPartialContent {
		return nil
	}
	mt, _, err := mime.ParseMediaType(h.Get("Content-Type"))
	if err != nil || !mediaTypes[kind][mt] || h.Get("Content-Encoding") != "" {
		return errMediaType
	}
	h.Set("Content-Type", mt)
	h.Set("Content-Disposition", "inline")
	return nil
}

var errMediaType = errors.New("core answered a photo route with an unexpected content type")

func iconHeaders(h http.Header, status int, path string) {
	switch status {
	case http.StatusOK, http.StatusNotModified:
		h.Set("Cache-Control", iconCache)
		if ct, ok := iconTypes[extension(path)]; ok && status == http.StatusOK {
			h.Set("Content-Type", ct)
		}
	default:
		h.Set("Cache-Control", "no-store")
	}
	h.Set("X-Content-Type-Options", "nosniff")
}

func (g *Gateway) ogFallback(w http.ResponseWriter, r *http.Request, kind string) {
	g.m.OGFallback.Inc(kind)
	h := w.Header()
	h.Set("Content-Type", "image/png")
	h.Set("Content-Length", strconv.Itoa(len(ogDefault)))
	h.Set("Cache-Control", ogFallbackCache)
	h.Set("Content-Security-Policy", "default-src 'none'")
	if st := stateFrom(r.Context()); st != nil {
		h.Set("X-Request-Id", st.requestID)
	}
	addOriginHeaders(h, g.originFor(r), false)
	w.WriteHeader(http.StatusOK)
	if r.Method != http.MethodHead {
		_, _ = w.Write(ogDefault)
	}
}
