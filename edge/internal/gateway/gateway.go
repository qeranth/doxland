package gateway

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"strconv"
	"strings"
	"sync"
	"time"

	"doxland/edge/internal/clientip"
	"doxland/edge/internal/config"
	"doxland/edge/internal/framing"
	"doxland/edge/internal/metrics"
	"doxland/edge/internal/ratelimit"
	"doxland/edge/internal/trace"
)

const (
	upstreamTimeout    = 60 * time.Second
	coreWriteTimeout   = 30 * time.Second
	readyTimeout       = 2 * time.Second
	dialTimeout        = 2 * time.Second
	statusClientClosed = 499
	listenerName       = "public"
	originClearnet     = "clearnet"
	originOnion        = "onion"
	onionPort          = "80"
)

var (
	classAll    = newClass("all", 3000, time.Minute, 200)
	classWrite  = newClass("write", 300, time.Minute, 30)
	classRaw    = newClass("raw", 1200, time.Minute, 100)
	classAPI    = newClass("api", 1200, time.Minute, 60)
	classFeed   = newClass("feed", 60, time.Minute, 20)
	classEmbed  = newClass("embed", 600, time.Minute, 60)
	classQR     = newClass("qr", 60, time.Minute, 20)
	classTg     = newClass("tg", 600, time.Minute, 100)
	classOG     = newClass("og", 60, time.Minute, 20)
	classUpload = newClass("upload", 2400, time.Hour, 200)
	classPhoto  = newClass("photo", 1200, time.Minute, 200)
	classDM     = newClass("dm", 600, time.Minute, 120)
)

var routeBuckets = []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2.5, 10, 60}

var clientFaults = map[string]bool{"client_closed": true, "client_write": true, "client_timeout": true}

type Limiter interface {
	Allow(ctx context.Context, classes []ratelimit.Class, subject string) ratelimit.Decision
}

type Metrics struct {
	Requests         *metrics.CounterVec
	RouteRequests    *metrics.CounterVec
	EmbedFraming     *metrics.CounterVec
	SharedCacheFixes *metrics.CounterVec
	Duration         *metrics.HistogramVec
	RouteDuration    *metrics.HistogramVec
	Compression      *metrics.CounterVec
	CompressErrors   *metrics.CounterVec
	CompressAborts   *metrics.CounterVec
	OGFallback       *metrics.CounterVec
	MediaRefused     *metrics.CounterVec
	ReadyProbes      *metrics.CounterVec
	LiveStreams      *metrics.Gauge
	EventStreams     *metrics.Gauge
	RateLimited      *metrics.CounterVec
	Rejected         *metrics.CounterVec
	UpstreamErrors   *metrics.CounterVec
	ClientAborts     *metrics.CounterVec
	Inflight         *metrics.Gauge
	FallbackActive   *metrics.Gauge
	RateLimitErrors  *metrics.CounterVec
	SpansDropped     *metrics.CounterVec
	SpansExported    *metrics.CounterVec
	SpanExportErrors *metrics.CounterVec
	NavCache         *metrics.CounterVec
	NavCacheBytes    *metrics.Gauge
	Precompressed    *metrics.CounterVec
	OriginRequests   *metrics.CounterVec
}

func NewMetrics(r *metrics.Registry) *Metrics {
	return &Metrics{
		Requests:         r.NewCounterVec("doxland_edge_requests_total", "Requests answered by the edge.", "upstream", "method", "status_class"),
		RouteRequests:    r.NewCounterVec("doxland_edge_route_requests_total", "Requests answered by the edge per route template.", "route", "status_class"),
		EmbedFraming:     r.NewCounterVec("doxland_edge_embed_framing_total", "Embed responses by whether the upstream policy allowed third-party framing.", "result"),
		SharedCacheFixes: r.NewCounterVec("doxland_edge_shared_cache_fixes_total", "Upstream responses setting a cookie whose cache policy the edge made private.", "upstream"),
		Duration:         r.NewHistogramVec("doxland_edge_request_duration_seconds", "Request duration at the edge.", []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2.5, 5, 10, 30, 60}, "upstream"),
		RouteDuration:    r.NewHistogramVec("doxland_edge_route_duration_seconds", "Request duration at the edge per route template.", routeBuckets, "route"),
		Compression:      r.NewCounterVec("doxland_edge_compression_total", "Compressible responses by coding, content class and reason.", "coding", "class", "reason"),
		CompressErrors:   r.NewCounterVec("doxland_edge_compression_errors_total", "Encoder failures by coding (the encoder itself failed, not the client).", "coding"),
		CompressAborts:   r.NewCounterVec("doxland_edge_compression_aborts_total", "Compressed answers cut short because the client stopped reading, by coding.", "coding"),
		OGFallback:       r.NewCounterVec("doxland_edge_og_fallback_total", "Preview card requests answered with the edge's default card because cards failed.", "kind"),
		MediaRefused:     r.NewCounterVec("doxland_edge_media_refused_total", "Photo responses from core refused by the edge, by reason.", "reason"),
		ReadyProbes:      r.NewCounterVec("doxland_edge_ready_probes_total", "Readiness probes of web and core by outcome.", "outcome"),
		LiveStreams:      r.NewGauge("doxland_edge_live_streams", "Message live streams open through the edge."),
		EventStreams:     r.NewGauge("doxland_edge_event_streams", "Event streams of /api/v1/events open through the edge."),
		RateLimited:      r.NewCounterVec("doxland_edge_rate_limited_total", "Requests refused by the edge rate limiter.", "class"),
		Rejected:         r.NewCounterVec("doxland_edge_rejected_total", "Requests or connections refused before routing.", "reason"),
		UpstreamErrors:   r.NewCounterVec("doxland_edge_upstream_errors_total", "Failed upstream round trips.", "upstream", "kind"),
		ClientAborts:     r.NewCounterVec("doxland_edge_client_aborts_total", "Requests the client abandoned before the answer was complete.", "upstream"),
		Inflight:         r.NewGauge("doxland_edge_inflight", "Requests in flight."),
		FallbackActive:   r.NewGauge("doxland_edge_ratelimit_fallback_active", "1 while the in-process rate limiter replaces Valkey."),
		RateLimitErrors:  r.NewCounterVec("doxland_edge_ratelimit_errors_total", "Failed Valkey rate-limit calls by stable error kind.", "kind"),
		SpansDropped:     r.NewCounterVec("doxland_edge_trace_spans_dropped_total", "Sampled spans dropped because the export queue was full or the export failed."),
		SpansExported:    r.NewCounterVec("doxland_edge_trace_spans_exported_total", "Sampled spans accepted by the OTLP collector."),
		SpanExportErrors: r.NewCounterVec("doxland_edge_trace_export_errors_total", "Failed OTLP export requests by stable error kind.", "kind"),
		NavCache:         r.NewCounterVec("doxland_edge_nav_cache_total", "Fragment requests and the micro-cache by result.", "result"),
		NavCacheBytes:    r.NewGauge("doxland_edge_nav_cache_bytes", "Bytes held by the fragment micro-cache."),
		Precompressed:    r.NewCounterVec("doxland_edge_precompressed_total", "Brotli asset siblings by whether web had one.", "result"),
		OriginRequests:   r.NewCounterVec("doxland_edge_origin_requests_total", "Requests answered by the edge per origin (clearnet or onion).", "origin"),
	}
}

func (m *Metrics) ExportMetrics() trace.ExportMetrics {
	return trace.ExportMetrics{
		Dropped:  func(n int) { m.SpansDropped.Add(uint64(max(n, 0))) },
		Exported: func(n int) { m.SpansExported.Add(uint64(max(n, 0))) },
		Failed:   func(kind string) { m.SpanExportErrors.Inc(kind) },
	}
}

type Options struct {
	Config                *config.Config
	Resolver              *clientip.Resolver
	Limiter               Limiter
	Metrics               *Metrics
	Logger                *slog.Logger
	Tracer                *trace.Tracer
	Exporter              *trace.Exporter
	UpstreamTimeout       time.Duration
	ResponseHeaderTimeout time.Duration
	CoreWriteTimeout      time.Duration
}

type origin struct {
	name   string
	host   string
	port   string
	scheme string
	hsts   bool
	onion  bool
}

type Gateway struct {
	cfg              *config.Config
	clear            *origin
	onion            *origin
	ips              *clientip.Resolver
	limiter          Limiter
	m                *Metrics
	log              *slog.Logger
	tracer           *trace.Tracer
	exporter         *trace.Exporter
	web              *httputil.ReverseProxy
	core             *httputil.ReverseProxy
	tg               *httputil.ReverseProxy
	cards            *httputil.ReverseProxy
	probe            *http.Client
	streams          *streams
	eventStreams     *streams
	streamCtx        context.Context
	stopStreams      context.CancelFunc
	upstreamTimeout  time.Duration
	headerTimeout    time.Duration
	coreWriteTimeout time.Duration
	nav              *navCache
	refusals         *refusalLog
}

type requestState struct {
	origin       *origin
	target       string
	fragment     bool
	requestID    string
	ipHash       string
	method       string
	route        string
	rt           route
	path         string
	upstream     string
	clientIP     string
	proto        string
	errKind      string
	status       int
	span         trace.Span
	start        time.Time
	deadline     time.Time
	encoding     string
	noCompress   bool
	navKey       string
	navTTL       int
	sibling      bool
	limited      bool
	limit        ratelimit.Decision
	refusedClass string
	body         *bodyReader
	writer       *http.ResponseController
}

type stateKey struct{}

func stateFrom(ctx context.Context) *requestState {
	s, _ := ctx.Value(stateKey{}).(*requestState)
	return s
}

func New(o Options) *Gateway {
	g := &Gateway{
		cfg:              o.Config,
		ips:              o.Resolver,
		limiter:          o.Limiter,
		m:                o.Metrics,
		log:              o.Logger,
		tracer:           o.Tracer,
		exporter:         o.Exporter,
		upstreamTimeout:  o.UpstreamTimeout,
		headerTimeout:    o.ResponseHeaderTimeout,
		coreWriteTimeout: o.CoreWriteTimeout,
		clear: &origin{name: originClearnet, host: o.Config.PublicHost, port: o.Config.PublicPort, scheme: o.Config.PublicScheme,
			hsts: o.Config.HSTS},
	}
	if o.Config.OnionHost != "" {
		g.onion = &origin{name: originOnion, host: o.Config.OnionHost, port: onionPort, scheme: "http", onion: true}
	}
	if g.upstreamTimeout <= 0 {
		g.upstreamTimeout = upstreamTimeout
	}
	if g.coreWriteTimeout <= 0 {
		g.coreWriteTimeout = coreWriteTimeout
	}
	g.nav = newNavCache(o.Config.NavCacheBytes, o.Config.NavCacheEntries, time.Now,
		func(result string) { g.m.NavCache.Inc(result) }, g.m.NavCacheBytes.Set)
	g.streams = newStreams(maxStreamsPerSubject)
	g.refusals = newRefusalLog()
	g.eventStreams = newStreams(maxEventStreams)
	g.streamCtx, g.stopStreams = context.WithCancel(context.Background())
	g.web = g.newProxy(upstreamWeb, o.Config.WebUpstream)
	g.core = g.newProxy(upstreamCore, o.Config.CoreUpstream)
	if o.Config.TgUpstream != nil {
		g.tg = g.newProxy(upstreamTg, o.Config.TgUpstream)
	}
	if o.Config.CardsUpstream != nil {
		g.cards = g.newProxy(upstreamCards, o.Config.CardsUpstream)
	}
	g.probe = &http.Client{
		Timeout:   readyTimeout,
		Transport: newTransport(readyTimeout),
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	return g
}

var loopbackV4 = netip.MustParsePrefix("127.0.0.0/8")

type recorder struct {
	http.ResponseWriter
	status   int
	bytes    int64
	writeErr error
}

func (r *recorder) WriteHeader(code int) {
	if r.status == 0 && code >= http.StatusOK {
		r.status = code
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *recorder) Write(b []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK
	}
	n, err := r.ResponseWriter.Write(b)
	r.bytes += int64(n)
	if err != nil && r.writeErr == nil {
		r.writeErr = err
	}
	return n, err
}

func (r *recorder) Flush() {
	if err := http.NewResponseController(r.ResponseWriter).Flush(); err != nil && r.writeErr == nil {
		r.writeErr = err
	}
}

func (r *recorder) Unwrap() http.ResponseWriter {
	return r.ResponseWriter
}

func (g *Gateway) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	start := time.Now()
	g.m.Inflight.Add(1)
	rec := &recorder{ResponseWriter: w}
	st := &requestState{origin: g.clear, method: methodLabel(r.Method), route: "-", upstream: "edge", start: start}
	defer func() {
		p := recover()
		if p != nil {
			g.aborted(r, rec, st, p)
		}
		g.finish(rec, r, st, start)
		if p != nil {
			panic(p)
		}
	}()

	if len(r.TransferEncoding) > 0 {
		w.Header().Set("Connection", "close")
	}
	peer, ok := clientip.Peer(r.RemoteAddr)
	if !ok {
		st.requestID = newRequestID()
		st.span = g.tracer.Start(r.Header, false)
		g.m.Rejected.Inc(reasonPeer)
		w.Header().Set("Connection", "close")
		g.text(rec, r, http.StatusBadRequest, "bad request\n")
		return
	}
	trustedPeer := g.ips.Trusted(peer)
	innerPeer := g.ips.InnerTrusted(peer)
	st.requestID = requestID(r.Header, innerPeer)
	st.span = g.tracer.Start(r.Header, innerPeer)
	st.origin = g.originOf(r.Host)
	client, admitted := g.client(peer, innerPeer, st.origin.onion, r.Header.Values("X-Forwarded-For"))
	st.clientIP = clientip.Canonical(client)
	st.ipHash = g.ips.Hash(client)
	st.proto = st.origin.scheme
	if trustedPeer && !st.origin.onion {
		if vs := r.Header.Values("X-Forwarded-Proto"); len(vs) == 1 && (vs[0] == "http" || vs[0] == "https") {
			st.proto = vs[0]
		}
	}
	r = r.WithContext(context.WithValue(r.Context(), stateKey{}, st))

	if framing.IsRejection(r) {
		w.Header().Set("Connection", "close")
		g.text(rec, r, http.StatusBadRequest, "bad request\n")
		return
	}
	if !admitted {
		g.m.Rejected.Inc(reasonOnionClient)
		w.Header().Set("Connection", "close")
		g.text(rec, r, http.StatusBadRequest, "bad request\n")
		return
	}
	path, reason := validateRequest(r)
	if reason != "" {
		g.m.Rejected.Inc(reason)
		w.Header().Set("Connection", "close")
		g.text(rec, r, http.StatusBadRequest, "bad request\n")
		return
	}
	st.target = r.RequestURI
	rt := classify(path)
	if rt.api {
		rt = g.routeAPI(r, rt, path)
	}
	st.route, st.rt, st.path = rt.label, rt, path
	if rt.kind == routeTg && (g.tg == nil || r.Method != http.MethodPost) || rt.kind == routeCards && g.cards == nil {
		g.text(rec, r, http.StatusNotFound, "not found\n")
		return
	}
	if rt.api && !g.allow(rec, r, rt, st.ipHash) {
		return
	}
	if rt.kind == routeAPIOff {
		g.refuse(rec, r, http.StatusNotFound, "not_found", "not found")
		return
	}
	if !rt.allows(r.Method) {
		g.m.Rejected.Inc(reasonMethod)
		rec.Header().Set("Allow", rt.allowHeader())
		g.refuse(rec, r, http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed")
		return
	}
	if rt.events && !validEventToken(r.Header.Values("Authorization")) {
		g.m.Rejected.Inc(reasonBearer)
		rec.Header().Set("Www-Authenticate", "Bearer")
		g.refuse(rec, r, http.StatusUnauthorized, "unauthorized", "a valid event token is required")
		return
	}
	if rt.bearer && !validBearer(r.Header.Values("Authorization")) {
		g.m.Rejected.Inc(reasonBearer)
		rec.Header().Set("Www-Authenticate", "Bearer")
		g.refuse(rec, r, http.StatusUnauthorized, "unauthorized", "a valid token is required")
		return
	}
	if rt.chunk && r.Method == http.MethodPut && !validContentRange(r.Header.Values("Content-Range"), r.ContentLength) {
		g.m.Rejected.Inc(reasonRange)
		g.refuse(rec, r, http.StatusBadRequest, "bad_request", "a valid content range is required")
		return
	}
	if g.navHit(rec, r, rt, st) {
		return
	}
	if !rt.api && !g.allow(rec, r, rt, st.ipHash) {
		return
	}
	switch rt.kind {
	case routeHealth:
		g.health(rec, r)
	case routeReady:
		g.ready(rec, r, peer)
	case routeHidden:
		g.text(rec, r, http.StatusNotFound, "not found\n")
	case routeCore:
		st.upstream = "core"
		if rt.stream {
			g.stream(rec, r, g.core, rt)
			return
		}
		g.forward(rec, r, g.core, rt)
	case routeTg:
		st.upstream = "tg"
		g.forward(rec, r, g.tg, rt)
	case routeCards:
		st.upstream = "cards"
		g.forward(rec, r, g.cards, rt)
	default:
		st.upstream = "web"
		g.forward(rec, r, g.web, rt)
	}
}

func (g *Gateway) originOf(host string) *origin {
	if g.onion != nil && strings.TrimSuffix(strings.ToLower(host), ":"+onionPort) == g.onion.host {
		return g.onion
	}
	return g.clear
}

func (g *Gateway) client(peer netip.Addr, innerPeer, onion bool, forwardedFor []string) (netip.Addr, bool) {
	if !onion {
		client := g.ips.Resolve(peer, forwardedFor)
		return client, !clientip.Circuit(client)
	}
	if !innerPeer || len(forwardedFor) != 1 || strings.Contains(forwardedFor[0], ",") {
		return peer, false
	}
	a, err := netip.ParseAddr(forwardedFor[0])
	if err != nil || !clientip.Circuit(a) {
		return peer, false
	}
	return a, true
}

func (g *Gateway) aborted(r *http.Request, rec *recorder, st *requestState, p any) {
	switch {
	case p != http.ErrAbortHandler:
		st.errKind = "panic"
		return
	case rec.writeErr != nil && isTimeout(rec.writeErr):
		st.errKind = "client_timeout"
	case r.Context().Err() != nil:
		st.errKind = "client_closed"
	case rec.writeErr != nil:
		st.errKind = "client_write"
	default:
		st.errKind = "response_aborted"
		if st.upstream != "edge" {
			g.m.UpstreamErrors.Inc(st.upstream, "aborted")
		}
		return
	}
	if st.upstream != "edge" {
		g.m.ClientAborts.Inc(st.upstream)
	}
}

func (g *Gateway) allow(w http.ResponseWriter, r *http.Request, rt route, ipHash string) bool {
	d := g.limiter.Allow(r.Context(), rt.classes(r.Method), ipHash)
	if st := stateFrom(r.Context()); st != nil {
		st.limit, st.limited = d, true
	}
	if d.Allowed {
		return true
	}
	g.m.RateLimited.Inc(d.Class)
	if st := stateFrom(r.Context()); st != nil {
		st.refusedClass = d.Class
	}
	w.Header().Set("Retry-After", strconv.FormatInt(d.RetryAfterSeconds(), 10))
	g.refuse(w, r, http.StatusTooManyRequests, "rate_limited", "too many requests")
	return false
}

func (g *Gateway) prepare(w http.ResponseWriter, r *http.Request, rt route) (*requestState, bool) {
	limit := rt.bodyLimit(r.Method)
	if r.ContentLength > limit {
		g.m.Rejected.Inc(reasonBody)
		w.Header().Set("Connection", "close")
		g.refuse(w, r, http.StatusRequestEntityTooLarge, "payload_too_large", "payload too large")
		return nil, false
	}
	st := stateFrom(r.Context())
	st.deadline = time.Now().Add(rt.budget(r.Method))
	if rt.passesEncoding(r.Method) {
		st.encoding = normalizeAcceptEncoding(r.Header.Values("Accept-Encoding"))
	}
	st.body = &bodyReader{ReadCloser: http.MaxBytesReader(w, r.Body, limit)}
	st.writer = http.NewResponseController(w)
	r.Body = st.body
	return st, true
}

func (g *Gateway) forward(w http.ResponseWriter, r *http.Request, proxy *httputil.ReverseProxy, rt route) {
	st, ok := g.prepare(w, r, rt)
	if !ok {
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), g.upstreamTimeout)
	defer cancel()
	r = r.WithContext(ctx)
	coding := chooseCoding(r.Header.Values("Accept-Encoding"))
	if precompressible(r, rt, coding) {
		st.sibling = true
		r.URL.Path, r.URL.RawPath = st.path+siblingSuffix, ""
	}
	var out http.ResponseWriter = w
	var capture *navCapture
	if st.navKey != "" {
		capture = &navCapture{ResponseWriter: w, st: st}
		out = capture
	}
	c := &compressor{
		ResponseWriter: out,
		m:              g.m,
		st:             st,
		eligible:       rt.kind != routeTg && rt.kind != routeCards && !rt.raw && !rt.download && !rt.identity,
		coding:         coding,
		head:           r.Method == http.MethodHead,
	}
	if capture != nil {
		c.observe = capture.observe
	}
	defer c.finish()
	proxy.ServeHTTP(c, r)
	c.finish()
	if capture != nil && st.errKind == "" {
		if e := capture.entry(time.Now()); e != nil && g.nav.put(e) {
			g.m.NavCache.Inc(navResultStore)
		}
	}
}

func (g *Gateway) navHit(w http.ResponseWriter, r *http.Request, rt route, st *requestState) bool {
	if _, nav := navPurpose(r.Header); !nav {
		return false
	}
	st.fragment = true
	key, ok := g.navKey(r, rt, chooseCoding(r.Header.Values("Accept-Encoding")))
	if !ok || g.nav == nil {
		g.m.NavCache.Inc(navResultBypass)
		return false
	}
	if e := g.nav.get(key); e != nil {
		g.m.NavCache.Inc(navResultHit)
		g.serveNav(w, r, e)
		return true
	}
	g.m.NavCache.Inc(navResultMiss)
	st.navKey = key
	return false
}

func (g *Gateway) health(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		g.text(w, r, http.StatusMethodNotAllowed, "method not allowed\n")
		return
	}
	g.json(w, r, http.StatusOK, `{"status":"ok"}`)
}

func (g *Gateway) ready(w http.ResponseWriter, r *http.Request, peer netip.Addr) {
	loopback := peer.Is4() && loopbackV4.Contains(peer)
	if !loopback || hasForwardingHeaders(r.Header) {
		g.text(w, r, http.StatusNotFound, "not found\n")
		return
	}
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		g.text(w, r, http.StatusMethodNotAllowed, "method not allowed\n")
		return
	}
	targets := []string{
		g.cfg.WebUpstream.String() + "/up",
		g.cfg.CoreUpstream.String() + "/api/v1/health",
	}
	results := make([]bool, len(targets))
	var wg sync.WaitGroup
	for i, t := range targets {
		wg.Go(func() {
			results[i] = g.probeOK(r.Context(), t)
		})
	}
	wg.Wait()
	for _, ok := range results {
		if !ok {
			g.json(w, r, http.StatusServiceUnavailable, `{"status":"unavailable"}`)
			return
		}
	}
	g.json(w, r, http.StatusOK, `{"status":"ready"}`)
}

func (g *Gateway) probeOK(parent context.Context, target string) bool {
	ctx, cancel := context.WithTimeout(parent, readyTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, target, nil)
	if err != nil {
		g.m.ReadyProbes.Inc("request")
		return false
	}
	req.Host = g.cfg.PublicHost
	req.Header.Set("User-Agent", "doxland-edge-readiness")
	resp, err := g.probe.Do(req)
	if err != nil {
		kind, _, _ := classifyUpstream(err)
		g.m.ReadyProbes.Inc(kind)
		return false
	}
	_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
	_ = resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		g.m.ReadyProbes.Inc("status")
		return false
	}
	g.m.ReadyProbes.Inc("ok")
	return true
}

func (g *Gateway) edgeHeaders(w http.ResponseWriter, r *http.Request, contentType string, n int) {
	h := w.Header()
	h.Set("Content-Type", contentType)
	h.Set("Content-Length", strconv.Itoa(n))
	h.Set("Cache-Control", "no-store")
	h.Set("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'")
	h.Del("Content-Encoding")
	h.Del("Etag")
	h.Del("Last-Modified")
	h.Del("Accept-Ranges")
	h.Del("Content-Range")
	if st := stateFrom(r.Context()); st != nil {
		h.Set("X-Request-Id", st.requestID)
	}
	addOriginHeaders(h, g.originFor(r), false)
}

func (g *Gateway) originFor(r *http.Request) *origin {
	if st := stateFrom(r.Context()); st != nil {
		return st.origin
	}
	return g.clear
}

func (g *Gateway) text(w http.ResponseWriter, r *http.Request, status int, body string) {
	g.write(w, r, status, "text/plain; charset=utf-8", body)
}

func (g *Gateway) refuse(w http.ResponseWriter, r *http.Request, status int, code, message string) {
	st := stateFrom(r.Context())
	if st != nil && st.rt.api {
		g.json(w, r, status, apiEnvelope(w.Header(), st, code, message))
		return
	}
	if st != nil && st.rt.json || prefersJSON(r.Header.Values("Accept")) {
		g.json(w, r, status, `{"error":{"code":"`+code+`","message":"`+message+`"}}`)
		return
	}
	g.text(w, r, status, message+"\n")
}

func apiEnvelope(h http.Header, st *requestState, code, message string) string {
	if classes := st.rt.classes(st.method); st.limited && len(classes) > 0 {
		rateLimitHeaders(h, st.limit, classes[len(classes)-1])
	}
	body := `{"error":{"code":"` + code + `","message":"` + message + `","request_id":"` + st.requestID + `"`
	if ra := h.Get("Retry-After"); ra != "" {
		if n, err := strconv.ParseInt(ra, 10, 64); err == nil && n >= 0 {
			body += `,"retry_after":` + strconv.FormatInt(n, 10)
		}
	}
	return body + "}}"
}

func prefersJSON(values []string) bool {
	if len(values) != 1 {
		return false
	}
	first, _, _ := strings.Cut(values[0], ",")
	mt, _, _ := strings.Cut(strings.TrimSpace(first), ";")
	return strings.EqualFold(strings.TrimSpace(mt), "application/json")
}

func (g *Gateway) json(w http.ResponseWriter, r *http.Request, status int, body string) {
	g.write(w, r, status, "application/json", body)
}

func (g *Gateway) write(w http.ResponseWriter, r *http.Request, status int, contentType, body string) {
	g.edgeHeaders(w, r, contentType, len(body))
	w.WriteHeader(status)
	if r.Method != http.MethodHead {
		_, _ = io.WriteString(w, body)
	}
}

func statusClass(code int) string {
	switch {
	case code >= 500:
		return "5xx"
	case code >= 400:
		return "4xx"
	case code >= 300:
		return "3xx"
	case code >= 200:
		return "2xx"
	default:
		return "1xx"
	}
}

func (g *Gateway) finish(rec *recorder, r *http.Request, st *requestState, start time.Time) {
	defer g.m.Inflight.Add(-1)
	status := rec.status
	if st.status != 0 {
		status = st.status
	}
	if status == 0 {
		status = http.StatusOK
	}
	end := time.Now()
	elapsed := end.Sub(start)
	g.m.Requests.Inc(st.upstream, st.method, statusClass(status))
	g.m.OriginRequests.Inc(st.origin.name)
	g.m.RouteRequests.Inc(st.route, statusClass(status))
	g.m.Duration.Observe(elapsed.Seconds(), st.upstream)
	g.m.RouteDuration.Observe(elapsed.Seconds(), st.route)
	attrs := []slog.Attr{
		slog.String("request_id", st.requestID),
		slog.String("trace_id", st.span.TraceID.String()),
		slog.String("span_id", st.span.SpanID.String()),
		slog.String("method", st.method),
		slog.String("route", st.route),
		slog.Int("status", status),
		slog.Int64("duration_ms", elapsed.Milliseconds()),
		slog.Int64("bytes", rec.bytes),
		slog.String("upstream", st.upstream),
		slog.String("origin", st.origin.name),
	}
	if st.refusedClass != "" {
		admitted, suppressed := g.refusals.admit(st.refusedClass, st.ipHash, end)
		if !admitted {
			g.export(st, status, start, end)
			return
		}
		attrs = append(attrs, slog.String("limit_class", st.refusedClass), slog.Int64("suppressed", suppressed))
	}
	level := slog.LevelInfo
	if st.errKind != "" {
		attrs = append(attrs, slog.String("error_kind", st.errKind))
		if !clientFaults[st.errKind] {
			level = slog.LevelWarn
		}
	}
	g.log.LogAttrs(r.Context(), level, "request", attrs...)
	g.export(st, status, start, end)
}

func (g *Gateway) export(st *requestState, status int, start, end time.Time) {
	if g.exporter == nil || !st.span.Sampled {
		return
	}
	method := st.method
	name := method + " " + st.route
	if method == "OTHER" {
		method = "_OTHER"
		name = "HTTP " + st.route
	}
	attrs := []trace.Attr{
		trace.String("http.request.method", method),
		trace.String("http.route", st.route),
		trace.Int("http.response.status_code", int64(status)),
		trace.String("doxland.listener", listenerName),
	}
	failed := status >= 500
	switch {
	case st.errKind != "":
		attrs = append(attrs, trace.String("error.type", st.errKind))
	case failed:
		attrs = append(attrs, trace.String("error.type", strconv.Itoa(status)))
	}
	g.exporter.Enqueue(trace.Finished{Span: st.span, Name: name, Start: start, End: end, Error: failed, Attrs: attrs})
}

func (g *Gateway) FramingRejected(reason string) {
	g.m.Rejected.Inc(reasonFraming)
	g.log.LogAttrs(context.Background(), slog.LevelInfo, "framing rejected", slog.String("reason", reason))
}

func (g *Gateway) ConnectionRefused() {
	g.m.Rejected.Inc(reasonConns)
}
