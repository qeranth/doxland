package trace

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestValidateEndpoint(t *testing.T) {
	ok := map[string]string{
		"https://otel.example:4318":       "https://otel.example:4318",
		"https://otel.example/otlp/":      "https://otel.example/otlp",
		"http://127.0.0.1:4318":           "http://127.0.0.1:4318",
		"http://[::1]:4318/":              "http://[::1]:4318",
		"https://collector.internal":      "https://collector.internal",
		"http://127.0.0.2:4318/base/path": "http://127.0.0.2:4318/base/path",
	}
	for in, want := range ok {
		u, err := ValidateEndpoint(in)
		if err != nil || u.String() != want {
			t.Errorf("%q: %v %v", in, u, err)
		}
	}
	for _, bad := range []string{
		"", "otel.example:4318", "ftp://otel.example", "http://otel.example:4318", "http://localhost:4318",
		"http://10.0.0.1:4318", "http://127.0.0.1", "https://user:pw@otel.example", "https://otel.example?x=1",
		"https://otel.example#f", "https://otel.example:0", "https://otel.example:70000", "https:///path", "https://otel.example?",
	} {
		if u, err := ValidateEndpoint(bad); err == nil {
			t.Errorf("%q accepted as %v", bad, u)
		}
	}
}

type collector struct {
	mu       sync.Mutex
	bodies   []otlpRequest
	status   int
	requests atomic.Int64
}

func (c *collector) handler(t *testing.T) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		c.requests.Add(1)
		if r.Method != http.MethodPost || r.URL.Path != "/base/v1/traces" || r.Header.Get("Content-Type") != "application/json" {
			t.Errorf("unexpected export request %s %s %q", r.Method, r.URL.Path, r.Header.Get("Content-Type"))
		}
		var body otlpRequest
		data, _ := io.ReadAll(r.Body)
		if err := json.Unmarshal(data, &body); err != nil {
			t.Errorf("export body is not JSON: %v", err)
		}
		c.mu.Lock()
		c.bodies = append(c.bodies, body)
		status := c.status
		c.mu.Unlock()
		if status != 0 {
			w.WriteHeader(status)
		}
	}
}

func (c *collector) spans() []otlpSpan {
	c.mu.Lock()
	defer c.mu.Unlock()
	var out []otlpSpan
	for _, b := range c.bodies {
		for _, rs := range b.ResourceSpans {
			for _, ss := range rs.ScopeSpans {
				out = append(out, ss.Spans...)
			}
		}
	}
	return out
}

type counters struct {
	dropped  atomic.Int64
	exported atomic.Int64
	failed   sync.Map
}

func (c *counters) metrics() ExportMetrics {
	return ExportMetrics{
		Dropped:  func(n int) { c.dropped.Add(int64(n)) },
		Exported: func(n int) { c.exported.Add(int64(n)) },
		Failed: func(kind string) {
			v, _ := c.failed.LoadOrStore(kind, new(atomic.Int64))
			v.(*atomic.Int64).Add(1)
		},
	}
}

func (c *counters) failures(kind string) int64 {
	v, ok := c.failed.Load(kind)
	if !ok {
		return 0
	}
	return v.(*atomic.Int64).Load()
}

func newTestExporter(t *testing.T, srv *httptest.Server, c *counters, batch, queue int, interval time.Duration) *Exporter {
	t.Helper()
	u, _ := url.Parse(srv.URL + "/base/")
	e, err := NewExporter(ExporterOptions{Endpoint: u, Service: "doxland-edge", BatchSize: batch, QueueSize: queue, Interval: interval, Timeout: time.Second, Metrics: c.metrics()})
	if err != nil {
		t.Fatal(err)
	}
	return e
}

func finished(sampled bool) Finished {
	start := time.Unix(1_800_000_000, 5)
	return Finished{
		Span:  Span{TraceID: newTraceID(), SpanID: newSpanID(), Sampled: sampled},
		Name:  "GET /api/v1/*",
		Start: start,
		End:   start.Add(1500 * time.Microsecond),
		Error: true,
		Attrs: []Attr{
			String("http.request.method", "GET"),
			String("http.route", "/api/v1/*"),
			Int("http.response.status_code", 502),
			String("url.path", "/api/v1/pastes/secret"),
			String("client.address", "203.0.113.9"),
		},
	}
}

func TestExporterPayloadAndAllowList(t *testing.T) {
	c := &collector{}
	srv := httptest.NewServer(c.handler(t))
	defer srv.Close()
	var m counters
	e := newTestExporter(t, srv, &m, 512, 2048, time.Hour)
	go e.Run()
	f := finished(true)
	f.Span.Parent = newSpanID()
	e.Enqueue(f)
	e.Enqueue(finished(false))
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	e.Shutdown(ctx)
	spans := c.spans()
	if len(spans) != 1 || m.exported.Load() != 1 || m.dropped.Load() != 0 {
		t.Fatalf("spans %d exported %d dropped %d", len(spans), m.exported.Load(), m.dropped.Load())
	}
	s := spans[0]
	if s.TraceID != f.Span.TraceID.String() || s.SpanID != f.Span.SpanID.String() || s.ParentSpanID != f.Span.Parent.String() {
		t.Fatalf("ids: %+v", s)
	}
	if s.Kind != spanKindServer || s.Status.Code != statusError || s.Start != "1800000000000000005" || s.End != "1800000000001500005" {
		t.Fatalf("span fields: %+v", s)
	}
	keys := map[string]otlpValue{}
	for _, a := range s.Attributes {
		keys[a.Key] = a.Value
	}
	if _, leak := keys["url.path"]; leak {
		t.Fatal("url.path exported")
	}
	if _, leak := keys["client.address"]; leak {
		t.Fatal("client.address exported")
	}
	if v := keys["http.response.status_code"]; v.IntValue == nil || *v.IntValue != "502" {
		t.Fatalf("status attribute %+v", v)
	}
	c.mu.Lock()
	res := c.bodies[0].ResourceSpans[0].Resource.Attributes
	c.mu.Unlock()
	if len(res) != 1 || res[0].Key != "service.name" || *res[0].Value.StringValue != "doxland-edge" {
		t.Fatalf("resource %+v", res)
	}
}

func TestExporterBatchesAndOverflow(t *testing.T) {
	c := &collector{}
	release := make(chan struct{})
	var blocked atomic.Bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if blocked.CompareAndSwap(false, true) {
			<-release
		}
		c.handler(t)(w, r)
	}))
	defer srv.Close()
	var m counters
	e := newTestExporter(t, srv, &m, 4, 8, time.Hour)
	for range 8 {
		e.Enqueue(finished(true))
	}
	for range 3 {
		e.Enqueue(finished(true))
	}
	if m.dropped.Load() != 3 {
		t.Fatalf("overflow dropped %d, want 3", m.dropped.Load())
	}
	go e.Run()
	close(release)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	e.Shutdown(ctx)
	if m.exported.Load() != 8 || len(c.spans()) != 8 {
		t.Fatalf("exported %d (%d spans)", m.exported.Load(), len(c.spans()))
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, b := range c.bodies {
		if n := len(b.ResourceSpans[0].ScopeSpans[0].Spans); n > 4 {
			t.Fatalf("batch of %d spans", n)
		}
	}
}

func TestExporterFlushesFullBatchBeforeInterval(t *testing.T) {
	c := &collector{}
	srv := httptest.NewServer(c.handler(t))
	defer srv.Close()
	var m counters
	e := newTestExporter(t, srv, &m, 2, 16, time.Hour)
	go e.Run()
	defer e.Shutdown(context.Background())
	e.Enqueue(finished(true))
	e.Enqueue(finished(true))
	deadline := time.Now().Add(3 * time.Second)
	for m.exported.Load() < 2 {
		if time.Now().After(deadline) {
			t.Fatal("a full batch was not sent before the interval")
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func TestExporterFailuresAreCountedAndDropped(t *testing.T) {
	c := &collector{status: http.StatusServiceUnavailable}
	srv := httptest.NewServer(c.handler(t))
	var m counters
	e := newTestExporter(t, srv, &m, 512, 16, time.Hour)
	e.Enqueue(finished(true))
	e.Enqueue(finished(true))
	go e.Run()
	e.Shutdown(context.Background())
	if m.failures("status_5xx") != 1 || m.dropped.Load() != 2 || m.exported.Load() != 0 {
		t.Fatalf("5xx: failures %d dropped %d exported %d", m.failures("status_5xx"), m.dropped.Load(), m.exported.Load())
	}
	srv.Close()
	var m2 counters
	e2 := newTestExporter(t, srv, &m2, 512, 16, time.Hour)
	e2.Enqueue(finished(true))
	go e2.Run()
	e2.Shutdown(context.Background())
	if m2.failures("connect") != 1 || m2.dropped.Load() != 1 {
		t.Fatalf("dead collector: connect %d dropped %d", m2.failures("connect"), m2.dropped.Load())
	}
}

func TestExporterTimeoutAndRedirects(t *testing.T) {
	block := make(chan struct{})
	slow := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-block:
		case <-r.Context().Done():
		}
	}))
	defer slow.Close()
	defer close(block)
	var m counters
	u, _ := url.Parse(slow.URL)
	e, err := NewExporter(ExporterOptions{Endpoint: u, Service: "doxland-edge", Timeout: 100 * time.Millisecond, Interval: time.Hour, Metrics: m.metrics()})
	if err != nil {
		t.Fatal(err)
	}
	e.Enqueue(finished(true))
	go e.Run()
	e.Shutdown(context.Background())
	if m.failures("timeout") != 1 {
		t.Fatal("slow collector not counted as a timeout")
	}

	var followed atomic.Bool
	target := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { followed.Store(true) }))
	defer target.Close()
	redirect := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, target.URL+"/v1/traces", http.StatusTemporaryRedirect)
	}))
	defer redirect.Close()
	var m2 counters
	u2, _ := url.Parse(redirect.URL)
	e2, _ := NewExporter(ExporterOptions{Endpoint: u2, Service: "doxland-edge", Interval: time.Hour, Metrics: m2.metrics()})
	e2.Enqueue(finished(true))
	go e2.Run()
	e2.Shutdown(context.Background())
	if followed.Load() || m2.failures("status_3xx") != 1 {
		t.Fatal("exporter followed a redirect")
	}
}

func TestExporterShutdownWithExpiredContextDrops(t *testing.T) {
	c := &collector{}
	srv := httptest.NewServer(c.handler(t))
	defer srv.Close()
	var m counters
	e := newTestExporter(t, srv, &m, 512, 16, time.Hour)
	go e.Run()
	time.Sleep(10 * time.Millisecond)
	e.Enqueue(finished(true))
	ctx, cancel := context.WithCancel(context.Background())
	e.once.Do(func() { close(e.stop) })
	<-e.done
	cancel()
	e.drain(ctx)
	if m.dropped.Load() != 1 || c.requests.Load() != 0 {
		t.Fatalf("expired shutdown: dropped %d requests %d", m.dropped.Load(), c.requests.Load())
	}
	e.Shutdown(context.Background())
	var nilExporter *Exporter
	nilExporter.Enqueue(finished(true))
	nilExporter.Shutdown(context.Background())
}

func TestNewExporterRejectsBadEndpoint(t *testing.T) {
	if _, err := NewExporter(ExporterOptions{}); err == nil {
		t.Fatal("nil endpoint accepted")
	}
	u, _ := url.Parse("http://10.1.2.3:4318")
	if _, err := NewExporter(ExporterOptions{Endpoint: u}); err == nil || !strings.Contains(err.Error(), "loopback") {
		t.Fatalf("non-loopback http accepted: %v", err)
	}
}
