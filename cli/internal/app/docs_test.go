package app

import (
	"context"
	"flag"
	"os"
	"os/exec"
	"slices"
	"strings"
	"testing"
)

func registeredFlags(t *testing.T, c *commandDoc) map[string]bool {
	t.Helper()
	r := &runtime{sys: IO{Getenv: func(string) string { return "" }}, opts: common{timeout: defaultTimeout, retries: defaultRetries}, cmd: c}
	err := c.run(context.Background(), r, []string{"--help"})
	if !isHelp(err) {
		t.Fatalf("%s --help returned %v", c.name, err)
	}
	if r.flags == nil {
		t.Fatalf("%s did not register its flags through newFlags", c.name)
	}
	out := map[string]bool{}
	r.flags.VisitAll(func(f *flag.Flag) {
		b, ok := f.Value.(interface{ IsBoolFlag() bool })
		out[f.Name] = ok && b.IsBoolFlag()
	})
	return out
}

func TestEveryRegisteredFlagIsDocumented(t *testing.T) {
	for i := range commandDocs {
		c := &commandDocs[i]
		got := registeredFlags(t, c)
		documented := map[string]bool{}
		for _, f := range append(slices.Clone(c.flags), commonFlags...) {
			if _, dup := documented[f.name]; dup {
				t.Errorf("%s documents --%s twice", c.name, f.name)
			}
			documented[f.name] = f.arg == ""
		}
		for name, isBool := range got {
			docBool, ok := documented[name]
			if !ok {
				t.Errorf("%s registers --%s without documentation", c.name, name)
				continue
			}
			if docBool != isBool {
				t.Errorf("%s --%s: documented bool=%v, registered bool=%v", c.name, name, docBool, isBool)
			}
		}
		for name := range documented {
			if _, ok := got[name]; !ok {
				t.Errorf("%s documents --%s but does not accept it", c.name, name)
			}
		}
		for _, f := range c.flags {
			if f.help == "" || strings.ContainsAny(f.help, "\n\t") {
				t.Errorf("%s --%s has no single-line help", c.name, f.name)
			}
		}
	}
}

func TestUsageListsEveryCommandAndFlag(t *testing.T) {
	usage := usageText()
	for i := range commandDocs {
		c := &commandDocs[i]
		if !strings.Contains(usage, "  "+c.synopsis()) {
			t.Errorf("usage lacks %s", c.name)
		}
		one := commandUsage(c)
		for _, f := range c.flags {
			if !strings.Contains(one, f.synopsis()) || !strings.Contains(one, f.help) {
				t.Errorf("help for %s lacks --%s", c.name, f.name)
			}
		}
	}
	for _, e := range exitDocs {
		if !strings.Contains(usage, e.help) {
			t.Errorf("usage lacks exit code %d", e.code)
		}
	}
}

func TestHelpRouting(t *testing.T) {
	for _, args := range [][]string{{"help", "paste"}, {"paste", "--help"}, {"paste", "-h"}} {
		r := run(t, options{}, args...)
		expectCode(t, r, ExitOK)
		if !strings.HasPrefix(r.stdout, "usage: doxland paste [flags] [FILE...]") || !strings.Contains(r.stdout, "--passphrase-stdin") {
			t.Fatalf("%v: %q", args, r.stdout)
		}
	}
	r := run(t, options{}, "help", "pastee")
	expectCode(t, r, ExitUsage)
	if !strings.Contains(r.stderr, "did you mean paste?") {
		t.Fatalf("stderr %q", r.stderr)
	}
	r = run(t, options{}, "--help")
	expectCode(t, r, ExitOK)
	if !strings.Contains(r.stdout, "completion bash|zsh|fish") {
		t.Fatalf("global help %q", r.stdout)
	}
}

func completionScript(t *testing.T, shell string) string {
	t.Helper()
	r := run(t, options{}, "completion", shell)
	expectCode(t, r, ExitOK)
	return r.stdout
}

func TestCompletionScriptsCoverEveryCommandAndFlag(t *testing.T) {
	for _, shell := range shellChoices {
		script := completionScript(t, shell)
		for i := range commandDocs {
			c := &commandDocs[i]
			if !strings.Contains(script, c.name) {
				t.Errorf("%s completion lacks %s", shell, c.name)
			}
			for _, f := range c.flags {
				want := "--" + f.name
				if shell == "fish" {
					want = "-l " + f.name
				}
				if !strings.Contains(script, want) {
					t.Errorf("%s completion lacks %s for %s", shell, want, c.name)
				}
			}
		}
		for _, choice := range expiryChoices {
			if !strings.Contains(script, choice) {
				t.Errorf("%s completion lacks the expiry %s", shell, choice)
			}
		}
	}
	expectCode(t, run(t, options{}, "completion", "tcsh"), ExitUsage)
	expectCode(t, run(t, options{}, "completion"), ExitUsage)
}

func shellWord(s string) bool {
	if s == "" || strings.HasPrefix(s, "-") {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9') && c != '-' && c != '_' && c != '.' {
			return false
		}
	}
	return true
}

func printableLine(s string) bool {
	for _, r := range s {
		if r < 0x20 || r == 0x7f || (r >= 0x80 && r < 0xa0) || r == ' ' || r == ' ' {
			return false
		}
	}
	return true
}

func TestGeneratedScriptsOnlyEmbedInertWords(t *testing.T) {
	words := append(append([]string{}, shellChoices...), commandNames()...)
	flags := append([]flagDoc{}, commonFlags...)
	var texts []string
	for i := range commandDocs {
		c := &commandDocs[i]
		words = append(words, c.actions...)
		words = append(words, c.keys...)
		flags = append(flags, c.flags...)
		texts = append(texts, c.summary, c.args)
		texts = append(texts, c.details...)
	}
	for _, f := range flags {
		words = append(words, f.name)
		words = append(words, f.choices...)
		texts = append(texts, f.help, f.arg)
	}
	for _, e := range envDocs {
		texts = append(texts, e.name, e.help)
	}
	for _, e := range exitDocs {
		texts = append(texts, e.help)
	}
	for _, w := range words {
		if !shellWord(w) {
			t.Errorf("completion word %q is not shell-inert", w)
		}
	}
	for _, s := range texts {
		if !printableLine(s) || strings.Contains(s, "`") {
			t.Errorf("help text %q could break a generated script or the man page", s)
		}
	}
	for _, bad := range []string{"", "-x", "a b", "$(id)", "a;b", "`id`", "a\nb", "é"} {
		if shellWord(bad) {
			t.Errorf("shellWord accepted %q", bad)
		}
	}
	if printableLine("a\nb") || printableLine("a b") || !printableLine("plain $VAR text") {
		t.Error("printableLine misclassifies line breaks")
	}
}

func TestShellsAcceptTheirScripts(t *testing.T) {
	for _, shell := range shellChoices {
		bin, err := exec.LookPath(shell)
		if err != nil {
			t.Logf("%s not installed; syntax not checked", shell)
			continue
		}
		path := t.TempDir() + "/doxland." + shell
		if err := os.WriteFile(path, []byte(completionScript(t, shell)), 0o600); err != nil {
			t.Fatal(err)
		}
		if out, err := exec.Command(bin, "-n", path).CombinedOutput(); err != nil {
			t.Errorf("%s rejected its completion script: %v\n%s", shell, err, out)
		}
	}
}

func bashComplete(t *testing.T, script string, words ...string) []string {
	t.Helper()
	bash, err := exec.LookPath("bash")
	if err != nil {
		t.Skip("bash not installed")
	}
	path := t.TempDir() + "/doxland.bash"
	if err := os.WriteFile(path, []byte(script), 0o600); err != nil {
		t.Fatal(err)
	}
	quoted := make([]string, len(words))
	for i, w := range words {
		quoted[i] = "'" + strings.ReplaceAll(w, "'", `'\''`) + "'"
	}
	prog := `complete() { :; }; source "$1"; COMP_WORDS=(` + strings.Join(quoted, " ") + `); COMP_CWORD=$((${#COMP_WORDS[@]} - 1)); _doxland; printf '%s\n' "${COMPREPLY[@]}"`
	out, err := exec.Command(bash, "--norc", "--noprofile", "-c", prog, "bash", path).Output()
	if err != nil {
		t.Fatalf("completion of %v failed: %v", words, err)
	}
	return strings.Fields(string(out))
}

func TestBashCompletionBehaviour(t *testing.T) {
	script := completionScript(t, "bash")
	cases := []struct {
		words []string
		want  []string
	}{
		{[]string{"doxland", "pa"}, []string{"paste"}},
		{[]string{"doxland", "--url", "http://x", "co"}, []string{"collection", "config", "completion"}},
		{[]string{"doxland", "edit", "--expire", ""}, expiryKeepChoices},
		{[]string{"doxland", "revision", ""}, []string{"remove"}},
		{[]string{"doxland", "paste", "--exp"}, []string{"--expire"}},
		{[]string{"doxland", "paste", "--expire", ""}, expiryChoices},
		{[]string{"doxland", "paste", "--visibility", "un"}, []string{"unlisted"}},
		{[]string{"doxland", "config", ""}, []string{"show", "path", "set", "unset"}},
		{[]string{"doxland", "config", "set", ""}, []string{"url", "api-key"}},
		{[]string{"doxland", "completion", "f"}, []string{"fish"}},
		{[]string{"doxland", "help", "de"}, []string{"delete"}},
		{[]string{"doxland", "list", "--limit", ""}, nil},
	}
	for _, c := range cases {
		got := bashComplete(t, script, c.words...)
		if !slices.Equal(got, c.want) {
			t.Errorf("%v: got %v, want %v", c.words, got, c.want)
		}
	}
}

func TestManPage(t *testing.T) {
	r := run(t, options{}, "man")
	expectCode(t, r, ExitOK)
	page := r.stdout
	if !strings.HasPrefix(page, ".TH DOXLAND 1 ") {
		t.Fatalf("man page header %q", page[:min(len(page), 40)])
	}
	for _, line := range strings.Split(page, "\n") {
		if strings.HasPrefix(line, "'") {
			t.Errorf("line starts with a control quote: %q", line)
		}
		if strings.HasPrefix(line, ".") {
			macro, _, _ := strings.Cut(line[1:], " ")
			switch macro {
			case "TH", "SH", "B", "TP", "PP", "RS", "RE", "nf", "fi":
			default:
				t.Errorf("unexpected roff request %q", line)
			}
		}
	}
	for i := range commandDocs {
		if !strings.Contains(page, `\fB`+roff(commandDocs[i].name)+`\fR`) {
			t.Errorf("man page lacks %s", commandDocs[i].name)
		}
	}
	groff, err := exec.LookPath("groff")
	if err != nil {
		t.Log("groff not installed; rendering not checked")
		return
	}
	cmd := exec.Command(groff, "-man", "-Tutf8", "-ww", "-z")
	cmd.Stdin = strings.NewReader(page)
	if out, err := cmd.CombinedOutput(); err != nil || len(out) > 0 {
		t.Fatalf("groff warnings: %v\n%s", err, out)
	}
}

func TestRoffEscaping(t *testing.T) {
	cases := map[string]string{
		`a\b`:     `a\eb`,
		"--flag":  `\-\-flag`,
		".start":  `\&.start`,
		"'quote":  `\&'quote`,
		"plain":   "plain",
		"x-y.z'w": `x\-y.z'w`,
	}
	for in, want := range cases {
		if got := roff(in); got != want {
			t.Errorf("roff(%q) = %q, want %q", in, got, want)
		}
	}
}
