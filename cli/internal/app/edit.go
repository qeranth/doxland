package app

import (
	"context"
	"flag"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

const maxMessageRunes = 200

var (
	expiryKeepChoices = append([]string{"keep"}, expiryChoices...)
	errNothingToEdit  = &usageError{msg: "nothing to change: give a FILE or one of --title, --syntax, --display, --visibility, --expire, --message"}
	errNeedsOwnerKey  = &usageError{msg: "editing needs the owner's API key (doxland config set api-key)"}
	errSealedMessage  = &usageError{msg: "edit messages are not allowed for encrypted pastes: they would tell the server what changed"}
	errV1Edit         = &usageError{msg: "pastes encrypted in the old format cannot be edited; fork them instead"}
	errSealedCode     = &usageError{msg: "--display code needs --syntax for this encrypted paste: its sealed syntax names no language"}
	errNarrowing      = &usageError{msg: "a public paste cannot become unlisted or private: its history can be read by the server; make a protected copy with doxland fork --unlisted, then delete this one"}
	errWidening       = &usageError{msg: "an encrypted paste cannot become public; publish a copy with doxland fork --public"}
)

type editFlags struct {
	title           string
	syntax          string
	display         string
	visibility      string
	expire          string
	message         string
	passphrase      bool
	passphraseStdin bool
	set             map[string]bool
}

func (f *editFlags) validate() error {
	if f.set["visibility"] && !visibilities[f.visibility] {
		return usagef("--visibility must be public, unlisted or private")
	}
	if f.expire != "keep" && !expiries[f.expire] {
		return usagef("--expire must be keep or one of never, 10m, 1h, 1d, 1w, 1M, 1y")
	}
	if f.set["syntax"] && !syntaxPattern.MatchString(f.syntax) {
		return usagef("--syntax must be a language id from doxland langs, or auto")
	}
	if f.set["display"] {
		if err := validDisplayFlag(f.display); err != nil {
			return err
		}
		if f.display != displayCode && f.set["syntax"] && namesLanguage(f.syntax) {
			return displayConflict(f.display, f.syntax)
		}
	}
	if f.set["title"] {
		if err := validateTitle(f.title); err != nil {
			return err
		}
	}
	if f.set["message"] && (!utf8.ValidString(f.message) || utf8.RuneCountInString(f.message) > maxMessageRunes || strings.ContainsAny(f.message, "\r\n")) {
		return usagef("--message is one line of at most %d characters", maxMessageRunes)
	}
	if f.passphrase && f.passphraseStdin {
		return usagef("use either --passphrase or --passphrase-stdin")
	}
	return nil
}

func cmdEdit(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("edit")
	f := editFlags{set: map[string]bool{}}
	fs.StringVar(&f.title, "title", "", "")
	fs.StringVar(&f.syntax, "syntax", "", "")
	fs.StringVar(&f.display, "display", "", "")
	fs.StringVar(&f.visibility, "visibility", "", "")
	fs.StringVar(&f.expire, "expire", "keep", "")
	fs.StringVar(&f.message, "message", "", "")
	fs.BoolVar(&f.passphrase, "passphrase", false, "")
	fs.BoolVar(&f.passphraseStdin, "passphrase-stdin", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	fs.Visit(func(fl *flag.Flag) { f.set[fl.Name] = true })
	if len(positional) < 1 || len(positional) > 2 {
		return usagef("doxland edit needs a paste URL or id and at most one FILE")
	}
	if err := f.validate(); err != nil {
		return err
	}
	file := ""
	if len(positional) == 2 {
		file = positional[1]
	}
	if positional[0] == "-" && file == "-" {
		return usagef("stdin can only be read once: give the URL as an argument or the content as a file")
	}
	if f.passphraseStdin && (positional[0] == "-" || file == "-") {
		return usagef("stdin is used for the passphrase, so the URL and the content must come from arguments")
	}
	ref, err := r.refArg(positional[0], f.passphraseStdin || file == "-")
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	if !client.HasKey() {
		return errNeedsOwnerKey
	}
	var content *string
	if file != "" {
		text, err := r.contentArg(file)
		if err != nil {
			return err
		}
		content = &text
	}
	current, err := client.GetPaste(ctx, ref.id)
	if needsConfirmation(err) {
		return usagef("burn-after-read and view-limited pastes cannot be edited")
	}
	if err != nil {
		return err
	}
	body := api.EditPaste{BaseRevision: current.Paste.Revision}
	if f.set["visibility"] {
		switch {
		case !current.Paste.Encrypted && f.visibility != "public":
			return errNarrowing
		case current.Paste.Encrypted && f.visibility == "public":
			return errWidening
		}
		body.Visibility = &f.visibility
	}
	if f.expire != "keep" {
		body.Expiry = &f.expire
	}
	link := ""
	if current.Paste.Encrypted {
		link, err = r.sealEdit(ref, current, f, content, &body)
	} else {
		plainEdit(f, string(current.Paste.Display), content, &body)
	}
	if err != nil {
		return err
	}
	if body.Title == nil && body.Content == nil && body.Syntax == nil && body.Display == nil && body.Visibility == nil && body.Expiry == nil && body.Message == nil {
		return errNothingToEdit
	}
	edited, err := client.EditPaste(ctx, ref.id, body)
	if err != nil {
		return err
	}
	url := pasteURL(client.Base(), edited.Paste.URL, "/p/", edited.Paste.ID) + link
	if r.opts.json {
		return r.printJSON(map[string]any{"paste": edited.Paste, "revision": int(edited.Revision), "url": url})
	}
	fmt.Fprintln(r.sys.Stdout, url)
	r.stderr("revision %d of %s saved\n", int(edited.Revision), edited.Paste.ID)
	return nil
}

func (r *runtime) contentArg(file string) (string, error) {
	if file == "-" {
		return readContent(r.sys.Stdin)
	}
	return readFile(file)
}

func plainEdit(f editFlags, current string, content *string, body *api.EditPaste) {
	if f.set["title"] {
		body.Title = &f.title
	}
	if f.set["syntax"] {
		body.Syntax = &f.syntax
	}
	display := ""
	switch {
	case f.set["display"]:
		display = f.display
	case f.set["syntax"] && namesLanguage(f.syntax) && current != displayCode:
		display = displayCode
	}
	if display != "" {
		body.Display = &display
	}
	if display != "" && display != displayCode && !f.set["syntax"] {
		syntax := "text"
		body.Syntax = &syntax
	}
	if f.set["message"] {
		body.Message = &f.message
	}
	body.Content = content
}

func sealedEditHint(f editFlags, sealed string) (string, error) {
	switch {
	case f.set["display"] && f.display != displayCode:
		return sealedHint(f.display, ""), nil
	case f.set["display"] && f.set["syntax"]:
		return f.syntax, nil
	case f.set["display"]:
		if display, _ := hintDisplay(sealed); display != displayCode {
			return "", errSealedCode
		}
		return sealed, nil
	case f.set["syntax"]:
		return f.syntax, nil
	default:
		return sealed, nil
	}
}

func unpinned(link *e2e.Fragment) *e2e.Fragment {
	out := *link
	out.Pin = nil
	return &out
}

func fragmentText(link *e2e.Fragment) string {
	switch link.Kind {
	case e2e.SecretKey:
		return "#" + e2e.KeyFragment(link.Key, nil)
	case e2e.SecretPassphrase:
		return "#" + e2e.PassphraseFragment(*link.Anchor, nil)
	default:
		return ""
	}
}

func (r *runtime) sealEdit(ref pasteRef, current api.PasteContent, f editFlags, content *string, body *api.EditPaste) (string, error) {
	if f.set["message"] {
		return "", errSealedMessage
	}
	if f.set["syntax"] && f.syntax == "auto" && f.set["display"] && f.display == displayCode {
		return "", errEncryptedAutoSyntax
	}
	if e2e.IsV1(current.Content) {
		return "", errV1Edit
	}
	link, err := ref.link()
	if err == nil && link.Kind == e2e.SecretNone {
		err = errNoKey
	}
	if err != nil {
		return "", err
	}
	link = unpinned(link)
	source := &secretSource{flag: f.passphrase, fromStdin: f.passphraseStdin, prompt: "encryption passphrase", flagName: "--passphrase"}
	passphrase, err := r.passphraseFor(current.Content, link, source)
	if err != nil {
		return "", err
	}
	if passphrase != nil {
		defer passphrase.Wipe()
	}
	now := time.Now()
	key, opened, previous, err := e2e.OpenWithKey(current.Content, link, passphrase, uint64(now.Unix()))
	if err != nil {
		return "", err
	}
	defer key.Wipe()
	next := e2e.PasteInput{
		Content:       opened.Content,
		Title:         opened.Title,
		Syntax:        opened.Syntax,
		ExpiresAt:     opened.ExpiresAt,
		BurnAfterRead: opened.BurnAfterRead,
	}
	if content != nil {
		next.Content = *content
	}
	if f.set["title"] {
		next.Title = f.title
	}
	if next.Syntax, err = sealedEditHint(f, opened.Syntax); err != nil {
		return "", err
	}
	if f.expire != "keep" {
		next.ExpiresAt = expiryHint(f.expire, now)
	}
	unchanged := next == e2e.PasteInput{Content: opened.Content, Title: opened.Title, Syntax: opened.Syntax, ExpiresAt: opened.ExpiresAt, BurnAfterRead: opened.BurnAfterRead}
	if unchanged && body.Visibility == nil && body.Expiry == nil {
		return "", errNothingToEdit
	}
	if len(next.Content) > e2e.SiteContentMaxBytes {
		return "", errSealedLarge
	}
	sealed, err := e2e.SealNext(key, previous, next, uint64(now.Unix()))
	if err != nil {
		return "", err
	}
	body.Content = &sealed.Armored
	return fragmentText(link), nil
}
