package app

import (
	"bytes"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"time"
	"unicode/utf8"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/pow"
)

const (
	MaxContentBytes = 2_097_152
	MaxTitleRunes   = 120
	MaxViews        = 1000
)

var (
	expiries       = map[string]bool{"never": true, "10m": true, "1h": true, "1d": true, "1w": true, "1M": true, "1y": true}
	visibilities   = map[string]bool{"public": true, "unlisted": true, "private": true}
	syntaxPattern  = regexp.MustCompile(`^[a-z0-9_+-]{1,32}$`)
	errEmpty       = &usageError{msg: "the content is empty"}
	errTooLarge    = &usageError{msg: "the content is larger than 2 MiB"}
	errNotUTF8     = &usageError{msg: "the content is not valid UTF-8"}
	errNul         = &usageError{msg: "the content contains a NUL byte"}
	errTitleLength = &usageError{msg: "the title is longer than 120 characters"}
	errSealedLarge = &usageError{msg: "the content is larger than 1540096 bytes, the limit for encrypted pastes"}
	expiryDuration = map[string]time.Duration{"10m": 10 * time.Minute, "1h": time.Hour, "1d": 24 * time.Hour, "1w": 7 * 24 * time.Hour, "1M": 30 * 24 * time.Hour, "1y": 365 * 24 * time.Hour}
)

type pasteFlags struct {
	title           string
	syntax          string
	display         string
	expire          string
	visibility      string
	public          bool
	unlisted        bool
	private         bool
	burn            bool
	comments        bool
	password        bool
	passwordStdin   bool
	encrypt         bool
	passphrase      bool
	passphraseStdin bool
	passphraseOnly  bool
	views           int
	noPow           bool
	photos          listFlag
	describe        listFlag
	inputs          []photoInput
}

type source struct {
	name     string
	path     string
	useStdin bool
}

type createdPaste struct {
	ID          string      `json:"id"`
	URL         string      `json:"url"`
	RawURL      string      `json:"raw_url"`
	Title       string      `json:"title"`
	Syntax      string      `json:"syntax"`
	Display     api.Display `json:"display"`
	Kind        api.Kind    `json:"kind"`
	Visibility  string      `json:"visibility"`
	Encrypted   bool        `json:"encrypted"`
	ExpiresAt   *string     `json:"expires_at"`
	DeleteToken *string     `json:"delete_token"`
	MaxViews    *int        `json:"max_views"`
	Source      string      `json:"source"`
	Photos      int         `json:"photos,omitempty"`
}

func readContent(in io.Reader) (string, error) {
	data, err := io.ReadAll(io.LimitReader(in, MaxContentBytes+1))
	if err != nil {
		return "", fmt.Errorf("read the content: %w", err)
	}
	return checkContent(data)
}

func checkContent(data []byte) (string, error) {
	switch {
	case len(data) == 0:
		return "", errEmpty
	case len(data) > MaxContentBytes:
		return "", errTooLarge
	case !utf8.Valid(data):
		return "", errNotUTF8
	case bytes.IndexByte(data, 0) >= 0:
		return "", errNul
	}
	return string(data), nil
}

func fileError(op, path string, err error) error {
	var pathErr *fs.PathError
	if errors.As(err, &pathErr) {
		err = pathErr.Err
	}
	return fmt.Errorf("%s %s: %w", op, singleLine(path), err)
}

func readFile(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", fileError("open", path, err)
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return "", fileError("stat", path, err)
	}
	if !info.Mode().IsRegular() {
		return "", fmt.Errorf("%s is not a regular file", singleLine(path))
	}
	if info.Size() > MaxContentBytes {
		return "", fmt.Errorf("%s: %w", singleLine(path), errTooLarge)
	}
	text, err := readContent(f)
	if err != nil {
		return "", fmt.Errorf("%s: %w", singleLine(path), err)
	}
	return text, nil
}

func validateTitle(title string) error {
	if !utf8.ValidString(title) {
		return usagef("the title is not valid UTF-8")
	}
	if utf8.RuneCountInString(strings.TrimSpace(title)) > MaxTitleRunes {
		return errTitleLength
	}
	return nil
}

func titleFromPath(path string) string {
	return clipRunes(singleLine(filepath.Base(path)), MaxTitleRunes)
}

func (f *pasteFlags) visibilityFlags(set map[string]bool) (bool, error) {
	chosen := map[string]bool{"public": f.public, "unlisted": f.unlisted, "private": f.private}
	named := ""
	for v, on := range chosen {
		if !on {
			continue
		}
		if named != "" {
			return false, usagef("use only one of --public, --unlisted and --private")
		}
		named = v
	}
	if named == "" {
		return set["visibility"], nil
	}
	if set["visibility"] && f.visibility != named {
		return false, usagef("--%s contradicts --visibility %s", named, singleLine(f.visibility))
	}
	f.visibility = named
	return true, nil
}

func (f *pasteFlags) secretFlags() bool {
	return f.passphrase || f.passphraseStdin || f.passphraseOnly
}

func (f *pasteFlags) protect(explicit bool) (string, error) {
	if (f.password || f.passwordStdin) && (f.passphrase || f.passphraseStdin) {
		return "", usagef("--passphrase is the same as --password: use only one of them")
	}
	f.passphrase = f.passphrase || f.password
	f.passphraseStdin = f.passphraseStdin || f.passwordStdin
	if f.passphrase && f.passphraseStdin {
		return "", usagef("ask for the password either on the terminal or from stdin, not both")
	}
	if f.visibility == "public" && !f.burn && f.views == 0 && !f.secretFlags() && !f.encrypt {
		return "", nil
	}
	f.encrypt = true
	if f.visibility != "public" {
		return "", nil
	}
	if explicit {
		return "", usagef("a protected paste is never public: drop --public, or drop the password, --burn, --views and --encrypt")
	}
	f.visibility = "unlisted"
	return "protected pastes are end-to-end encrypted and never listed, so this one is unlisted", nil
}

func (f *pasteFlags) validate(sources []source, hasKey bool) error {
	if f.expire != "" && !expiries[f.expire] {
		return usagef("--expire must be one of never, 10m, 1h, 1d, 1w, 1M, 1y")
	}
	if !visibilities[f.visibility] {
		return usagef("--visibility must be public, unlisted or private")
	}
	if f.syntax != "" && !syntaxPattern.MatchString(f.syntax) {
		return usagef("--syntax must be a language id from doxland langs, or auto")
	}
	if f.display != "" {
		if _, _, err := resolveDisplay(f.display, f.syntax, true); err != nil {
			return err
		}
	}
	if f.encrypt && f.syntax == "auto" && f.display == displayCode {
		return errEncryptedAutoSyntax
	}
	if f.views < 0 || f.views > MaxViews {
		return usagef("--views must be between 1 and %d", MaxViews)
	}
	if f.views > 0 && f.burn {
		return usagef("use either --burn or --views")
	}
	if f.passphraseOnly && !f.passphrase && !f.passphraseStdin {
		f.passphrase = true
	}
	if f.visibility == "private" && !hasKey {
		return usagef("private pastes need an API key (doxland config set api-key)")
	}
	stdinSources := 0
	for _, s := range sources {
		if s.useStdin {
			stdinSources++
		}
	}
	if stdinSources > 1 {
		return usagef("stdin can only be read once")
	}
	if stdinSources > 0 && f.passphraseStdin {
		return usagef("stdin is used for a secret, so the content must come from files")
	}
	if len(f.describe) > 0 && len(f.photos) == 0 {
		return errDescribe
	}
	if len(f.photos) > 0 {
		if len(sources) != 1 {
			return errPhotoSource
		}
		if !hasKey {
			return api.ErrNeedsKey
		}
		inputs, err := photoInputs(f.photos, f.describe)
		if err != nil {
			return err
		}
		f.inputs = inputs
	}
	if f.title != "" {
		return validateTitle(f.title)
	}
	return nil
}

func cmdPaste(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("paste")
	var f pasteFlags
	fs.StringVar(&f.title, "title", "", "")
	fs.StringVar(&f.syntax, "syntax", "", "")
	fs.StringVar(&f.display, "display", "", "")
	fs.StringVar(&f.expire, "expire", "", "")
	fs.StringVar(&f.visibility, "visibility", "public", "")
	fs.BoolVar(&f.public, "public", false, "")
	fs.BoolVar(&f.unlisted, "unlisted", false, "")
	fs.BoolVar(&f.private, "private", false, "")
	fs.BoolVar(&f.burn, "burn", false, "")
	fs.BoolVar(&f.comments, "comments", true, "")
	fs.BoolVar(&f.password, "password", false, "")
	fs.BoolVar(&f.passwordStdin, "password-stdin", false, "")
	fs.BoolVar(&f.encrypt, "encrypt", false, "")
	fs.BoolVar(&f.passphrase, "passphrase", false, "")
	fs.BoolVar(&f.passphraseStdin, "passphrase-stdin", false, "")
	fs.BoolVar(&f.passphraseOnly, "passphrase-only", false, "")
	fs.IntVar(&f.views, "views", 0, "")
	fs.BoolVar(&f.noPow, "no-pow", false, "")
	fs.Var(&f.photos, "photo", "")
	fs.Var(&f.describe, "describe", "")
	files, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	set := map[string]bool{}
	fs.Visit(func(fl *flag.Flag) { set[fl.Name] = true })
	explicit, err := f.visibilityFlags(set)
	if err != nil {
		return err
	}
	notice, err := f.protect(explicit)
	if err != nil {
		return err
	}
	sources := make([]source, 0, len(files))
	for _, file := range files {
		if file == "-" {
			sources = append(sources, source{name: "stdin", useStdin: true})
		} else {
			sources = append(sources, source{name: file, path: file})
		}
	}
	if len(sources) == 0 {
		sources = append(sources, source{name: "stdin", useStdin: true})
	}
	client, err := r.client(true)
	if err != nil {
		return err
	}
	if err := f.validate(sources, client.HasKey()); err != nil {
		return err
	}
	if notice != "" && !r.opts.json {
		r.stderr("%s\n", notice)
	}
	var passphrase *e2e.Passphrase
	if f.passphrase || f.passphraseStdin {
		passphrase, err = r.newPassphrase(f.passphraseStdin, f.passphraseOnly)
		if err != nil {
			return err
		}
		defer passphrase.Wipe()
	}
	var created []createdPaste
	for _, s := range sources {
		draft, err := r.draftFrom(f, s)
		if err != nil {
			return err
		}
		item, err := r.createOne(ctx, client, f, draft, passphrase)
		if err != nil {
			if r.opts.json && len(created) > 0 {
				_ = r.printJSON(map[string]any{"pastes": created})
			}
			return err
		}
		created = append(created, item)
		if !r.opts.json {
			r.announce(item)
		}
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"pastes": created})
	}
	return nil
}

func (r *runtime) announce(item createdPaste) {
	fmt.Fprintln(r.sys.Stdout, item.URL)
	if item.Encrypted {
		r.stderr("this link is the only key to %s: keep it, nobody can recover it\n", item.ID)
	}
	if item.DeleteToken != nil {
		r.stderr("delete token for %s (shown once, keep it to delete the paste): %s\n", item.ID, *item.DeleteToken)
	}
}

type draft struct {
	source  string
	content string
	title   string
	syntax  string
	display string
	forkOf  *api.ForkOf
}

func (r *runtime) newPassphrase(fromStdin, only bool) (*e2e.Passphrase, error) {
	text, err := r.secret(fromStdin, "encryption passphrase", true)
	if err != nil {
		return nil, err
	}
	passphrase, err := e2e.NewPassphrase(text)
	if err != nil {
		return nil, err
	}
	if only && passphrase.Chars() < e2e.PassphraseOnlyMinChars {
		passphrase.Wipe()
		return nil, e2e.ErrPassphraseShort
	}
	return passphrase, nil
}

func (r *runtime) draftFrom(f pasteFlags, s source) (draft, error) {
	var content string
	var err error
	if s.useStdin {
		content, err = readContent(r.sys.Stdin)
	} else {
		content, err = readFile(s.path)
	}
	if err != nil {
		return draft{}, err
	}
	d := draft{source: s.name, content: content, title: f.title, syntax: f.syntax}
	if d.title == "" && !s.useStdin {
		d.title = titleFromPath(s.path)
	}
	if d.syntax == "" {
		d.syntax = "text"
		if !s.useStdin {
			d.syntax = syntaxFor(s.path)
		}
	}
	d.display, d.syntax, err = resolveDisplay(f.display, d.syntax, f.syntax != "")
	return d, err
}

func expiryHint(expire string, now time.Time) uint64 {
	d, ok := expiryDuration[expire]
	if !ok {
		return 0
	}
	return uint64(now.Add(d).Unix())
}

func sealMode(f pasteFlags, passphrase *e2e.Passphrase) e2e.Mode {
	switch {
	case f.passphraseOnly:
		return e2e.ModePassphrase
	case passphrase != nil:
		return e2e.ModeKeyPassphrase
	default:
		return e2e.ModeKey
	}
}

func (r *runtime) createOne(ctx context.Context, client *api.Client, f pasteFlags, d draft, passphrase *e2e.Passphrase) (createdPaste, error) {
	body := api.CreatePaste{
		Title:           d.title,
		Content:         d.content,
		Syntax:          d.syntax,
		Expiry:          f.expire,
		Visibility:      f.visibility,
		BurnAfterRead:   f.burn,
		Encrypted:       f.encrypt,
		CommentsEnabled: f.comments && !f.burn && f.views == 0,
		ForkOf:          d.forkOf,
		Display:         d.display,
	}
	if f.views > 0 {
		views := f.views
		body.MaxViews = &views
	}
	fragment := ""
	var photos *e2e.PhotoSet
	switch {
	case len(f.inputs) > 0 && f.encrypt:
		attachments, set, err := r.protectedPhotos(ctx, client, f.inputs)
		if err != nil {
			return createdPaste{}, err
		}
		defer set.Wipe()
		body.Attachments, photos = attachments, set
	case len(f.inputs) > 0:
		attachments, err := r.publicPhotos(ctx, client, f.inputs)
		if err != nil {
			return createdPaste{}, err
		}
		body.Attachments = attachments
	}
	if f.encrypt {
		if len(d.content) > e2e.SiteContentMaxBytes {
			return createdPaste{}, errSealedLarge
		}
		if d.display == displayCode && d.syntax == "auto" {
			return createdPaste{}, errEncryptedAutoSyntax
		}
		now := time.Now()
		sealed, err := e2e.SealNewWithPhotos(sealMode(f, passphrase), passphrase, e2e.ArgonParams{}, e2e.PasteInput{
			Content:       d.content,
			Title:         d.title,
			Syntax:        sealedHint(d.display, d.syntax),
			ExpiresAt:     expiryHint(f.expire, now),
			BurnAfterRead: f.burn,
		}, uint64(now.Unix()), photos)
		if err != nil {
			return createdPaste{}, err
		}
		body.Title, body.Content, body.Syntax, body.Display = "", sealed.Armored, "text", displayAuto
		body.Manifest = sealed.Manifest
		fragment = sealed.Fragment
	}
	anonymousPow := !client.HasKey() && !f.noPow
	if anonymousPow {
		solution, err := r.solvePow(ctx, client)
		if err != nil {
			return createdPaste{}, err
		}
		body.Pow = solution
	}
	idempotencyKey := api.NewIdempotencyKey()
	result, err := client.CreatePaste(ctx, body, idempotencyKey)
	if anonymousPow && apiCode(err) == "pow_invalid" {
		solution, serr := r.solvePow(ctx, client)
		if serr != nil {
			return createdPaste{}, serr
		}
		body.Pow = solution
		result, err = client.CreatePaste(ctx, body, idempotencyKey)
	}
	if err != nil {
		return createdPaste{}, err
	}
	out := createdPaste{
		ID:         result.Paste.ID,
		URL:        pasteURL(client.Base(), result.Paste.URL, "/p/", result.Paste.ID),
		RawURL:     pasteURL(client.Base(), result.Paste.RawURL, "/raw/", result.Paste.ID),
		Title:      singleLine(result.Paste.Title),
		Syntax:     singleLine(result.Paste.Syntax),
		Display:    result.Paste.Display,
		Kind:       result.Paste.Kind,
		Visibility: singleLine(result.Paste.Visibility),
		Encrypted:  f.encrypt,
		ExpiresAt:  result.Paste.ExpiresAt,
		MaxViews:   result.Paste.MaxViews,
		Source:     singleLine(d.source),
		Photos:     len(f.inputs),
	}
	if f.encrypt {
		out.Title, out.Syntax, out.Display, out.Kind = singleLine(d.title), d.syntax, api.Display(d.display), ""
		out.URL += "#" + fragment
	}
	if result.DeleteToken != nil {
		if !api.ValidDeleteToken(*result.DeleteToken) {
			return out, errors.New("the server returned a malformed delete token")
		}
		token := *result.DeleteToken
		out.DeleteToken = &token
	}
	return out, nil
}

func pasteURL(base *url.URL, given, prefix, id string) string {
	if u, err := url.Parse(given); err == nil && (u.Scheme == "https" || u.Scheme == "http") && u.Host != "" && u.User == nil && u.RawQuery == "" && u.Fragment == "" && u.EscapedPath() == prefix+id {
		return u.String()
	}
	fallback := *base
	fallback.Path = prefix + id
	return fallback.String()
}

const (
	maxChallengeLifetime = 10 * time.Minute
	challengeMargin      = 2 * time.Second
	solveAttempts        = 2
)

var errChallengeExpired = errors.New("the proof-of-work challenge expired before it was solved")

func challengeDeadline(c pow.Challenge, serverTime, now time.Time) time.Time {
	lifetime := time.Unix(c.Exp, 0).Sub(serverTime)
	lifetime = min(max(lifetime, 0), maxChallengeLifetime)
	return now.Add(lifetime - challengeMargin)
}

func (r *runtime) solvePow(ctx context.Context, client *api.Client) (*api.PowSolution, error) {
	var last error
	for range solveAttempts {
		solution, err := r.solveOnce(ctx, client)
		if err == nil {
			return solution, nil
		}
		if !errors.Is(err, errChallengeExpired) && !errors.Is(err, pow.ErrExhausted) {
			return nil, err
		}
		last = err
	}
	return nil, fmt.Errorf("proof of work: %w", last)
}

func (r *runtime) solveOnce(ctx context.Context, client *api.Client) (*api.PowSolution, error) {
	issued, err := client.PowChallenge(ctx, "paste")
	if err != nil {
		return nil, err
	}
	challenge, err := pow.Parse(issued.Challenge)
	if err != nil || challenge.Scope != "paste" || (issued.Bits != 0 && issued.Bits != challenge.Bits) {
		return nil, errors.New("the server sent a malformed proof-of-work challenge")
	}
	deadline := challengeDeadline(challenge, issued.ServerTime, time.Now())
	if !time.Now().Before(deadline) {
		return nil, errChallengeExpired
	}
	solveCtx, cancel := context.WithDeadline(ctx, deadline)
	defer cancel()
	opts := pow.Options{}
	interactive := r.sys.StderrIsTTY && !r.opts.json
	if interactive {
		expected := float64(uint64(1) << challenge.Bits)
		opts.Progress = func(hashes uint64) {
			percent := min(99, int(100*float64(hashes)/expected))
			r.stderr("\rproof of work: solving... %d%%", percent)
		}
	}
	nonce, err := pow.Solve(solveCtx, challenge, opts)
	if interactive {
		r.stderr("\r\033[K")
	}
	if err != nil {
		if ctx.Err() == nil && errors.Is(err, context.DeadlineExceeded) {
			return nil, errChallengeExpired
		}
		return nil, fmt.Errorf("proof of work: %w", err)
	}
	return &api.PowSolution{Challenge: challenge.Raw, Nonce: nonce}, nil
}
