package rpc

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync/atomic"
	"testing"

	"doxland/tgbot/internal/sign"
)

var signer = sign.Signer{Prefix: sign.PrefixPay, KeyID: "tgbot-1", Key: []byte("0123456789abcdef0123456789abcdef"), Actor: "service:tgbot", ActorName: "-"}

func serve(t *testing.T, h http.HandlerFunc) *Client {
	t.Helper()
	s := httptest.NewServer(h)
	t.Cleanup(s.Close)
	u, _ := url.Parse(s.URL)
	return New(u, signer)
}

func TestSignedRequests(t *testing.T) {
	c := serve(t, func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		q, _ := sign.CanonicalQuery(r.URL.RawQuery)
		f := sign.Fields{Prefix: sign.PrefixPay, Method: r.Method, Path: r.URL.EscapedPath(), Query: q, Timestamp: r.Header.Get(sign.HeaderTimestamp),
			Nonce: r.Header.Get(sign.HeaderNonce), KeyID: "tgbot-1", Actor: "service:tgbot", ActorName: "-", ClientIP: "-", BodyHash: sign.BodyHash(body)}
		if !sign.Equal(signer.Key, f.Canonical(), r.Header.Get(sign.HeaderSignature)) || r.Header.Get(sign.HeaderDeadline) == "" {
			w.WriteHeader(401)
			return
		}
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		_, _ = w.Write([]byte(`{"ok":true}`))
	})
	var out struct{ OK bool }
	if err := c.Get(context.Background(), "/internal/v1/x", Query{{"b", "2 3"}, {"a", "é"}}, &out); err != nil || !out.OK {
		t.Fatalf("%v", err)
	}
	if err := c.Post(context.Background(), "/internal/v1/x", map[string]any{"k": "v"}, &out); err != nil || !out.OK {
		t.Fatalf("%v", err)
	}
}

func TestErrorsDecoded(t *testing.T) {
	c := serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(404)
		_, _ = w.Write([]byte(`{"error":{"code":"unknown_order","message":"x","reason":"Bad Reason","retry_after":99999}}`))
	})
	err := c.Post(context.Background(), "/internal/v1/x", map[string]any{}, nil)
	var e *Error
	if !errors.As(err, &e) || e.Status != 404 || e.Code != "unknown_order" || e.Reason != "" || e.RetryAfter != 0 || StatusOf(err) != 404 ||
		CodeOf(err) != "unknown_order" {
		t.Fatalf("%+v", e)
	}
	c = serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Retry-After", "7")
		w.WriteHeader(503)
		_, _ = w.Write([]byte(`<html>`))
	})
	err = c.Post(context.Background(), "/internal/v1/x", map[string]any{}, nil)
	if !errors.As(err, &e) || e.Code != "http_503" || e.RetryAfter != 7 {
		t.Fatalf("%+v", e)
	}
}

func TestNoRedirectsCapsAndContentType(t *testing.T) {
	c := serve(t, func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "http://169.254.169.254/latest", http.StatusFound)
	})
	if err := c.Post(context.Background(), "/internal/v1/x", map[string]any{}, nil); StatusOf(err) != 302 {
		t.Fatalf("redirect: %v", err)
	}
	c = serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"x":"` + strings.Repeat("a", responseCap) + `"}`))
	})
	var out map[string]any
	if err := c.Post(context.Background(), "/internal/v1/x", map[string]any{}, &out); CodeOf(err) != "transport" {
		t.Fatalf("cap: %v", err)
	}
	c = serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html")
		_, _ = w.Write([]byte(`{}`))
	})
	if err := c.Post(context.Background(), "/internal/v1/x", map[string]any{}, &out); CodeOf(err) != "malformed" {
		t.Fatalf("content type: %v", err)
	}
}

func TestRetryPolicy(t *testing.T) {
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	var accepted atomic.Int32
	go func() {
		for {
			conn, err := l.Accept()
			if err != nil {
				return
			}
			accepted.Add(1)
			_ = conn.Close()
		}
	}()
	t.Cleanup(func() { _ = l.Close() })
	u, _ := url.Parse("http://" + l.Addr().String())
	c := New(u, signer)
	if err := c.Get(context.Background(), "/internal/v1/x", nil, nil); CodeOf(err) != "transport" {
		t.Fatalf("%v", err)
	}
	if n := accepted.Load(); n != 2 {
		t.Fatalf("GET attempted %d times", n)
	}
	accepted.Store(0)
	if err := c.Post(context.Background(), "/internal/v1/x", map[string]any{}, nil); CodeOf(err) != "transport" {
		t.Fatalf("%v", err)
	}
	if n := accepted.Load(); n != 1 {
		t.Fatalf("POST attempted %d times", n)
	}
}
