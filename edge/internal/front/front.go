package front

import (
	"context"
	"errors"
	"io"
	"log"
	"log/slog"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"
)

type Rules struct {
	UnsetRequestHeaders  []string
	SetRequestHeaders    map[string]string
	DeniedLocations      []string
	DeniedPatterns       []string
	UnsetResponseHeaders []string
	MaxBody              int64
	ProxyTimeout         time.Duration
	ConnectTimeout       time.Duration
	PreserveHost         bool
	AddForwardedHeaders  bool
	NoCanon              bool
	AllowEncodedSlashes  string
	Target               string
}

var Apache = Rules{
	UnsetRequestHeaders:  []string{"Proxy", "X-Request-Id", "Traceparent", "Tracestate", "X-Forwarded-Proto"},
	SetRequestHeaders:    map[string]string{"X-Forwarded-Proto": "https"},
	DeniedLocations:      []string{"/readyz"},
	DeniedPatterns:       []string{`^/(up|_internal)(/|$)`, `(?i)/index\.php`},
	UnsetResponseHeaders: []string{"X-Powered-By"},
	MaxBody:              14680064,
	ProxyTimeout:         65 * time.Second,
	ConnectTimeout:       2 * time.Second,
	PreserveHost:         false,
	AddForwardedHeaders:  true,
	NoCanon:              true,
	AllowEncodedSlashes:  "NoDecode",
	Target:               "http://127.0.0.1:21080/",
}

var hopHeaders = []string{"Connection", "Keep-Alive", "Proxy-Connection", "Te", "Trailer", "Transfer-Encoding", "Upgrade"}

type Options struct {
	Rules      Rules
	Domain     string
	PublicPort string
	Upstream   *url.URL
	Logger     *slog.Logger
	Transport  http.RoundTripper
}

type Front struct {
	rules    Rules
	domain   string
	port     string
	upstream *url.URL
	denied   []*regexp.Regexp
	proxy    *httputil.ReverseProxy
	log      *slog.Logger
}

type idleBody struct {
	io.ReadCloser
	timer *time.Timer
	idle  time.Duration
	once  sync.Once
	stop  context.CancelFunc
}

func (b *idleBody) Read(p []byte) (int, error) {
	n, err := b.ReadCloser.Read(p)
	b.timer.Reset(b.idle)
	return n, err
}

func (b *idleBody) Close() error {
	b.once.Do(func() {
		b.timer.Stop()
		b.stop()
	})
	return b.ReadCloser.Close()
}

type idleTransport struct {
	base http.RoundTripper
	idle time.Duration
}

func (t *idleTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	ctx, cancel := context.WithCancel(req.Context())
	timer := time.AfterFunc(t.idle, cancel)
	resp, err := t.base.RoundTrip(req.WithContext(ctx))
	if err != nil {
		timer.Stop()
		cancel()
		return nil, err
	}
	timer.Reset(t.idle)
	resp.Body = &idleBody{ReadCloser: resp.Body, timer: timer, idle: t.idle, stop: cancel}
	return resp, nil
}

func NewTransport(rules Rules) *http.Transport {
	return &http.Transport{
		Proxy:                  nil,
		DialContext:            (&net.Dialer{Timeout: rules.ConnectTimeout, KeepAlive: 30 * time.Second}).DialContext,
		MaxIdleConns:           64,
		MaxIdleConnsPerHost:    64,
		IdleConnTimeout:        90 * time.Second,
		ResponseHeaderTimeout:  rules.ProxyTimeout,
		DisableCompression:     true,
		MaxResponseHeaderBytes: 64 << 10,
	}
}

func New(o Options) (*Front, error) {
	if o.Upstream == nil || o.Upstream.Scheme != "http" || o.Upstream.Host == "" {
		return nil, errors.New("front: the upstream must be an http URL")
	}
	if o.Domain == "" || strings.ContainsAny(o.Domain, ":/ ") {
		return nil, errors.New("front: the domain must be a bare host name")
	}
	f := &Front{rules: o.Rules, domain: strings.ToLower(o.Domain), port: o.PublicPort, upstream: o.Upstream, log: o.Logger}
	for _, p := range o.Rules.DeniedPatterns {
		re, err := regexp.Compile(p)
		if err != nil {
			return nil, err
		}
		f.denied = append(f.denied, re)
	}
	base := o.Transport
	if base == nil {
		base = NewTransport(o.Rules)
	}
	f.proxy = &httputil.ReverseProxy{
		Transport:     &idleTransport{base: base, idle: o.Rules.ProxyTimeout},
		FlushInterval: -1,
		ErrorLog:      log.New(io.Discard, "", 0),
		Rewrite:       f.rewrite,
		ModifyResponse: func(resp *http.Response) error {
			for _, name := range f.rules.UnsetResponseHeaders {
				resp.Header.Del(name)
			}
			return nil
		},
		ErrorHandler: f.proxyError,
	}
	return f, nil
}

func hostname(host string) string {
	if h, _, err := net.SplitHostPort(host); err == nil {
		host = h
	}
	return strings.ToLower(strings.TrimSuffix(host, "."))
}

func (f *Front) origin() string {
	if f.port == "" || f.port == "443" {
		return "https://" + f.domain
	}
	return "https://" + net.JoinHostPort(f.domain, f.port)
}

func (f *Front) deniedPath(path string) bool {
	for _, loc := range f.rules.DeniedLocations {
		if path == loc || strings.HasPrefix(path, loc+"/") {
			return true
		}
	}
	for _, re := range f.denied {
		if re.MatchString(path) {
			return true
		}
	}
	return false
}

func (f *Front) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	start := time.Now()
	rec := &statusWriter{ResponseWriter: w}
	defer func() {
		f.log.LogAttrs(r.Context(), slog.LevelInfo, "request",
			slog.String("method", methodLabel(r.Method)),
			slog.Int("status", rec.code()),
			slog.Int64("duration_ms", time.Since(start).Milliseconds()),
			slog.String("proto", r.Proto))
	}()
	switch hostname(r.Host) {
	case f.domain:
	case "www." + f.domain:
		target := f.origin() + r.URL.EscapedPath()
		if r.URL.RawQuery != "" {
			target += "?" + r.URL.RawQuery
		}
		rec.Header().Set("Location", target)
		plain(rec, http.StatusMovedPermanently, "moved permanently\n")
		return
	default:
		plain(rec, http.StatusForbidden, "forbidden\n")
		return
	}
	if f.deniedPath(r.URL.Path) {
		plain(rec, http.StatusForbidden, "forbidden\n")
		return
	}
	if r.ContentLength > f.rules.MaxBody {
		plain(rec, http.StatusRequestEntityTooLarge, "request entity too large\n")
		return
	}
	r.Body = http.MaxBytesReader(rec, r.Body, f.rules.MaxBody)
	f.proxy.ServeHTTP(rec, r)
}

func (f *Front) rewrite(pr *httputil.ProxyRequest) {
	in := pr.In
	out := pr.Out
	out.URL.Scheme = f.upstream.Scheme
	out.URL.Host = f.upstream.Host
	if f.rules.NoCanon {
		raw, _, _ := strings.Cut(in.RequestURI, "?")
		out.URL.Opaque = ""
		out.URL.Path = in.URL.Path
		out.URL.RawPath = canonical(raw)
		out.URL.RawQuery = in.URL.RawQuery
	}
	if !f.rules.PreserveHost {
		out.Host = f.upstream.Host
	}
	for _, name := range hopHeaders {
		out.Header.Del(name)
	}
	for _, name := range f.rules.UnsetRequestHeaders {
		out.Header.Del(name)
	}
	if f.rules.AddForwardedHeaders {
		client, _, err := net.SplitHostPort(in.RemoteAddr)
		if err != nil {
			client = in.RemoteAddr
		}
		appendHeader(out.Header, "X-Forwarded-For", in.Header.Values("X-Forwarded-For"), client)
		appendHeader(out.Header, "X-Forwarded-Host", in.Header.Values("X-Forwarded-Host"), in.Host)
		appendHeader(out.Header, "X-Forwarded-Server", in.Header.Values("X-Forwarded-Server"), f.domain)
	}
	for name, value := range f.rules.SetRequestHeaders {
		out.Header.Set(name, value)
	}
}

const canonAllowed = "/~$-_.+!*'(),;:@&=%"

func canonical(raw string) string {
	var b strings.Builder
	for i := 0; i < len(raw); i++ {
		c := raw[i]
		if c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || strings.IndexByte(canonAllowed, c) >= 0 {
			b.WriteByte(c)
			continue
		}
		b.WriteString("%" + strings.ToUpper(strconv.FormatInt(int64(c)>>4, 16)) + strings.ToUpper(strconv.FormatInt(int64(c)&15, 16)))
	}
	return b.String()
}

func appendHeader(h http.Header, name string, existing []string, value string) {
	parts := append([]string{}, existing...)
	parts = append(parts, value)
	h.Set(name, strings.Join(parts, ", "))
}

func (f *Front) proxyError(w http.ResponseWriter, r *http.Request, err error) {
	var mbe *http.MaxBytesError
	var op *net.OpError
	switch {
	case errors.As(err, &mbe):
		plain(w, http.StatusRequestEntityTooLarge, "request entity too large\n")
	case errors.Is(r.Context().Err(), context.Canceled):
	case errors.As(err, &op) && op.Op == "dial":
		plain(w, http.StatusServiceUnavailable, "service unavailable\n")
	default:
		plain(w, http.StatusBadGateway, "proxy error\n")
	}
}

func plain(w http.ResponseWriter, status int, body string) {
	h := w.Header()
	h.Set("Content-Type", "text/plain; charset=utf-8")
	h.Set("Content-Length", strconv.Itoa(len(body)))
	h.Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_, _ = io.WriteString(w, body)
}

func methodLabel(m string) string {
	switch m {
	case http.MethodGet, http.MethodHead, http.MethodPost, http.MethodPut, http.MethodPatch, http.MethodDelete:
		return m
	default:
		return "OTHER"
	}
}

type statusWriter struct {
	http.ResponseWriter
	status int
}

func (s *statusWriter) WriteHeader(code int) {
	if s.status == 0 && code >= http.StatusOK {
		s.status = code
	}
	s.ResponseWriter.WriteHeader(code)
}

func (s *statusWriter) Write(b []byte) (int, error) {
	if s.status == 0 {
		s.status = http.StatusOK
	}
	return s.ResponseWriter.Write(b)
}

func (s *statusWriter) Flush() {
	_ = http.NewResponseController(s.ResponseWriter).Flush()
}

func (s *statusWriter) Unwrap() http.ResponseWriter {
	return s.ResponseWriter
}

func (s *statusWriter) code() int {
	if s.status == 0 {
		return http.StatusOK
	}
	return s.status
}
