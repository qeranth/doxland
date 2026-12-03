package app

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/config"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/pow"
)

const (
	testKey   = "doxland_abcdefghijklmnopqrstuvwxyz012345"
	testToken = "dlt_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
)

var testChallenge = fmt.Sprintf("v1.paste.16.%d.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg", time.Now().Add(10*time.Minute).Unix())

type result struct {
	code   int
	stdout string
	stderr string
}

type options struct {
	stdin      string
	env        map[string]string
	prompts    []string
	stdoutTTY  bool
	stdinTTY   bool
	configPath string
}

func run(t *testing.T, o options, args ...string) result {
	t.Helper()
	var stdout, stderr bytes.Buffer
	prompts := append([]string(nil), o.prompts...)
	path := o.configPath
	if path == "" {
		path = filepath.Join(t.TempDir(), "doxland", "config.toml")
	}
	sys := IO{
		Stdin:       strings.NewReader(o.stdin),
		Stdout:      &stdout,
		Stderr:      &stderr,
		StdinIsTTY:  o.stdinTTY,
		StdoutIsTTY: o.stdoutTTY,
		Getenv:      func(name string) string { return o.env[name] },
		ConfigPath:  func() (string, error) { return path, nil },
		RetryDelay:  time.Millisecond,
	}
	if o.prompts != nil {
		sys.Prompt = func(string) (string, error) {
			if len(prompts) == 0 {
				return "", errors.New("no more input")
			}
			value := prompts[0]
			prompts = prompts[1:]
			return value, nil
		}
	}
	code := Run(context.Background(), args, sys)
	return result{code: code, stdout: stdout.String(), stderr: stderr.String()}
}

func expectCode(t *testing.T, r result, code int) {
	t.Helper()
	if r.code != code {
		t.Fatalf("exit %d, want %d\nstdout: %s\nstderr: %s", r.code, code, r.stdout, r.stderr)
	}
}

func TestPasteAnonymousSolvesPow(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "hello\n"}, "--url", f.server.URL, "paste", "--title", "greeting", "--expire", "1d")
	expectCode(t, r, ExitOK)
	if !strings.HasPrefix(r.stdout, f.server.URL+"/p/Ab3dE5gH9j01\n") {
		t.Fatalf("stdout %q", r.stdout)
	}
	if !strings.Contains(r.stderr, testToken) || strings.Contains(r.stdout, testToken) {
		t.Fatal("the delete token must be printed once, on stderr only")
	}
	req, body := f.last("/api/v1/pastes")
	if req.Header.Get("Authorization") != "" {
		t.Fatal("anonymous paste sent an Authorization header")
	}
	var sent api.CreatePaste
	if err := json.Unmarshal(body, &sent); err != nil || sent.Pow == nil || !pow.Check(sent.Pow.Challenge, sent.Pow.Nonce, 16) {
		t.Fatalf("pow missing or invalid: %s", body)
	}
	if sent.Title != "greeting" || sent.Expiry != "1d" || sent.Content != "hello\n" || sent.Syntax != "text" || !sent.CommentsEnabled {
		t.Fatalf("sent %+v", sent)
	}
	if strings.Contains(string(body), `"password"`) || !strings.Contains(string(body), `"burn_after_read":false`) {
		t.Fatalf("CLI 1.5 never sends a server-side password member: %s", body)
	}
}

func TestPasteNoPowAndKey(t *testing.T) {
	f := newFake(t)
	expectCode(t, run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--no-pow"), ExitOK)
	_, body := f.last("/api/v1/pastes")
	if !strings.Contains(string(body), `"pow":null`) {
		t.Fatalf("expected pow null: %s", body)
	}
	r := run(t, options{stdin: "y", env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", f.server.URL, "paste", "--visibility", "private")
	expectCode(t, r, ExitOK)
	req, body := f.last("/api/v1/pastes")
	if req.Header.Get("Authorization") != "Bearer "+testKey || !strings.Contains(string(body), `"pow":null`) {
		t.Fatal("API key paste must authenticate and skip PoW")
	}
	if strings.Contains(r.stderr, "delete token") {
		t.Fatal("owned pastes have no delete token")
	}
	if strings.Contains(r.stdout+r.stderr, testKey) {
		t.Fatal("the API key leaked into the output")
	}
}

func TestPasteFilesDetectsSyntaxAndTitle(t *testing.T) {
	f := newFake(t)
	dir := t.TempDir()
	goFile := filepath.Join(dir, "main.go")
	if err := os.WriteFile(goFile, []byte("package main\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	mk := filepath.Join(dir, "Makefile")
	if err := os.WriteFile(mk, []byte("all:\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	r := run(t, options{}, "paste", goFile, "--no-pow", "--url", f.server.URL, mk, "--json")
	expectCode(t, r, ExitOK)
	var out struct {
		Pastes []createdPaste `json:"pastes"`
	}
	if err := json.Unmarshal([]byte(r.stdout), &out); err != nil || len(out.Pastes) != 2 {
		t.Fatalf("json output %s", r.stdout)
	}
	if out.Pastes[0].Title != "main.go" || out.Pastes[0].Syntax != "go" || out.Pastes[1].Syntax != "makefile" {
		t.Fatalf("pastes %+v", out.Pastes)
	}
	if out.Pastes[0].DeleteToken == nil || *out.Pastes[0].DeleteToken != testToken {
		t.Fatal("json output must carry the delete token")
	}
}

func TestEncryptedRoundTrip(t *testing.T) {
	f := newFake(t)
	plaintext := "top secret\r\n\tline \u2014 \u00fcnicode\n"
	r := run(t, options{stdin: plaintext}, "--url", f.server.URL, "paste", "--encrypt", "--no-pow", "--title", "hidden title", "--syntax", "go")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	base, key, ok := strings.Cut(link, "#k2=")
	if !ok || len(key) != 43 {
		t.Fatalf("link %q", link)
	}
	_, body := f.last("/api/v1/pastes")
	for _, secret := range []string{key, "top secret", "hidden title"} {
		if strings.Contains(string(body), secret) {
			t.Fatalf("%q reached the server", secret)
		}
	}
	var sent api.CreatePaste
	_ = json.Unmarshal(body, &sent)
	raw, err := e2e.Dearmor(sent.Content)
	if err != nil || !sent.Encrypted || sent.Syntax != "text" || sent.Title != "" {
		t.Fatalf("sent %+v %v", sent, err)
	}
	if env, err := e2e.ParsePaste(raw); err != nil || env.Header.Mode != e2e.ModeKey || env.Header.Revision != 0 {
		t.Fatalf("envelope %v", err)
	}
	got := run(t, options{}, "get", link)
	expectCode(t, got, ExitOK)
	if got.stdout != plaintext {
		t.Fatalf("decrypted %q", got.stdout)
	}
	view := run(t, options{}, "get", link, "--json")
	expectCode(t, view, ExitOK)
	if !strings.Contains(view.stdout, `"title": "hidden title"`) || !strings.Contains(view.stdout, `"syntax": "go"`) || !strings.Contains(view.stdout, `"version": 2`) {
		t.Fatalf("json %s", view.stdout)
	}
	missing := run(t, options{}, "get", base)
	expectCode(t, missing, ExitCrypto)
	wrong := run(t, options{}, "get", base+"#k2=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8")
	expectCode(t, wrong, ExitCrypto)
	if !strings.Contains(wrong.stderr, "cannot be decrypted") {
		t.Fatalf("stderr %q", wrong.stderr)
	}
	v1Link := run(t, options{}, "get", base+"#k=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8")
	expectCode(t, v1Link, ExitCrypto)
	malformed := run(t, options{}, "get", base+"#k2=short")
	expectCode(t, malformed, ExitCrypto)
	if !strings.Contains(malformed.stderr, "malformed") {
		t.Fatalf("stderr %q", malformed.stderr)
	}
	envelope := run(t, options{}, "get", base, "--json")
	expectCode(t, envelope, ExitOK)
	if !strings.Contains(envelope.stdout, `"decrypted": false`) {
		t.Fatalf("json %s", envelope.stdout)
	}
}

func TestEncryptedWithPassphrase(t *testing.T) {
	f := newFake(t)
	dir := t.TempDir()
	file := filepath.Join(dir, "notes.txt")
	if err := os.WriteFile(file, []byte("k\u0131sa not\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	r := run(t, options{stdin: "\u0130stanbul parolas\u0131\n"}, "--url", f.server.URL, "paste", "--passphrase-stdin", "--no-pow", file)
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	_, body := f.last("/api/v1/pastes")
	if strings.Contains(string(body), "parolas") {
		t.Fatal("the passphrase reached the server")
	}
	var sent api.CreatePaste
	_ = json.Unmarshal(body, &sent)
	raw, _ := e2e.Dearmor(sent.Content)
	env, err := e2e.ParsePaste(raw)
	if err != nil || env.Header.Mode != e2e.ModeKeyPassphrase || env.Header.Argon != e2e.KeyPassphraseDefault {
		t.Fatalf("envelope %v", err)
	}
	expectCode(t, run(t, options{}, "get", link), ExitUsage)
	ok := run(t, options{stdin: "\u0130stanbul parolas\u0131"}, "get", link, "--passphrase-stdin")
	expectCode(t, ok, ExitOK)
	if ok.stdout != "k\u0131sa not\n" {
		t.Fatalf("decrypted %q", ok.stdout)
	}
	prompted := run(t, options{prompts: []string{"\u0130stanbul parolas\u0131"}}, "get", link, "--passphrase")
	expectCode(t, prompted, ExitOK)
	bad := run(t, options{stdin: "wrong"}, "get", link, "--passphrase-stdin")
	expectCode(t, bad, ExitCrypto)
	if !strings.Contains(bad.stderr, "cannot be decrypted") {
		t.Fatalf("stderr %q", bad.stderr)
	}
}

func TestPasswordAndBurnAreEncryptedEndToEnd(t *testing.T) {
	f := newFake(t)
	secret := "correct horse battery"
	r := run(t, options{prompts: []string{secret, secret}, stdin: "guarded"}, "--url", f.server.URL, "paste", "--password", "--burn", "--no-pow")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	if !strings.Contains(link, "#k2=") {
		t.Fatalf("link %q", link)
	}
	if !strings.Contains(r.stderr, "never listed") || !strings.Contains(r.stderr, "only key") {
		t.Fatalf("stderr %q", r.stderr)
	}
	_, body := f.last("/api/v1/pastes")
	for _, leak := range []string{`"password"`, "guarded", secret} {
		if strings.Contains(string(body), leak) {
			t.Fatalf("%q reached the server: %s", leak, body)
		}
	}
	var sent api.CreatePaste
	_ = json.Unmarshal(body, &sent)
	raw, err := e2e.Dearmor(sent.Content)
	if err != nil || !sent.Encrypted || sent.Visibility != "unlisted" || !sent.BurnAfterRead || sent.CommentsEnabled {
		t.Fatalf("sent %+v %v", sent, err)
	}
	if env, err := e2e.ParsePaste(raw); err != nil || env.Header.Mode != e2e.ModeKeyPassphrase {
		t.Fatalf("a password must give mode 2 (link and password): %v", err)
	}
	noBurn := run(t, options{stdin: secret}, "get", link, "--password-stdin")
	expectCode(t, noBurn, ExitUsage)
	if !strings.Contains(noBurn.stderr, "--burn") {
		t.Fatalf("stderr %q", noBurn.stderr)
	}
	got := run(t, options{stdin: secret}, "get", link, "--password-stdin", "--burn")
	expectCode(t, got, ExitOK)
	if got.stdout != "guarded" {
		t.Fatalf("content %q", got.stdout)
	}
	expectCode(t, run(t, options{stdin: secret}, "get", link, "--password-stdin", "--burn"), ExitNotFound)
	for _, sent := range f.bodies {
		if strings.Contains(string(sent), secret) {
			t.Fatal("the end-to-end password reached the server")
		}
	}
	mismatch := run(t, options{prompts: []string{secret, secret + "!"}, stdin: "x"}, "--url", f.server.URL, "paste", "--password", "--no-pow")
	expectCode(t, mismatch, ExitUsage)
	public := run(t, options{prompts: []string{secret, secret}, stdin: "x"}, "--url", f.server.URL, "paste", "--public", "--burn", "--no-pow")
	expectCode(t, public, ExitUsage)
	if len(f.pastes) != 1 {
		t.Fatal("a refused paste reached the server")
	}
}

func TestPasswordPaste(t *testing.T) {
	f := newFake(t)
	r := run(t, options{prompts: []string{"opensesame", "opensesame"}, stdin: "body"}, "--url", f.server.URL, "paste", "--password", "--no-pow")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	expectCode(t, run(t, options{stdin: "wrongpass"}, "get", link, "--password-stdin"), ExitCrypto)
	auto := run(t, options{stdinTTY: true, prompts: []string{"opensesame"}}, "get", link)
	expectCode(t, auto, ExitOK)
	if auto.stdout != "body" {
		t.Fatalf("content %q", auto.stdout)
	}
}

func TestEveryProtectionEncrypts(t *testing.T) {
	f := newFake(t)
	for _, c := range []struct {
		args       []string
		env        map[string]string
		visibility string
	}{
		{[]string{"--unlisted"}, nil, "unlisted"},
		{[]string{"--visibility", "unlisted"}, nil, "unlisted"},
		{[]string{"--views", "3"}, nil, "unlisted"},
		{[]string{"--encrypt"}, nil, "unlisted"},
		{[]string{"--private"}, map[string]string{"DOXLAND_API_KEY": testKey}, "private"},
		{[]string{"--burn", "--private"}, map[string]string{"DOXLAND_API_KEY": testKey}, "private"},
	} {
		args := append([]string{"--url", f.server.URL, "paste", "--no-pow", "--title", "plain title"}, c.args...)
		r := run(t, options{stdin: "plain words", env: c.env}, args...)
		expectCode(t, r, ExitOK)
		_, body := f.last("/api/v1/pastes")
		var sent api.CreatePaste
		_ = json.Unmarshal(body, &sent)
		if !sent.Encrypted || sent.Visibility != c.visibility || strings.Contains(string(body), "plain words") ||
			strings.Contains(string(body), "plain title") || !strings.Contains(strings.TrimSpace(r.stdout), "#k2=") {
			t.Fatalf("%v sent %s", c.args, body)
		}
	}
	plain := run(t, options{stdin: "plain words"}, "--url", f.server.URL, "paste", "--no-pow", "--public")
	expectCode(t, plain, ExitOK)
	_, body := f.last("/api/v1/pastes")
	if !strings.Contains(string(body), `"encrypted":false`) || !strings.Contains(string(body), "plain words") || strings.Contains(plain.stderr, "only key") {
		t.Fatalf("a public paste must stay plain: %s", body)
	}
	before := len(f.pastes)
	for _, args := range [][]string{
		{"--public", "--unlisted"},
		{"--unlisted", "--visibility", "private"},
		{"--public", "--views", "2"},
		{"--public", "--encrypt"},
		{"--password-stdin", "--passphrase-stdin"},
	} {
		r := run(t, options{stdin: "x"}, append([]string{"--url", f.server.URL, "paste", "--no-pow"}, args...)...)
		expectCode(t, r, ExitUsage)
	}
	if len(f.pastes) != before {
		t.Fatal("a refused combination reached the server")
	}
}

func TestEditNeverCrossesPublicAndProtected(t *testing.T) {
	f := newFake(t)
	env := ownerEnv(f)
	public := strings.TrimSpace(run(t, options{stdin: "open\n", env: env}, "--url", f.server.URL, "paste").stdout)
	narrowing := run(t, options{env: env}, "edit", public, "--visibility", "unlisted")
	expectCode(t, narrowing, ExitUsage)
	if !strings.Contains(narrowing.stderr, "doxland fork --unlisted") {
		t.Fatalf("stderr %q", narrowing.stderr)
	}
	sealed := strings.TrimSpace(run(t, options{stdin: "closed\n", env: env}, "--url", f.server.URL, "paste", "--unlisted").stdout)
	widening := run(t, options{env: env}, "edit", sealed, "--visibility", "public")
	expectCode(t, widening, ExitUsage)
	if !strings.Contains(widening.stderr, "doxland fork --public") {
		t.Fatalf("stderr %q", widening.stderr)
	}
	for _, s := range f.pastes {
		if len(s.revisions) != 1 {
			t.Fatal("a refused edit reached the server")
		}
	}
}

func TestInfoShowsReactionCounts(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "hello\n"}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	info := run(t, options{}, "get", link, "--info")
	expectCode(t, info, ExitOK)
	if !strings.Contains(info.stdout, "reactions  +1 3 · <3 2\n") {
		t.Fatalf("info %q", info.stdout)
	}
	sealed := strings.TrimSpace(run(t, options{stdin: "hidden\n"}, "--url", f.server.URL, "paste", "--no-pow", "--unlisted").stdout)
	if out := run(t, options{}, "get", sealed, "--info").stdout; !strings.Contains(out, "reactions  -\n") {
		t.Fatalf("protected info %q", out)
	}
}

func TestServerRefusalsOfPlaintextExplainTheFix(t *testing.T) {
	f := newFake(t)
	f.refusal = map[string]any{"code": "validation_failed", "message": "bad", "fields": map[string]any{"content": []string{"e2e_required"}}}
	r := run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--no-pow")
	expectCode(t, r, ExitRejected)
	if !strings.Contains(r.stderr, "doxland 1.7") {
		t.Fatalf("stderr %q", r.stderr)
	}
}

func TestDelete(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "a"}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	expectCode(t, run(t, options{}, "delete", link), ExitUsage)
	expectCode(t, run(t, options{stdin: "dlt_short"}, "delete", link, "--token-stdin"), ExitUsage)
	expectCode(t, run(t, options{stdin: "dlt_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh9"}, "delete", link, "--token-stdin"), ExitAuth)
	ok := run(t, options{stdin: testToken + "\n"}, "delete", link, "--token-stdin")
	expectCode(t, ok, ExitOK)
	req, _ := f.last("/api/v1/pastes/Ab3dE5gH9j01")
	if req.Header.Get("X-Delete-Token") != testToken || req.Method != http.MethodDelete {
		t.Fatal("delete token header missing")
	}
	if strings.Contains(ok.stdout+ok.stderr, testToken) {
		t.Fatal("the delete token was echoed")
	}
	second := strings.TrimSpace(run(t, options{stdin: "b"}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	expectCode(t, run(t, options{env: map[string]string{"DOXLAND_DELETE_TOKEN": testToken}}, "delete", second), ExitOK)
	third := strings.TrimSpace(run(t, options{stdin: "c", env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", f.server.URL, "paste").stdout)
	owner := run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey, "DOXLAND_URL": f.server.URL}}, "delete", third, "--json")
	expectCode(t, owner, ExitOK)
	if !strings.Contains(owner.stdout, `"deleted": "Ab3dE5gH9j03"`) {
		t.Fatalf("json %s", owner.stdout)
	}
}

func TestKeyOnlyForConfiguredOrigin(t *testing.T) {
	configured := newFake(t)
	other := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "z"}, "--url", other.server.URL, "paste", "--no-pow").stdout)
	got := run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey, "DOXLAND_URL": configured.server.URL}}, "get", link)
	expectCode(t, got, ExitOK)
	req, _ := other.last("/api/v1/pastes/Ab3dE5gH9j01")
	if req.Header.Get("Authorization") != "" {
		t.Fatal("the API key was sent to another origin")
	}
}

func TestStatusMapping(t *testing.T) {
	f := newFake(t)
	cases := map[int]int{404: ExitNotFound, 410: ExitNotFound, 429: ExitRateLimited, 500: ExitUnavailable}
	for status, code := range cases {
		f.status["/api/v1/pastes/Ab3dE5gH9jK1"] = status
		r := run(t, options{}, "--url", f.server.URL, "get", "Ab3dE5gH9jK1")
		expectCode(t, r, code)
		if status == 429 && !strings.Contains(r.stderr, "retry after 30 s") {
			t.Fatalf("stderr %q", r.stderr)
		}
	}
	f.status["/api/v1/pastes/Ab3dE5gH9jK1"] = 500
	jsonErr := run(t, options{}, "--url", f.server.URL, "--json", "get", "Ab3dE5gH9jK1")
	var body struct {
		Error struct {
			Code     string `json:"code"`
			Status   int    `json:"status"`
			ExitCode int    `json:"exit_code"`
		} `json:"error"`
	}
	if err := json.Unmarshal([]byte(jsonErr.stderr), &body); err != nil || body.Error.Status != 500 || body.Error.ExitCode != ExitUnavailable {
		t.Fatalf("json error %q", jsonErr.stderr)
	}
	closed := httptest.NewServer(http.NotFoundHandler())
	closed.Close()
	expectCode(t, run(t, options{}, "--url", closed.URL, "get", "Ab3dE5gH9jK1"), ExitUnavailable)
}

func TestRedirectsAreNotFollowed(t *testing.T) {
	target := newFake(t)
	redirector := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, target.server.URL+r.URL.Path, http.StatusFound)
	}))
	t.Cleanup(redirector.Close)
	r := run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", redirector.URL, "list")
	expectCode(t, r, ExitFailure)
	if req, _ := target.last("/api/v1/me/pastes"); req != nil {
		t.Fatal("the redirect was followed")
	}
}

func TestInputValidation(t *testing.T) {
	f := newFake(t)
	url := f.server.URL
	cases := []struct {
		stdin string
		env   map[string]string
		args  []string
	}{
		{"", nil, []string{"--url", url, "paste", "--no-pow"}},
		{"a\x00b", nil, []string{"--url", url, "paste", "--no-pow"}},
		{"\xff\xfe", nil, []string{"--url", url, "paste", "--no-pow"}},
		{strings.Repeat("a", MaxContentBytes+1), nil, []string{"--url", url, "paste", "--no-pow"}},
		{"x", nil, []string{"--url", url, "paste", "--title", strings.Repeat("t", 121)}},
		{"x", nil, []string{"--url", url, "paste", "--expire", "2d"}},
		{"x", nil, []string{"--url", url, "paste", "--visibility", "secret"}},
		{"x", nil, []string{"--url", url, "paste", "--visibility", "private"}},
		{"x", nil, []string{"--url", url, "paste", "--encrypt", "--display", "code", "--syntax", "auto"}},
		{"x", nil, []string{"--url", url, "paste", "--display", "plain"}},
		{"x", nil, []string{"--url", url, "paste", "--display", "text", "--syntax", "python"}},
		{"x", nil, []string{"--url", url, "paste", "--display", "auto", "--syntax", "go"}},
		{"", nil, []string{"--url", url, "list", "--kind", "person"}},
		{"", nil, []string{"--url", url, "list", "--kind", "TEXT"}},
		{"", map[string]string{"DOXLAND_API_KEY": testKey}, []string{"--url", url, "list", "--kind", "text"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "html"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "text", "--raw"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "code", "--info"}},
		{"", nil, []string{"--url", url, "--json", "get", "Ab3dE5gH9jK1", "--as", "text"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--info", "--raw"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--width", "60"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "code", "--width", "60"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "text", "--width", "19"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--as", "text", "--width", "401"}},
		{"", nil, []string{"--url", url, "edit", "Ab3dE5gH9jK1", "--display", "rendered"}},
		{"", nil, []string{"--url", url, "edit", "Ab3dE5gH9jK1", "--display", "text", "--syntax", "rust"}},
		{"x", nil, []string{"--url", url, "paste", "--encrypt", "--syntax", "c-sharp"}},
		{"x", nil, []string{"--url", url, "paste", "--views", "1001"}},
		{"x", nil, []string{"--url", url, "paste", "--views", "2", "--burn"}},
		{"x", nil, []string{"--url", url, "paste", "--passphrase-only", "--passphrase-stdin"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--rev", "101"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "--rev", "-1"}},
		{"x", nil, []string{"--url", url, "paste", "--syntax", "Go!"}},
		{"x", nil, []string{"--url", url, "paste", "-", "-"}},
		{"x", nil, []string{"--url", url, "paste", "--passphrase-stdin"}},
		{"x", nil, []string{"--url", url, "paste", "--password-stdin", "--passphrase-stdin", "file"}},
		{"x", nil, []string{"--url", "ftp://example", "paste"}},
		{"x", nil, []string{"--url", "http://user:pass@example", "paste"}},
		{"x", nil, []string{"--url", url + "/path", "paste"}},
		{"x", map[string]string{"DOXLAND_API_KEY": "not-a-key"}, []string{"--url", url, "paste"}},
		{"x", map[string]string{"DOXLAND_API_KEY": testKey}, []string{"--url", "http://doxland.example", "paste"}},
		{"", nil, []string{"--url", url, "get", "not-an-id"}},
		{"", nil, []string{"--url", url, "get", "javascript:alert(1)"}},
		{"", nil, []string{"--url", url, "get", "Ab3dE5gH9jK1", "extra"}},
		{"", nil, []string{"--url", url, "list", "--limit", "0"}},
		{"", nil, []string{"--url", url, "list", "--after", "bad cursor"}},
		{"", nil, []string{"--url", url, "frobnicate"}},
		{"", nil, []string{"--url", url, "paste", "--bogus"}},
	}
	for _, c := range cases {
		r := run(t, options{stdin: c.stdin, env: c.env}, c.args...)
		if r.code != ExitUsage {
			t.Fatalf("%v: exit %d, stderr %q", c.args, r.code, r.stderr)
		}
	}
	if len(f.pastes) != 0 {
		t.Fatal("an invalid request reached the server")
	}
	if _, body := f.last("/api/v1/pastes"); body != nil {
		t.Fatal("an invalid paste was sent")
	}
}

func TestListAndLangs(t *testing.T) {
	f := newFake(t)
	run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--no-pow", "--title", "evil\x1b]0;pwned\x07title")
	r := run(t, options{}, "--url", f.server.URL, "list")
	expectCode(t, r, ExitOK)
	if strings.ContainsAny(r.stdout, "\x1b\x07") || !strings.Contains(r.stdout, "evil?]0;pwned?title") {
		t.Fatalf("terminal escapes not neutralised: %q", r.stdout)
	}
	if !strings.Contains(r.stderr, "doxland list --public --after Q3Vyc29yQ3Vyc29yQ3Vyc29y") {
		t.Fatalf("next hint %q", r.stderr)
	}
	mine := run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", f.server.URL, "list", "--json", "--limit", "5")
	expectCode(t, mine, ExitOK)
	req, _ := f.last("/api/v1/me/pastes")
	if req == nil || req.URL.Query().Get("limit") != "5" {
		t.Fatal("list with a key must use /me/pastes")
	}
	langs := run(t, options{}, "--url", f.server.URL, "langs")
	expectCode(t, langs, ExitOK)
	if strings.Contains(langs.stdout, "\x1b") || !strings.Contains(langs.stdout, "text") {
		t.Fatalf("langs %q", langs.stdout)
	}
}

func TestTerminalOutputIsNeutralised(t *testing.T) {
	f := newFake(t)
	content := "line\x1b[2Jcleared\r\nbell\x07 rtl\u202eevil\n"
	link := strings.TrimSpace(run(t, options{stdin: content}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	tty := run(t, options{stdoutTTY: true}, "get", link)
	expectCode(t, tty, ExitOK)
	if tty.stdout != "line^[[2Jcleared\r\nbell^G rtl[U+202E]evil\n" {
		t.Fatalf("tty output %q", tty.stdout)
	}
	raw := run(t, options{stdoutTTY: true}, "get", link, "--raw")
	if raw.stdout != content {
		t.Fatal("--raw must write the exact bytes")
	}
	piped := run(t, options{}, "get", link)
	if piped.stdout != content {
		t.Fatal("piped output must be exact")
	}
}

const hostileText = "csi\u009b31m nel\u0085 rtl\u202e tag\U000E0041 bom\ufeff end"

func rawRunes(s string) bool {
	return strings.ContainsAny(s, "\u009b\u0085\u202e\U000E0041\ufeff\x1b")
}

func TestJSONOutputNeverCarriesRawControlCharacters(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: hostileText}, "--url", f.server.URL, "paste", "--no-pow", "--title", hostileText).stdout)
	got := run(t, options{stdoutTTY: true}, "get", link, "--json")
	expectCode(t, got, ExitOK)
	var paste struct {
		Content string `json:"content"`
	}
	if rawRunes(got.stdout) || json.Unmarshal([]byte(got.stdout), &paste) != nil || paste.Content != hostileText {
		t.Fatalf("get --json %q", got.stdout)
	}
	list := run(t, options{}, "--url", f.server.URL, "list", "--json")
	expectCode(t, list, ExitOK)
	var page struct {
		Items []api.Paste `json:"items"`
	}
	if rawRunes(list.stdout) || json.Unmarshal([]byte(list.stdout), &page) != nil || len(page.Items) != 1 || page.Items[0].Title != hostileText {
		t.Fatalf("list --json %q", list.stdout)
	}
	hostile := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, 400, map[string]any{"error": map[string]any{"code": hostileText, "message": hostileText}})
	}))
	defer hostile.Close()
	failed := run(t, options{}, "--url", hostile.URL, "--json", "get", "Ab3dE5gH9jK1")
	var body struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	if failed.code != ExitRejected || rawRunes(failed.stderr) || json.Unmarshal([]byte(failed.stderr), &body) != nil || body.Error.Code != hostileText {
		t.Fatalf("json error %q", failed.stderr)
	}
}

func TestEscapeJSONControls(t *testing.T) {
	cases := map[string]string{
		`"plain"`:                               `"plain"`,
		"\"a\u009bb\"":                          `"a\u009bb"`,
		"\"\u202e\u200b\"":                      `"\u202e\u200b"`,
		"\"\U000E0041\"":                        `"\udb40\udc41"`,
		"\"\u0130stanbul \u00fc \u4e16\u754c\"": "\"\u0130stanbul \u00fc \u4e16\u754c\"",
	}
	for in, want := range cases {
		if got := string(escapeJSONControls([]byte(in))); got != want {
			t.Errorf("%q -> %q, want %q", in, got, want)
		}
		var a, b string
		if json.Unmarshal([]byte(in), &a) != nil || json.Unmarshal([]byte(want), &b) != nil || a != b {
			t.Errorf("%q changed meaning", in)
		}
	}
}

func TestPasteURLFromStdinKeepsTheKeyOutOfArgv(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "secret body\n"}, "--url", f.server.URL, "paste", "--encrypt", "--no-pow")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	got := run(t, options{stdin: link + "\n"}, "get", "-")
	expectCode(t, got, ExitOK)
	if got.stdout != "secret body\n" {
		t.Fatalf("decrypted %q", got.stdout)
	}
	expectCode(t, run(t, options{stdin: link + "\n"}, "get", "-", "--passphrase-stdin"), ExitUsage)
	expectCode(t, run(t, options{stdin: "\n"}, "get", "-"), ExitUsage)
	expectCode(t, run(t, options{stdin: link + "\n"}, "delete", "-", "--token-stdin"), ExitUsage)
	del := run(t, options{stdin: link + "\n", env: map[string]string{"DOXLAND_DELETE_TOKEN": testToken}}, "delete", "-")
	expectCode(t, del, ExitOK)
	if req, _ := f.last("/api/v1/pastes/" + strings.TrimPrefix(strings.SplitN(link, "#", 2)[0], f.server.URL+"/p/")); req == nil || req.Method != http.MethodDelete {
		t.Fatal("delete - did not reach the paste")
	}
}

func TestConfigCommands(t *testing.T) {
	path := filepath.Join(t.TempDir(), "doxland", "config.toml")
	o := options{configPath: path}
	expectCode(t, run(t, o, "config", "set", "url", "https://doxland.example/"), ExitOK)
	expectCode(t, run(t, o, "config", "set", "api-key", testKey), ExitUsage)
	o.stdin = testKey + "\n"
	expectCode(t, run(t, o, "config", "set", "api-key"), ExitOK)
	o.stdin = ""
	info, err := os.Stat(path)
	if err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("config mode %v %v", info, err)
	}
	cfg, err := config.Load(path)
	if err != nil || cfg.URL != "https://doxland.example" || cfg.APIKey != testKey {
		t.Fatalf("config %+v %v", cfg, err)
	}
	show := run(t, o, "config")
	expectCode(t, show, ExitOK)
	if strings.Contains(show.stdout, testKey) || !strings.Contains(show.stdout, "doxland_abcd...") || !strings.Contains(show.stdout, "https://doxland.example (config)") {
		t.Fatalf("show %q", show.stdout)
	}
	env := run(t, options{configPath: path, env: map[string]string{"DOXLAND_URL": "http://127.0.0.1:9"}}, "config", "--json")
	if !strings.Contains(env.stdout, `"url_source": "env"`) || strings.Contains(env.stdout, testKey) {
		t.Fatalf("json show %q", env.stdout)
	}
	o.stdin = "garbage\n"
	expectCode(t, run(t, o, "config", "set", "api-key"), ExitUsage)
	expectCode(t, run(t, o, "config", "unset", "api-key"), ExitOK)
	cfg, _ = config.Load(path)
	if cfg.APIKey != "" {
		t.Fatal("unset did not remove the key")
	}
	if err := os.Chmod(path, 0o644); err != nil {
		t.Fatal(err)
	}
	expectCode(t, run(t, o, "list"), ExitUsage)
	path2 := run(t, o, "config", "path")
	expectCode(t, path2, ExitOK)
	if strings.TrimSpace(path2.stdout) != path {
		t.Fatalf("path %q", path2.stdout)
	}
}

func TestParseRef(t *testing.T) {
	key := "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
	good := map[string]struct {
		id      string
		kind    e2e.SecretKind
		pin     bool
		keyItem bool
		bad     bool
	}{
		"Ab3dE5gH9jK1": {id: "Ab3dE5gH9jK1"},
		"https://doxland.example/p/Ab3dE5gH9jK1#k=" + key + "&L2-L4":       {id: "Ab3dE5gH9jK1", kind: e2e.SecretV1, keyItem: true},
		"https://doxland.example/p/Ab3dE5gH9jK1#L3&k2=" + key:              {id: "Ab3dE5gH9jK1", kind: e2e.SecretKey, keyItem: true},
		"https://doxland.example/p/Ab3dE5gH9jK1#k2=" + key + "&h2=" + key:  {id: "Ab3dE5gH9jK1", kind: e2e.SecretKey, pin: true, keyItem: true},
		"https://doxland.example/p/Ab3dE5gH9jK1#p2=AAECAwQFBgcICQoLDA0ODw": {id: "Ab3dE5gH9jK1", kind: e2e.SecretPassphrase, keyItem: true},
		"http://127.0.0.1:21080/raw/Ab3dE5gH9jK1":                          {id: "Ab3dE5gH9jK1"},
		"http://127.0.0.1:21080/p/Ab3dE5gH9jK1/token":                      {id: "Ab3dE5gH9jK1"},
		"https://doxland.example/p/Ab3dE5gH9jK1#L5&k2=bad":                 {id: "Ab3dE5gH9jK1", keyItem: true, bad: true},
		"https://doxland.example/p/Ab3dE5gH9jK1#k2=" + key + "&k2=" + key:  {id: "Ab3dE5gH9jK1", keyItem: true, bad: true},
		"https://doxland.example/p/Ab3dE5gH9jK1#h2=" + key:                 {id: "Ab3dE5gH9jK1", keyItem: true, bad: true},
	}
	for raw, want := range good {
		got, err := parseRef(raw)
		if err != nil || got.id != want.id || got.keyItem != want.keyItem || (got.linkErr != nil) != want.bad {
			t.Fatalf("%s: %+v %v", raw, got, err)
		}
		link, err := got.link()
		if want.bad {
			if err == nil {
				t.Fatalf("%s: a malformed link was accepted", raw)
			}
			continue
		}
		if err != nil || link.Kind != want.kind || (link.Pin != nil) != want.pin {
			t.Fatalf("%s: link %+v %v", raw, link, err)
		}
	}
	for _, raw := range []string{"", "Ab3dE5gH9jK", "ftp://doxland.example/p/Ab3dE5gH9jK1", "https://doxland.example/u/alice", "https://u:p@doxland.example/p/Ab3dE5gH9jK1", "https://doxland.example/p/Ab3dE5gH9jK1/%2e%2e", "https://doxland.example/p/Ab3dE5gH9jK1/../x", "/p/Ab3dE5gH9jK1", "https://doxland.example/p/Ab3dE5gH9jK1?x=1"} {
		if got, err := parseRef(raw); err == nil {
			t.Fatalf("accepted %q: %+v", raw, got)
		}
	}
	if _, id, err := parseCollectionRef("https://doxland.example/c/Zz9Yy8Xx7Ww6"); err != nil || id != "Zz9Yy8Xx7Ww6" {
		t.Fatalf("collection %v", err)
	}
	for _, raw := range []string{"https://doxland.example/p/Zz9Yy8Xx7Ww6", "https://doxland.example/c/Zz9Yy8Xx7Ww6#k2=x", "c/Zz9Yy8Xx7Ww6"} {
		if _, _, err := parseCollectionRef(raw); err == nil {
			t.Fatalf("collection %q accepted", raw)
		}
	}
}

func TestSecretFromStdinLimits(t *testing.T) {
	if _, err := readLine(strings.NewReader(strings.Repeat("a", maxSecretBytes+10))); err == nil {
		t.Fatal("an oversized secret was accepted")
	}
	value, err := readLine(strings.NewReader("pass word\r\nnext line"))
	if err != nil || value != "pass word" {
		t.Fatalf("readLine %q %v", value, err)
	}
}

func TestHelpAndVersion(t *testing.T) {
	expectCode(t, run(t, options{}, "help"), ExitOK)
	v := run(t, options{}, "version", "--json")
	expectCode(t, v, ExitOK)
	if !strings.Contains(v.stdout, Version) {
		t.Fatalf("version %q", v.stdout)
	}
	expectCode(t, run(t, options{}), ExitUsage)
}

func TestJSONErrorsCarryTheRequestID(t *testing.T) {
	for _, c := range []struct{ header, body, want string }{
		{"edge-0123456789abcdef", `{"error":{"code":"service_unavailable","message":"x","request_id":"core-0123456789abcdef"}}`, "core-0123456789abcdef"},
		{"edge-0123456789abcdef", `{"error":{"code":"service_unavailable","message":"x"}}`, "edge-0123456789abcdef"},
		{"bad id\u0007", `{"error":{"code":"service_unavailable","message":"x","request_id":"<script>"}}`, ""},
	} {
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Content-Type", "application/json")
			w.Header().Set("X-Request-Id", c.header)
			w.WriteHeader(http.StatusServiceUnavailable)
			_, _ = w.Write([]byte(c.body))
		}))
		r := run(t, options{}, "--url", srv.URL, "--json", "get", "Ab3dE5gH9jK1")
		srv.Close()
		var body struct {
			Error struct {
				RequestID *string `json:"request_id"`
			} `json:"error"`
		}
		if err := json.Unmarshal([]byte(r.stderr), &body); err != nil {
			t.Fatalf("json error %q", r.stderr)
		}
		got := ""
		if body.Error.RequestID != nil {
			got = *body.Error.RequestID
		}
		if got != c.want {
			t.Fatalf("request_id %q, want %q (stderr %q)", got, c.want, r.stderr)
		}
	}
}
