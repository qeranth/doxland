package trace

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"sync"
	"time"
)

const (
	DefaultBatchSize = 512
	DefaultQueueSize = 2048
	DefaultInterval  = 5 * time.Second
	DefaultTimeout   = 10 * time.Second
	maxResponseBytes = 64 << 10
	spanKindServer   = 2
	statusError      = 2
)

type Attr struct {
	Key   string
	Str   string
	Int   int64
	IsInt bool
}

var allowedAttrs = map[string]bool{
	"http.request.method":       true,
	"http.route":                true,
	"http.response.status_code": true,
	"doxland.listener":          true,
	"doxland.actor":             true,
	"doxland.job":               true,
	"error.type":                true,
}

func String(key, value string) Attr { return Attr{Key: key, Str: value} }

func Int(key string, value int64) Attr { return Attr{Key: key, Int: value, IsInt: true} }

type Finished struct {
	Span  Span
	Name  string
	Start time.Time
	End   time.Time
	Error bool
	Attrs []Attr
}

type ExportMetrics struct {
	Dropped  func(n int)
	Exported func(n int)
	Failed   func(kind string)
}

type ExporterOptions struct {
	Endpoint  *url.URL
	Service   string
	BatchSize int
	QueueSize int
	Interval  time.Duration
	Timeout   time.Duration
	Transport http.RoundTripper
	Metrics   ExportMetrics
}

type Exporter struct {
	target   string
	service  string
	batch    int
	interval time.Duration
	timeout  time.Duration
	client   *http.Client
	queue    chan Finished
	full     chan struct{}
	stop     chan struct{}
	done     chan struct{}
	once     sync.Once
	metrics  ExportMetrics
}

var ErrEndpoint = errors.New("OTLP endpoint must be an https URL, or http to a loopback address, without credentials, query or fragment")

func ValidateEndpoint(raw string) (*url.URL, error) {
	u, err := url.Parse(raw)
	if err != nil || u.User != nil || u.RawQuery != "" || u.ForceQuery || u.Fragment != "" || u.Opaque != "" || u.Host == "" {
		return nil, ErrEndpoint
	}
	switch u.Scheme {
	case "https":
	case "http":
		host := u.Hostname()
		ip := net.ParseIP(host)
		if ip == nil || !ip.IsLoopback() || u.Port() == "" {
			return nil, ErrEndpoint
		}
	default:
		return nil, ErrEndpoint
	}
	if p := u.Port(); p != "" {
		n, err := strconv.Atoi(p)
		if err != nil || n < 1 || n > 65535 {
			return nil, ErrEndpoint
		}
	}
	for len(u.Path) > 0 && u.Path[len(u.Path)-1] == '/' {
		u.Path = u.Path[:len(u.Path)-1]
	}
	u.RawPath = ""
	return &url.URL{Scheme: u.Scheme, Host: u.Host, Path: u.Path}, nil
}

func NewExporter(o ExporterOptions) (*Exporter, error) {
	if o.Endpoint == nil {
		return nil, ErrEndpoint
	}
	endpoint, err := ValidateEndpoint(o.Endpoint.String())
	if err != nil {
		return nil, err
	}
	e := &Exporter{
		target:   endpoint.String() + "/v1/traces",
		service:  o.Service,
		batch:    o.BatchSize,
		interval: o.Interval,
		timeout:  o.Timeout,
		metrics:  o.Metrics,
		stop:     make(chan struct{}),
		done:     make(chan struct{}),
		full:     make(chan struct{}, 1),
	}
	if e.batch <= 0 || e.batch > DefaultBatchSize {
		e.batch = DefaultBatchSize
	}
	queue := o.QueueSize
	if queue <= 0 || queue > DefaultQueueSize {
		queue = DefaultQueueSize
	}
	e.queue = make(chan Finished, queue)
	if e.interval <= 0 {
		e.interval = DefaultInterval
	}
	if e.timeout <= 0 {
		e.timeout = DefaultTimeout
	}
	if e.metrics.Dropped == nil {
		e.metrics.Dropped = func(int) {}
	}
	if e.metrics.Exported == nil {
		e.metrics.Exported = func(int) {}
	}
	if e.metrics.Failed == nil {
		e.metrics.Failed = func(string) {}
	}
	transport := o.Transport
	if transport == nil {
		transport = &http.Transport{
			Proxy:                  nil,
			DialContext:            (&net.Dialer{Timeout: 2 * time.Second, KeepAlive: 30 * time.Second}).DialContext,
			TLSHandshakeTimeout:    5 * time.Second,
			ResponseHeaderTimeout:  e.timeout,
			MaxIdleConns:           2,
			IdleConnTimeout:        60 * time.Second,
			MaxResponseHeaderBytes: 16 << 10,
			ForceAttemptHTTP2:      true,
		}
	}
	e.client = &http.Client{
		Transport: transport,
		Timeout:   e.timeout,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	return e, nil
}

func (e *Exporter) Enqueue(f Finished) {
	if e == nil || !f.Span.Sampled {
		return
	}
	select {
	case e.queue <- f:
	default:
		e.metrics.Dropped(1)
		return
	}
	if len(e.queue) >= e.batch {
		select {
		case e.full <- struct{}{}:
		default:
		}
	}
}

func (e *Exporter) Run() {
	defer close(e.done)
	ticker := time.NewTicker(e.interval)
	defer ticker.Stop()
	for {
		select {
		case <-e.stop:
			return
		case <-ticker.C:
			e.drain(context.Background())
		case <-e.full:
			e.drain(context.Background())
		}
	}
}

func (e *Exporter) Shutdown(ctx context.Context) {
	if e == nil {
		return
	}
	e.once.Do(func() { close(e.stop) })
	select {
	case <-e.done:
	case <-ctx.Done():
		return
	}
	e.drain(ctx)
}

func (e *Exporter) drain(ctx context.Context) {
	for {
		batch := e.take()
		if len(batch) == 0 {
			return
		}
		if ctx.Err() != nil {
			e.metrics.Dropped(len(batch))
			continue
		}
		e.send(ctx, batch)
	}
}

func (e *Exporter) take() []Finished {
	batch := make([]Finished, 0, min(len(e.queue), e.batch))
	for len(batch) < e.batch {
		select {
		case f := <-e.queue:
			batch = append(batch, f)
		default:
			return batch
		}
	}
	return batch
}

func (e *Exporter) send(ctx context.Context, batch []Finished) {
	body, err := json.Marshal(e.payload(batch))
	if err != nil {
		e.metrics.Failed("encode")
		e.metrics.Dropped(len(batch))
		return
	}
	cctx, cancel := context.WithTimeout(ctx, e.timeout)
	defer cancel()
	req, err := http.NewRequestWithContext(cctx, http.MethodPost, e.target, bytes.NewReader(body))
	if err != nil {
		e.metrics.Failed("request")
		e.metrics.Dropped(len(batch))
		return
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("User-Agent", e.service)
	resp, err := e.client.Do(req)
	if err != nil {
		e.metrics.Failed(transportKind(err))
		e.metrics.Dropped(len(batch))
		return
	}
	_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, maxResponseBytes))
	_ = resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		e.metrics.Failed("status_" + strconv.Itoa(resp.StatusCode/100) + "xx")
		e.metrics.Dropped(len(batch))
		return
	}
	e.metrics.Exported(len(batch))
}

func transportKind(err error) string {
	var ne net.Error
	switch {
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, context.Canceled):
		return "canceled"
	}
	var op *net.OpError
	if errors.As(err, &op) && op.Op == "dial" {
		return "connect"
	}
	return "transport"
}

type otlpValue struct {
	StringValue *string `json:"stringValue,omitempty"`
	IntValue    *string `json:"intValue,omitempty"`
}

type otlpAttr struct {
	Key   string    `json:"key"`
	Value otlpValue `json:"value"`
}

type otlpStatus struct {
	Code int `json:"code,omitempty"`
}

type otlpSpan struct {
	TraceID      string     `json:"traceId"`
	SpanID       string     `json:"spanId"`
	ParentSpanID string     `json:"parentSpanId,omitempty"`
	Name         string     `json:"name"`
	Kind         int        `json:"kind"`
	Start        string     `json:"startTimeUnixNano"`
	End          string     `json:"endTimeUnixNano"`
	Attributes   []otlpAttr `json:"attributes,omitempty"`
	Status       otlpStatus `json:"status"`
}

type otlpScope struct {
	Name string `json:"name"`
}

type otlpScopeSpans struct {
	Scope otlpScope  `json:"scope"`
	Spans []otlpSpan `json:"spans"`
}

type otlpResource struct {
	Attributes []otlpAttr `json:"attributes"`
}

type otlpResourceSpans struct {
	Resource   otlpResource     `json:"resource"`
	ScopeSpans []otlpScopeSpans `json:"scopeSpans"`
}

type otlpRequest struct {
	ResourceSpans []otlpResourceSpans `json:"resourceSpans"`
}

func encodeAttr(a Attr) otlpAttr {
	if a.IsInt {
		v := strconv.FormatInt(a.Int, 10)
		return otlpAttr{Key: a.Key, Value: otlpValue{IntValue: &v}}
	}
	v := a.Str
	return otlpAttr{Key: a.Key, Value: otlpValue{StringValue: &v}}
}

func (e *Exporter) payload(batch []Finished) otlpRequest {
	spans := make([]otlpSpan, 0, len(batch))
	for _, f := range batch {
		s := otlpSpan{
			TraceID: f.Span.TraceID.String(),
			SpanID:  f.Span.SpanID.String(),
			Name:    f.Name,
			Kind:    spanKindServer,
			Start:   strconv.FormatInt(f.Start.UnixNano(), 10),
			End:     strconv.FormatInt(f.End.UnixNano(), 10),
		}
		if !f.Span.Parent.IsZero() {
			s.ParentSpanID = f.Span.Parent.String()
		}
		for _, a := range f.Attrs {
			if allowedAttrs[a.Key] {
				s.Attributes = append(s.Attributes, encodeAttr(a))
			}
		}
		if f.Error {
			s.Status.Code = statusError
		}
		spans = append(spans, s)
	}
	return otlpRequest{ResourceSpans: []otlpResourceSpans{{
		Resource:   otlpResource{Attributes: []otlpAttr{encodeAttr(String("service.name", e.service))}},
		ScopeSpans: []otlpScopeSpans{{Scope: otlpScope{Name: e.service}, Spans: spans}},
	}}}
}
