package app

import (
	"context"
	"errors"
	"io"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

type getFlags struct {
	password        bool
	passwordStdin   bool
	passphrase      bool
	passphraseStdin bool
	burn            bool
	raw             bool
	info            bool
	as              string
	width           int
	rev             int
	photos          string
}

func (f *getFlags) validate(asJSON bool) error {
	switch {
	case f.as != "" && f.as != "text" && f.as != "code":
		return usagef("--as must be text or code")
	case f.as != "" && (f.raw || f.info || asJSON):
		return usagef("--as renders the paste for reading and cannot be combined with --raw, --info or --json")
	case f.info && f.raw:
		return usagef("--info prints the metadata, so --raw has nothing to apply to")
	case f.width != 0 && f.as != "text":
		return usagef("--width applies to --as text")
	case f.width != 0 && (f.width < minTextWidth || f.width > maxTextWidth):
		return usagef("--width must be between %d and %d", minTextWidth, maxTextWidth)
	case f.photos != "" && f.info:
		return usagef("--info prints the metadata, so --photos has nothing to save")
	case f.photos != "":
		return photoDir(f.photos)
	}
	return nil
}

var errConfirm = &usageError{msg: "this paste is destroyed when read, or each read uses one of its views; run again with --burn to read it"}

type secretSource struct {
	flag      bool
	fromStdin bool
	prompt    string
	flagName  string
	value     *string
}

func (r *runtime) obtain(s *secretSource, missing string) (string, error) {
	if s.value != nil {
		return *s.value, nil
	}
	if !s.flag && !s.fromStdin {
		if !r.sys.StdinIsTTY || r.sys.Prompt == nil {
			return "", usagef("%s", missing)
		}
	}
	value, err := r.secret(s.fromStdin, s.prompt, false)
	if err != nil {
		return "", err
	}
	s.value = &value
	return value, nil
}

func apiCode(err error) string {
	var apiErr *api.Error
	if errors.As(err, &apiErr) {
		return apiErr.Code
	}
	return ""
}

func (r *runtime) fetch(ctx context.Context, client *api.Client, id string, f getFlags) (api.PasteContent, error) {
	result, err := client.GetPaste(ctx, id)
	if !needsConfirmation(err) {
		return result, err
	}
	if !f.burn {
		return result, errConfirm
	}
	return client.Consume(ctx, id)
}

func needsConfirmation(err error) bool {
	code := apiCode(err)
	return code == "burn_confirmation_required" || code == "view_confirmation_required"
}

func (r *runtime) passphraseFor(content string, link *e2e.Fragment, source *secretSource) (*e2e.Passphrase, error) {
	needs, err := e2e.NeedsPassphrase(content)
	if err != nil || !needs || link.Kind == e2e.SecretNone {
		return nil, err
	}
	text, err := r.obtain(source, "this paste also needs its passphrase; use "+source.flagName+" or "+source.flagName+"-stdin")
	if err != nil {
		return nil, err
	}
	return e2e.NewPassphrase(text)
}

func (r *runtime) decrypt(content string, link *e2e.Fragment, source *secretSource) (*e2e.Opened, error) {
	passphrase, err := r.passphraseFor(content, link, source)
	if err != nil {
		return nil, err
	}
	if passphrase != nil {
		defer passphrase.Wipe()
	}
	return e2e.OpenText(content, link, passphrase, uint64(time.Now().Unix()))
}

func (r *runtime) open(ctx context.Context, client *api.Client, result readResult, link *e2e.Fragment, source *secretSource, dir string) (*e2e.Opened, []savedPhoto, error) {
	if dir == "" {
		opened, err := r.decrypt(result.Content, link, source)
		return opened, nil, err
	}
	if result.Photos == nil || result.Photos.World != "e2e" || e2e.IsV1(result.Content) {
		return nil, nil, errNoPhotos
	}
	passphrase, err := r.passphraseFor(result.Content, link, source)
	if err != nil {
		return nil, nil, err
	}
	if passphrase != nil {
		defer passphrase.Wipe()
	}
	key, opened, _, err := e2e.OpenWithKey(result.Content, link, passphrase, uint64(time.Now().Unix()))
	if err != nil {
		return nil, nil, err
	}
	defer key.Wipe()
	saved, err := r.saveProtected(ctx, client, result.Photos, key, opened.ID, dir)
	if err != nil {
		return nil, nil, err
	}
	return &e2e.Opened{V2: opened}, saved, nil
}

func (r *runtime) announcePhotos(saved []savedPhoto) {
	if r.opts.json {
		return
	}
	for _, p := range saved {
		r.stderr("saved photo %d (%s) to %s\n", p.Position+1, p.Variant, singleLine(p.File))
	}
}

type sealedView struct {
	Version       int     `json:"version"`
	Title         *string `json:"title,omitempty"`
	Syntax        *string `json:"syntax,omitempty"`
	Revision      *uint32 `json:"revision,omitempty"`
	EnvelopeID    *string `json:"envelope_id,omitempty"`
	Parent        *string `json:"parent,omitempty"`
	ExpiresAt     *uint64 `json:"expires_at,omitempty"`
	BurnAfterRead *bool   `json:"burn_after_read,omitempty"`
}

func viewOf(opened *e2e.Opened) (string, sealedView) {
	if opened.V1 != nil {
		return *opened.V1, sealedView{Version: 1}
	}
	o := opened.V2
	id, parent := e2e.EncodeID(o.ID), e2e.EncodeID(o.Parent)
	title, syntax := singleLine(o.Title), o.Syntax
	return o.Content, sealedView{Version: 2, Title: &title, Syntax: &syntax, Revision: &o.Revision, EnvelopeID: &id,
		Parent: &parent, ExpiresAt: &o.ExpiresAt, BurnAfterRead: &o.BurnAfterRead}
}

type readResult struct {
	api.PasteContent
	detail *api.Revision
}

func (r *runtime) read(ctx context.Context, client *api.Client, ref pasteRef, f getFlags) (readResult, error) {
	pin := ref.fragment != nil && ref.fragment.Pin != nil
	switch {
	case pin && f.rev > 0:
		return readResult{}, usagef("the URL already names one revision with #h2=; drop --rev")
	case pin:
		rc, err := client.EnvelopeByID(ctx, ref.id, e2e.EncodeID(*ref.fragment.Pin))
		return readResult{PasteContent: api.PasteContent{Paste: rc.Paste, Content: rc.Content}, detail: rc.Detail}, err
	case f.rev > 0:
		rc, err := client.GetRevision(ctx, ref.id, f.rev)
		if needsConfirmation(err) {
			result, err := r.fetch(ctx, client, ref.id, f)
			return readResult{PasteContent: result}, err
		}
		return readResult{PasteContent: api.PasteContent{Paste: rc.Paste, Content: rc.Content}, detail: rc.Detail}, err
	default:
		result, err := r.fetch(ctx, client, ref.id, f)
		return readResult{PasteContent: result}, err
	}
}

func cmdGet(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("get")
	var f getFlags
	fs.BoolVar(&f.password, "password", false, "")
	fs.BoolVar(&f.passwordStdin, "password-stdin", false, "")
	fs.BoolVar(&f.passphrase, "passphrase", false, "")
	fs.BoolVar(&f.passphraseStdin, "passphrase-stdin", false, "")
	fs.BoolVar(&f.burn, "burn", false, "")
	fs.BoolVar(&f.raw, "raw", false, "")
	fs.BoolVar(&f.info, "info", false, "")
	fs.StringVar(&f.as, "as", "", "")
	fs.IntVar(&f.width, "width", 0, "")
	fs.IntVar(&f.rev, "rev", 0, "")
	fs.StringVar(&f.photos, "photos", "", "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland get needs exactly one paste URL or id")
	}
	if err := f.validate(r.opts.json); err != nil {
		return err
	}
	if f.passwordStdin && f.passphraseStdin {
		return usagef("only one secret can come from stdin")
	}
	if f.rev != 0 && !api.ValidRevision(f.rev) {
		return usagef("--rev must be between 1 and %d", api.MaxRevision)
	}
	if (f.password && f.passwordStdin) || (f.passphrase && f.passphraseStdin) {
		return usagef("use either the prompt or the -stdin flag for a secret, not both")
	}
	ref, err := r.refArg(positional[0], f.passwordStdin || f.passphraseStdin)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	result, err := r.read(ctx, client, ref, f)
	if err != nil {
		return err
	}
	content := result.Content
	if !result.Paste.Encrypted {
		var saved []savedPhoto
		if f.photos != "" {
			if result.Photos == nil || result.Photos.World != "public" {
				return errNoPhotos
			}
			if saved, err = r.savePublic(ctx, client, result.Photos, f.photos); err != nil {
				return err
			}
			r.announcePhotos(saved)
		}
		switch {
		case f.info:
			return r.writeInfo(plainInfo(result, content))
		case r.opts.json:
			return r.printJSON(map[string]any{"paste": result.Paste, "content": content, "decrypted": false, "photos": saved})
		default:
			return r.writeContent(content, f)
		}
	}
	link, err := ref.link()
	if err == nil && link.Kind == e2e.SecretNone {
		err = errNoKey
	}
	if err != nil {
		switch {
		case f.info:
			return r.writeInfo(sealedInfo(result, nil, ""))
		case r.opts.json:
			return r.printJSON(map[string]any{"paste": result.Paste, "content": content, "decrypted": false})
		default:
			return err
		}
	}
	source := &secretSource{flag: f.passphrase || f.password, fromStdin: f.passphraseStdin || f.passwordStdin, prompt: "paste password",
		flagName: "--password"}
	opened, saved, err := r.open(ctx, client, result, link, source, f.photos)
	if err != nil {
		return err
	}
	if err := checkRevision(opened, f.rev); err != nil {
		return err
	}
	r.announcePhotos(saved)
	plain, view := viewOf(opened)
	if view.BurnAfterRead != nil && *view.BurnAfterRead && !result.Paste.BurnAfterRead {
		r.stderr("warning: the author sealed this paste as burn after read, but the server keeps it\n")
	}
	switch {
	case f.info:
		return r.writeInfo(sealedInfo(result, &view, plain))
	case r.opts.json:
		return r.printJSON(map[string]any{"paste": result.Paste, "content": plain, "decrypted": true, "e2e": view, "photos": saved})
	default:
		return r.writeContent(plain, f)
	}
}

func checkRevision(opened *e2e.Opened, rev int) error {
	if rev > 0 && opened.V2 != nil && int64(opened.V2.Revision)+1 != int64(rev) {
		return e2e.ErrHistory
	}
	return nil
}

func (r *runtime) writeContent(content string, f getFlags) error {
	switch {
	case f.as == "text":
		content = renderText(content, r.textWidth(f.width))
	case f.as == "code":
		content = renderCode(content, r.color())
	case r.sys.StdoutIsTTY && !f.raw:
		content = terminalSafe(content)
	}
	_, err := io.WriteString(r.sys.Stdout, content)
	return err
}

func (r *runtime) color() bool {
	return r.sys.StdoutIsTTY && r.sys.Getenv("NO_COLOR") == ""
}

func (r *runtime) textWidth(requested int) int {
	if requested != 0 {
		return requested
	}
	if r.sys.StdoutIsTTY && r.sys.Width != nil {
		if columns := r.sys.Width(); columns > 0 {
			return min(max(columns, minTextWidth), defaultTextWidth)
		}
	}
	return defaultTextWidth
}
