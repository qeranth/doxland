package app

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/qr"
)

func ownerEnv(f *fake) map[string]string {
	return map[string]string{"DOXLAND_API_KEY": testKey, "DOXLAND_URL": f.server.URL}
}

func sentEnvelope(t *testing.T, f *fake, path string) *e2e.PasteEnvelope {
	t.Helper()
	_, body := f.last(path)
	var sent struct {
		Content string `json:"content"`
	}
	if err := json.Unmarshal(body, &sent); err != nil {
		t.Fatal(err)
	}
	raw, err := e2e.Dearmor(sent.Content)
	if err != nil {
		t.Fatalf("not an armored envelope: %v", err)
	}
	env, err := e2e.ParsePaste(raw)
	if err != nil {
		t.Fatal(err)
	}
	return env
}

func TestPassphraseOnlyPastes(t *testing.T) {
	f := newFake(t)
	short := run(t, options{stdin: "eleven char\n"}, "--url", f.server.URL, "paste", "--passphrase-only", "--passphrase-stdin", "--no-pow", "/dev/null")
	expectCode(t, short, ExitUsage)
	if !strings.Contains(short.stderr, "12 characters") {
		t.Fatalf("stderr %q", short.stderr)
	}
	dir := t.TempDir()
	file := filepath.Join(dir, "only.txt")
	if err := os.WriteFile(file, []byte("only words protect this\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	pass := "correct horse battery staple"
	r := run(t, options{stdin: pass + "\n"}, "--url", f.server.URL, "paste", "--passphrase-only", "--passphrase-stdin", "--no-pow", file)
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	_, anchor, ok := strings.Cut(link, "#p2=")
	if !ok || len(anchor) != 22 || strings.Contains(link, "k2=") {
		t.Fatalf("link %q", link)
	}
	env := sentEnvelope(t, f, "/api/v1/pastes")
	if env.Header.Mode != e2e.ModePassphrase || env.Header.Argon != e2e.PassphraseOnlyDefault {
		t.Fatalf("mode %v params %v", env.Header.Mode, env.Header.Argon)
	}
	got := run(t, options{stdin: pass}, "get", link, "--passphrase-stdin")
	expectCode(t, got, ExitOK)
	if got.stdout != "only words protect this\n" {
		t.Fatalf("decrypted %q", got.stdout)
	}
	expectCode(t, run(t, options{stdin: "correct horse battery stapler"}, "get", link, "--passphrase-stdin"), ExitCrypto)
	withoutAnchor := run(t, options{stdin: pass}, "get", strings.Split(link, "#")[0], "--passphrase-stdin")
	expectCode(t, withoutAnchor, ExitCrypto)
}

func TestViewLimitedPastes(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "twice"}, "--url", f.server.URL, "paste", "--views", "2", "--no-pow")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	_, body := f.last("/api/v1/pastes")
	if !strings.Contains(string(body), `"max_views":2`) || !strings.Contains(string(body), `"comments_enabled":false`) {
		t.Fatalf("body %s", body)
	}
	refused := run(t, options{}, "get", link)
	expectCode(t, refused, ExitUsage)
	if !strings.Contains(refused.stderr, "--burn") {
		t.Fatalf("stderr %q", refused.stderr)
	}
	for range 2 {
		got := run(t, options{}, "get", link, "--burn")
		expectCode(t, got, ExitOK)
		if got.stdout != "twice" {
			t.Fatalf("content %q", got.stdout)
		}
	}
	expectCode(t, run(t, options{}, "get", link, "--burn"), ExitNotFound)
	plain := run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--no-pow", "--syntax", "auto")
	expectCode(t, plain, ExitOK)
	_, body = f.last("/api/v1/pastes")
	if !strings.Contains(string(body), `"syntax":"auto"`) || strings.Contains(string(body), "max_views") || strings.Contains(string(body), "fork_of") {
		t.Fatalf("body %s", body)
	}
}

func TestEditPlainPasteAndReadRevisions(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "first\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste", "--title", "notes").stdout)
	dir := t.TempDir()
	file := filepath.Join(dir, "next.txt")
	if err := os.WriteFile(file, []byte("second\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	expectCode(t, run(t, options{}, "edit", link, file), ExitUsage)
	edited := run(t, options{env: ownerEnv(f)}, "edit", link, file, "--title", "renamed", "--message", "fix the thing", "--syntax", "auto")
	expectCode(t, edited, ExitOK)
	if !strings.Contains(edited.stderr, "revision 2") {
		t.Fatalf("stderr %q", edited.stderr)
	}
	_, body := f.last("/api/v1/pastes/Ab3dE5gH9j01/revisions")
	var sent map[string]any
	if err := json.Unmarshal(body, &sent); err != nil || sent["base_revision"] != float64(1) || sent["title"] != "renamed" || sent["message"] != "fix the thing" || sent["content"] != "second\n" || sent["syntax"] != "auto" {
		t.Fatalf("edit body %s", body)
	}
	if _, present := sent["visibility"]; present {
		t.Fatalf("unchanged members must be absent: %s", body)
	}
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link), ExitUsage)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, "--message", "two\nlines"), ExitUsage)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, "--expire", "2d"), ExitUsage)
	current := run(t, options{}, "get", link)
	if current.stdout != "second\n" {
		t.Fatalf("current %q", current.stdout)
	}
	old := run(t, options{}, "get", link, "--rev", "1")
	expectCode(t, old, ExitOK)
	if old.stdout != "first\n" {
		t.Fatalf("revision 1 %q", old.stdout)
	}
	history := run(t, options{}, "history", link)
	expectCode(t, history, ExitOK)
	lines := strings.Split(strings.TrimSpace(history.stdout), "\n")
	if len(lines) != 3 || !strings.HasPrefix(lines[1], "2*") || !strings.HasPrefix(lines[2], "1 ") || !strings.Contains(lines[1], "fix the thing") {
		t.Fatalf("history %q", history.stdout)
	}
	expectCode(t, run(t, options{}, "history", link, "--verify"), ExitUsage)
	f.conflict = true
	conflict := run(t, options{env: ownerEnv(f)}, "edit", link, "--title", "renamed")
	expectCode(t, conflict, ExitRejected)
	if !strings.Contains(conflict.stderr, "doxland history") {
		t.Fatalf("stderr %q", conflict.stderr)
	}
	f.conflict = false
	expectCode(t, run(t, options{}, "revision", "remove", link, "1"), ExitUsage)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "revision", "remove", link, "2"), ExitRejected)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "revision", "remove", link, "01"), ExitUsage)
	removed := run(t, options{env: ownerEnv(f)}, "revision", "remove", link, "1")
	expectCode(t, removed, ExitOK)
	expectCode(t, run(t, options{}, "get", link, "--rev", "1"), ExitNotFound)
	after := run(t, options{}, "history", link)
	if !strings.Contains(after.stdout, "(removed by owner)") {
		t.Fatalf("history %q", after.stdout)
	}
}

func TestEditEncryptedPasteExtendsTheChain(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "sealed one\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste", "--encrypt", "--title", "secret title", "--syntax", "go")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	first := sentEnvelope(t, f, "/api/v1/pastes")
	dir := t.TempDir()
	file := filepath.Join(dir, "two.txt")
	if err := os.WriteFile(file, []byte("sealed two\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, file, "--message", "leaks"), ExitUsage)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", strings.Split(link, "#")[0], file), ExitCrypto)
	edited := run(t, options{env: ownerEnv(f)}, "edit", link, file, "--title", "new secret title")
	expectCode(t, edited, ExitOK)
	if strings.TrimSpace(edited.stdout) != link {
		t.Fatalf("edit printed %q, want %q", edited.stdout, link)
	}
	next := sentEnvelope(t, f, "/api/v1/pastes/Ab3dE5gH9j01/revisions")
	if !next.Follows(first) {
		t.Fatal("the edit does not extend the revision chain")
	}
	_, body := f.last("/api/v1/pastes/Ab3dE5gH9j01/revisions")
	for _, leak := range []string{"sealed two", "new secret title", strings.Split(link, "#k2=")[1]} {
		if strings.Contains(string(body), leak) {
			t.Fatalf("%q reached the server", leak)
		}
	}
	if strings.Contains(string(body), `"title"`) || strings.Contains(string(body), `"message"`) {
		t.Fatalf("plaintext title or message sent: %s", body)
	}
	visibility := run(t, options{env: ownerEnv(f)}, "edit", link, "--visibility", "unlisted")
	expectCode(t, visibility, ExitOK)
	third := sentEnvelope(t, f, "/api/v1/pastes/Ab3dE5gH9j01/revisions")
	if !third.Follows(next) {
		t.Fatal("a visibility edit of an encrypted paste must still seal the next revision")
	}
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link), ExitUsage)
	view := run(t, options{}, "get", link, "--json")
	if !strings.Contains(view.stdout, `"title": "new secret title"`) || !strings.Contains(view.stdout, `"syntax": "go"`) || !strings.Contains(view.stdout, `"revision": 2`) {
		t.Fatalf("view %s", view.stdout)
	}
	old := run(t, options{}, "get", link, "--rev", "1")
	if old.stdout != "sealed one\n" {
		t.Fatalf("revision 1 %q", old.stdout)
	}
	swapped := f.pastes["Ab3dE5gH9j01"].revisions
	swapped[0].content, swapped[1].content = swapped[1].content, swapped[0].content
	expectCode(t, run(t, options{}, "get", link, "--rev", "1"), ExitCrypto)
	swapped[0].content, swapped[1].content = swapped[1].content, swapped[0].content
	pinned := link + "&h2=" + e2e.EncodeID(first.ID())
	exact := run(t, options{}, "get", pinned)
	expectCode(t, exact, ExitOK)
	if exact.stdout != "sealed one\n" {
		t.Fatalf("pinned %q", exact.stdout)
	}
	expectCode(t, run(t, options{}, "get", pinned, "--rev", "2"), ExitUsage)
	unknown := link + "&h2=" + e2e.EncodeID(e2e.ID{7})
	expectCode(t, run(t, options{}, "get", unknown), ExitNotFound)
	verified := run(t, options{}, "history", link, "--verify")
	expectCode(t, verified, ExitOK)
	if !strings.Contains(verified.stderr, "verified") {
		t.Fatalf("stderr %q", verified.stderr)
	}
	f.wrongE2E = true
	expectCode(t, run(t, options{}, "history", link, "--verify"), ExitFailure)
	f.wrongE2E = false
	diff := run(t, options{}, "diff", link, "1", "3")
	expectCode(t, diff, ExitUsage)
	if !strings.Contains(diff.stderr, "browser") {
		t.Fatalf("stderr %q", diff.stderr)
	}
}

func TestDiffRendering(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "old line\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste").stdout)
	dir := t.TempDir()
	file := filepath.Join(dir, "new.txt")
	if err := os.WriteFile(file, []byte("new\x1b[31m line\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, file), ExitOK)
	plain := run(t, options{}, "diff", link, "2", "1")
	expectCode(t, plain, ExitOK)
	want := "--- revision 1\n+++ revision 2\n@@ -1,1 +1,1 @@\n-old line\n+new\x1b[31m line\n+1 -1\n"
	if plain.stdout != want {
		t.Fatalf("diff %q", plain.stdout)
	}
	tty := run(t, options{stdoutTTY: true, env: map[string]string{"NO_COLOR": "1"}}, "diff", link, "1", "2")
	if strings.Contains(tty.stdout, "\x1b") || !strings.Contains(tty.stdout, "+new^[[31m line") {
		t.Fatalf("tty diff %q", tty.stdout)
	}
	colour := run(t, options{stdoutTTY: true}, "diff", link, "1", "2")
	if !strings.Contains(colour.stdout, ansiRed+"-old line") || strings.Contains(colour.stdout, "\x1b[31m line") {
		t.Fatalf("colour diff %q", colour.stdout)
	}
	expectCode(t, run(t, options{}, "diff", link, "1", "1"), ExitUsage)
	expectCode(t, run(t, options{}, "diff", link, "1", "x"), ExitUsage)
	asJSON := run(t, options{}, "diff", link, "1", "2", "--json")
	if !strings.Contains(asJSON.stdout, `"Kind": "del"`) {
		t.Fatalf("json %s", asJSON.stdout)
	}
}

func TestForkPlainAndEncryptedSources(t *testing.T) {
	f := newFake(t)
	source := strings.TrimSpace(run(t, options{stdin: "base text\n"}, "--url", f.server.URL, "paste", "--no-pow", "--title", "base").stdout)
	fork := run(t, options{}, "fork", source, "--no-pow")
	expectCode(t, fork, ExitOK)
	_, body := f.last("/api/v1/pastes")
	var sent api.CreatePaste
	if err := json.Unmarshal(body, &sent); err != nil || sent.ForkOf == nil || sent.ForkOf.PasteID != "Ab3dE5gH9j01" || sent.ForkOf.Revision != 1 {
		t.Fatalf("fork body %s", body)
	}
	if sent.Content != "base text\n" || sent.Title != "base" || sent.Visibility != "public" || sent.Encrypted {
		t.Fatalf("fork %+v", sent)
	}
	protectedFork := run(t, options{}, "fork", source, "--no-pow", "--unlisted")
	expectCode(t, protectedFork, ExitOK)
	_, body = f.last("/api/v1/pastes")
	if strings.Contains(string(body), "base text") || !strings.Contains(strings.TrimSpace(protectedFork.stdout), "#k2=") {
		t.Fatalf("a protected fork of a public paste must be encrypted: %s", body)
	}
	sealed := strings.TrimSpace(run(t, options{stdin: "sealed base\n"}, "--url", f.server.URL, "paste", "--encrypt", "--no-pow", "--title", "inner").stdout)
	expectCode(t, run(t, options{}, "fork", strings.Split(sealed, "#")[0], "--no-pow"), ExitCrypto)
	sealedFork := run(t, options{}, "fork", sealed, "--no-pow")
	expectCode(t, sealedFork, ExitOK)
	forkLink := strings.TrimSpace(sealedFork.stdout)
	if !strings.Contains(forkLink, "#k2=") || strings.Split(forkLink, "#k2=")[1] == strings.Split(sealed, "#k2=")[1] {
		t.Fatalf("the fork must be sealed with a fresh key: %q", forkLink)
	}
	if err := json.Unmarshal(lastBody(f, "/api/v1/pastes"), &sent); err != nil || !sent.Encrypted || sent.ForkOf == nil || sent.ForkOf.PasteID != "Ab3dE5gH9j04" {
		t.Fatalf("sealed fork %+v", sent)
	}
	opened := run(t, options{}, "get", forkLink, "--json")
	if !strings.Contains(opened.stdout, `"title": "inner"`) || !strings.Contains(opened.stdout, `sealed base\n`) {
		t.Fatalf("fork content %s", opened.stdout)
	}
	burn := strings.TrimSpace(run(t, options{stdin: "gone"}, "--url", f.server.URL, "paste", "--no-pow", "--burn").stdout)
	expectCode(t, run(t, options{}, "fork", burn, "--no-pow"), ExitUsage)
}

func lastBody(f *fake, path string) []byte {
	_, body := f.last(path)
	return body
}

func TestTrendingStatsAndCollections(t *testing.T) {
	f := newFake(t)
	run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--no-pow", "--title", "evil\x1b]0;x\x07")
	trending := run(t, options{}, "--url", f.server.URL, "trending", "--limit", "5")
	expectCode(t, trending, ExitOK)
	if strings.ContainsAny(trending.stdout, "\x1b\x07") || !strings.Contains(trending.stdout, "Ab3dE5gH9j01") {
		t.Fatalf("trending %q", trending.stdout)
	}
	if req, _ := f.last("/api/v1/trending"); req.URL.Query().Get("limit") != "5" {
		t.Fatal("limit not sent")
	}
	expectCode(t, run(t, options{}, "--url", f.server.URL, "trending", "--limit", "101"), ExitUsage)
	stats := run(t, options{}, "--url", f.server.URL, "stats")
	expectCode(t, stats, ExitOK)
	if strings.Contains(stats.stdout, "\x1b") || !strings.Contains(stats.stdout, "active pastes") || !strings.Contains(stats.stdout, "####") {
		t.Fatalf("stats %q", stats.stdout)
	}
	collection := run(t, options{}, "collection", f.server.URL+"/c/Zz9Yy8Xx7Ww6")
	expectCode(t, collection, ExitOK)
	if strings.ContainsAny(collection.stdout, "\x1b\x07") || !strings.Contains(collection.stdout, "(not available)") || !strings.Contains(collection.stderr, "--page 2") {
		t.Fatalf("collection %q %q", collection.stdout, collection.stderr)
	}
	second := run(t, options{}, "--url", f.server.URL, "collection", "Zz9Yy8Xx7Ww6", "--page", "2")
	expectCode(t, second, ExitOK)
	expectCode(t, run(t, options{}, "--url", f.server.URL, "collection", "Zz9Yy8Xx7Ww6", "--page", "11"), ExitUsage)
	expectCode(t, run(t, options{}, "collection", f.server.URL+"/p/Zz9Yy8Xx7Ww6"), ExitUsage)
}

func TestQRCodesAreLocal(t *testing.T) {
	f := newFake(t)
	key := "bjXnYkXin7LPq_j1bTa-2o8xwCpD-SNoULlwDYIye2g"
	link := "https://doxland.test/p/Zz9Yy8Xx7Ww6#L4&k2=" + key
	before := f.count()
	r := run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL}}, "qr", link, "--json")
	expectCode(t, r, ExitOK)
	if f.count() != before {
		t.Fatal("qr contacted the server")
	}
	var out struct {
		Version int      `json:"version"`
		Mask    int      `json:"mask"`
		Matrix  []string `json:"matrix"`
	}
	if err := json.Unmarshal([]byte(r.stdout), &out); err != nil {
		t.Fatal(err)
	}
	want, err := qr.Encode("https://doxland.test/p/Zz9Yy8Xx7Ww6#k2=" + key)
	if err != nil || out.Version != want.Version || out.Mask != want.Mask || !slices.Equal(out.Matrix, want.Rows()) {
		t.Fatalf("qr json %+v %v", out, err)
	}
	unicode := run(t, options{}, "qr", link)
	expectCode(t, unicode, ExitOK)
	if unicode.stdout != strings.Join(want.Unicode(), "\n")+"\n" {
		t.Fatal("unicode rendering differs")
	}
	painted := run(t, options{stdoutTTY: true}, "qr", link)
	if !strings.HasPrefix(painted.stdout, qrOnWhite) {
		t.Fatalf("tty qr %q", painted.stdout[:20])
	}
	noColor := run(t, options{stdoutTTY: true, env: map[string]string{"NO_COLOR": "1"}}, "qr", link)
	if strings.Contains(noColor.stdout, "\x1b") {
		t.Fatal("NO_COLOR ignored")
	}
	ascii := run(t, options{}, "qr", link, "--ascii")
	if ascii.stdout != strings.Join(want.ASCII(), "\n")+"\n" {
		t.Fatal("ascii rendering differs")
	}
	svg := run(t, options{}, "qr", link, "--svg")
	if svg.stdout != want.SVG()+"\n" {
		t.Fatal("svg differs")
	}
	bare := run(t, options{env: map[string]string{"DOXLAND_URL": "https://doxland.test"}}, "qr", "Zz9Yy8Xx7Ww6", "--json")
	plain, _ := qr.Encode("https://doxland.test/p/Zz9Yy8Xx7Ww6")
	if !strings.Contains(bare.stdout, `"version": `+strconv.Itoa(plain.Version)) {
		t.Fatalf("bare id %s", bare.stdout)
	}
	expectCode(t, run(t, options{}, "qr", "https://doxland.test/p/Zz9Yy8Xx7Ww6#k2=bad"), ExitCrypto)
	expectCode(t, run(t, options{}, "qr", link, "--ascii", "--svg"), ExitUsage)
}

func TestV1PastesStayReadable(t *testing.T) {
	f := newFake(t)
	data, err := os.ReadFile(filepath.Join("..", "..", "..", "docs", "vectors", "e2e.json"))
	if err != nil {
		t.Fatal(err)
	}
	var v1 struct {
		Vectors []struct {
			Fragment   string  `json:"fragment"`
			Passphrase *string `json:"passphrase"`
			Plaintext  string  `json:"plaintext"`
			Envelope   string  `json:"envelope"`
		} `json:"vectors"`
	}
	if err := json.Unmarshal(data, &v1); err != nil {
		t.Fatal(err)
	}
	for i, v := range v1.Vectors[:2] {
		id := "V1v1v1v1v1v" + strconv.Itoa(i)
		f.pastes[id] = &stored{id: id, body: api.CreatePaste{Encrypted: true, Visibility: "public", Syntax: "text"}, revisions: []*revision{{content: v.Envelope, syntax: "text"}}}
		link := f.server.URL + "/p/" + id + v.Fragment
		stdin := ""
		args := []string{"get", link}
		if v.Passphrase != nil {
			stdin = *v.Passphrase
			args = append(args, "--passphrase-stdin")
		}
		got := run(t, options{stdin: stdin}, args...)
		expectCode(t, got, ExitOK)
		if got.stdout != v.Plaintext {
			t.Fatalf("v1 vector %d: %q", i, got.stdout)
		}
		v2Link := strings.Replace(link, "#k=", "#k2=", 1)
		expectCode(t, run(t, options{stdin: stdin}, append([]string{"get", v2Link}, args[2:]...)...), ExitCrypto)
	}
	refused := run(t, options{env: ownerEnv(f)}, "edit", f.server.URL+"/p/V1v1v1v1v1v0"+v1.Vectors[0].Fragment, "--title", "x")
	expectCode(t, refused, ExitUsage)
	if !strings.Contains(refused.stderr, "fork") {
		t.Fatalf("stderr %q", refused.stderr)
	}
}
