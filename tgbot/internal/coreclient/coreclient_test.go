package coreclient

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/rpc"
	"doxland/tgbot/internal/sign"
)

func client(t *testing.T, h http.HandlerFunc) *Client {
	t.Helper()
	s := httptest.NewServer(h)
	t.Cleanup(s.Close)
	u, _ := url.Parse(s.URL)
	return New(rpc.New(u, sign.Signer{Prefix: sign.PrefixCore, KeyID: "tgbot-1", Key: []byte("0123456789abcdef0123456789abcdef"),
		Actor: "service:announcer", ActorName: "-"}))
}

func answer(body string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		_, _ = io.ReadAll(r.Body)
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(body))
	}
}

const good = `{"paste_id":"Ab3dE5gH9jK1","exists":true,"status":"active","visibility":"public","encrypted":false,"has_password":false,
"burn_after_read":false,"max_views":null,"purpose":null,"created_at":"2026-11-03T09:00:00Z","expires_at":null,"revision":1,
"title":"nginx notes","kind":"text","lang":"en","line_count":48,"size_bytes":1234,
"author":{"user_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b","username":"alice_01","rank":"elite","banned":false,"restricted":false},
"network_tag":"0123456789abcdef","verdict":"clean","blocking_flags":[],"open_reports":0,"severe_reports":0,"suppressed":false}`

func TestFactsAccepted(t *testing.T) {
	c := client(t, answer(`{"items":[`+good+`,{"paste_id":"Zz3dE5gH9jK1","exists":false,"status":null,"visibility":null,"encrypted":null,
"has_password":null,"burn_after_read":null,"max_views":null,"purpose":null,"created_at":null,"expires_at":null,"revision":null,"title":null,
"kind":null,"lang":null,"line_count":null,"size_bytes":null,"author":null,"network_tag":null,"verdict":null,"blocking_flags":null,
"open_reports":null,"severe_reports":null,"suppressed":null}]}`))
	facts, err := c.Facts(context.Background(), []string{"Ab3dE5gH9jK1", "Zz3dE5gH9jK1"})
	if err != nil {
		t.Fatal(err)
	}
	f := facts["Ab3dE5gH9jK1"]
	if *f.Title != "nginx notes" || *f.Author.Rank != "elite" || f.Created.Year() != 2026 || *facts["Zz3dE5gH9jK1"].Exists {
		t.Fatalf("%+v", f)
	}
}

func TestFactsRefusals(t *testing.T) {
	cases := map[string][2]string{
		"status":         {`"status":"active"`, `"status":"archived"`},
		"visibility":     {`"visibility":"public"`, `"visibility":"everyone"`},
		"verdict":        {`"verdict":"clean"`, `"verdict":"ok"`},
		"kind":           {`"kind":"text"`, `"kind":"html"`},
		"lang":           {`"lang":"en"`, `"lang":"klingon"`},
		"rank":           {`"rank":"elite"`, `"rank":"admin"`},
		"username":       {`"username":"alice_01"`, `"username":"Alice<b>"`},
		"user id":        {`"user_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"`, `"user_id":"x"`},
		"network tag":    {`"network_tag":"0123456789abcdef"`, `"network_tag":"0123"`},
		"flag":           {`"blocking_flags":[]`, `"blocking_flags":["copyright"]`},
		"duplicate flag": {`"blocking_flags":[]`, `"blocking_flags":["spam","spam"]`},
		"purpose":        {`"purpose":null`, `"purpose":"profile"`},
		"revision":       {`"revision":1`, `"revision":101`},
		"reports":        {`"severe_reports":0`, `"severe_reports":2`},
		"created":        {`"created_at":"2026-11-03T09:00:00Z"`, `"created_at":"yesterday"`},
		"size":           {`"size_bytes":1234`, `"size_bytes":4194304`},
		"paste id":       {`"paste_id":"Ab3dE5gH9jK1"`, `"paste_id":"Ab3dE5gH9jK2"`},
		"missing exists": {`"exists":true,`, ``},
		"null verdict":   {`"verdict":"clean"`, `"verdict":null`},
		"title too long": {`"title":"nginx notes"`, `"title":"` + strings.Repeat("x", 4097) + `"`},
	}
	for name, c := range cases {
		body := strings.Replace(good, c[0], c[1], 1)
		cl := client(t, answer(`{"items":[`+body+`]}`))
		if _, err := cl.Facts(context.Background(), []string{"Ab3dE5gH9jK1"}); !errors.Is(err, ErrMalformed) {
			t.Errorf("%s accepted: %v", name, err)
		}
	}
	cl := client(t, answer(`{"items":[]}`))
	if _, err := cl.Facts(context.Background(), []string{"Ab3dE5gH9jK1"}); !errors.Is(err, ErrMalformed) {
		t.Fatal("short answer accepted")
	}
}

func TestFactsBatches(t *testing.T) {
	var sizes []int
	cl := client(t, func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			PasteIDs []string `json:"paste_ids"`
		}
		_ = json.NewDecoder(r.Body).Decode(&req)
		sizes = append(sizes, len(req.PasteIDs))
		items := make([]json.RawMessage, len(req.PasteIDs))
		for i, id := range req.PasteIDs {
			items[i] = json.RawMessage(strings.Replace(good, "Ab3dE5gH9jK1", id, 1))
		}
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{"items": items})
	})
	ids := make([]string, 230)
	for i := range ids {
		ids[i] = "Ab3dE5gH9" + string(rune('a'+i/26)) + string(rune('a'+i%26)) + "K"
	}
	facts, err := cl.Facts(context.Background(), ids)
	if err != nil || len(facts) != 230 || len(sizes) != 3 || sizes[0] != 100 || sizes[2] != 30 {
		t.Fatalf("%v %v", sizes, err)
	}
}

func TestFeedValidation(t *testing.T) {
	ok := `{"items":[{"seq":5,"paste_id":"Ab3dE5gH9jK1","user_id":null,"cause":"created","at":"2026-11-03T09:00:00Z"},
{"seq":6,"paste_id":null,"user_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b","cause":"ban","at":"2026-11-03T09:00:00Z"}],"tail":6,"gap":false}`
	f, err := client(t, answer(ok)).Feed(context.Background(), 4, 500)
	if err != nil || len(f.Items) != 2 || *f.Tail != 6 {
		t.Fatalf("%+v %v", f, err)
	}
	for name, body := range map[string]string{
		"seq not after cursor": strings.Replace(ok, `"seq":5`, `"seq":4`, 1),
		"unordered":            strings.Replace(ok, `"seq":6`, `"seq":5`, 1),
		"user cause on paste":  strings.Replace(ok, `"cause":"created"`, `"cause":"ban"`, 1),
		"paste cause on user":  strings.Replace(ok, `"cause":"ban"`, `"cause":"edited"`, 1),
		"unknown cause":        strings.Replace(ok, `"cause":"created"`, `"cause":"liked"`, 1),
		"tail behind":          strings.Replace(ok, `"tail":6`, `"tail":3`, 1),
		"no gap":               strings.Replace(ok, `,"gap":false`, ``, 1),
		"bad paste id":         strings.Replace(ok, `"Ab3dE5gH9jK1"`, `"../../etc"`, 1),
		"bad time":             strings.Replace(ok, `"at":"2026-11-03T09:00:00Z"`, `"at":"now"`, 1),
	} {
		if _, err := client(t, answer(body)).Feed(context.Background(), 4, 500); !errors.Is(err, ErrMalformed) {
			t.Errorf("%s accepted: %v", name, err)
		}
	}
}

func TestRecentValidation(t *testing.T) {
	ok := `{"items":[{"paste_id":"Ab3dE5gH9jK1","created_at":"2026-11-03T09:00:00Z"}],"next":"AAAAAAAAAAAAAAAAAAAA"}`
	p, err := client(t, answer(ok)).Recent(context.Background(), time.Now(), "", 100)
	if err != nil || len(p.Items) != 1 || *p.Next == "" {
		t.Fatalf("%+v %v", p, err)
	}
	if _, err := client(t, answer(strings.Replace(ok, "AAAAAAAAAAAAAAAAAAAA", "a b", 1))).Recent(context.Background(), time.Now(), "", 100); err == nil {
		t.Fatal("bad cursor accepted")
	}
}
