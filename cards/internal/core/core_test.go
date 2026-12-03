package core

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

func client(t *testing.T, status int, ctype, body string) *Client {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", ctype)
		w.WriteHeader(status)
		_, _ = w.Write([]byte(body))
	}))
	t.Cleanup(srv.Close)
	u, _ := url.Parse(srv.URL)
	return &Client{Base: u, KeyID: "cards-1", Key: []byte("k"), Now: time.Now, HTTP: NewHTTP()}
}

func TestPasteAnswersAreValidated(t *testing.T) {
	ok := `{"id":"AAAAAAAAAAA1","title":"t","author":"ayla_dev","rank":"rich","kind":"text","lines":["a"],"created_at":"2026-11-04T10:00:00Z"}`
	if p, created, err := client(t, 200, "application/json", ok).Paste(context.Background(), "AAAAAAAAAAA1"); err != nil || p.Kind != "text" ||
		created.IsZero() {
		t.Fatal(err)
	}
	for name, body := range map[string]string{
		"other id":     strings.Replace(ok, "AAAAAAAAAAA1", "AAAAAAAAAAA2", 1),
		"bad author":   strings.Replace(ok, "ayla_dev", "Ayla Dev", 1),
		"bad rank":     strings.Replace(ok, `"rich"`, `"<b>"`, 1),
		"bad kind":     strings.Replace(ok, `"text"`, `"TEXT"`, 1),
		"bad date":     strings.Replace(ok, "2026-11-04T10:00:00Z", "yesterday", 1),
		"long line":    strings.Replace(ok, `["a"]`, `["`+strings.Repeat("a", 300)+`"]`, 1),
		"many lines":   strings.Replace(ok, `["a"]`, `[`+strings.Repeat(`"a",`, 14)+`"a"]`, 1),
		"not json":     "nope",
		"truncated":    ok[:20],
		"title length": strings.Replace(ok, `"title":"t"`, `"title":"`+strings.Repeat("t", 1100)+`"`, 1),
	} {
		if _, _, err := client(t, 200, "application/json", body).Paste(context.Background(), "AAAAAAAAAAA1"); !errors.Is(err, ErrMalformed) {
			t.Errorf("%s: %v", name, err)
		}
	}
	if _, _, err := client(t, 200, "text/html", ok).Paste(context.Background(), "AAAAAAAAAAA1"); !errors.Is(err, ErrMalformed) {
		t.Error("a non-JSON content type accepted")
	}
	if _, _, err := client(t, 404, "application/json", `{}`).Paste(context.Background(), "AAAAAAAAAAA1"); !errors.Is(err, ErrNotFound) {
		t.Error("404")
	}
	if _, _, err := client(t, 500, "application/json", `{}`).Paste(context.Background(), "AAAAAAAAAAA1"); !errors.Is(err, ErrUnavailable) {
		t.Error("500")
	}
	if _, _, err := client(t, 200, "application/json", strings.Repeat(" ", responseCap+1)).Paste(context.Background(), "AAAAAAAAAAA1"); !errors.Is(err, ErrUnavailable) {
		t.Error("oversized answer accepted")
	}
	if _, _, err := client(t, 200, "application/json", ok).Paste(context.Background(), "../x"); !errors.Is(err, ErrNotFound) {
		t.Error("an invalid id was requested")
	}
}

func TestUserAnswersAreValidated(t *testing.T) {
	ok := `{"username":"zoe_writes","rank":null,"banner":["x"],"joined":"2026-03-01"}`
	if u, joined, err := client(t, 200, "application/json", ok).User(context.Background(), "zoe_writes"); err != nil || u.Rank != nil ||
		joined.Month() != time.March {
		t.Fatal(err)
	}
	for name, body := range map[string]string{
		"other name":  strings.Replace(ok, `"zoe_writes"`, `"other"`, 1),
		"long banner": strings.Replace(ok, `["x"]`, `[`+strings.Repeat(`"x",`, 8)+`"x"]`, 1),
		"bad joined":  strings.Replace(ok, "2026-03-01", "march", 1),
	} {
		if _, _, err := client(t, 200, "application/json", body).User(context.Background(), "zoe_writes"); !errors.Is(err, ErrMalformed) {
			t.Errorf("%s: %v", name, err)
		}
	}
}

func TestSignatureCanonicalForm(t *testing.T) {
	c := Canonical("GET", "/internal/v1/cards/pastes/AAAAAAAAAAA1", "1700000000", "n", "cards-1", nil)
	want := "DOXLAND-HMAC-SHA256\nGET\n/internal/v1/cards/pastes/AAAAAAAAAAA1\n\n1700000000\nn\ncards-1\nservice:cards\n-\n-\n" +
		"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
	if c != want {
		t.Fatalf("canonical:\n%q", c)
	}
	if len(Sign([]byte("k"), c)) != 64 {
		t.Fatal("signature")
	}
}
