package loadgen

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"doxland/cli/internal/api"
)

const key = "doxland_abcdefghijklmnopqrstuvwxyz012345"

type target struct {
	server  *httptest.Server
	creates atomic.Int64
	reads   atomic.Int64
	mu      sync.Mutex
	bodies  []api.CreatePaste
	auth    []string
}

func newTarget(t *testing.T) *target {
	tg := &target{}
	tg.server = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		tg.mu.Lock()
		tg.auth = append(tg.auth, r.Header.Get("Authorization"))
		tg.mu.Unlock()
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/pastes":
			var body api.CreatePaste
			data, _ := io.ReadAll(r.Body)
			if err := json.Unmarshal(data, &body); err != nil {
				w.WriteHeader(422)
				return
			}
			tg.mu.Lock()
			tg.bodies = append(tg.bodies, body)
			tg.mu.Unlock()
			n := tg.creates.Add(1)
			w.WriteHeader(201)
			_, _ = w.Write([]byte(`{"paste":{"id":"Ab3dE5gH9j` + string(rune('A'+n%26)) + string(rune('a'+n%26)) + `"},"delete_token":null}`))
		case strings.HasPrefix(r.URL.Path, "/api/v1/pastes/") || strings.HasPrefix(r.URL.Path, "/raw/"):
			tg.reads.Add(1)
			_, _ = w.Write([]byte(`{"paste":{},"content":"x"}`))
		case r.URL.Path == "/api/v1/health" || r.URL.Path == "/api/v1/languages" || r.URL.Path == "/api/v1/pastes":
			_, _ = w.Write([]byte(`{}`))
		default:
			w.WriteHeader(404)
		}
	}))
	t.Cleanup(tg.server.Close)
	return tg
}

func env(values map[string]string) func(string) string {
	return func(name string) string { return values[name] }
}

func TestParseMix(t *testing.T) {
	mix, err := ParseMix("get=3, raw=1,create=0")
	if err != nil || mix["get"] != 3 || mix["raw"] != 1 || mix["create"] != 0 {
		t.Fatalf("mix %v %v", mix, err)
	}
	for _, bad := range []string{"", "get", "get=x", "get=-1", "drop=1", "get=1,get=2", "get=0", "get=1001"} {
		if _, err := ParseMix(bad); err == nil {
			t.Fatalf("accepted %q", bad)
		}
	}
}

func TestParseRefusesUnsafeTargets(t *testing.T) {
	bad := [][]string{
		{"--url", "http://doxland.example"},
		{"--url", "https://10.0.0.1"},
		{"--url", "http://127.0.0.1:1", "--concurrency", "0"},
		{"--url", "http://127.0.0.1:1", "--duration", "0s"},
		{"--url", "http://127.0.0.1:1", "--size", "0"},
		{"--url", "http://127.0.0.1:1", "--ids", "../etc/passwd"},
		{"--url", "http://127.0.0.1:1", "extra"},
	}
	for _, args := range bad {
		if _, err := parse(args, env(nil)); err == nil {
			t.Fatalf("accepted %v", args)
		}
	}
	if _, err := parse([]string{"--url", "http://doxland.example", "--allow-remote"}, env(map[string]string{"DOXLAND_API_KEY": key})); err == nil {
		t.Fatal("an API key over plain http to a remote host was accepted")
	}
	if _, err := parse([]string{"--url", "https://doxland.example", "--allow-remote"}, env(map[string]string{"DOXLAND_API_KEY": key})); err != nil {
		t.Fatalf("https remote with --allow-remote: %v", err)
	}
	if _, err := parse([]string{}, env(map[string]string{"DOXLAND_API_KEY": "nope"})); err == nil {
		t.Fatal("a malformed API key was accepted")
	}
}

func TestRunReportsPerOperation(t *testing.T) {
	tg := newTarget(t)
	var stdout, stderr bytes.Buffer
	code := Main(context.Background(), []string{"--url", tg.server.URL, "--requests", "200", "--duration", "30s", "--concurrency", "4", "--mix", "get=5,raw=3,list=1,health=1,create=1", "--json", "--seed", "3"}, &stdout, &stderr, env(map[string]string{"DOXLAND_API_KEY": key}))
	if code != 0 {
		t.Fatalf("exit %d: %s", code, stderr.String())
	}
	var rep Report
	if err := json.Unmarshal(stdout.Bytes(), &rep); err != nil {
		t.Fatalf("report %s", stdout.String())
	}
	if rep.Seeded != 3 || rep.Total < 195 || rep.Total > 200+int64(4) || rep.TransportErrors != 0 {
		t.Fatalf("report %+v", rep)
	}
	for _, op := range []string{"get", "raw"} {
		s := rep.Ops[op]
		if s == nil || s.Count == 0 || s.Status["200"] != int(s.Count) || s.LatencyMS.Max < s.LatencyMS.P50 {
			t.Fatalf("%s stats %+v", op, s)
		}
	}
	tg.mu.Lock()
	defer tg.mu.Unlock()
	for _, body := range tg.bodies {
		if body.Visibility != "unlisted" || body.Expiry != "10m" || body.Pow != nil || len(body.Content) != 512 {
			t.Fatalf("created paste %+v", body)
		}
	}
	for _, auth := range tg.auth {
		if auth != "Bearer "+key {
			t.Fatal("a request went out without the API key")
		}
	}
}

func TestRunWithRateAndText(t *testing.T) {
	tg := newTarget(t)
	var stdout, stderr bytes.Buffer
	code := Main(context.Background(), []string{"--url", tg.server.URL, "--duration", "300ms", "--rate", "50", "--mix", "health=1", "--concurrency", "2"}, &stdout, &stderr, env(nil))
	if code != 0 {
		t.Fatalf("exit %d: %s", code, stderr.String())
	}
	if !strings.Contains(stdout.String(), "health") || !strings.Contains(stdout.String(), "200=") || !strings.Contains(stdout.String(), "P95 MS") {
		t.Fatalf("text report %q", stdout.String())
	}
	if n := tg.reads.Load() + tg.creates.Load(); n != 0 {
		t.Fatalf("unexpected traffic %d", n)
	}
}

func TestRunAgainstDeadTargetFails(t *testing.T) {
	dead := httptest.NewServer(http.NotFoundHandler())
	dead.Close()
	var stdout, stderr bytes.Buffer
	code := Main(context.Background(), []string{"--url", dead.URL, "--requests", "5", "--mix", "health=1", "--concurrency", "1"}, &stdout, &stderr, env(nil))
	if code != 1 {
		t.Fatalf("exit %d", code)
	}
}

func TestLatencyPercentiles(t *testing.T) {
	s := &OpStats{}
	for i := 100; i >= 1; i-- {
		s.samples = append(s.samples, time.Duration(i)*time.Millisecond)
	}
	s.finish()
	want := Latency{P50: 50, P90: 90, P95: 95, P99: 99, Max: 100}
	if s.LatencyMS != want {
		t.Fatalf("latency %+v, want %+v", s.LatencyMS, want)
	}
	empty := &OpStats{}
	empty.finish()
	if empty.LatencyMS != (Latency{}) {
		t.Fatalf("empty latency %+v", empty.LatencyMS)
	}
}

func TestUsage(t *testing.T) {
	var stdout, stderr bytes.Buffer
	if code := Main(context.Background(), []string{"--bogus"}, &stdout, &stderr, env(nil)); code != 2 {
		t.Fatalf("exit %d", code)
	}
	if code := Main(context.Background(), []string{"-h"}, &stdout, &stderr, env(nil)); code != 0 || !strings.Contains(stdout.String(), "usage: loadgen") {
		t.Fatalf("help exit %d", code)
	}
}

func TestHTMLOperationsFetchPagesAsHTML(t *testing.T) {
	var mu sync.Mutex
	seen := map[string]string{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seen[r.URL.Path] = r.Header.Get("Accept") + "|" + r.Header.Get("Accept-Language")
		mu.Unlock()
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_, _ = w.Write([]byte("<!DOCTYPE html><title>x</title>"))
	}))
	t.Cleanup(server.Close)
	var out, errOut bytes.Buffer
	code := Main(context.Background(), []string{"--url", server.URL, "--requests", "40", "--concurrency", "2", "--mix", "home=1,page=1", "--ids", "Ab3dE5gH9jK1", "--json"}, &out, &errOut, env(nil))
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errOut.String())
	}
	var rep Report
	if err := json.Unmarshal(out.Bytes(), &rep); err != nil {
		t.Fatal(err)
	}
	if rep.Ops["home"] == nil || rep.Ops["page"] == nil || rep.Total != 40 {
		t.Fatalf("report %+v", rep)
	}
	mu.Lock()
	defer mu.Unlock()
	if seen["/"] != "text/html|en" || seen["/p/Ab3dE5gH9jK1"] != "text/html|en" {
		t.Fatalf("requests %v", seen)
	}
	if len(seen) != 2 {
		t.Fatalf("unexpected paths %v", seen)
	}
}

func TestDiffAndFeedOperations(t *testing.T) {
	var mu sync.Mutex
	seen := map[string]string{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seen[r.URL.Path] = r.Header.Get("Accept")
		mu.Unlock()
		_, _ = w.Write([]byte("{}"))
	}))
	t.Cleanup(server.Close)
	var out, errOut bytes.Buffer
	code := Main(context.Background(), []string{"--url", server.URL, "--requests", "30", "--concurrency", "2", "--mix", "diff=1,feed=1", "--ids", "Ab3dE5gH9jK1", "--json"}, &out, &errOut, env(nil))
	if code != 0 {
		t.Fatalf("exit %d: %s", code, errOut.String())
	}
	var rep Report
	if err := json.Unmarshal(out.Bytes(), &rep); err != nil {
		t.Fatal(err)
	}
	if rep.Ops["diff"] == nil || rep.Ops["feed"] == nil || rep.Total != 30 {
		t.Fatalf("report %+v", rep)
	}
	mu.Lock()
	defer mu.Unlock()
	if seen["/api/v1/pastes/Ab3dE5gH9jK1/diff/1/2"] != "application/json" || seen["/feed/recent.atom"] != "application/atom+xml" || len(seen) != 2 {
		t.Fatalf("requests %v", seen)
	}
}

func TestDiffNeedsExplicitIDs(t *testing.T) {
	var out, errOut bytes.Buffer
	if code := Main(context.Background(), []string{"--requests", "1", "--mix", "diff=1"}, &out, &errOut, env(nil)); code != 2 || !strings.Contains(errOut.String(), "--ids") {
		t.Fatalf("exit %d: %s", code, errOut.String())
	}
}
