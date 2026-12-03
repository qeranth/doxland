package app

import (
	"strconv"
	"strings"
)

var roffEscaper = strings.NewReplacer(`\`, `\e`, "-", `\-`)

func roff(s string) string {
	s = roffEscaper.Replace(s)
	if strings.HasPrefix(s, ".") || strings.HasPrefix(s, "'") {
		s = `\&` + s
	}
	return s
}

func roffFlag(b *strings.Builder, f flagDoc) {
	b.WriteString(".TP\n")
	b.WriteString(`\fB` + roff("--"+f.name) + `\fR`)
	if f.arg != "" {
		b.WriteString(` \fI` + roff(f.arg) + `\fR`)
	}
	b.WriteString("\n" + roff(f.help) + "\n")
}

func manPage() string {
	var b strings.Builder
	b.WriteString(`.TH DOXLAND 1 "" "doxland ` + roff(Version) + `" "User Commands"` + "\n")
	b.WriteString(".SH NAME\n")
	b.WriteString(`doxland \- command\-line client for the doxland paste site` + "\n")
	b.WriteString(".SH SYNOPSIS\n")
	b.WriteString(`.B doxland` + "\n")
	b.WriteString(`[\fB\-\-url\fR \fIURL\fR] [\fB\-\-json\fR] [\fB\-\-timeout\fR \fID\fR] [\fB\-\-retries\fR \fIN\fR] \fIcommand\fR [\fIflags\fR] [\fIargs\fR]` + "\n")
	b.WriteString(".SH DESCRIPTION\n")
	b.WriteString(roff("doxland creates, reads, edits, forks, compares, lists and deletes pastes through the public API of a doxland site. Anonymous pastes solve a proof of work first; with an API key they are owned by your account and can be edited. End-to-end encrypted pastes (E2E v2) are sealed and opened locally: the key travels only in the URL fragment after #k2= (or, for passphrase-only pastes, the paste anchor after #p2=), and a #h2= item pins one exact revision. Pastes of the first encrypted format (#k=) stay readable. The limits of an account (paste size, expiries, rates, revisions, collections) depend on its tier; the paid ranks rich and elite raise them and show as [rich] or [elite] after names in every listing, and doxland whoami prints them.") + "\n")
	b.WriteString(".PP\n")
	b.WriteString(roff("Secrets (API keys, paste passwords, passphrases and delete tokens) are never taken from command-line arguments: they come from the terminal, from the first line of stdin with the -stdin flags, from the environment or from the config file.") + "\n")
	b.WriteString(".SH COMMANDS\n")
	for i := range commandDocs {
		c := &commandDocs[i]
		b.WriteString(".TP\n")
		b.WriteString(`\fB` + roff(c.name) + `\fR`)
		if c.args != "" {
			b.WriteString(` \fI` + roff(c.args) + `\fR`)
		}
		b.WriteString("\n" + roff(c.summary) + "\n")
		if len(c.details) == 0 && len(c.flags) == 0 {
			continue
		}
		b.WriteString(".RS\n")
		for _, d := range c.details {
			b.WriteString(".PP\n" + roff(d) + "\n")
		}
		for _, f := range c.flags {
			roffFlag(&b, f)
		}
		b.WriteString(".RE\n")
	}
	b.WriteString(".SH OPTIONS\n")
	b.WriteString(roff("Every command accepts these flags, before or after the command name:") + "\n")
	for _, f := range commonFlags {
		roffFlag(&b, f)
	}
	b.WriteString(".SH ENVIRONMENT\n")
	for _, e := range envDocs {
		b.WriteString(".TP\n" + `\fB` + roff(e.name) + `\fR` + "\n" + roff(e.help) + "\n")
	}
	b.WriteString(".SH FILES\n")
	b.WriteString(".TP\n")
	b.WriteString(`\fI$XDG_CONFIG_HOME/doxland/config.toml\fR` + "\n")
	b.WriteString(roff(`url = "..." and api_key = "..." lines; written with mode 600 and refused when other users can read it.`) + "\n")
	b.WriteString(".SH EXIT STATUS\n")
	for _, e := range exitDocs {
		b.WriteString(".TP\n" + `\fB` + strconv.Itoa(e.code) + `\fR` + "\n" + roff(e.help) + "\n")
	}
	b.WriteString(".SH EXAMPLES\n")
	for _, ex := range []string{
		"doxland paste --title notes notes.txt",
		"doxland paste --encrypt --expire 1d < secret.txt",
		"doxland paste --passphrase-only notes.txt",
		"printf '%s\\n' \"$URL\" | doxland get -",
		"printf '%s\\n' \"$URL\" | doxland edit - notes.txt",
		"doxland history --verify \"$URL\"",
		"doxland diff Ab3dE5gH9jK1 1 2",
		"printf '%s\\n' \"$URL\" | doxland qr -",
		"doxland verify-site https://doxland.example --build web/public/build",
		"doxland list --public --limit 5",
		"source <(doxland completion bash)",
	} {
		b.WriteString(".PP\n.nf\n" + roff(ex) + "\n.fi\n")
	}
	b.WriteString(".SH SEE ALSO\n")
	b.WriteString(roff("The API documentation of the site at /docs/api and /docs/cli.") + "\n")
	return b.String()
}
