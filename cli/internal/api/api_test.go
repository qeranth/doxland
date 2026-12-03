package api

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const key = "doxland_abcdefghijklmnopqrstuvwxyz012345"

func base(t *testing.T, raw string) *url.URL {
	t.Helper()
	u, err := ParseBase(raw)
	if err != nil {
		t.Fatal(err)
	}
	return u
}

func TestParseBase(t *testing.T) {
	for _, ok := range []string{"http://127.0.0.1:21080", "https://doxland.example/", "https://DOXLAND.example"} {
		if _, err := ParseBase(ok); err != nil {
			t.Fatalf("rejected %s", ok)
		}
	}
	for _, bad := range []string{"", "doxland.example", "ftp://x", "https://u:p@x", "https://x/?q", "https://x/#f", "https://x/api", "javascript:alert(1)", "https://"} {
		if _, err := ParseBase(bad); err == nil {
			t.Fatalf("accepted %s", bad)
		}
	}
}

func TestKeyNeverTravelsInClearToRemoteHosts(t *testing.T) {
	if _, err := New(base(t, "http://doxland.example"), key, time.Second); !errors.Is(err, ErrInsecureKey) {
		t.Fatalf("plain http to a remote host: %v", err)
	}
	for _, ok := range []string{"http://127.0.0.1:21080", "http://localhost:1", "http://[::1]:2", "https://doxland.example"} {
		if _, err := New(base(t, ok), key, time.Second); err != nil {
			t.Fatalf("%s: %v", ok, err)
		}
	}
	if _, err := New(base(t, "https://doxland.example"), "doxland_short", time.Second); !errors.Is(err, ErrInvalidAPIKey) {
		t.Fatal("malformed key accepted")
	}
	if _, err := New(base(t, "http://doxland.example"), "", time.Second); err != nil {
		t.Fatal("anonymous http must be allowed")
	}
}

func TestSecretsNeverTravelInClearToRemoteHosts(t *testing.T) {
	var reached atomic.Bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		reached.Store(true)
		w.WriteHeader(http.StatusNoContent)
	}))
	defer srv.Close()
	remote, err := New(base(t, "http://doxland.example"), "", time.Second)
	if err != nil {
		t.Fatal(err)
	}
	remote.http.Transport = &http.Transport{
		Proxy: http.ProxyURL(base(t, srv.URL)),
	}
	ctx := context.Background()
	token := "dlt_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
	checks := map[string]error{}
	checks["delete"] = remote.DeletePaste(ctx, "Ab3dE5gH9jK1", token)
	for op, err := range checks {
		if !errors.Is(err, ErrInsecureSecret) {
			t.Errorf("%s over plain http to a remote host: %v", op, err)
		}
	}
	if reached.Load() {
		t.Fatal("a secret left the client in clear text")
	}
	if err := remote.DeletePaste(ctx, "Ab3dE5gH9jK1", ""); err != nil || !reached.Load() {
		t.Fatalf("a request without secrets must still be sent: %v", err)
	}
	local, err := New(base(t, srv.URL), "", time.Second)
	if err != nil {
		t.Fatal(err)
	}
	if err := local.DeletePaste(ctx, "Ab3dE5gH9jK1", token); err != nil {
		t.Fatalf("loopback delete with a token: %v", err)
	}
}

func TestValidators(t *testing.T) {
	if !ValidID("Ab3dE5gH9jK1") || ValidID("Ab3dE5gH9jK") || ValidID("Ab3dE5gH9jK1/") || ValidID("../../etc/pa") {
		t.Fatal("id validation")
	}
	if !ValidDeleteToken("dlt_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8") || ValidDeleteToken("dlt_x") {
		t.Fatal("token validation")
	}
	c, err := New(base(t, "http://127.0.0.1:1"), "", time.Second)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, err := c.GetPaste(ctx, "../x"); !errors.Is(err, ErrInvalidID) {
		t.Fatal("path traversal id accepted")
	}
	if err := c.DeletePaste(ctx, "Ab3dE5gH9jK1", "nope"); !errors.Is(err, ErrInvalidToken) {
		t.Fatal("bad token accepted")
	}
	if _, err := c.ListPublic(ctx, "a b", 1, ""); !errors.Is(err, ErrInvalidCursor) {
		t.Fatal("bad cursor accepted")
	}
	for _, kind := range []string{"person", "TEXT", "text&x=1", "text ", "dox"} {
		if _, err := c.ListPublic(ctx, "", 1, kind); !errors.Is(err, ErrInvalidKind) {
			t.Fatalf("kind %q accepted", kind)
		}
	}
}

func TestErrorsAndLimits(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/api/v1/languages":
			w.Header().Set("Content-Type", "text/html")
			_, _ = w.Write([]byte("<html>"))
		case "/api/v1/health":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(strings.Repeat(" ", MaxResponseBytes+1)))
		case "/api/v1/pow/challenge":
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(422)
			_, _ = w.Write([]byte(`{"error":{"code":"validation_failed","message":"bad \u001b[31m","fields":{"scope":["invalid"]}}}`))
		default:
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"paste":{"id":"bad"},"delete_token":null}`))
		}
	}))
	defer srv.Close()
	c, err := New(base(t, srv.URL), "", 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, err := c.Languages(ctx); err == nil || !strings.Contains(err.Error(), "JSON") {
		t.Fatalf("non-JSON answer accepted: %v", err)
	}
	if err := c.Health(ctx); err == nil || !strings.Contains(err.Error(), "16 MiB") {
		t.Fatalf("oversized answer accepted: %v", err)
	}
	_, err = c.PowChallenge(ctx, "x")
	var apiErr *Error
	if !errors.As(err, &apiErr) || apiErr.Status != 422 || apiErr.Fields["scope"][0] != "invalid" {
		t.Fatalf("error envelope: %v", err)
	}
	if strings.Contains(err.Error(), "\x1b") {
		t.Fatal("control characters from the server reached the error text")
	}
	if _, err := c.CreatePaste(ctx, CreatePaste{}, ""); err == nil {
		t.Fatal("an invalid paste id from the server was accepted")
	}
}

func TestTransportErrorsHideDetails(t *testing.T) {
	srv := httptest.NewServer(http.NotFoundHandler())
	srv.Close()
	c, err := New(base(t, srv.URL), key, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	_, err = c.ListMine(context.Background(), "", 5)
	var te *TransportError
	if !errors.As(err, &te) {
		t.Fatalf("transport error type: %v", err)
	}
	if strings.Contains(err.Error(), key) || strings.Contains(err.Error(), "Bearer") {
		t.Fatal("the key leaked into a transport error")
	}
}

func TestPrintable(t *testing.T) {
	if got := Printable("a\x1b[2Jb\u202ec\nd"); got != "a?[2Jb?c?d" {
		t.Fatalf("printable %q", got)
	}
}
