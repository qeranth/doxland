package app

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"doxland/cli/internal/api"
)

func sentCreate(t *testing.T, f *fake) api.CreatePaste {
	t.Helper()
	var body api.CreatePaste
	if err := json.Unmarshal(lastBody(f, "/api/v1/pastes"), &body); err != nil {
		t.Fatal(err)
	}
	return body
}

func sealedSyntax(t *testing.T, link string) string {
	t.Helper()
	view := run(t, options{}, "get", link, "--json")
	expectCode(t, view, ExitOK)
	var out struct {
		E2E sealedView `json:"e2e"`
	}
	if err := json.Unmarshal([]byte(view.stdout), &out); err != nil || out.E2E.Syntax == nil {
		t.Fatalf("view %s", view.stdout)
	}
	return *out.E2E.Syntax
}

func writeFile(t *testing.T, name, content string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), name)
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestPasteDisplayDefaultsFollowTheSyntax(t *testing.T) {
	f := newFake(t)
	cases := []struct {
		args            []string
		display, syntax string
	}{
		{nil, "auto", "text"},
		{[]string{"--syntax", "go"}, "code", "go"},
		{[]string{"--syntax", "text"}, "auto", "text"},
		{[]string{"--syntax", "auto"}, "auto", "auto"},
		{[]string{"--display", "text"}, "text", "text"},
		{[]string{"--display", "code"}, "code", "text"},
		{[]string{"--display", "code", "--syntax", "auto"}, "code", "auto"},
		{[]string{"--display", "auto", "--syntax", "text"}, "auto", "text"},
		{[]string{writeFile(t, "tool.py", "print(1)\n")}, "code", "python"},
		{[]string{writeFile(t, "notes.txt", "milk\n")}, "auto", "text"},
		{[]string{"--display", "auto", writeFile(t, "tool.py", "print(1)\n")}, "auto", "text"},
		{[]string{"--display", "text", writeFile(t, "main.go", "package main\n")}, "text", "text"},
	}
	for _, c := range cases {
		args := append([]string{"--url", f.server.URL, "paste", "--no-pow"}, c.args...)
		expectCode(t, run(t, options{stdin: "hello\n"}, args...), ExitOK)
		if body := sentCreate(t, f); body.Display != c.display || body.Syntax != c.syntax {
			t.Errorf("%v: sent display %q syntax %q, want %q %q", c.args, body.Display, body.Syntax, c.display, c.syntax)
		}
	}
	conflict := run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--display", "text", "--syntax", "rust")
	expectCode(t, conflict, ExitUsage)
	if !strings.Contains(conflict.stderr, "--display code") {
		t.Fatalf("stderr %q", conflict.stderr)
	}
}

func TestEncryptedPastesSealTheDisplay(t *testing.T) {
	f := newFake(t)
	for _, c := range []struct {
		args []string
		hint string
	}{
		{nil, "auto"},
		{[]string{"--syntax", "auto"}, "auto"},
		{[]string{"--display", "text"}, "plain"},
		{[]string{"--syntax", "go"}, "go"},
		{[]string{"--display", "code", "--syntax", "sql"}, "sql"},
		{[]string{writeFile(t, "a.rs", "fn main() {}\n")}, "rust"},
	} {
		args := append([]string{"--url", f.server.URL, "paste", "--no-pow", "--encrypt"}, c.args...)
		r := run(t, options{stdin: "sealed\n"}, args...)
		expectCode(t, r, ExitOK)
		if body := sentCreate(t, f); body.Display != "auto" || body.Syntax != "text" || body.Title != "" {
			t.Fatalf("%v: the server learned the display: %+v", c.args, body)
		}
		if got := sealedSyntax(t, strings.TrimSpace(r.stdout)); got != c.hint {
			t.Errorf("%v: sealed %q, want %q", c.args, got, c.hint)
		}
	}
	expectCode(t, run(t, options{stdin: "x"}, "--url", f.server.URL, "paste", "--encrypt", "--display", "code", "--syntax", "auto"), ExitUsage)
}

func TestEditDisplayOfPlainPastes(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "notes\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	path := "/api/v1/pastes/Ab3dE5gH9j01/revisions"
	steps := []struct {
		args            []string
		display, syntax string
	}{
		{[]string{"--syntax", "python"}, "code", "python"},
		{[]string{"--syntax", "text"}, "", "text"},
		{[]string{"--display", "text"}, "text", "text"},
		{[]string{"--display", "code"}, "code", ""},
		{[]string{"--display", "auto"}, "auto", "text"},
		{[]string{"--display", "auto", "--syntax", "auto"}, "auto", "auto"},
	}
	for _, step := range steps {
		edited := run(t, options{env: ownerEnv(f)}, append([]string{"edit", link}, step.args...)...)
		expectCode(t, edited, ExitOK)
		var body api.EditPaste
		if err := json.Unmarshal(lastBody(f, path), &body); err != nil {
			t.Fatal(err)
		}
		display, syntax := "", ""
		if body.Display != nil {
			display = *body.Display
		}
		if body.Syntax != nil {
			syntax = *body.Syntax
		}
		if display != step.display || syntax != step.syntax {
			t.Errorf("%v: sent display %q syntax %q, want %q %q", step.args, display, syntax, step.display, step.syntax)
		}
	}
	history := run(t, options{}, "history", link)
	if !strings.Contains(history.stdout, "DISPLAY") || !strings.Contains(history.stdout, " code ") {
		t.Fatalf("history %q", history.stdout)
	}
	conflict := run(t, options{env: ownerEnv(f)}, "edit", link, "--display", "auto", "--syntax", "go")
	expectCode(t, conflict, ExitUsage)
	if !strings.Contains(conflict.stderr, "syntax applies to the code display") {
		t.Fatalf("stderr %q", conflict.stderr)
	}
}

func TestEditDisplayOfEncryptedPastes(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "sealed\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste", "--encrypt")
	expectCode(t, r, ExitOK)
	link := strings.TrimSpace(r.stdout)
	if sealedSyntax(t, link) != "auto" {
		t.Fatal("a new encrypted paste must seal auto")
	}
	refused := run(t, options{env: ownerEnv(f)}, "edit", link, "--display", "code")
	expectCode(t, refused, ExitUsage)
	if !strings.Contains(refused.stderr, "needs --syntax") {
		t.Fatalf("stderr %q", refused.stderr)
	}
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, "--display", "code", "--syntax", "auto"), ExitUsage)
	for _, step := range []struct {
		args []string
		hint string
	}{
		{[]string{"--display", "text"}, "plain"},
		{[]string{"--display", "code", "--syntax", "rust"}, "rust"},
		{[]string{"--display", "code", "--title", "kept syntax"}, "rust"},
		{[]string{"--syntax", "auto"}, "auto"},
		{[]string{"--syntax", "go"}, "go"},
		{[]string{"--display", "auto"}, "auto"},
	} {
		expectCode(t, run(t, options{env: ownerEnv(f)}, append([]string{"edit", link}, step.args...)...), ExitOK)
		body := string(lastBody(f, "/api/v1/pastes/Ab3dE5gH9j01/revisions"))
		if strings.Contains(body, `"display"`) || strings.Contains(body, `"syntax"`) {
			t.Fatalf("%v: the display reached the server: %s", step.args, body)
		}
		if got := sealedSyntax(t, link); got != step.hint {
			t.Errorf("%v: sealed %q, want %q", step.args, got, step.hint)
		}
	}
}

func TestForksCarryTheDisplay(t *testing.T) {
	f := newFake(t)
	code := strings.TrimSpace(run(t, options{stdin: "x = 1\n"}, "--url", f.server.URL, "paste", "--no-pow", "--syntax", "python").stdout)
	expectCode(t, run(t, options{}, "--url", f.server.URL, "fork", code, "--no-pow"), ExitOK)
	if body := sentCreate(t, f); body.Display != "code" || body.Syntax != "python" {
		t.Fatalf("fork of a code paste: %+v", body)
	}
	auto := strings.TrimSpace(run(t, options{stdin: "notes\n"}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	f.pastes["Ab3dE5gH9j03"].revisions[0].syntax = "python"
	expectCode(t, run(t, options{}, "--url", f.server.URL, "fork", auto, "--no-pow"), ExitOK)
	if body := sentCreate(t, f); body.Display != "auto" || body.Syntax != "text" {
		t.Fatalf("fork of an auto paste with a detected syntax: %+v", body)
	}
	expectCode(t, run(t, options{}, "--url", f.server.URL, "fork", code, "--no-pow", "--display", "text"), ExitOK)
	if body := sentCreate(t, f); body.Display != "text" || body.Syntax != "text" {
		t.Fatalf("fork as text: %+v", body)
	}
	expectCode(t, run(t, options{}, "--url", f.server.URL, "fork", auto, "--no-pow", "--syntax", "go"), ExitOK)
	if body := sentCreate(t, f); body.Display != "code" || body.Syntax != "go" {
		t.Fatalf("fork with a new syntax: %+v", body)
	}
	sealed := strings.TrimSpace(run(t, options{stdin: "s\n"}, "--url", f.server.URL, "paste", "--no-pow", "--encrypt", "--display", "text").stdout)
	forked := run(t, options{}, "--url", f.server.URL, "fork", sealed, "--no-pow")
	expectCode(t, forked, ExitOK)
	if got := sealedSyntax(t, strings.TrimSpace(forked.stdout)); got != "plain" {
		t.Fatalf("encrypted fork sealed %q", got)
	}
}

func TestListFiltersByKind(t *testing.T) {
	f := newFake(t)
	run(t, options{stdin: "notes\n"}, "--url", f.server.URL, "paste", "--no-pow", "--title", "garden")
	run(t, options{stdin: "x = 1\n"}, "--url", f.server.URL, "paste", "--no-pow", "--syntax", "python", "--title", "script")
	run(t, options{stdin: "s\n"}, "--url", f.server.URL, "paste", "--no-pow", "--encrypt")
	f.pastes["Ab3dE5gH9j01"].pending = true
	all := run(t, options{}, "--url", f.server.URL, "list")
	expectCode(t, all, ExitOK)
	for _, want := range []string{"KIND", "pending", "code:python", " - "} {
		if !strings.Contains(all.stdout, want) {
			t.Fatalf("list lacks %q: %q", want, all.stdout)
		}
	}
	code := run(t, options{}, "--url", f.server.URL, "list", "--kind", "code")
	expectCode(t, code, ExitOK)
	if req, _ := f.last("/api/v1/pastes"); req.URL.Query().Get("kind") != "code" {
		t.Fatal("the kind filter was not sent")
	}
	if !strings.Contains(code.stdout, "script") || strings.Contains(code.stdout, "garden") || strings.Contains(code.stdout, "untitled") {
		t.Fatalf("list --kind code %q", code.stdout)
	}
	if !strings.Contains(code.stderr, "doxland list --public --kind code --after") {
		t.Fatalf("next hint %q", code.stderr)
	}
	asJSON := run(t, options{}, "--url", f.server.URL, "--json", "list", "--kind", "code")
	if !strings.Contains(asJSON.stdout, `"kind": "code"`) || !strings.Contains(asJSON.stdout, `"display": "code"`) {
		t.Fatalf("json %s", asJSON.stdout)
	}
	public := run(t, options{env: map[string]string{"DOXLAND_API_KEY": testKey}}, "--url", f.server.URL, "list", "--public", "--kind", "text")
	expectCode(t, public, ExitOK)
}

func TestServerValuesOutsideTheClosedListsAreRefused(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "hello there\n"}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	s := f.pastes["Ab3dE5gH9j01"]
	s.kind, s.lang = "person\x1b[31m", "xx"
	s.revisions[0].display = "<b>rendered</b>"
	s.stats = map[string]any{"bytes": 12, "chars": 12, "words": 99, "lines": 1, "cjk_chars": 0, "reading_seconds": 1}
	info := run(t, options{}, "get", link, "--info")
	expectCode(t, info, ExitOK)
	for _, want := range []string{"kind       pending", "language   -", "display    -", "words      2"} {
		if !strings.Contains(info.stdout, want) {
			t.Fatalf("info lacks %q: %q", want, info.stdout)
		}
	}
	if strings.Contains(info.stdout, "\x1b") || strings.Contains(info.stdout, "<b>") || strings.Contains(info.stdout, "person") {
		t.Fatalf("an unchecked server value was printed: %q", info.stdout)
	}
	asJSON := run(t, options{}, "--json", "get", link, "--info")
	var out struct {
		Paste       map[string]any `json:"paste"`
		Stats       api.Stats      `json:"stats"`
		StatsSource string         `json:"stats_source"`
	}
	if err := json.Unmarshal([]byte(asJSON.stdout), &out); err != nil {
		t.Fatal(err)
	}
	if out.Paste["kind"] != nil || out.Paste["lang"] != nil || out.Paste["display"] != nil || out.StatsSource != "local" || out.Stats.Words != 2 {
		t.Fatalf("json %s", asJSON.stdout)
	}
}

func TestGetInfo(t *testing.T) {
	f := newFake(t)
	link := strings.TrimSpace(run(t, options{stdin: "garden notes for saturday\n"}, "--url", f.server.URL, "paste", "--no-pow", "--title", "garden\x07notes").stdout)
	f.pastes["Ab3dE5gH9j01"].stats = map[string]any{"bytes": 26, "chars": 26, "words": 4, "lines": 1, "cjk_chars": 0, "reading_seconds": 2}
	info := run(t, options{}, "get", link, "--info")
	expectCode(t, info, ExitOK)
	for _, want := range []string{
		"title      garden?notes", "author     anonymous", "display    auto", "kind       text", "language   en", "direction  ltr",
		"syntax     text", "size       26 bytes", "lines      1", "words      4", "reading    1 min", "views      0", "revision   1",
		"expires    never",
	} {
		if !strings.Contains(info.stdout, want) {
			t.Fatalf("info lacks %q:\n%s", want, info.stdout)
		}
	}
	if strings.Contains(info.stdout, "garden notes for saturday") {
		t.Fatal("--info printed the content")
	}
	asJSON := run(t, options{}, "--json", "get", link, "--info")
	if !strings.Contains(asJSON.stdout, `"stats_source": "server"`) || !strings.Contains(asJSON.stdout, `"words": 4`) || !strings.Contains(asJSON.stdout, `"kind": "text"`) {
		t.Fatalf("json %s", asJSON.stdout)
	}
	f.pastes["Ab3dE5gH9j01"].pending = true
	f.pastes["Ab3dE5gH9j01"].stats = nil
	pending := run(t, options{}, "get", link, "--info")
	if !strings.Contains(pending.stdout, "kind       pending") {
		t.Fatalf("pending %q", pending.stdout)
	}
	sealed := strings.TrimSpace(run(t, options{stdin: "один два три\n"}, "--url", f.server.URL, "paste", "--no-pow", "--encrypt", "--title", "sealed title", "--syntax", "go").stdout)
	open := run(t, options{}, "get", sealed, "--info")
	expectCode(t, open, ExitOK)
	for _, want := range []string{"title      sealed title", "display    code", "syntax     go", "words      3", "marks      encrypted", "kind       - (encrypted"} {
		if !strings.Contains(open.stdout, want) {
			t.Fatalf("sealed info lacks %q:\n%s", want, open.stdout)
		}
	}
	closed := run(t, options{}, "get", strings.Split(sealed, "#")[0], "--info")
	expectCode(t, closed, ExitOK)
	if !strings.Contains(closed.stdout, "(sealed; the URL carries no key)") || strings.Contains(closed.stdout, "sealed title") {
		t.Fatalf("closed info %q", closed.stdout)
	}
}

func TestGetInfoOfARevision(t *testing.T) {
	f := newFake(t)
	r := run(t, options{stdin: "first words here\n", env: ownerEnv(f)}, "--url", f.server.URL, "paste", "--title", "one", "--syntax", "go")
	link := strings.TrimSpace(r.stdout)
	expectCode(t, run(t, options{env: ownerEnv(f)}, "edit", link, "--title", "two", "--display", "text"), ExitOK)
	info := run(t, options{}, "get", link, "--info", "--rev", "1")
	expectCode(t, info, ExitOK)
	for _, want := range []string{"title      one", "display    code", "syntax     go", "words      3", "revision   1"} {
		if !strings.Contains(info.stdout, want) {
			t.Fatalf("revision info lacks %q:\n%s", want, info.stdout)
		}
	}
}

func TestGetAsTextWrapsProseAndKeepsLayout(t *testing.T) {
	f := newFake(t)
	content := strings.Join([]string{
		"the beds by the fence need compost before the frost, so bring the wheelbarrow if you still have it",
		"- tulip bulbs, bone meal, twine and the long gloves from the shed next to the garage door",
		"    indented lines stay exactly as they are even when they are much longer than the width",
		"+------+------+",
		"| name | qty  |",
		"```",
		"for (int i = 0; i < count; i++) { total += values[i] * weights[i]; } // one long line",
		"```",
		"rtl\u202eevil and جمله\u200cای",
		"",
		strings.Repeat("字", 30),
	}, "\n") + "\n"
	link := strings.TrimSpace(run(t, options{stdin: content}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	r := run(t, options{}, "get", link, "--as", "text", "--width", "40")
	expectCode(t, r, ExitOK)
	want := strings.Join([]string{
		"the beds by the fence need compost",
		"before the frost, so bring the",
		"wheelbarrow if you still have it",
		"- tulip bulbs, bone meal, twine and the",
		"  long gloves from the shed next to the",
		"  garage door",
		"    indented lines stay exactly as they are even when they are much longer than the width",
		"+------+------+",
		"| name | qty  |",
		"```",
		"for (int i = 0; i < count; i++) { total += values[i] * weights[i]; } // one long line",
		"```",
		"rtl[U+202E]evil and جمله\u200cای",
		"",
		strings.Repeat("字", 20),
		strings.Repeat("字", 10),
	}, "\n") + "\n"
	if r.stdout != want {
		t.Fatalf("text view\n%s\nwant\n%s", r.stdout, want)
	}
	narrow := run(t, options{stdoutTTY: true}, "get", link, "--as", "text")
	if !strings.HasPrefix(narrow.stdout, "the beds by the fence need compost before the frost, so bring the wheelbarrow if\n") {
		t.Fatalf("default width %q", narrow.stdout)
	}
}

func TestGetAsCodeNumbersEveryLine(t *testing.T) {
	f := newFake(t)
	content := "def load(path):\r\n\treturn open(path)\n\nzero\u200bwidth\x07\n"
	link := strings.TrimSpace(run(t, options{stdin: content}, "--url", f.server.URL, "paste", "--no-pow").stdout)
	r := run(t, options{}, "get", link, "--as", "code")
	expectCode(t, r, ExitOK)
	want := "1 | def load(path):\n2 | \treturn open(path)\n3 |\n4 | zero[U+200B]width[U+0007]\n"
	if got := renderCode("last\r", false); got != "1 | last[U+000D]\n" {
		t.Fatalf("a CR without a line feed is content: %q", got)
	}
	if r.stdout != want {
		t.Fatalf("code view %q, want %q", r.stdout, want)
	}
	colored := run(t, options{stdoutTTY: true}, "get", link, "--as", "code")
	if !strings.HasPrefix(colored.stdout, ansiDim+"1 |"+ansiReset+" def") {
		t.Fatalf("tty code view %q", colored.stdout)
	}
	plain := run(t, options{stdoutTTY: true, env: map[string]string{"NO_COLOR": "1"}}, "get", link, "--as", "code")
	if strings.Contains(plain.stdout, "\x1b") {
		t.Fatalf("NO_COLOR ignored: %q", plain.stdout)
	}
	raw := run(t, options{}, "get", link)
	if raw.stdout != content {
		t.Fatal("without --as the bytes must stay exact")
	}
}

func TestTextWidthFollowsTheTerminal(t *testing.T) {
	r := &runtime{sys: IO{StdoutIsTTY: true, Width: func() int { return 200 }}}
	if r.textWidth(0) != defaultTextWidth || r.textWidth(33) != 33 {
		t.Fatal("wide terminals use the reading column")
	}
	r.sys.Width = func() int { return 52 }
	if r.textWidth(0) != 52 {
		t.Fatal("narrow terminals use their width")
	}
	r.sys.Width = func() int { return 7 }
	if r.textWidth(0) != minTextWidth {
		t.Fatal("tiny terminals use the minimum width")
	}
	r.sys.Width = func() int { return 0 }
	if r.textWidth(0) != defaultTextWidth {
		t.Fatal("an unknown width uses the default")
	}
	r.sys.StdoutIsTTY = false
	r.sys.Width = func() int { return 30 }
	if r.textWidth(0) != defaultTextWidth {
		t.Fatal("pipes use the default width")
	}
}

func TestStatsShowTheKinds(t *testing.T) {
	f := newFake(t)
	r := run(t, options{}, "--url", f.server.URL, "stats")
	expectCode(t, r, ExitOK)
	for _, want := range []string{"pastes by kind (30 days)", "text", "not analysed yet  3"} {
		if !strings.Contains(r.stdout, want) {
			t.Fatalf("stats lack %q: %q", want, r.stdout)
		}
	}
	if strings.Contains(r.stdout, "person") || strings.Contains(r.stdout, "log ") || strings.Contains(r.stdout, "\x1b") {
		t.Fatalf("stats printed an invalid kind: %q", r.stdout)
	}
	asJSON := run(t, options{}, "--url", f.server.URL, "--json", "stats")
	var out api.PublicStats
	if err := json.Unmarshal([]byte(asJSON.stdout), &out); err != nil || len(out.Kinds) != 3 || out.Kinds[0].Kind != "text" || out.KindsPending != 3 {
		t.Fatalf("json %s", asJSON.stdout)
	}
}

func TestTerminalSafetyFollowsTheMarkerSet(t *testing.T) {
	cases := map[string]string{
		"a\rb\n":                    "a^Mb\n",
		"crlf\r\nnext":              "crlf\r\nnext",
		"nul\x00":                   "nul^@",
		"fa جمله\u200cای\n":         "fa جمله\u200cای\n",
		" \u200cleading":            " [U+200C]leading",
		"heart \u2764\ufe0f":        "heart \u2764\ufe0f",
		" \ufe0f":                   " [U+FE0F]",
		"filler\u3164 hangul\u115f": "filler[U+3164] hangul[U+115F]",
		"tag\U000E0041":             "tag[U+E0041]",
		"line\u2028sep":             "line[U+2028]sep",
		"c1\u0085 del\x7f":          "c1[U+0085] del^?",
		"soft\u00adhyphen":          "soft[U+00AD]hyphen",
		"tab\tkept":                 "tab\tkept",
	}
	for in, want := range cases {
		if got := terminalSafe(in); got != want {
			t.Errorf("terminalSafe(%q) = %q, want %q", in, got, want)
		}
	}
	if singleLine("a\tb\u3164c\u202ed") != "a?b?c?d" {
		t.Fatal("single-line values keep markers")
	}
	var out strings.Builder
	if err := encodeJSON(&out, map[string]string{"v": "x\u3164\x7fy"}, false); err != nil || !strings.Contains(out.String(), `x\u3164\u007fy`) {
		t.Fatalf("json %q", out.String())
	}
}

func TestLocalStatsFollowTheEngineRules(t *testing.T) {
	cases := []struct {
		content                 string
		words, cjk, lines, read int64
	}{
		{"", 0, 0, 0, 0},
		{"don't stop-gap rock’n’roll\n", 3, 0, 1, 1},
		{"one, two... three!", 3, 0, 1, 1},
		{"東京は晴れ", 5, 5, 1, 1},
		{"สวัสดีครับ", 2, 0, 1, 1},
		{"a\nb\n\nc", 3, 0, 4, 1},
		{"n°42 -x- 'q'", 4, 0, 1, 2},
		{strings.Repeat("word ", 230), 230, 0, 1, 60},
		{strings.Repeat("字", 500), 500, 500, 1, 60},
		{"mi\u200dx", 1, 0, 1, 1},
		{"क्षमा करें", 2, 0, 1, 1},
	}
	for _, c := range cases {
		s := countStats(c.content)
		if s.Words != c.words || s.CJKChars != c.cjk || s.Lines != c.lines || s.ReadingSeconds != c.read || s.Bytes != int64(len(c.content)) {
			t.Errorf("countStats(%q) = %+v", c.content, s)
		}
		if !s.Plausible() {
			t.Errorf("countStats(%q) is implausible: %+v", c.content, s)
		}
	}
}

func TestFencesNeedAClosingFence(t *testing.T) {
	lines := []string{"```go", "a", "```", "~~~", "never closed", "```` x", "````"}
	got := fencedLines(lines)
	want := []bool{true, true, true, false, false, true, true}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("fenced %v, want %v", got, want)
		}
	}
	if !preformatted("name   qty") || !preformatted("(_)@(_)") || preformatted("end.  Next sentence") || preformatted("plain words") || !preformatted("a  b") {
		t.Fatal("preformatted rules")
	}
	if hangingIndent("- [ ] buy milk") != 6 || hangingIndent("12) step") != 4 || hangingIndent("-nope") != 0 || hangingIndent("1.no") != 0 {
		t.Fatal("hanging indents")
	}
}

func FuzzRenderings(f *testing.F) {
	for _, seed := range []string{"", "a\r\nb", "```\nx\n```", "- " + strings.Repeat("字", 50), "\u200c\ufe0f\u202e\x00", "x  y   z"} {
		f.Add(seed, 20)
	}
	f.Fuzz(func(t *testing.T, content string, width int) {
		width = minTextWidth + int(uint(width)%uint(maxTextWidth-minTextWidth+1))
		for _, out := range []string{renderText(content, width), renderCode(content, false), terminalSafe(content)} {
			for _, r := range out {
				if r != '\n' && r != '\r' && r != '\t' && unsafeRune(r) && !(r == 0x200C || r == 0x200D || r == 0xFE0E || r == 0xFE0F) {
					t.Fatalf("unsafe rune %U in %q", r, out)
				}
			}
		}
		_ = countStats(content)
	})
}
