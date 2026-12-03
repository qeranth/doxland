package gateway

import (
	"bufio"
	"context"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/edge/internal/metrics"
	"doxland/edge/internal/trace"
)

const clientParent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"

var traceparentRE = regexp.MustCompile(`^00-([0-9a-f]{32})-([0-9a-f]{16})-(0[01])$`)

func upstreamTrace(t *testing.T, r *http.Request) (string, string, string) {
	t.Helper()
	vs := r.Header.Values("Traceparent")
	if len(vs) != 1 {
		t.Fatalf("upstream traceparent %v", vs)
	}
	m := traceparentRE.FindStringSubmatch(vs[0])
	if m == nil {
		t.Fatalf("malformed upstream traceparent %q", vs[0])
	}
	return m[1], m[2], m[3]
}

func mustSampler(t *testing.T, ratio float64) *trace.Tracer {
	t.Helper()
	s, err := trace.NewSampler(ratio)
	if err != nil {
		t.Fatal(err)
	}
	return trace.NewTracer(s)
}

func TestTrustedInnerProxyContinuesTrace(t *testing.T) {
	h := newHarness(t, harnessOpts{trusted: "127.0.0.1/32", tracer: mustSampler(t, 0)})
	r := h.do(t, "GET", "/p/Ab3dE5gH9jK1", nil, map[string]string{"Traceparent": clientParent, "Tracestate": "rojo=1 , congo=2"})
	if r.Header.Get("Traceparent") != "" || r.Header.Get("Tracestate") != "" {
		t.Fatal("trace headers echoed to the client")
	}
	req, _ := h.webSeen.last(t)
	traceID, spanID, flags := upstreamTrace(t, req)
	if traceID != "4bf92f3577b34da6a3ce929d0e0e4736" || spanID == "00f067aa0ba902b7" || flags != "01" {
		t.Fatalf("trace not continued: %s %s %s", traceID, spanID, flags)
	}
	if got := req.Header.Values("Tracestate"); len(got) != 1 || got[0] != "rojo=1,congo=2" {
		t.Fatalf("tracestate %v", got)
	}
	waitFor(t, func() bool {
		logs := h.logs.String()
		return strings.Contains(logs, `"trace_id":"`+traceID+`"`) && strings.Contains(logs, `"span_id":"`+spanID+`"`)
	})
}

func TestUntrustedAndOuterPeersStartNewTraces(t *testing.T) {
	for name, o := range map[string]harnessOpts{
		"untrusted": {},
		"outer":     {outer: "127.0.0.0/8\n"},
	} {
		t.Run(name, func(t *testing.T) {
			o.tracer = mustSampler(t, 0)
			h := newHarness(t, o)
			h.do(t, "GET", "/api/v1/health", nil, map[string]string{"Traceparent": clientParent, "Tracestate": "rojo=1"})
			req, _ := h.coreSeen.last(t)
			traceID, _, flags := upstreamTrace(t, req)
			if traceID == "4bf92f3577b34da6a3ce929d0e0e4736" || flags != "00" {
				t.Fatalf("client trace continued from a %s peer: %s %s", name, traceID, flags)
			}
			if req.Header.Get("Tracestate") != "" {
				t.Fatal("client tracestate forwarded")
			}
		})
	}
}

func TestOnlyInnerProxiesChooseTheRequestID(t *testing.T) {
	for name, c := range map[string]struct {
		opts harnessOpts
		kept bool
	}{
		"inner":     {harnessOpts{trusted: "127.0.0.1/32"}, true},
		"outer":     {harnessOpts{outer: "127.0.0.0/8\n"}, false},
		"untrusted": {harnessOpts{}, false},
	} {
		t.Run(name, func(t *testing.T) {
			h := newHarness(t, c.opts)
			r := h.do(t, "GET", "/", nil, map[string]string{"X-Request-Id": "client-chosen-id-0001"})
			req, _ := h.webSeen.last(t)
			upstream, echoed := req.Header.Get("X-Request-Id"), r.Header.Get("X-Request-Id")
			if upstream != echoed {
				t.Fatalf("upstream %q, echoed %q", upstream, echoed)
			}
			if kept := upstream == "client-chosen-id-0001"; kept != c.kept {
				t.Fatalf("request id %q from a %s peer", upstream, name)
			}
			if !c.kept && (len(upstream) != 32 || strings.Trim(upstream, "0123456789abcdef") != "") {
				t.Fatalf("replacement request id %q", upstream)
			}
		})
	}
}

func TestInvalidTraceContextIsDiscarded(t *testing.T) {
	h := newHarness(t, harnessOpts{trusted: "127.0.0.1/32", tracer: mustSampler(t, 0)})
	for _, bad := range []string{
		"00-00000000000000000000000000000000-00f067aa0ba902b7-01",
		"00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
		"00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
		"ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
		"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-00",
		"garbage",
	} {
		h.do(t, "GET", "/", nil, map[string]string{"Traceparent": bad, "Tracestate": "rojo=1"})
		req, _ := h.webSeen.last(t)
		traceID, _, _ := upstreamTrace(t, req)
		if strings.Contains(strings.ToLower(bad), traceID) || req.Header.Get("Tracestate") != "" {
			t.Errorf("%q continued: %s", bad, traceID)
		}
	}
	h.raw(t, "GET / HTTP/1.1\r\nHost: a\r\nTraceparent: "+clientParent+"\r\nTraceparent: "+clientParent+"\r\n\r\n")
	req, _ := h.webSeen.last(t)
	if traceID, _, _ := upstreamTrace(t, req); traceID == "4bf92f3577b34da6a3ce929d0e0e4736" {
		t.Fatal("duplicate traceparent headers continued")
	}
	h.do(t, "GET", "/", nil, map[string]string{"Traceparent": clientParent, "Tracestate": "Upper=1"})
	req, _ = h.webSeen.last(t)
	if traceID, _, _ := upstreamTrace(t, req); traceID != "4bf92f3577b34da6a3ce929d0e0e4736" || req.Header.Get("Tracestate") != "" {
		t.Fatal("an invalid tracestate must be dropped while the valid parent is kept")
	}
}

type otlpCollector struct {
	mu     sync.Mutex
	bodies []map[string]any
}

func (c *otlpCollector) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var body map[string]any
	data, _ := io.ReadAll(r.Body)
	_ = json.Unmarshal(data, &body)
	c.mu.Lock()
	c.bodies = append(c.bodies, body)
	c.mu.Unlock()
}

func (c *otlpCollector) spans() []map[string]any {
	c.mu.Lock()
	defer c.mu.Unlock()
	var out []map[string]any
	for _, b := range c.bodies {
		for _, rs := range b["resourceSpans"].([]any) {
			for _, ss := range rs.(map[string]any)["scopeSpans"].([]any) {
				for _, s := range ss.(map[string]any)["spans"].([]any) {
					out = append(out, s.(map[string]any))
				}
			}
		}
	}
	return out
}

func spanAttrs(s map[string]any) map[string]string {
	out := map[string]string{}
	attrs, _ := s["attributes"].([]any)
	for _, a := range attrs {
		m := a.(map[string]any)
		v := m["value"].(map[string]any)
		for _, k := range []string{"stringValue", "intValue"} {
			if x, ok := v[k]; ok {
				out[m["key"].(string)] = x.(string)
			}
		}
	}
	return out
}

func TestSampledSpansAreExportedWithoutPersonalData(t *testing.T) {
	col := &otlpCollector{}
	srv := httptest.NewServer(col)
	defer srv.Close()
	u, _ := url.Parse(srv.URL)
	em := NewMetrics(metrics.NewRegistry())
	exp, err := trace.NewExporter(trace.ExporterOptions{Endpoint: u, Service: "doxland-edge", Interval: time.Hour, Metrics: em.ExportMetrics()})
	if err != nil {
		t.Fatal(err)
	}
	h2 := newHarness(t, harnessOpts{trusted: "127.0.0.1/32", tracer: mustSampler(t, 1), exporter: exp})
	go exp.Run()
	h2.do(t, "GET", "/search/supersecretterm?token=hunter2", nil, map[string]string{"Traceparent": clientParent})
	h2.core.Close()
	h2.do(t, "GET", "/api/v1/pastes/Ab3dE5gH9jK1", nil, nil)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	exp.Shutdown(ctx)
	spans := col.spans()
	if len(spans) != 2 || em.SpansExported.Value() != 2 {
		t.Fatalf("exported %d spans (counter %d)", len(spans), em.SpansExported.Value())
	}
	first, second := spans[0], spans[1]
	if first["traceId"] != "4bf92f3577b34da6a3ce929d0e0e4736" || first["parentSpanId"] != "00f067aa0ba902b7" || first["name"] != "GET /*" {
		t.Fatalf("first span %v", first)
	}
	a := spanAttrs(first)
	if a["http.route"] != "/*" || a["http.request.method"] != "GET" || a["http.response.status_code"] != "200" || a["doxland.listener"] != "public" {
		t.Fatalf("attributes %v", a)
	}
	b := spanAttrs(second)
	if b["error.type"] != "connect" || b["http.response.status_code"] != "503" || second["status"].(map[string]any)["code"] != float64(2) {
		t.Fatalf("failed span %v %v", second, b)
	}
	col.mu.Lock()
	raw, _ := json.Marshal(col.bodies)
	col.mu.Unlock()
	for _, leak := range []string{"supersecretterm", "hunter2", "127.0.0.1", "Ab3dE5gH9jK1", "/search"} {
		if strings.Contains(string(raw), leak) {
			t.Errorf("export contains %q", leak)
		}
	}
}

func deadlineOf(t *testing.T, r *http.Request) time.Duration {
	t.Helper()
	vs := r.Header.Values("X-Doxland-Deadline")
	if len(vs) != 1 {
		t.Fatalf("deadline headers %v", vs)
	}
	ms, err := strconv.ParseInt(vs[0], 10, 64)
	if err != nil {
		t.Fatalf("deadline %q", vs[0])
	}
	return time.Until(time.UnixMilli(ms))
}

func TestDeadlineHeader(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	cases := []struct {
		method, path string
		core         bool
		want         time.Duration
	}{
		{"GET", "/", false, 30 * time.Second},
		{"POST", "/new", false, 60 * time.Second},
		{"POST", "/p/Ab3dE5gH9jK1/comments", false, 30 * time.Second},
		{"POST", "/api/v1/pastes", true, 60 * time.Second},
		{"GET", "/api/v1/pastes/Ab3dE5gH9jK1", true, 30 * time.Second},
		{"DELETE", "/api/v1/pastes/Ab3dE5gH9jK1", true, 30 * time.Second},
		{"GET", "/raw/Ab3dE5gH9jK1", true, 30 * time.Second},
	}
	for _, c := range cases {
		h.do(t, c.method, c.path, strings.NewReader("x"), map[string]string{"X-Doxland-Deadline": "1"})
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

func TestAcceptEncodingPassthrough(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	cases := []struct {
		method, path, in, want string
		core                   bool
	}{
		{"GET", "/raw/Ab3dE5gH9jK1", "gzip, deflate, br, zstd", "zstd, gzip", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "br", "", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "zstd;q=0, gzip", "gzip", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "ZSTD;q=0.5", "zstd", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "*", "zstd, gzip", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "*;q=0, zstd", "zstd", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "identity", "", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "x-gzip", "gzip", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "zstd;q=abc", "", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "zstd;q=1.5", "", true},
		{"GET", "/raw/Ab3dE5gH9jK1", "zstd, " + strings.Repeat("x", 260), "", true},
		{"HEAD", "/raw/Ab3dE5gH9jK1", "zstd", "zstd", true},
		{"GET", "/api/v1/pastes/Ab3dE5gH9jK1", "gzip, zstd", "zstd, gzip", true},
		{"GET", "/api/v1/pastes", "gzip, zstd", "", true},
		{"GET", "/api/v1/pastes/Ab3dE5gH9jK1/x", "gzip", "", true},
		{"GET", "/api/v1/pastes/short", "gzip", "", true},
		{"POST", "/api/v1/pastes", "gzip", "", true},
		{"GET", "/p/Ab3dE5gH9jK1", "gzip, zstd", "", false},
		{"GET", "/p/Ab3dE5gH9jK1/download", "gzip", "", false},
	}
	for _, c := range cases {
		h.do(t, c.method, c.path, nil, map[string]string{"Accept-Encoding": c.in})
		seen := h.webSeen
		if c.core {
			seen = h.coreSeen
		}
		req, _ := seen.last(t)
		got := strings.Join(req.Header.Values("Accept-Encoding"), ";")
		if got != c.want {
			t.Errorf("%s %s with %q forwarded %q, want %q", c.method, c.path, c.in, got, c.want)
		}
	}
}

func TestConditionalHeadersPassThrough(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	hdr := map[string]string{
		"Range":             "bytes=0-9",
		"If-Range":          `"abc"`,
		"If-None-Match":     `W/"abc", "def"`,
		"If-Modified-Since": "Sat, 31 Oct 2026 10:00:00 GMT",
	}
	h.do(t, "GET", "/raw/Ab3dE5gH9jK1", nil, hdr)
	h.do(t, "GET", "/p/Ab3dE5gH9jK1/download", nil, hdr)
	core, _ := h.coreSeen.last(t)
	web, _ := h.webSeen.last(t)
	for k, v := range hdr {
		if core.Header.Get(k) != v || web.Header.Get(k) != v {
			t.Errorf("%s not passed through: core %q web %q", k, core.Header.Get(k), web.Header.Get(k))
		}
	}
}

func TestEdgeNeverCompressesRangeAndDownloadResponses(t *testing.T) {
	big := strings.Repeat("downloadable text\n", 200)
	h := newHarness(t, harnessOpts{
		webHandler: func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Content-Type", "text/plain; charset=utf-8")
			if strings.HasPrefix(r.URL.Path, "/range") {
				w.WriteHeader(http.StatusRequestedRangeNotSatisfiable)
			}
			_, _ = io.WriteString(w, big)
		},
		coreHandler: func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Content-Type", "application/json")
			w.Header().Set("Vary", "Accept-Encoding, Authorization")
			w.Header().Set("Etag", `"0123456789abcdefghijkl"`)
			_, _ = io.WriteString(w, `{"pad":"`+strings.Repeat("y", 600)+`"}`)
		},
	})
	ae := map[string]string{"Accept-Encoding": "gzip"}
	if r := h.do(t, "GET", "/p/Ab3dE5gH9jK1/download", nil, ae); r.Header.Get("Content-Encoding") != "" || readAll(t, r) != big {
		t.Fatal("download compressed by the edge")
	}
	if r := h.do(t, "GET", "/range/x", nil, ae); r.StatusCode != http.StatusRequestedRangeNotSatisfiable || r.Header.Get("Content-Encoding") != "" {
		t.Fatalf("416 compressed: %v", r.Header)
	}
	r := h.do(t, "GET", "/api/v1/pastes/Ab3dE5gH9jK1", nil, ae)
	if r.Header.Get("Content-Encoding") != "gzip" || r.Header.Get("Etag") != `W/"0123456789abcdefghijkl"` {
		t.Fatalf("api json: %v", r.Header)
	}
	_ = gunzip(t, r)
	vary := strings.ToLower(strings.Join(r.Header.Values("Vary"), ","))
	if strings.Count(vary, "accept-encoding") != 1 || !strings.Contains(vary, "authorization") {
		t.Fatalf("vary %q", vary)
	}
}

func TestHeaderDeadlineDoesNotCutStreamingBodies(t *testing.T) {
	h := newHarness(t, harnessOpts{
		header:  200 * time.Millisecond,
		timeout: 5 * time.Second,
		webHandler: func(w http.ResponseWriter, r *http.Request) {
			if r.URL.Path == "/late" {
				time.Sleep(500 * time.Millisecond)
				return
			}
			w.Header().Set("Content-Type", "application/octet-stream")
			w.WriteHeader(http.StatusOK)
			for range 5 {
				_, _ = io.WriteString(w, "chunk\n")
				http.NewResponseController(w).Flush()
				time.Sleep(100 * time.Millisecond)
			}
		},
	})
	if r := h.do(t, "GET", "/late", nil, nil); r.StatusCode != http.StatusGatewayTimeout {
		t.Fatalf("late headers: %d", r.StatusCode)
	}
	if h.m.UpstreamErrors.Value("web", "timeout") != 1 {
		t.Fatal("header timeout not counted")
	}
	r := h.do(t, "GET", "/stream", nil, nil)
	if r.StatusCode != http.StatusOK || readAll(t, r) != strings.Repeat("chunk\n", 5) {
		t.Fatal("streaming body cut by the header deadline")
	}
}

func waitFor(t *testing.T, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatal("condition not reached")
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func TestClientDisconnectIsNotAnUpstreamError(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		<-r.Context().Done()
	}})
	ctx, cancel := context.WithTimeout(context.Background(), 150*time.Millisecond)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, "GET", h.url+"/hang", nil)
	if resp, err := client.Do(req); err == nil {
		_ = resp.Body.Close()
		t.Fatal("request did not time out on the client")
	}
	waitFor(t, func() bool { return h.m.ClientAborts.Value("web") == 1 })
	waitFor(t, func() bool { return strings.Contains(h.logs.String(), `"error_kind":"client_closed"`) })
	if h.m.UpstreamErrors.Value("web", "other") != 0 || h.m.UpstreamErrors.Value("web", "timeout") != 0 {
		t.Fatal("client disconnect counted as an upstream error")
	}
	if !strings.Contains(h.logs.String(), `"status":499`) {
		t.Fatalf("log status: %s", h.logs.String())
	}
}

func TestTruncatedClientBodyIsAClientError(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	c, err := net.Dial("tcp", h.addr)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := io.WriteString(c, "POST /new HTTP/1.1\r\nHost: a\r\nContent-Type: text/plain\r\nContent-Length: 1000\r\n\r\nonly ten b"); err != nil {
		t.Fatal(err)
	}
	_ = c.(*net.TCPConn).CloseWrite()
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatalf("no response: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusBadRequest || !resp.Close {
		t.Fatalf("truncated body answered %d %v", resp.StatusCode, resp.Header)
	}
	if h.m.Rejected.Value(reasonBodyRead) != 1 || h.m.UpstreamErrors.Value("web", "other") != 0 || h.m.UpstreamErrors.Value("web", "reset") != 0 {
		t.Fatal("truncated client body attributed to the upstream")
	}
}

func TestUpstreamAbortMidBodyIsRecorded(t *testing.T) {
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/octet-stream")
		w.WriteHeader(http.StatusOK)
		_, _ = io.WriteString(w, strings.Repeat("x", 4096))
		http.NewResponseController(w).Flush()
		panic(http.ErrAbortHandler)
	}})
	resp, err := client.Get(h.url + "/abort")
	if err == nil {
		_, err = io.ReadAll(resp.Body)
		_ = resp.Body.Close()
	}
	if err == nil {
		t.Fatal("aborted upstream body reached the client as complete")
	}
	waitFor(t, func() bool { return h.m.UpstreamErrors.Value("web", "aborted") == 1 })
	waitFor(t, func() bool { return strings.Contains(h.logs.String(), `"error_kind":"response_aborted"`) })
	if h.m.Inflight.Value() != 0 {
		t.Fatalf("inflight gauge leaked: %d", h.m.Inflight.Value())
	}
}

func TestDeniedRequestNamesTheDenyingClass(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	denied := 0
	for range 40 {
		r := h.do(t, "POST", "/p/Ab3dE5gH9jK1/comments", strings.NewReader("x"), nil)
		if r.StatusCode == http.StatusTooManyRequests {
			denied++
			if r.Header.Get("Retry-After") == "" {
				t.Fatal("429 without Retry-After")
			}
		}
	}
	if denied < 5 || h.m.RateLimited.Value("write") != uint64(denied) || h.m.RateLimited.Value("all") != 0 {
		t.Fatalf("denied %d, write %d, all %d", denied, h.m.RateLimited.Value("write"), h.m.RateLimited.Value("all"))
	}
}

func FuzzNormalizeAcceptEncoding(f *testing.F) {
	for _, s := range []string{"gzip, deflate, br, zstd", "*;q=0", "zstd;q=0.001, gzip;q=1.000", "x-gzip, gzip;q=0", ""} {
		f.Add(s)
	}
	f.Fuzz(func(t *testing.T, in string) {
		got := normalizeAcceptEncoding([]string{in})
		switch got {
		case "", "zstd", "gzip", "zstd, gzip":
		default:
			t.Fatalf("%q normalised to %q", in, got)
		}
		if len(in) > maxAcceptEncodingBytes && got != "" {
			t.Fatalf("oversized header honoured: %d bytes", len(in))
		}
		if got != "" && normalizeAcceptEncoding([]string{got}) != got {
			t.Fatalf("normalisation of %q is not stable", got)
		}
	})
}
