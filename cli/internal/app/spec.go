package app

import (
	"fmt"
	"strings"

	"doxland/cli/internal/api"
)

type argKind int

const (
	argNone argKind = iota
	argFiles
	argRef
	argAction
	argShell
	argCommand
)

type flagDoc struct {
	name    string
	arg     string
	help    string
	choices []string
}

type commandDoc struct {
	name     string
	args     string
	summary  string
	details  []string
	flags    []flagDoc
	actions  []string
	keys     []string
	argument argKind
	run      handlerFunc
}

var (
	expiryChoices     = []string{"never", "10m", "1h", "1d", "1w", "1M", "1y"}
	visibilityChoices = []string{"public", "unlisted", "private"}
	shellChoices      = []string{"bash", "zsh", "fish"}
)

var commonFlags = []flagDoc{
	{name: "url", arg: "URL", help: "server URL (default $DOXLAND_URL, the config file, then " + DefaultURL + ")"},
	{name: "json", help: "print machine-readable JSON"},
	{name: "timeout", arg: "D", help: "timeout for each HTTP request, 1s to 1h (default 60s)"},
	{name: "retries", arg: "N", help: "retries of safe requests after network errors, 502, 503 and 504, 0 to 5 (default 2)"},
}

func pasteFlagDocs() []flagDoc {
	return []flagDoc{
		{name: "title", arg: "T", help: "title (default: the file name, or the source's title for a fork)"},
		{name: "syntax", arg: "S", help: `language id from "doxland langs", or auto (default: from the file extension, else text)`},
		{name: "display", arg: "D", help: "auto (the site decides per part, biased to text), text or code (default: code when --syntax or the file extension names a language, else auto)", choices: api.Displays},
		{name: "expire", arg: "E", help: "never, 10m, 1h, 1d, 1w, 1M or 1y (default: the account's tier default, see doxland whoami; never is for paid ranks)", choices: expiryChoices},
		{name: "visibility", arg: "V", help: "public, unlisted or private (private needs an API key; default public, a fork never wider than its source)", choices: visibilityChoices},
		{name: "public", help: "anyone can find and read it (the default); never encrypted"},
		{name: "unlisted", help: "only people with the link can read it; encrypted end to end"},
		{name: "private", help: "only you, with the link; encrypted end to end (needs an API key)"},
		{name: "burn", help: "destroy the paste after it is read once (encrypted end to end)"},
		{name: "views", arg: "N", help: "destroy the paste after N reads, 1 to 1000 (encrypted end to end)"},
		{name: "comments", help: "allow comments; --comments=false disables them"},
		{name: "password", help: "also require a password, asked on the terminal; the link alone does not open the paste"},
		{name: "password-stdin", help: "read that password from the first line of stdin"},
		{name: "encrypt", help: "encrypt end to end even without other protection (the paste becomes unlisted)"},
		{name: "passphrase", help: "the same as --password"},
		{name: "passphrase-stdin", help: "the same as --password-stdin"},
		{name: "passphrase-only", help: "protect with the passphrase alone, at least 12 characters; the URL carries no key"},
		{name: "no-pow", help: "skip the proof of work for anonymous pastes (stricter limits apply)"},
	}
}

var commandDocs []commandDoc

var commands map[string]*commandDoc

func init() {
	commandDocs = []commandDoc{
		{
			name: "paste", args: "[FILE...]", argument: argFiles,
			summary: `create a paste from stdin or from each FILE ("-" is stdin)`,
			flags: append(pasteFlagDocs(),
				flagDoc{name: "photo", arg: "FILE", help: "attach a JPEG, PNG, WebP or GIF photo of at most 20 MiB; repeat for up to 32 (needs an API key)"},
				flagDoc{name: "describe", arg: "TEXT", help: "a description of at most 280 characters for the photo of the same order; repeat once per photo"},
			),
			details: []string{
				"Each create carries a fresh Idempotency-Key, so a retry after a network error never creates a second paste.",
				"Photos are prepared on this computer by the same media module the site runs in the browser. For an encrypted paste each photo is re-encoded, its metadata dropped, and every size is encrypted with keys of the paste and padded before it is uploaded, so the server never sees the photo or its true size or count. For a public paste the original, with its metadata stripped, is uploaded and the site checks it before anyone can see it. Uploads resume after a network error.",
				"Every unlisted, private, password, burn-after-read and view-limited paste is encrypted end to end on this computer before it is sent (E2E v2): the content, title, display (as the sealed syntax: auto, plain or a language id), expiry and burn flag are sealed, the server stores only the envelope, and the printed URL carries the key after #k2= (or the anchor after #p2= for --passphrase-only). That link is the only key: doxland cannot recover it.",
				"Public pastes are never encrypted: anyone can read, search and scan them. Choosing a protection without --public makes the paste unlisted; choosing one with --public is refused.",
				"doxland is plain text first: with display auto the site shows notes, lists and letters as readable text and recognises code, data, logs, diffs and markdown by itself; display code keeps the numbered code view.",
			},
			run: cmdPaste,
		},
		{
			name: "edit", args: "URL|ID|- [FILE]", argument: argRef,
			summary: `save a new revision of your paste; FILE ("-" is stdin) replaces the content`,
			flags: []flagDoc{
				{name: "title", arg: "T", help: `new title ("" removes it)`},
				{name: "syntax", arg: "S", help: "new language id, or auto; a language id switches an auto or text display to code"},
				{name: "display", arg: "D", help: "new display: auto, text or code; auto and text also set the syntax back to text unless --syntax is given", choices: api.Displays},
				{name: "visibility", arg: "V", help: "public, unlisted or private", choices: visibilityChoices},
				{name: "expire", arg: "E", help: "keep (default), never, 10m, 1h, 1d, 1w, 1M or 1y, counted from now", choices: expiryKeepChoices},
				{name: "message", arg: "M", help: "one-line edit message (plain pastes only)"},
				{name: "passphrase", help: "ask for the encryption passphrase on the terminal"},
				{name: "passphrase-stdin", help: "read the encryption passphrase from the first line of stdin"},
			},
			details: []string{
				"The current revision is read first and sent as base_revision, so an edit never overwrites a change made in the meantime (exit 6, revision_conflict).",
				"Encrypted pastes are opened with the key from the URL and sealed again as the next revision of the verified chain; their display travels inside the envelope as the sealed syntax (auto, plain or a language id).",
			},
			run: cmdEdit,
		},
		{
			name: "history", args: "URL|ID|-", argument: argRef,
			summary: "list the revisions of a paste, newest first",
			flags: []flagDoc{
				{name: "verify", help: "fetch every revision of an encrypted paste and verify the chain with the key"},
				{name: "passphrase", help: "ask for the encryption passphrase on the terminal"},
				{name: "passphrase-stdin", help: "read the encryption passphrase from the first line of stdin"},
			},
			run: cmdHistory,
		},
		{
			name: "diff", args: "URL|ID|- A B", argument: argRef,
			summary: "show the changes between two revisions as a unified diff",
			details: []string{
				"Colour is used only on a terminal and never with NO_COLOR. Encrypted pastes are compared in the browser.",
			},
			run: cmdDiff,
		},
		{
			name: "fork", args: "URL|ID|- [FILE]", argument: argRef,
			summary: "create a new paste that starts from a revision of another one",
			flags: append([]flagDoc{
				{name: "rev", arg: "N", help: "the revision to fork (default: the current one)"},
				{name: "source-passphrase", help: "ask for the passphrase of an encrypted source on the terminal"},
				{name: "source-passphrase-stdin", help: "read the passphrase of an encrypted source from stdin"},
			}, pasteFlagDocs()...),
			details: []string{
				"An encrypted source is decrypted locally and the fork is always sealed again with a fresh key.",
			},
			run: cmdFork,
		},
		{
			name: "revision", args: "remove URL|ID|- N", argument: argAction,
			summary: "remove an earlier revision of your paste from its history",
			actions: []string{"remove"},
			run:     cmdRevision,
		},
		{
			name: "get", args: "URL|ID|-", argument: argRef,
			summary: "print a paste; decrypts when the URL carries its key",
			details: []string{
				`"-" reads the URL from the first line of stdin, which keeps the key after # out of the process list and the shell history.`,
				"A URL with #h2= opens exactly that revision and fails when the server serves anything else.",
				"Without --as, pipes and files get the exact bytes; --as text and --as code are renderings for reading that show control, bidi and invisible characters as [U+XXXX].",
				"--as text wraps prose lines at word boundaries and keeps indented lines, aligned columns, ASCII and box-drawing art and fenced blocks exactly as they are.",
				"--info counts words and reading time locally for encrypted pastes after decryption, and for revisions the server has no statistics for.",
				"--photos opens the photo list of an encrypted paste with the paste key, checks every photo against it and never overwrites a file.",
			},
			flags: []flagDoc{
				{name: "rev", arg: "N", help: "print revision N instead of the current one"},
				{name: "password", help: "ask for the paste password on the terminal"},
				{name: "password-stdin", help: "read the paste password from the first line of stdin"},
				{name: "passphrase", help: "ask for the encryption passphrase on the terminal"},
				{name: "passphrase-stdin", help: "read the encryption passphrase from the first line of stdin"},
				{name: "burn", help: "confirm reading a burn-after-read paste (destroys it) or a view-limited one (uses a view)"},
				{name: "raw", help: "write control characters unchanged even to a terminal"},
				{name: "info", help: "print the metadata (title, author, display, kind, language, direction, syntax, size, lines, words, reading time, views, created, expires) instead of the content"},
				{name: "as", arg: "V", help: "render for reading: text (wrapped paragraphs, preformatted lines kept) or code (numbered lines)", choices: asChoices},
				{name: "width", arg: "N", help: "line width of --as text, 20 to 400 (default: the terminal width, at most 80)"},
				{name: "photos", arg: "DIR", help: "also save the paste's photos into the existing directory DIR, decrypted for encrypted pastes, as 01-full.jpg and so on"},
			},
			run: cmdGet,
		},
		{
			name: "delete", args: "URL|ID|-", argument: argRef,
			summary: "delete with your API key, or with the anonymous delete token",
			flags: []flagDoc{
				{name: "token", help: "ask for the delete token on the terminal"},
				{name: "token-stdin", help: "read the delete token from the first line of stdin"},
			},
			run: cmdDelete,
		},
		{
			name:    "list",
			summary: "list your pastes (with an API key) or the public archive",
			flags: []flagDoc{
				{name: "public", help: "list the public archive even when an API key is set"},
				{name: "kind", arg: "K", help: "only pastes of one kind in the public archive: text, code, mixed, data, log, diff, markdown or art", choices: api.Kinds},
				{name: "limit", arg: "N", help: "number of pastes, 1 to 100 (default 20)"},
				{name: "after", arg: "CURSOR", help: "continue after the cursor printed by the previous page"},
			},
			run: cmdList,
		},
		{name: "langs", summary: "list the syntax ids", run: cmdLangs},
		{
			name: "verify-site", args: "URL", argument: argNone,
			summary: "check that a site serves exactly the client of a local reproducible build",
			flags: []flagDoc{
				{name: "build", arg: "DIR", help: "the local build directory with integrity.json (default " + defaultBuildDir + ")"},
			},
			details: []string{
				"Fetches /build/integrity.json and every listed asset, checks each against the site's own manifest and against the local build (docs/crypto/INTEGRITY.md); nothing but those public files is requested.",
			},
			run: cmdVerifySite,
		},
		{
			name:    "trending",
			summary: "list the pastes with the most distinct visitors lately",
			flags: []flagDoc{
				{name: "limit", arg: "N", help: "number of pastes, 1 to 100 (default 20)"},
			},
			run: cmdTrending,
		},
		{
			name: "forks", args: "URL|ID|-", argument: argRef,
			summary: "list the listable forks of a paste, newest first",
			flags: []flagDoc{
				{name: "limit", arg: "N", help: "number of forks, 1 to 100 (default 20)"},
				{name: "after", arg: "CURSOR", help: "continue after the cursor printed by the previous page"},
			},
			run: cmdForks,
		},
		{name: "stats", summary: "print the public statistics of the site", run: cmdStats},
		{
			name:    "whoami",
			summary: "print the account of the API key with its rank and limits, or the guest limits without a key",
			details: []string{
				"Ranks (rich and elite) are lifetime purchases on the site that raise the limits shown here; they never change moderation, reach or ranking. Names carry [rich] or [elite] in every listing.",
			},
			run: cmdWhoami,
		},
		{
			name: "collection", args: "URL|ID", argument: argRef,
			summary: "list the pastes of a public collection",
			flags: []flagDoc{
				{name: "page", arg: "N", help: "page 1 to 10 (default 1)"},
			},
			run: cmdCollection,
		},
		{
			name: "qr", args: "URL|ID|-", argument: argRef,
			summary: "print a QR code of a paste URL; nothing is sent anywhere",
			flags: []flagDoc{
				{name: "ascii", help: "draw with ## and spaces instead of half blocks"},
				{name: "svg", help: "write an SVG image to stdout"},
			},
			details: []string{
				"The key part of the URL is kept in the code, so treat the code like the link.",
			},
			run: cmdQR,
		},
		{
			name:    "ping",
			summary: "check that the server answers and that the API key is accepted",
			run:     cmdPing,
		},
		{
			name: "config", args: "[show|path|set|unset] ...", argument: argAction,
			summary: "show or change the configuration (the API key is never printed)",
			actions: []string{"show", "path", "set", "unset"},
			keys:    []string{"url", "api-key"},
			details: []string{
				"config path              print the config file path",
				"config set url URL       store the server URL",
				"config set api-key       read the key from stdin or the terminal, never from arguments",
				"config unset url|api-key remove a stored value",
			},
			flags: []flagDoc{
				{name: "stdin", help: "read the API key for config set api-key from stdin"},
			},
			run: cmdConfig,
		},
		{
			name: "completion", args: "bash|zsh|fish", argument: argShell,
			summary: "print a shell completion script",
			details: []string{
				`bash: source <(doxland completion bash)`,
				`zsh:  doxland completion zsh > "${fpath[1]}/_doxland"`,
				`fish: doxland completion fish > ~/.config/fish/completions/doxland.fish`,
			},
			run: cmdCompletion,
		},
		{name: "man", summary: "print the manual page (roff); man <(doxland man)", run: cmdMan},
		{name: "version", summary: "print the client version", run: cmdVersion},
		{name: "help", args: "[COMMAND]", argument: argCommand, summary: "show help for doxland or for one command", run: cmdHelp},
	}
	commands = make(map[string]*commandDoc, len(commandDocs))
	for i := range commandDocs {
		commands[commandDocs[i].name] = &commandDocs[i]
	}
}

type envDoc struct{ name, help string }

var envDocs = []envDoc{
	{"DOXLAND_URL", "server URL"},
	{"DOXLAND_API_KEY", "API key (overrides the config file)"},
	{"DOXLAND_DELETE_TOKEN", `delete token for "doxland delete"`},
}

type exitDoc struct {
	code int
	help string
}

var exitDocs = []exitDoc{
	{ExitOK, "ok"},
	{ExitFailure, "failure"},
	{ExitUsage, "usage error or invalid input"},
	{ExitNotFound, "not found or gone"},
	{ExitAuth, "unauthorised or forbidden"},
	{ExitRateLimited, "rate limited"},
	{ExitRejected, "rejected by the server"},
	{ExitUnavailable, "server or network unavailable"},
	{ExitCrypto, "decryption failed or key missing"},
}

func (f flagDoc) synopsis() string {
	if f.arg == "" {
		return "--" + f.name
	}
	return "--" + f.name + " " + f.arg
}

func (c *commandDoc) synopsis() string {
	if c.args == "" {
		return c.name
	}
	return c.name + " " + c.args
}

func writeFlags(b *strings.Builder, flags []flagDoc, indent string) {
	width := 0
	for _, f := range flags {
		width = max(width, len(f.synopsis()))
	}
	for _, f := range flags {
		fmt.Fprintf(b, "%s%-*s  %s\n", indent, width, f.synopsis(), f.help)
	}
}

func globalSynopsis() string {
	return "doxland [--url URL] [--json] [--timeout D] [--retries N] <command> [flags] [args]"
}

func usageText() string {
	var b strings.Builder
	b.WriteString("doxland - command-line client for the doxland paste site\n\n")
	b.WriteString("usage: " + globalSynopsis() + "\n\ncommands:\n")
	width := 0
	for i := range commandDocs {
		width = max(width, len(commandDocs[i].synopsis()))
	}
	for i := range commandDocs {
		c := &commandDocs[i]
		fmt.Fprintf(&b, "  %-*s  %s\n", width, c.synopsis(), c.summary)
	}
	b.WriteString("\nflags of every command:\n")
	writeFlags(&b, commonFlags, "  ")
	b.WriteString("\nenvironment:\n")
	for _, e := range envDocs {
		fmt.Fprintf(&b, "  %-21s %s\n", e.name, e.help)
	}
	b.WriteString("\nexit codes:\n")
	for _, e := range exitDocs {
		fmt.Fprintf(&b, "  %d  %s\n", e.code, e.help)
	}
	b.WriteString("\nrun doxland help COMMAND for the flags of a command\n")
	return b.String()
}

func commandUsage(c *commandDoc) string {
	var b strings.Builder
	fmt.Fprintf(&b, "usage: doxland %s", c.name)
	if len(c.flags) > 0 {
		b.WriteString(" [flags]")
	}
	if c.args != "" {
		b.WriteString(" " + c.args)
	}
	fmt.Fprintf(&b, "\n\n%s\n", c.summary)
	if len(c.details) > 0 {
		b.WriteString("\n")
		for _, d := range c.details {
			b.WriteString("  " + d + "\n")
		}
	}
	if len(c.flags) > 0 {
		b.WriteString("\nflags:\n")
		writeFlags(&b, c.flags, "  ")
	}
	b.WriteString("\nflags of every command:\n")
	writeFlags(&b, commonFlags, "  ")
	return b.String()
}

func (c *commandDoc) flag(name string) (flagDoc, bool) {
	for _, f := range c.flags {
		if f.name == name {
			return f, true
		}
	}
	for _, f := range commonFlags {
		if f.name == name {
			return f, true
		}
	}
	return flagDoc{}, false
}

func (c *commandDoc) flagNames() []string {
	names := make([]string, 0, len(c.flags)+len(commonFlags))
	for _, f := range c.flags {
		names = append(names, f.name)
	}
	for _, f := range commonFlags {
		names = append(names, f.name)
	}
	return names
}

func commandNames() []string {
	names := make([]string, len(commandDocs))
	for i := range commandDocs {
		names[i] = commandDocs[i].name
	}
	return names
}
