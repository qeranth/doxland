package app

import (
	"context"
	"errors"
	"fmt"
	"io"
	"slices"
	"strconv"
	"strings"
	"text/tabwriter"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

var (
	errDiffSealed   = &usageError{msg: "encrypted pastes are compared in the browser, where the key stays: open the paste and use [ diff ] in its history"}
	errVerifyPlain  = &usageError{msg: "--verify checks the revision chain of encrypted pastes; this paste is not encrypted"}
	errHistoryDrift = errors.New("the server's revision list does not match the verified revision chain")
)

func cmdHistory(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("history")
	var verify, passphrase, passphraseStdin bool
	fs.BoolVar(&verify, "verify", false, "")
	fs.BoolVar(&passphrase, "passphrase", false, "")
	fs.BoolVar(&passphraseStdin, "passphrase-stdin", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland history needs exactly one paste URL or id")
	}
	if passphrase && passphraseStdin {
		return usagef("use either --passphrase or --passphrase-stdin")
	}
	ref, err := r.refArg(positional[0], passphraseStdin)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	list, err := client.Revisions(ctx, ref.id)
	if err != nil {
		return err
	}
	items := slices.Clone(list.Items)
	slices.SortFunc(items, func(a, b api.Revision) int { return b.Revision - a.Revision })
	verified := false
	if verify {
		if !list.Paste.Encrypted {
			return errVerifyPlain
		}
		source := &secretSource{flag: passphrase, fromStdin: passphraseStdin, prompt: "encryption passphrase", flagName: "--passphrase"}
		if err := r.verifyHistory(ctx, client, ref, items, source); err != nil {
			return err
		}
		verified = true
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"paste": list.Paste, "items": items, "verified": verified})
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	fmt.Fprintln(w, "REV\tCREATED\tDISPLAY\tCHANGES\tSIZE\tLINES\tMESSAGE")
	for _, item := range items {
		rev := strconv.Itoa(item.Revision)
		if item.Current {
			rev += "*"
		}
		message := clipRunes(singleLine(item.Message), 60)
		if item.Removed != nil {
			message = "(removed by " + singleLine(item.Removed.By) + ")"
		}
		display := orDash(string(item.Display))
		if list.Paste.Encrypted {
			display = "-"
		}
		fmt.Fprintf(w, "%s\t%s\t%s\t%s\t%d\t%d\t%s\n", rev, singleLine(item.CreatedAt), display, singleLine(strings.Join(item.Changes, ",")), item.SizeBytes, item.LineCount, message)
	}
	if err := w.Flush(); err != nil {
		return err
	}
	if verified {
		r.stderr("the revision chain of %d revisions verified with the key\n", len(items))
	}
	return nil
}

func (r *runtime) verifyHistory(ctx context.Context, client *api.Client, ref pasteRef, newestFirst []api.Revision, source *secretSource) error {
	link, err := ref.link()
	if err == nil && link.Kind == e2e.SecretNone {
		err = errNoKey
	}
	if err != nil {
		return err
	}
	link = unpinned(link)
	if len(newestFirst) == 0 || !newestFirst[0].Current || newestFirst[0].Revision != len(newestFirst) {
		return e2e.ErrHistory
	}
	envelopes := make([][]byte, len(newestFirst))
	for _, item := range newestFirst {
		if item.Removed != nil {
			continue
		}
		rc, err := client.GetRevision(ctx, ref.id, item.Revision)
		if err != nil {
			return err
		}
		raw, err := e2e.Dearmor(rc.Content)
		if err != nil {
			return err
		}
		envelopes[item.Revision-1] = raw
	}
	current := e2e.Armor(envelopes[len(envelopes)-1])
	passphrase, err := r.passphraseFor(current, link, source)
	if err != nil {
		return err
	}
	if passphrase != nil {
		defer passphrase.Wipe()
	}
	key, _, _, err := e2e.OpenWithKey(current, link, passphrase, uint64(time.Now().Unix()))
	if err != nil {
		return err
	}
	defer key.Wipe()
	ids, err := key.VerifyHistory(envelopes)
	if err != nil {
		return err
	}
	for _, item := range newestFirst {
		id := ids[item.Revision-1]
		switch {
		case item.Removed != nil:
		case id == nil || item.E2E == nil || item.E2E.ID != e2e.EncodeID(*id):
			return errHistoryDrift
		}
	}
	return nil
}

func cmdRevision(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("revision")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 3 || positional[0] != "remove" {
		return usagef("doxland revision remove URL|ID|- N")
	}
	n, err := strconv.Atoi(positional[2])
	if err != nil || !api.ValidRevision(n) || strconv.Itoa(n) != positional[2] {
		return usagef("the revision number is 1 to %d", api.MaxRevision)
	}
	ref, err := r.refArg(positional[1], false)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	if !client.HasKey() {
		return usagef("removing a revision needs the owner's API key (doxland config set api-key)")
	}
	removed, err := client.RemoveRevision(ctx, ref.id, n)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"revision": removed})
	}
	fmt.Fprintf(r.sys.Stdout, "removed revision %d of %s\n", n, ref.id)
	return nil
}

func cmdDiff(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("diff")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 3 {
		return usagef("doxland diff needs a paste URL or id and two revision numbers")
	}
	numbers := [2]int{}
	for i, raw := range positional[1:] {
		n, err := strconv.Atoi(raw)
		if err != nil || !api.ValidRevision(n) || strconv.Itoa(n) != raw {
			return usagef("revision numbers are 1 to %d", api.MaxRevision)
		}
		numbers[i] = n
	}
	a, b := min(numbers[0], numbers[1]), max(numbers[0], numbers[1])
	if a == b {
		return usagef("give two different revisions")
	}
	ref, err := r.refArg(positional[0], false)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	diff, err := client.Diff(ctx, ref.id, a, b)
	if apiCode(err) == "not_diffable" {
		return errDiffSealed
	}
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"diff": diff})
	}
	if err := writeDiff(r.sys.Stdout, diff, r.color(), r.sys.StdoutIsTTY); err != nil {
		return err
	}
	if diff.Truncated {
		r.stderr("the diff was cut after %d lines; the statistics count all of it\n", api.MaxDiffLines)
	}
	return nil
}

const (
	ansiReset  = "\x1b[0m"
	ansiDim    = "\x1b[2m"
	ansiRed    = "\x1b[31m"
	ansiGreen  = "\x1b[32m"
	ansiCyan   = "\x1b[36m"
	ansiStrong = "\x1b[1;7m"
)

func writeDiff(w io.Writer, d api.Diff, color, terminal bool) error {
	var b strings.Builder
	paint := func(code, text string) string {
		if !color {
			return text
		}
		return code + text + ansiReset
	}
	fmt.Fprintf(&b, "--- revision %d\n+++ revision %d\n", d.From, d.To)
	if d.Identical {
		b.WriteString("(the contents are identical)\n")
	}
	for _, h := range d.Hunks {
		b.WriteString(paint(ansiCyan, fmt.Sprintf("@@ -%d,%d +%d,%d @@", h.OldStart, h.OldCount, h.NewStart, h.NewCount)) + "\n")
		for _, line := range h.Lines {
			prefix, base := " ", ""
			switch line.Kind {
			case "del":
				prefix, base = "-", ansiRed
			case "ins":
				prefix, base = "+", ansiGreen
			}
			var text strings.Builder
			for _, s := range line.Segments {
				segment := strings.TrimSuffix(s.Text, "\r")
				if terminal {
					segment = terminalSafe(segment)
				}
				if color && s.Class != "t" {
					segment = ansiStrong + segment + ansiReset + base
				}
				text.WriteString(segment)
			}
			if line.Cut {
				text.WriteString(" [...]")
			}
			if color && base != "" {
				b.WriteString(base + prefix + text.String() + ansiReset + "\n")
			} else {
				b.WriteString(prefix + text.String() + "\n")
			}
		}
	}
	fmt.Fprintf(&b, "%s %s\n", paint(ansiGreen, "+"+strconv.Itoa(d.Stats.Added)), paint(ansiRed, "-"+strconv.Itoa(d.Stats.Removed)))
	_, err := io.WriteString(w, b.String())
	return err
}
