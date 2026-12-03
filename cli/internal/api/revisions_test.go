package api

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func serve(t *testing.T, handler http.HandlerFunc) (*Client, *atomic.Int32) {
	t.Helper()
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits.Add(1)
		handler(w, r)
	}))
	t.Cleanup(srv.Close)
	c, err := New(base(t, srv.URL), key, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	return c, &hits
}

func answer(body string) http.HandlerFunc {
	return func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(body))
	}
}

func TestDiffLinesAreParsedStrictly(t *testing.T) {
	var line DiffLine
	if err := json.Unmarshal([]byte(`["del", 11, null, [["t", "  listen "], ["d", "8080"]], false]`), &line); err != nil {
		t.Fatal(err)
	}
	if line.Kind != "del" || *line.Old != 11 || line.New != nil || len(line.Segments) != 2 || line.Segments[1] != (Segment{Class: "d", Text: "8080"}) {
		t.Fatalf("line %+v", line)
	}
	for _, bad := range []string{
		`["mod", 1, 1, [], false]`,
		`["eq", 1, 1, [["x", "text"]], false]`,
		`["eq", 1, 1, [["t", "two\nlines"]], false]`,
		`["eq", 1, 1, [["t"]], false]`,
		`["eq", 1, 1, []]`,
		`["eq", "1", 1, [], false]`,
		`{"kind": "eq"}`,
		`["eq", 1, 1, [` + strings.Repeat(`["t", "x"],`, MaxDiffLineSeg) + `["t", "x"]], false]`,
	} {
		if err := json.Unmarshal([]byte(bad), &line); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestRevisionNumbersAcceptBothShapes(t *testing.T) {
	var n RevisionNumber
	if err := json.Unmarshal([]byte(`3`), &n); err != nil || n != 3 {
		t.Fatalf("number: %v %d", err, n)
	}
	if err := json.Unmarshal([]byte(`{"revision": 4, "current": true}`), &n); err != nil || n != 4 {
		t.Fatalf("object: %v %d", err, n)
	}
	if err := json.Unmarshal([]byte(`"5"`), &n); err == nil {
		t.Fatal("a string revision was accepted")
	}
}

func TestRevisionRequestsAreBoundedBeforeSending(t *testing.T) {
	c, hits := serve(t, answer(`{}`))
	ctx := context.Background()
	if _, err := c.GetRevision(ctx, "Ab3dE5gH9jK1", 101); !errors.Is(err, ErrInvalidRevision) {
		t.Fatalf("revision 101: %v", err)
	}
	if _, err := c.Diff(ctx, "Ab3dE5gH9jK1", 2, 2); !errors.Is(err, ErrInvalidRevision) {
		t.Fatalf("diff 2 2: %v", err)
	}
	if _, err := c.EditPaste(ctx, "Ab3dE5gH9jK1", EditPaste{BaseRevision: 100}); !errors.Is(err, ErrInvalidRevision) {
		t.Fatalf("base 100: %v", err)
	}
	if _, err := c.EnvelopeByID(ctx, "Ab3dE5gH9jK1", "short"); err == nil {
		t.Fatal("a malformed envelope id was sent")
	}
	if _, err := c.Collection(ctx, "Zz9Yy8Xx7Ww6", 11); !errors.Is(err, ErrInvalidPage) {
		t.Fatalf("page 11: %v", err)
	}
	if _, err := c.Trending(ctx, 0); err == nil {
		t.Fatal("limit 0 accepted")
	}
	if _, err := c.Revisions(ctx, "bad/id"); !errors.Is(err, ErrInvalidID) {
		t.Fatalf("id: %v", err)
	}
	if hits.Load() != 0 {
		t.Fatal("an invalid request reached the server")
	}
}

func TestAnswersThatContradictTheRequestAreRefused(t *testing.T) {
	ctx := context.Background()
	other, _ := serve(t, answer(`{"paste": {"id": "Ab3dE5gH9jK1"}, "revision": 2, "content": "x"}`))
	if _, err := other.GetRevision(ctx, "Ab3dE5gH9jK1", 1); err == nil {
		t.Fatal("another revision was accepted")
	}
	diff, _ := serve(t, answer(`{"diff": {"from": 1, "to": 3, "hunks": []}}`))
	if _, err := diff.Diff(ctx, "Ab3dE5gH9jK1", 1, 2); err == nil {
		t.Fatal("a diff of other revisions was accepted")
	}
	page, _ := serve(t, answer(`{"collection": {"id": "Zz9Yy8Xx7Ww6"}, "items": [], "page": 1, "pages": 12}`))
	if _, err := page.Collection(ctx, "Zz9Yy8Xx7Ww6", 1); err == nil {
		t.Fatal("an impossible page count was accepted")
	}
	many := `{"paste": {"id": "Ab3dE5gH9jK1"}, "items": [` + strings.TrimSuffix(strings.Repeat(`{"revision": 1},`, 101), ",") + `]}`
	list, _ := serve(t, answer(many))
	if _, err := list.Revisions(ctx, "Ab3dE5gH9jK1"); err == nil {
		t.Fatal("more than 100 revisions were accepted")
	}
	trending, _ := serve(t, answer(`{"computed_at": null, "items": [{"rank": 1}, {"rank": 2}, {"rank": 3}]}`))
	got, err := trending.Trending(ctx, 2)
	if err != nil || len(got.Items) != 2 {
		t.Fatalf("trending %v %d", err, len(got.Items))
	}
}

func TestEditsAndRemovalsUseTheirRoutes(t *testing.T) {
	var method, path, body, ctype string
	c, _ := serve(t, func(w http.ResponseWriter, r *http.Request) {
		method, path, ctype = r.Method, r.URL.Path, r.Header.Get("Content-Type")
		data := make([]byte, 512)
		n, _ := r.Body.Read(data)
		body = string(data[:n])
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"paste": {"id": "Ab3dE5gH9jK1", "revision": 2}, "revision": {"revision": 2}}`))
	})
	ctx := context.Background()
	title := "t"
	edited, err := c.EditPaste(ctx, "Ab3dE5gH9jK1", EditPaste{BaseRevision: 1, Title: &title})
	if err != nil || method != http.MethodPost || path != "/api/v1/pastes/Ab3dE5gH9jK1/revisions" || body != `{"base_revision":1,"title":"t"}` || edited.Revision != 2 {
		t.Fatalf("edit %s %s %s %v", method, path, body, err)
	}
	if _, err := c.RemoveRevision(ctx, "Ab3dE5gH9jK1", 1); err != nil || path != "/api/v1/pastes/Ab3dE5gH9jK1/revisions/1/remove" || body != "" || ctype != "" {
		t.Fatalf("remove %s %q %q %v", path, body, ctype, err)
	}
}

func TestRevisionNumbersOutsideTheRangeAreRefused(t *testing.T) {
	for _, raw := range []string{`0`, `-1`, `101`, `{"revision": 0}`, `{"revision": 101}`, `{}`} {
		var n RevisionNumber
		if err := json.Unmarshal([]byte(raw), &n); !errors.Is(err, ErrRevisionRange) {
			t.Errorf("%s: %v", raw, err)
		}
	}
	for raw, want := range map[string]RevisionNumber{`1`: 1, `100`: 100, `{"revision": 100}`: 100} {
		var n RevisionNumber
		if err := json.Unmarshal([]byte(raw), &n); err != nil || n != want {
			t.Errorf("%s: %d %v", raw, n, err)
		}
	}
}
