package upstream

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"doxland/pay/internal/jsonx"
)

type Kind string

const (
	KindRateLimited Kind = "rate_limited"
	KindHTTP        Kind = "http"
	KindTransport   Kind = "transport"
	KindTimeout     Kind = "timeout"
	KindMalformed   Kind = "malformed"
	KindTooLarge    Kind = "too_large"
	KindNotFound    Kind = "not_found"
	KindBenched     Kind = "benched"
)

type Error struct {
	Kind       Kind
	Status     int
	RetryAfter time.Duration
}

func (e *Error) Error() string { return "upstream: " + string(e.Kind) }

func KindOf(err error) Kind {
	var e *Error
	if errors.As(err, &e) {
		return e.Kind
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return KindTimeout
	}
	return KindTransport
}

func Malformed() error { return &Error{Kind: KindMalformed} }

func NewHTTPClient(control func(network, address string, conn syscall.RawConn) error, timeout time.Duration) *http.Client {
	dialer := &net.Dialer{Timeout: 5 * time.Second, Control: control}
	return &http.Client{
		Transport: &http.Transport{
			Proxy:                 nil,
			DialContext:           dialer.DialContext,
			TLSHandshakeTimeout:   5 * time.Second,
			ResponseHeaderTimeout: timeout,
			MaxIdleConnsPerHost:   4,
			IdleConnTimeout:       90 * time.Second,
			DisableCompression:    false,
			ForceAttemptHTTP2:     true,
		},
		Timeout:       timeout,
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
}

type Result struct {
	Body         []byte
	LastModified time.Time
}

func Do(ctx context.Context, client *http.Client, method, target string, body []byte, limit int64, headers map[string]string) (Result, error) {
	var reader io.Reader
	if body != nil {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, target, reader)
	if err != nil {
		return Result{}, &Error{Kind: KindTransport}
	}
	req.Header.Set("Accept", "application/json")
	req.Header.Set("User-Agent", "doxland-pay")
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	for k, v := range headers {
		req.Header.Set(k, v)
	}
	resp, err := client.Do(req)
	if err != nil {
		if ctx.Err() != nil || isTimeout(err) {
			return Result{}, &Error{Kind: KindTimeout}
		}
		return Result{}, &Error{Kind: KindTransport}
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusTooManyRequests {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
		return Result{}, &Error{Kind: KindRateLimited, Status: 429, RetryAfter: RetryAfter(resp.Header.Get("Retry-After"))}
	}
	if resp.StatusCode == http.StatusNotFound {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
		return Result{}, &Error{Kind: KindNotFound, Status: 404}
	}
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 4096))
		return Result{}, &Error{Kind: KindHTTP, Status: resp.StatusCode}
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err != nil {
		if ctx.Err() != nil || isTimeout(err) {
			return Result{}, &Error{Kind: KindTimeout}
		}
		return Result{}, &Error{Kind: KindTransport}
	}
	if int64(len(data)) > limit {
		return Result{}, &Error{Kind: KindTooLarge}
	}
	out := Result{Body: data}
	if lm := resp.Header.Get("Last-Modified"); lm != "" {
		if t, err := http.ParseTime(lm); err == nil {
			out.LastModified = t.UTC()
		}
	}
	return out, nil
}

func isTimeout(err error) bool {
	var ne net.Error
	return errors.As(err, &ne) && ne.Timeout()
}

func RetryAfter(v string) time.Duration {
	if v == "" {
		return 0
	}
	if n, err := strconv.Atoi(strings.TrimSpace(v)); err == nil && n >= 0 {
		return time.Duration(min(n, 3600)) * time.Second
	}
	if t, err := http.ParseTime(v); err == nil {
		if d := time.Until(t); d > 0 {
			return min(d, time.Hour)
		}
	}
	return 0
}

func DecodeStrict(data []byte, v any) error {
	if err := jsonx.Decode(data, jsonx.Upstream, v); err != nil {
		return Malformed()
	}
	return nil
}

func Join(base *url.URL, path string, query url.Values) string {
	u := *base
	u.Path = strings.TrimRight(base.Path, "/") + path
	u.RawPath = ""
	if len(query) > 0 {
		u.RawQuery = query.Encode()
	} else {
		u.RawQuery = ""
	}
	return u.String()
}

type endpointState struct {
	nextAllowed time.Time
	benchUntil  time.Time
	benchStep   time.Duration
	rateStep    time.Duration
	lastError   Kind
	ok          bool
}

type Endpoint struct {
	Name string
	URL  *url.URL
	mu   sync.Mutex
	st   endpointState
}

type EndpointStatus struct {
	Name      string
	State     string
	LastError string
}

type List struct {
	Endpoints []*Endpoint
	Spacing   time.Duration
	Client    *http.Client
	Limit     int64
	Now       func() time.Time
}

func NewList(name string, urls []*url.URL, spacing time.Duration, client *http.Client, limit int64) *List {
	l := &List{Spacing: spacing, Client: client, Limit: limit, Now: time.Now}
	for i, u := range urls {
		l.Endpoints = append(l.Endpoints, &Endpoint{Name: name + ":" + strconv.Itoa(i+1), URL: u})
	}
	return l
}

func (e *Endpoint) reserve(now time.Time, spacing time.Duration) (time.Duration, bool) {
	e.mu.Lock()
	defer e.mu.Unlock()
	if now.Before(e.st.benchUntil) {
		return 0, false
	}
	wait := time.Duration(0)
	if now.Before(e.st.nextAllowed) {
		wait = e.st.nextAllowed.Sub(now)
	}
	e.st.nextAllowed = now.Add(wait + spacing)
	return wait, true
}

func (e *Endpoint) record(now time.Time, err error) {
	e.mu.Lock()
	defer e.mu.Unlock()
	if err == nil {
		e.st.benchStep, e.st.rateStep, e.st.ok, e.st.lastError = 0, 0, true, ""
		return
	}
	kind := KindOf(err)
	if kind == KindNotFound {
		e.st.ok = true
		return
	}
	e.st.ok = false
	e.st.lastError = kind
	if kind == KindRateLimited {
		var ue *Error
		errors.As(err, &ue)
		e.st.rateStep = min(max(e.st.rateStep*2, 2*time.Second), 60*time.Second)
		bench := e.st.rateStep
		if ue != nil && ue.RetryAfter > 0 {
			bench = min(ue.RetryAfter, 300*time.Second)
		}
		e.st.benchUntil = now.Add(bench)
		return
	}
	e.st.benchStep = min(max(e.st.benchStep*2, 5*time.Second), 300*time.Second)
	e.st.benchUntil = now.Add(e.st.benchStep)
}

func (l *List) Status() []EndpointStatus {
	var out []EndpointStatus
	now := l.Now()
	for _, e := range l.Endpoints {
		e.mu.Lock()
		st := "ok"
		switch {
		case now.Before(e.st.benchUntil):
			st = "benched"
		case !e.st.ok && e.st.lastError != "":
			st = "down"
		}
		out = append(out, EndpointStatus{Name: e.Name, State: st, LastError: string(e.st.lastError)})
		e.mu.Unlock()
	}
	return out
}

func (l *List) Call(ctx context.Context, fn func(ctx context.Context, e *Endpoint) error) error {
	var last error = &Error{Kind: KindBenched}
	for _, e := range l.Endpoints {
		wait, ok := e.reserve(l.Now(), l.Spacing)
		if !ok {
			continue
		}
		if wait > 0 {
			select {
			case <-ctx.Done():
				return &Error{Kind: KindTimeout}
			case <-time.After(wait):
			}
		}
		err := fn(ctx, e)
		e.record(l.Now(), err)
		if err == nil || KindOf(err) == KindNotFound {
			return err
		}
		last = err
		if ctx.Err() != nil {
			return &Error{Kind: KindTimeout}
		}
	}
	return last
}

func (l *List) GetJSON(ctx context.Context, path string, query url.Values, v any) error {
	return l.Call(ctx, func(ctx context.Context, e *Endpoint) error {
		res, err := Do(ctx, l.Client, http.MethodGet, Join(e.URL, path, query), nil, l.Limit, nil)
		if err != nil {
			return err
		}
		return DecodeStrict(res.Body, v)
	})
}

func (l *List) PostJSON(ctx context.Context, path string, body []byte, v any) error {
	return l.Call(ctx, func(ctx context.Context, e *Endpoint) error {
		res, err := Do(ctx, l.Client, http.MethodPost, Join(e.URL, path, nil), body, l.Limit, nil)
		if err != nil {
			return err
		}
		return DecodeStrict(res.Body, v)
	})
}

func (l *List) GetText(ctx context.Context, path string, maxLen int) (string, error) {
	var out string
	err := l.Call(ctx, func(ctx context.Context, e *Endpoint) error {
		res, err := Do(ctx, l.Client, http.MethodGet, Join(e.URL, path, nil), nil, int64(maxLen), map[string]string{"Accept": "text/plain"})
		if err != nil {
			return err
		}
		s := strings.TrimSpace(string(res.Body))
		for i := 0; i < len(s); i++ {
			if s[i] < 0x21 || s[i] > 0x7e {
				return Malformed()
			}
		}
		out = s
		return nil
	})
	return out, err
}
