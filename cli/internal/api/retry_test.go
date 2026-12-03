package api

import (
	"context"
	"crypto/tls"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type scripted struct {
	mu       sync.Mutex
	statuses []int
	headers  []http.Header
	keys     []string
	hits     atomic.Int64
}

func (s *scripted) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	_, _ = io.Copy(io.Discard, r.Body)
	n := int(s.hits.Add(1)) - 1
	s.mu.Lock()
	s.keys = append(s.keys, r.Header.Get("Idempotency-Key"))
	status := http.StatusOK
	if n < len(s.statuses) {
		status = s.statuses[n]
	}
	var extra http.Header
	if n < len(s.headers) {
		extra = s.headers[n]
	}
	s.mu.Unlock()
	for k, vs := range extra {
		w.Header()[k] = vs
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	if status >= 300 {
		_, _ = io.WriteString(w, `{"error":{"code":"x","message":"failed"}}`)
		return
	}
	switch {
	case strings.HasSuffix(r.URL.Path, "/pastes") && r.Method == http.MethodPost:
		_, _ = io.WriteString(w, `{"paste":{"id":"Ab3dE5gH9jK1"},"delete_token":null}`)
	case strings.HasSuffix(r.URL.Path, "/health"):
		_, _ = io.WriteString(w, `{"status":"ok"}`)
	default:
		_, _ = io.WriteString(w, `{"paste":{"id":"Ab3dE5gH9jK1"},"content":"x"}`)
	}
}

func retryClient(t *testing.T, srv *httptest.Server, retries int) *Client {
	t.Helper()
	c, err := New(base(t, srv.URL), "", 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	c.SetRetries(retries, time.Millisecond)
	return c
}

func TestSafeReadsRetryGatewayErrors(t *testing.T) {
	s := &scripted{statuses: []int{502, 503, 200}}
	srv := httptest.NewServer(s)
	defer srv.Close()
	if err := retryClient(t, srv, 2).Health(context.Background()); err != nil || s.hits.Load() != 3 {
		t.Fatalf("health after two gateway errors: %v (%d requests)", err, s.hits.Load())
	}
	s2 := &scripted{statuses: []int{504, 504, 504, 504}}
	srv2 := httptest.NewServer(s2)
	defer srv2.Close()
	err := retryClient(t, srv2, 2).Health(context.Background())
	var apiErr *Error
	if !errors.As(err, &apiErr) || apiErr.Status != 504 || s2.hits.Load() != 3 {
		t.Fatalf("retries not bounded: %v (%d requests)", err, s2.hits.Load())
	}
}

func TestNonTransientStatusesAreNotRetried(t *testing.T) {
	for _, status := range []int{400, 401, 404, 429, 500} {
		s := &scripted{statuses: []int{status, 200}}
		srv := httptest.NewServer(s)
		if _, err := retryClient(t, srv, 3).GetPaste(context.Background(), "Ab3dE5gH9jK1"); err == nil || s.hits.Load() != 1 {
			t.Errorf("status %d retried (%d requests)", status, s.hits.Load())
		}
		srv.Close()
	}
}

func TestUnsafeRequestsAreNotRetriedAfterReachingTheServer(t *testing.T) {
	s := &scripted{statuses: []int{503, 200}}
	srv := httptest.NewServer(s)
	defer srv.Close()
	c := retryClient(t, srv, 3)
	if _, err := c.Consume(context.Background(), "Ab3dE5gH9jK1"); err == nil || s.hits.Load() != 1 {
		t.Fatalf("consume retried after a 503 (%d requests)", s.hits.Load())
	}
	s2 := &scripted{statuses: []int{503, 200}}
	srv2 := httptest.NewServer(s2)
	defer srv2.Close()
	if _, err := retryClient(t, srv2, 3).CreatePaste(context.Background(), CreatePaste{Content: "x"}, ""); err == nil || s2.hits.Load() != 1 {
		t.Fatalf("create without an idempotency key retried (%d requests)", s2.hits.Load())
	}
}

func TestIdempotentCreateRetriesWithTheSameKey(t *testing.T) {
	s := &scripted{statuses: []int{503, 409, 201}, headers: []http.Header{nil, {"Retry-After": {"1"}}}}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if s.hits.Load() == 1 {
			w.Header().Set("Content-Type", "application/json")
			w.Header().Set("Retry-After", "1")
			w.WriteHeader(409)
			_, _ = io.WriteString(w, `{"error":{"code":"idempotency_in_progress","message":"busy"}}`)
			s.hits.Add(1)
			s.mu.Lock()
			s.keys = append(s.keys, r.Header.Get("Idempotency-Key"))
			s.mu.Unlock()
			return
		}
		s.ServeHTTP(w, r)
	}))
	defer srv.Close()
	key := NewIdempotencyKey()
	started := time.Now()
	out, err := retryClient(t, srv, 3).CreatePaste(context.Background(), CreatePaste{Content: "x"}, key)
	if err != nil || out.Paste.ID != "Ab3dE5gH9jK1" {
		t.Fatalf("create: %v", err)
	}
	if time.Since(started) < 900*time.Millisecond {
		t.Fatal("Retry-After of the in-progress answer was not honoured")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.keys) != 3 {
		t.Fatalf("requests %d", len(s.keys))
	}
	for _, k := range s.keys {
		if k != `"`+key+`"` {
			t.Fatalf("idempotency header %q, want the same quoted key on every attempt", k)
		}
	}
}

func TestLongRetryAfterStopsRetrying(t *testing.T) {
	s := &scripted{statuses: []int{503, 200}, headers: []http.Header{{"Retry-After": {"120"}}}}
	srv := httptest.NewServer(s)
	defer srv.Close()
	err := retryClient(t, srv, 3).Health(context.Background())
	var apiErr *Error
	if !errors.As(err, &apiErr) || apiErr.RetryAfter != 120 || s.hits.Load() != 1 {
		t.Fatalf("waited for a long Retry-After: %v (%d requests)", err, s.hits.Load())
	}
}

func TestRetryWaitStopsOnCancellation(t *testing.T) {
	s := &scripted{statuses: []int{503, 200}, headers: []http.Header{{"Retry-After": {"20"}}}}
	srv := httptest.NewServer(s)
	defer srv.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	started := time.Now()
	if err := retryClient(t, srv, 3).Health(ctx); err == nil || time.Since(started) > 2*time.Second {
		t.Fatalf("retry wait ignored cancellation: %v after %v", err, time.Since(started))
	}
}

func TestUnsentRequestsAreRetried(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := ln.Addr().String()
	_ = ln.Close()
	c, err := New(base(t, "http://"+addr), "", time.Second)
	if err != nil {
		t.Fatal(err)
	}
	c.SetRetries(2, 50*time.Millisecond)
	done := make(chan error, 1)
	go func() {
		_, err := c.Consume(context.Background(), "Ab3dE5gH9jK1")
		done <- err
	}()
	time.Sleep(20 * time.Millisecond)
	s := &scripted{}
	srv := &http.Server{Handler: s, ReadHeaderTimeout: time.Second}
	ln2, err := net.Listen("tcp", addr)
	if err != nil {
		t.Skipf("port reuse: %v", err)
	}
	go func() { _ = srv.Serve(ln2) }()
	defer srv.Close()
	if err := <-done; err != nil || s.hits.Load() != 1 {
		t.Fatalf("a refused connection was not retried: %v (%d requests)", err, s.hits.Load())
	}
}

func TestTransportKinds(t *testing.T) {
	closed := httptest.NewServer(http.NotFoundHandler())
	closed.Close()
	c, _ := New(base(t, closed.URL), "", time.Second)
	err := c.Health(context.Background())
	var te *TransportError
	if !errors.As(err, &te) || te.Kind != "refused" || !strings.Contains(err.Error(), "connection refused") {
		t.Fatalf("refused: %v", err)
	}
	plain := httptest.NewServer(http.NotFoundHandler())
	defer plain.Close()
	c, _ = New(base(t, strings.Replace(plain.URL, "http://", "https://", 1)), "", time.Second)
	if err := c.Health(context.Background()); !errors.As(err, &te) || te.Kind != "tls" {
		t.Fatalf("https to a plain server: %v", err)
	}
	secure := httptest.NewTLSServer(http.NotFoundHandler())
	defer secure.Close()
	c, _ = New(base(t, secure.URL), "", time.Second)
	if err := c.Health(context.Background()); !errors.As(err, &te) || te.Kind != "tls_cert" {
		t.Fatalf("untrusted certificate: %v", err)
	}
	if strings.Contains(err.Error(), "127.0.0.1") || strings.Contains(err.Error(), "x509") {
		t.Fatalf("transport error leaks details: %v", err)
	}
	slow := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { time.Sleep(300 * time.Millisecond) }))
	defer slow.Close()
	c, _ = New(base(t, slow.URL), "", 100*time.Millisecond)
	if err := c.Health(context.Background()); !errors.As(err, &te) || te.Kind != "timeout" {
		t.Fatalf("timeout: %v", err)
	}
	if kind := transportKind(&tls.CertificateVerificationError{Err: errors.New("x")}); kind != "tls_cert" {
		t.Fatalf("verification error kind %q", kind)
	}
	if kind := transportKind(&net.DNSError{Err: "no such host", Name: "nowhere.invalid", IsNotFound: true}); kind != "dns" {
		t.Fatalf("dns kind %q", kind)
	}
	if (&TransportError{Kind: "dns", Err: &net.DNSError{IsNotFound: true}}).notSent() {
		t.Fatal("a permanent DNS failure must not be retried")
	}
	if !(&TransportError{Kind: "dns", Err: &net.DNSError{IsTemporary: true}}).notSent() {
		t.Fatal("a temporary DNS failure should be retried")
	}
}

func TestParseRetryAfter(t *testing.T) {
	now := time.Date(2026, 10, 31, 12, 0, 0, 0, time.UTC)
	cases := map[string]int{
		"":                              0,
		"30":                            30,
		"0":                             0,
		"-5":                            0,
		"999999999":                     86400,
		"soon":                          0,
		"Sat, 31 Oct 2026 12:00:45 GMT": 45,
		"Sat, 31 Oct 2026 11:00:00 GMT": 1,
	}
	for in, want := range cases {
		if got := parseRetryAfter(in, now); got != want {
			t.Errorf("%q: %d, want %d", in, got, want)
		}
	}
}

func TestErrorFieldsAreBounded(t *testing.T) {
	fields := map[string][]string{}
	for i := range 100 {
		fields[strconv.Itoa(i)+strings.Repeat("f", 100)] = []string{strings.Repeat("c", 200), "a", "b", "c", "d", "e", "f", "g", "h", "i"}
	}
	out := clipFields(fields)
	if len(out) != maxErrorFields {
		t.Fatalf("%d fields kept", len(out))
	}
	for name, codes := range out {
		if len([]rune(name)) > 64 || len(codes) > maxFieldCodes || len([]rune(codes[0])) > 64 {
			t.Fatalf("unbounded field %q %v", name, codes)
		}
	}
	if clipFields(nil) != nil {
		t.Fatal("empty fields")
	}
}

func TestRedirectOrigin(t *testing.T) {
	cases := map[string]string{
		"https://Doxland.Example/p/x?y": "https://doxland.example",
		"/relative":                     "",
		"javascript:alert(1)":           "",
		"https://u:p@evil.example/":     "",
		"https://evil.example\x1b[31m":  "",
	}
	for in, want := range cases {
		if got := redirectOrigin(in); got != want {
			t.Errorf("%q: %q, want %q", in, got, want)
		}
	}
}

func TestIdempotencyKeys(t *testing.T) {
	seen := map[string]bool{}
	for range 1000 {
		k := NewIdempotencyKey()
		if !ValidIdempotencyKey(k) || seen[k] {
			t.Fatalf("key %q invalid or repeated", k)
		}
		seen[k] = true
	}
	c, _ := New(base(t, "http://127.0.0.1:1"), "", time.Second)
	if _, err := c.CreatePaste(context.Background(), CreatePaste{}, "short"); !errors.Is(err, ErrInvalidIdempotencyKey) {
		t.Fatalf("short key accepted: %v", err)
	}
	if _, err := c.CreatePaste(context.Background(), CreatePaste{}, strings.Repeat("a", 16)+" "); !errors.Is(err, ErrInvalidIdempotencyKey) {
		t.Fatalf("key with a space accepted: %v", err)
	}
}
