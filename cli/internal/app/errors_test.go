package app

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

func TestFlagErrorsAreActionable(t *testing.T) {
	cases := []struct {
		args []string
		want string
	}{
		{[]string{"paste", "--titel", "x"}, "unknown flag --titel for doxland paste (did you mean --title?)"},
		{[]string{"list", "--limit", "many"}, "invalid value for --limit: number of pastes"},
		{[]string{"paste", "--burn=maybe"}, "invalid value for --burn: destroy the paste"},
		{[]string{"paste", "--title"}, "--title needs a value: title"},
		{[]string{"--jsno", "list"}, "unknown flag --jsno for doxland (did you mean --json?)"},
		{[]string{"lsit"}, `unknown command "lsit" (did you mean list?)`},
		{[]string{"--timeout", "0s", "list"}, "--timeout must be between 1s and 1h"},
		{[]string{"list", "--timeout", "2h"}, "--timeout must be between 1s and 1h"},
		{[]string{"list", "--retries", "9"}, "--retries must be between 0 and 5"},
		{[]string{"zzzzzzzz"}, `unknown command "zzzzzzzz"`},
	}
	for _, c := range cases {
		r := run(t, options{}, c.args...)
		expectCode(t, r, ExitUsage)
		if !strings.Contains(r.stderr, c.want) {
			t.Errorf("%v: stderr %q, want %q", c.args, r.stderr, c.want)
		}
	}
	r := run(t, options{}, "zzzzzzzz")
	if strings.Contains(r.stderr, "did you mean") {
		t.Fatalf("far-off word got a suggestion: %q", r.stderr)
	}
	r = run(t, options{}, "paste", "--"+strings.Repeat("\x1b", 80))
	if strings.Contains(r.stderr, "\x1b") {
		t.Fatal("control characters from an unknown flag reached the terminal")
	}
}

func TestErrorsCarryHints(t *testing.T) {
	f := newFake(t)
	f.status["/api/v1/pastes/Ab3dE5gH9jK1"] = 404
	r := run(t, options{}, "--url", f.server.URL, "get", "Ab3dE5gH9jK1")
	expectCode(t, r, ExitNotFound)
	if !strings.Contains(r.stderr, "hint: check the paste id or URL") {
		t.Fatalf("stderr %q", r.stderr)
	}
	r = run(t, options{}, "--url", f.server.URL, "--json", "get", "Ab3dE5gH9jK1")
	var body struct {
		Error struct {
			Hint string `json:"hint"`
			Code string `json:"code"`
		} `json:"error"`
	}
	if err := json.Unmarshal([]byte(r.stderr), &body); err != nil || body.Error.Hint == "" || body.Error.Code != "not_found" {
		t.Fatalf("json error %q", r.stderr)
	}
	closed := f.server.URL
	f.server.Close()
	r = run(t, options{}, "--url", closed, "--json", "--retries", "1", "langs")
	expectCode(t, r, ExitUnavailable)
	var transport struct {
		Error struct {
			Transport string `json:"transport"`
			Hint      string `json:"hint"`
		} `json:"error"`
	}
	if err := json.Unmarshal([]byte(r.stderr), &transport); err != nil || transport.Error.Transport != "refused" || !strings.Contains(transport.Error.Hint, "--url") {
		t.Fatalf("transport json %q", r.stderr)
	}
	redirector := newFake(t)
	redirector.server.Config.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "https://doxland.example"+r.URL.Path, http.StatusMovedPermanently)
	})
	r = run(t, options{}, "--url", redirector.server.URL, "langs")
	if !strings.Contains(r.stderr, "hint: the server redirects to https://doxland.example; use --url https://doxland.example") {
		t.Fatalf("redirect hint %q", r.stderr)
	}
}

func TestPing(t *testing.T) {
	f := newFake(t)
	r := run(t, options{}, "--url", f.server.URL, "ping")
	expectCode(t, r, ExitOK)
	if !strings.HasPrefix(r.stdout, f.server.URL+" ok (") || !strings.Contains(r.stdout, "api key not set") {
		t.Fatalf("ping %q", r.stdout)
	}
	r = run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", f.server.URL, "--json", "ping")
	expectCode(t, r, ExitOK)
	if !strings.Contains(r.stdout, `"api_key": "accepted"`) {
		t.Fatalf("ping json %q", r.stdout)
	}
	r = run(t, options{env: map[string]string{"DOXLAND_API_KEY": "doxland_ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ"}}, "--url", f.server.URL, "ping")
	expectCode(t, r, ExitAuth)
	if !strings.Contains(r.stderr, "hint: check the API key") {
		t.Fatalf("bad key %q", r.stderr)
	}
	expectCode(t, run(t, options{}, "--url", f.server.URL, "ping", "extra"), ExitUsage)
}

var idempotencyHeader = regexp.MustCompile(`^"[A-Za-z0-9_-]{32}"$`)

func TestCreateSendsAnIdempotencyKeyAndResolvesSpentProofs(t *testing.T) {
	f := newFake(t)
	expectCode(t, run(t, options{stdin: "one"}, "--url", f.server.URL, "paste"), ExitOK)
	expectCode(t, run(t, options{stdin: "two"}, "--url", f.server.URL, "paste"), ExitOK)
	var keys []string
	f.mu.Lock()
	for _, req := range f.requests {
		if req.URL.Path == "/api/v1/pastes" && req.Method == http.MethodPost {
			keys = append(keys, req.Header.Get("Idempotency-Key"))
		}
	}
	f.mu.Unlock()
	if len(keys) != 2 || keys[0] == keys[1] || !idempotencyHeader.MatchString(keys[0]) || !idempotencyHeader.MatchString(keys[1]) {
		t.Fatalf("idempotency keys %q", keys)
	}

	g := newFake(t)
	g.powFails = 1
	expectCode(t, run(t, options{stdin: "three"}, "--url", g.server.URL, "paste"), ExitOK)
	var challenges int
	keys = nil
	g.mu.Lock()
	for _, req := range g.requests {
		switch {
		case req.URL.Path == "/api/v1/pow/challenge":
			challenges++
		case req.URL.Path == "/api/v1/pastes" && req.Method == http.MethodPost:
			keys = append(keys, req.Header.Get("Idempotency-Key"))
		}
	}
	g.mu.Unlock()
	if challenges != 2 || len(keys) != 2 || keys[0] != keys[1] {
		t.Fatalf("spent proof: %d challenges, keys %q", challenges, keys)
	}
}

func TestExpiredChallengesAreRefetchedThenRefused(t *testing.T) {
	f := newFake(t)
	f.expired = true
	r := run(t, options{stdin: "x"}, "--url", f.server.URL, "paste")
	expectCode(t, r, ExitFailure)
	if !strings.Contains(r.stderr, "challenge expired") || !strings.Contains(r.stderr, "hint: the proof of work did not finish in time") {
		t.Fatalf("stderr %q", r.stderr)
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	challenges, creates := 0, 0
	for _, req := range f.requests {
		switch req.URL.Path {
		case "/api/v1/pow/challenge":
			challenges++
		case "/api/v1/pastes":
			creates++
		}
	}
	if challenges != solveAttempts || creates != 0 {
		t.Fatalf("%d challenges, %d creates", challenges, creates)
	}
}

func TestOversizedFileIsRefusedBeforeReading(t *testing.T) {
	path := filepath.Join(t.TempDir(), "big.txt")
	fh, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := fh.Truncate(1 << 30); err != nil {
		t.Fatal(err)
	}
	_ = fh.Close()
	f := newFake(t)
	r := run(t, options{}, "--url", f.server.URL, "paste", path)
	expectCode(t, r, ExitUsage)
	if !strings.Contains(r.stderr, "larger than 2 MiB") {
		t.Fatalf("stderr %q", r.stderr)
	}
}

func TestSuggest(t *testing.T) {
	cases := map[string]string{"lsit": "list", "pste": "paste", "conf": "config", "x": "", "": "", "deletee": "delete", "comp": "completion",
		"hsitory": "history", "frok": "fork", "qe": "qr", "edti": "edit", "trendign": "trending", "stast": "stats"}
	for in, want := range cases {
		if got := suggest(in, commandNames()); got != want {
			t.Errorf("suggest(%q) = %q, want %q", in, got, want)
		}
	}
	if suggest(strings.Repeat("a", 65), commandNames()) != "" {
		t.Fatal("long words are compared")
	}
	if distance("kitten", "sitting") != 3 || distance("", "abc") != 3 || distance("ab", "ab") != 0 || distance("lsit", "list") != 1 {
		t.Fatal("edit distance")
	}
}
