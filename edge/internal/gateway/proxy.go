package gateway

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
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

const (
	deadlineGrace     = time.Second
	createBudget      = 60 * time.Second
	defaultBudget     = 30 * time.Second
	backstopHeaderTTL = createBudget + deadlineGrace
)

var errHeaderTimeout = errors.New("upstream response headers not received before the deadline")

func newTransport(headerTimeout time.Duration) *http.Transport {
	return &http.Transport{
		Proxy:                  nil,
		DialContext:            (&net.Dialer{Timeout: dialTimeout, KeepAlive: 30 * time.Second}).DialContext,
		MaxIdleConns:           256,
		MaxIdleConnsPerHost:    128,
		IdleConnTimeout:        90 * time.Second,
		ResponseHeaderTimeout:  headerTimeout,
		DisableCompression:     true,
		MaxResponseHeaderBytes: 64 << 10,
		Protocols:              http1Only(),
	}
}

type deadlineTransport struct {
	base http.RoundTripper
	cap  time.Duration
}

type cancelBody struct {
	io.ReadCloser
	once   sync.Once
	cancel context.CancelCauseFunc
}

func (b *cancelBody) Close() error {
	err := b.ReadCloser.Close()
	b.once.Do(func() { b.cancel(nil) })
	return err
}

func (t *deadlineTransport) RoundTrip(req *http.Request) (*http.Response, error) {
	wait := backstopHeaderTTL
	if st := stateFrom(req.Context()); st != nil && !st.deadline.IsZero() {
		wait = time.Until(st.deadline) + deadlineGrace
	}
	if t.cap > 0 {
		wait = min(wait, t.cap)
	}
	if wait <= 0 {
		return nil, errHeaderTimeout
	}
	ctx, cancel := context.WithCancelCause(req.Context())
	timer := time.AfterFunc(wait, func() { cancel(errHeaderTimeout) })
	resp, err := t.base.RoundTrip(req.WithContext(ctx))
	if !timer.Stop() {
		if err == nil {
			_ = resp.Body.Close()
		}
		cancel(nil)
		return nil, errHeaderTimeout
	}
	if err != nil {
		cancel(nil)
		return nil, err
	}
	resp.Body = &cancelBody{ReadCloser: resp.Body, cancel: cancel}
	return resp, nil
}

type FixedLogWriter struct {
	Logger  *slog.Logger
	Message string
}

func (f FixedLogWriter) Write(p []byte) (int, error) {
	f.Logger.Warn(f.Message)
	return len(p), nil
}

func (g *Gateway) newProxy(kind upstreamKind, target *url.URL) *httputil.ReverseProxy {
	var proxy *httputil.ReverseProxy
	proxy = &httputil.ReverseProxy{
		Transport: &deadlineTransport{base: newTransport(backstopHeaderTTL), cap: g.headerTimeout},
		ErrorLog:  log.New(FixedLogWriter{Logger: g.log, Message: "proxy transfer error"}, "", 0),
		Rewrite: func(pr *httputil.ProxyRequest) {
			st := stateFrom(pr.In.Context())
			pr.SetURL(target)
			pr.Out.Host = st.origin.host
			sanitizeRequestHeaders(pr.In.Header, pr.Out.Header, kind)
			forwardNavHeaders(pr.In.Header, pr.Out.Header, kind)
			h := pr.Out.Header
			if st.rt.stripAuth {
				h.Del("Authorization")
			}
			h.Set("X-Forwarded-For", st.clientIP)
			h.Set("X-Forwarded-Proto", st.proto)
			h.Set("X-Forwarded-Host", st.origin.host)
			h.Set("X-Forwarded-Port", st.origin.port)
			h.Set("X-Request-Id", st.requestID)
			h.Set("Traceparent", st.span.Traceparent())
			if st.span.Tracestate != "" {
				h.Set("Tracestate", st.span.Tracestate)
			}
			h.Set(deadlineHeader, strconv.FormatInt(st.deadline.UnixMilli(), 10))
			if st.encoding != "" {
				h.Set("Accept-Encoding", st.encoding)
			}
		},
		ModifyResponse: func(resp *http.Response) error {
			st := stateFrom(resp.Request.Context())
			h := resp.Header
			st.noCompress = len(h.Values(compressHeader)) > 0
			if st.noCompress {
				h.Del("Etag")
			}
			sanitizeResponseHeaders(h, kind)
			h.Set("X-Request-Id", st.requestID)
			if st.rt.fallback && resp.StatusCode >= http.StatusInternalServerError {
				return errCardsFailed
			}
			if st.rt.media != mediaNone {
				if err := mediaHeaders(h, st.rt.media, resp.StatusCode); err != nil {
					g.m.MediaRefused.Inc("content_type")
					return err
				}
			}
			if st.sibling {
				if err := siblingHeaders(h, resp.StatusCode); err != nil {
					g.m.Precompressed.Inc("missing")
					return err
				}
				g.m.Precompressed.Inc("served")
			}
			g.shapeResponse(st, kind, resp.StatusCode, h)
			return nil
		},
		ErrorHandler: func(w http.ResponseWriter, r *http.Request, err error) {
			if st := stateFrom(r.Context()); st != nil && st.sibling && errors.Is(err, errNoSibling) && r.Context().Err() == nil {
				st.sibling = false
				r.URL.Path, r.URL.RawPath = st.path, ""
				proxy.ServeHTTP(w, r)
				return
			}
			g.proxyError(w, r, kind, err)
		},
	}
	return proxy
}

func (g *Gateway) shapeResponse(st *requestState, kind upstreamKind, status int, h http.Header) {
	switch {
	case st.rt.asset:
		assetHeaders(h, status, st.path)
	case st.rt.manifest:
		manifestHeaders(h, status)
	case st.rt.icon:
		iconHeaders(h, status, st.path)
	}
	if guardSharedCache(h) {
		g.m.SharedCacheFixes.Inc(kind.label())
	}
	if kind == upstreamWeb {
		shapeNavResponse(st, h)
	}
	if st.noCompress {
		forbidTransform(h)
	}
	if st.rt.api {
		privateAPI(h)
	}
	if st.rt.stream && status == http.StatusOK {
		h.Set("Cache-Control", "no-store, no-transform")
		h.Set("X-Accel-Buffering", "no")
	}
	framable := false
	if st.rt.embed {
		framable = embeddable(h)
		if framable {
			g.m.EmbedFraming.Inc("allowed")
		} else {
			g.m.EmbedFraming.Inc("denied")
		}
	}
	addOriginHeaders(h, st.origin, framable)
	if g.onion != nil && !st.origin.onion && kind == upstreamWeb && advertisesOnion(st, status, h) {
		h.Set(onionLocationHeader, "http://"+g.onion.host+st.target)
	}
	if kind == upstreamCore && st.writer != nil && !st.rt.stream {
		_ = st.writer.SetWriteDeadline(writeDeadline(time.Now(), st.start, g.coreWriteTimeout))
	}
}

func writeDeadline(now, start time.Time, budget time.Duration) time.Time {
	limit := start.Add(serverWriteTimeout)
	if d := now.Add(budget); d.Before(limit) {
		return d
	}
	return limit
}

type bodyReader struct {
	io.ReadCloser
	mu  sync.Mutex
	err error
}

func (b *bodyReader) Read(p []byte) (int, error) {
	n, err := b.ReadCloser.Read(p)
	if err != nil && !errors.Is(err, io.EOF) {
		b.mu.Lock()
		if b.err == nil {
			b.err = err
		}
		b.mu.Unlock()
	}
	return n, err
}

func (b *bodyReader) failure() error {
	if b == nil {
		return nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.err
}

func classifyUpstream(err error) (string, int, string) {
	var opErr *net.OpError
	switch {
	case errors.Is(err, errHeaderTimeout), errors.Is(err, context.DeadlineExceeded), isTimeout(err):
		return "timeout", http.StatusGatewayTimeout, "gateway timeout"
	case errors.As(err, &opErr) && opErr.Op == "dial":
		return "connect", http.StatusServiceUnavailable, "service unavailable"
	case errors.Is(err, errMediaType):
		return "media", http.StatusBadGateway, "bad gateway"
	case errors.Is(err, errCardsFailed):
		return "status", http.StatusBadGateway, "bad gateway"
	case errors.Is(err, syscall.ECONNRESET), errors.Is(err, syscall.EPIPE), errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF):
		return "reset", http.StatusBadGateway, "bad gateway"
	}
	msg := err.Error()
	switch {
	case strings.Contains(msg, "server response headers exceeded"):
		return "headers", http.StatusBadGateway, "bad gateway"
	case strings.Contains(msg, "malformed HTTP"), strings.Contains(msg, "unexpected status"), strings.Contains(msg, "invalid header"):
		return "protocol", http.StatusBadGateway, "bad gateway"
	default:
		return "other", http.StatusBadGateway, "bad gateway"
	}
}

func (g *Gateway) proxyError(w http.ResponseWriter, r *http.Request, kind upstreamKind, err error) {
	st := stateFrom(r.Context())
	var mbe *http.MaxBytesError
	if errors.As(err, &mbe) {
		g.m.Rejected.Inc(reasonBody)
		w.Header().Set("Connection", "close")
		g.refuse(w, r, http.StatusRequestEntityTooLarge, "payload_too_large", "payload too large")
		return
	}
	if bodyErr := st.body.failure(); bodyErr != nil {
		w.Header().Set("Connection", "close")
		if errors.As(bodyErr, &mbe) {
			g.m.Rejected.Inc(reasonBody)
			g.refuse(w, r, http.StatusRequestEntityTooLarge, "payload_too_large", "payload too large")
			return
		}
		g.m.Rejected.Inc(reasonBodyRead)
		st.errKind = "client_body"
		if isTimeout(bodyErr) {
			g.refuse(w, r, http.StatusRequestTimeout, "request_timeout", "request timeout")
			return
		}
		g.refuse(w, r, http.StatusBadRequest, "bad_request", "bad request")
		return
	}
	if errors.Is(r.Context().Err(), context.Canceled) {
		st.errKind = "client_closed"
		st.status = statusClientClosed
		g.m.ClientAborts.Inc(kind.label())
		return
	}
	errKind, status, message := classifyUpstream(err)
	st.errKind = errKind
	g.m.UpstreamErrors.Inc(kind.label(), errKind)
	if st.rt.fallback && r.Context().Err() == nil {
		g.ogFallback(w, r, errKind)
		return
	}
	code := "service_unavailable"
	if status == http.StatusServiceUnavailable {
		w.Header().Set("Retry-After", unavailableRetry)
	}
	g.refuse(w, r, status, code, message)
}

func isTimeout(err error) bool {
	var ne net.Error
	return errors.As(err, &ne) && ne.Timeout()
}
