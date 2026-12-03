package loadgen

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func eventTarget(t *testing.T, refuseAfter int64) (*httptest.Server, *atomic.Int64) {
	t.Helper()
	var streams atomic.Int64
	var creates atomic.Int64
	notify := make(chan struct{}, 64)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/events/tokens":
			var body struct {
				Topics []string `json:"topics"`
			}
			data, _ := io.ReadAll(r.Body)
			if json.Unmarshal(data, &body) != nil || len(body.Topics) == 0 {
				w.WriteHeader(422)
				return
			}
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(201)
			_, _ = io.WriteString(w, `{"token":"dxe_`+strings.Repeat("A", 43)+`","expires_at":"2026-11-11T12:10:00Z","topics":["live"]}`)
		case r.URL.Path == "/api/v1/events":
			if r.Header.Get("Authorization") != "Bearer dxe_"+strings.Repeat("A", 43) {
				w.WriteHeader(401)
				return
			}
			if streams.Add(1) > refuseAfter {
				w.Header().Set("Retry-After", "30")
				w.WriteHeader(429)
				return
			}
			w.Header().Set("Content-Type", "text/event-stream")
			_, _ = io.WriteString(w, "event: ready\ndata: {\"topics\":[\"live\"],\"resumed\":false}\n\n: ka\n\n")
			w.(http.Flusher).Flush()
			for {
				select {
				case <-r.Context().Done():
					return
				case <-notify:
					_, _ = io.WriteString(w, "id: AQ\nevent: live.item\ndata: {\"seq\":1}\n\n")
					w.(http.Flusher).Flush()
				}
			}
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/pastes":
			n := creates.Add(1)
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(201)
			_, _ = io.WriteString(w, `{"paste":{"id":"Ab3dE5gH9jK`+string(rune('A'+n%26))+`"},"delete_token":null}`)
			go func() {
				time.Sleep(5 * time.Millisecond)
				for range 2 {
					notify <- struct{}{}
				}
			}()
		default:
			w.WriteHeader(404)
		}
	}))
	t.Cleanup(srv.Close)
	return srv, &streams
}

func TestEventsModeHoldsStreamsAndMeasuresDelivery(t *testing.T) {
	srv, streams := eventTarget(t, 2)
	var out, errOut bytes.Buffer
	code := Main(context.Background(), []string{"--url", srv.URL, "--duration", "700ms", "--mix", "health=1", "--rate", "5",
		"--streams", "3", "--publish-rate", "5", "--json"}, &out, &errOut, env(map[string]string{"DOXLAND_API_KEY": key}))
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errOut.String())
	}
	var rep Report
	if err := json.Unmarshal(out.Bytes(), &rep); err != nil || rep.Events == nil {
		t.Fatalf("report %q %v", out.String(), err)
	}
	e := rep.Events
	if streams.Load() != 3 || e.Opened != 2 || e.Refused["status_429"] != 1 || e.Events["ready"] != 2 || e.Keepalives < 2 {
		t.Fatalf("streams %+v", e)
	}
	if e.Published < 1 || e.Events["live.item"] < 1 || e.DeliveryMS.Max <= 0 {
		t.Fatalf("delivery %+v", e)
	}
}

func TestEventsOptionsAreValidated(t *testing.T) {
	for _, args := range [][]string{
		{"--streams", "-1"},
		{"--streams", "5000"},
		{"--streams", "1", "--topics", "bad"},
		{"--streams", "1", "--topics", "live,live"},
		{"--streams", "1", "--topics", strings.Repeat("live,", 16) + "me"},
		{"--publish-rate", "1"},
		{"--streams", "1", "--publish-rate", "51"},
	} {
		if _, err := parse(append([]string{"--duration", "1s"}, args...), env(nil)); err == nil {
			t.Errorf("accepted %v", args)
		}
	}
	cfg, err := parse([]string{"--duration", "1s", "--streams", "2", "--topics", "me,paste:Ab3dE5gH9jK1"}, env(nil))
	if err != nil || cfg.Streams != 2 || len(cfg.Topics) != 2 {
		t.Fatalf("%+v %v", cfg, err)
	}
}

func TestV1ReadsAndConditionalRequests(t *testing.T) {
	var conditional, plain atomic.Int64
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.URL.Path == "/api/v1/pastes/Ab3dE5gH9jK1" && r.Header.Get("If-None-Match") == `"tag"`:
			conditional.Add(1)
			w.WriteHeader(304)
		case r.URL.Path == "/api/v1/pastes/Ab3dE5gH9jK1":
			plain.Add(1)
			w.Header().Set("ETag", `"tag"`)
			_, _ = io.WriteString(w, `{}`)
		case strings.HasPrefix(r.URL.Path, "/api/v1/"):
			_, _ = io.WriteString(w, `{}`)
		default:
			w.WriteHeader(404)
		}
	}))
	defer srv.Close()
	var out bytes.Buffer
	code := Main(context.Background(), []string{"--url", srv.URL, "--requests", "400", "--concurrency", "1", "--ids", "Ab3dE5gH9jK1",
		"--mix", "etag=1,trending=1,stats=1,ranks=1,discover=1,comments=1,reactions=1,revisions=1", "--json"}, &out, io.Discard, env(nil))
	if code != 0 {
		t.Fatalf("exit %d", code)
	}
	var rep Report
	if err := json.Unmarshal(out.Bytes(), &rep); err != nil {
		t.Fatal(err)
	}
	for _, op := range []string{"trending", "stats", "ranks", "discover", "comments", "reactions", "revisions", "etag"} {
		if rep.Ops[op] == nil {
			t.Fatalf("op %s missing from %v", op, out.String())
		}
	}
	if plain.Load() != 1 || conditional.Load() < 1 || rep.Ops["etag"].Status["304"] < 1 {
		t.Fatalf("etag: %d plain, %d conditional, %v", plain.Load(), conditional.Load(), rep.Ops["etag"].Status)
	}
}
