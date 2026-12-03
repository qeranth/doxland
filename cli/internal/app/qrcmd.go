package app

import (
	"context"
	"fmt"
	"io"
	"strings"

	"doxland/cli/internal/e2e"
	"doxland/cli/internal/qr"
)

const (
	qrOnWhite = "\x1b[30;47m"
	qrReset   = "\x1b[0m"
)

func (r *runtime) qrText(ref pasteRef) (string, error) {
	origin := ref.origin
	if origin == nil {
		base, _, err := r.baseURL()
		if err != nil {
			return "", err
		}
		origin = base
	}
	text := origin.String() + "/p/" + ref.id
	link, err := ref.link()
	if err != nil {
		return "", err
	}
	switch link.Kind {
	case e2e.SecretKey:
		text += "#" + e2e.KeyFragment(link.Key, link.Pin)
	case e2e.SecretPassphrase:
		text += "#" + e2e.PassphraseFragment(*link.Anchor, link.Pin)
	case e2e.SecretV1:
		text += "#k=" + link.Key.Encode()
	}
	return text, nil
}

func cmdQR(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("qr")
	var ascii, svg bool
	fs.BoolVar(&ascii, "ascii", false, "")
	fs.BoolVar(&svg, "svg", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland qr needs exactly one paste URL or id")
	}
	if ascii && svg {
		return usagef("use either --ascii or --svg")
	}
	ref, err := r.refArg(positional[0], false)
	if err != nil {
		return err
	}
	text, err := r.qrText(ref)
	if err != nil {
		return err
	}
	code, err := qr.Encode(text)
	if err != nil {
		return usagef("%s", err.Error())
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"version": code.Version, "mask": code.Mask, "quiet_zone": qr.QuietZone, "matrix": code.Rows()})
	}
	if svg {
		_, err := io.WriteString(r.sys.Stdout, code.SVG()+"\n")
		return err
	}
	lines := code.Unicode()
	if ascii {
		lines = code.ASCII()
	}
	paint := r.sys.StdoutIsTTY && r.sys.Getenv("NO_COLOR") == "" && !ascii
	var b strings.Builder
	for _, line := range lines {
		if paint {
			b.WriteString(qrOnWhite + line + qrReset + "\n")
		} else {
			b.WriteString(line + "\n")
		}
	}
	if _, err := io.WriteString(r.sys.Stdout, b.String()); err != nil {
		return err
	}
	fmt.Fprintf(r.sys.Stderr, "QR version %d; the link stays on this machine\n", code.Version)
	return nil
}
