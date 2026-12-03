package app

import (
	"context"
	"flag"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

var errForkLocked = &usageError{msg: "burn-after-read and view-limited pastes cannot be forked"}

type forkSource struct {
	revision int
	title    string
	syntax   string
	display  string
	content  string
}

func cmdFork(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("fork")
	var f pasteFlags
	var rev int
	var sourcePassphrase, sourcePassphraseStdin bool
	fs.IntVar(&rev, "rev", 0, "")
	fs.StringVar(&f.title, "title", "", "")
	fs.StringVar(&f.syntax, "syntax", "", "")
	fs.StringVar(&f.display, "display", "", "")
	fs.StringVar(&f.expire, "expire", "", "")
	fs.StringVar(&f.visibility, "visibility", "", "")
	fs.BoolVar(&f.public, "public", false, "")
	fs.BoolVar(&f.unlisted, "unlisted", false, "")
	fs.BoolVar(&f.private, "private", false, "")
	fs.BoolVar(&f.comments, "comments", true, "")
	fs.BoolVar(&f.burn, "burn", false, "")
	fs.IntVar(&f.views, "views", 0, "")
	fs.BoolVar(&f.password, "password", false, "")
	fs.BoolVar(&f.passwordStdin, "password-stdin", false, "")
	fs.BoolVar(&f.encrypt, "encrypt", false, "")
	fs.BoolVar(&f.passphrase, "passphrase", false, "")
	fs.BoolVar(&f.passphraseStdin, "passphrase-stdin", false, "")
	fs.BoolVar(&f.passphraseOnly, "passphrase-only", false, "")
	fs.BoolVar(&sourcePassphrase, "source-passphrase", false, "")
	fs.BoolVar(&sourcePassphraseStdin, "source-passphrase-stdin", false, "")
	fs.BoolVar(&f.noPow, "no-pow", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	set := map[string]bool{}
	fs.Visit(func(fl *flag.Flag) { set[fl.Name] = true })
	if len(positional) < 1 || len(positional) > 2 {
		return usagef("doxland fork needs a paste URL or id and at most one FILE")
	}
	if rev != 0 && !api.ValidRevision(rev) {
		return usagef("--rev must be between 1 and %d", api.MaxRevision)
	}
	file := ""
	if len(positional) == 2 {
		file = positional[1]
	}
	stdinSecrets := 0
	for _, used := range []bool{f.passwordStdin, f.passphraseStdin, sourcePassphraseStdin, positional[0] == "-", file == "-"} {
		if used {
			stdinSecrets++
		}
	}
	if stdinSecrets > 1 {
		return usagef("stdin can only be read once")
	}
	if sourcePassphrase && sourcePassphraseStdin {
		return usagef("use either --source-passphrase or --source-passphrase-stdin")
	}
	ref, err := r.refArg(positional[0], false)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	sourceSecret := &secretSource{flag: sourcePassphrase, fromStdin: sourcePassphraseStdin, prompt: "passphrase of the source paste", flagName: "--source-passphrase"}
	meta, src, err := r.readSource(ctx, client, ref, rev, sourceSecret)
	if err != nil {
		return err
	}
	explicit, err := f.visibilityFlags(set)
	if err != nil {
		return err
	}
	if !explicit {
		f.visibility = forkVisibility(meta, client.HasKey())
	}
	f.encrypt = f.encrypt || meta.Encrypted
	notice, err := f.protect(explicit)
	if err != nil {
		return err
	}
	d := draft{source: "fork of " + meta.ID, content: src.content, title: src.title, syntax: src.syntax, display: src.display,
		forkOf: &api.ForkOf{PasteID: meta.ID, Revision: src.revision}}
	if file != "" {
		if d.content, err = r.contentArg(file); err != nil {
			return err
		}
	}
	if set["title"] {
		d.title = f.title
	}
	if set["syntax"] {
		d.syntax, d.display = f.syntax, ""
	}
	if set["display"] {
		d.display = f.display
	}
	if d.display, d.syntax, err = resolveDisplay(d.display, d.syntax, set["syntax"]); err != nil {
		return err
	}
	if f.encrypt && (d.syntax == "" || d.syntax == "auto") {
		d.syntax = "text"
	}
	f.syntax, f.display = d.syntax, d.display
	if err := f.validate([]source{{name: d.source, useStdin: file == "-"}}, client.HasKey()); err != nil {
		return err
	}
	if notice != "" && !r.opts.json {
		r.stderr("%s\n", notice)
	}
	var passphrase *e2e.Passphrase
	if f.passphrase || f.passphraseStdin {
		if passphrase, err = r.newPassphrase(f.passphraseStdin, f.passphraseOnly); err != nil {
			return err
		}
		defer passphrase.Wipe()
	}
	created, err := r.createOne(ctx, client, f, d, passphrase)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"paste": created, "forked_from": map[string]any{"paste_id": meta.ID, "revision": src.revision}})
	}
	r.announce(created)
	return nil
}

func forkVisibility(meta api.Paste, hasKey bool) string {
	switch {
	case meta.Visibility == "private" && hasKey:
		return "private"
	case meta.Visibility != "public" || meta.HasPassword:
		return "unlisted"
	default:
		return "public"
	}
}

func (r *runtime) readSource(ctx context.Context, client *api.Client, ref pasteRef, rev int, source *secretSource) (api.Paste, forkSource, error) {
	var content api.PasteContent
	var detail *api.Revision
	var err error
	if rev > 0 {
		var rc api.RevisionContent
		rc, err = client.GetRevision(ctx, ref.id, rev)
		content, detail = api.PasteContent{Paste: rc.Paste, Content: rc.Content}, rc.Detail
	} else {
		content, err = client.GetPaste(ctx, ref.id)
		rev = content.Paste.Revision
	}
	if needsConfirmation(err) {
		return api.Paste{}, forkSource{}, errForkLocked
	}
	if err != nil {
		return api.Paste{}, forkSource{}, err
	}
	meta := content.Paste
	if rev < 1 {
		rev = 1
	}
	out := forkSource{revision: rev, title: meta.Title, syntax: meta.Syntax, display: string(meta.Display), content: content.Content}
	if detail != nil && detail.Revision == rev {
		out.title, out.syntax, out.display = detail.Title, detail.Syntax, string(detail.Display)
	}
	if !meta.Encrypted {
		return meta, out, nil
	}
	link, err := ref.link()
	if err == nil && link.Kind == e2e.SecretNone {
		err = errNoKey
	}
	if err != nil {
		return meta, out, err
	}
	link = unpinned(link)
	passphrase, err := r.passphraseFor(content.Content, link, source)
	if err != nil {
		return meta, out, err
	}
	if passphrase != nil {
		defer passphrase.Wipe()
	}
	opened, err := e2e.OpenText(content.Content, link, passphrase, uint64(time.Now().Unix()))
	if err != nil {
		return meta, out, err
	}
	if err := checkRevision(opened, rev); err != nil {
		return meta, out, err
	}
	out.content, _ = viewOf(opened)
	out.title, out.display, out.syntax = "", displayAuto, "text"
	if opened.V2 != nil {
		out.title = opened.V2.Title
		out.display, out.syntax = hintDisplay(opened.V2.Syntax)
	}
	return meta, out, nil
}
