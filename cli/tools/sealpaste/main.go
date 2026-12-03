package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"time"

	"doxland/cli/internal/e2e"
)

type input struct {
	Content       string `json:"content"`
	Title         string `json:"title"`
	SyntaxHint    string `json:"syntax_hint"`
	ExpiresAt     uint64 `json:"expires_at"`
	BurnAfterRead bool   `json:"burn_after_read"`
	Passphrase    string `json:"passphrase"`
}

type output struct {
	Content  string `json:"content"`
	Fragment string `json:"fragment"`
}

func run(stdin io.Reader, stdout io.Writer) error {
	dec := json.NewDecoder(io.LimitReader(stdin, 4*e2e.SiteContentMaxBytes))
	dec.DisallowUnknownFields()
	var in input
	if err := dec.Decode(&in); err != nil {
		return errors.New("stdin must hold one JSON object with content, title, syntax_hint, expires_at, burn_after_read and passphrase")
	}
	mode := e2e.ModeKey
	var passphrase *e2e.Passphrase
	if in.Passphrase != "" {
		p, err := e2e.NewPassphrase(in.Passphrase)
		if err != nil {
			return err
		}
		defer p.Wipe()
		passphrase, mode = p, e2e.ModeKeyPassphrase
	}
	sealed, err := e2e.SealNew(mode, passphrase, e2e.ArgonParams{}, e2e.PasteInput{
		Content:       in.Content,
		Title:         in.Title,
		Syntax:        in.SyntaxHint,
		ExpiresAt:     in.ExpiresAt,
		BurnAfterRead: in.BurnAfterRead,
	}, uint64(time.Now().Unix()))
	if err != nil {
		return err
	}
	return json.NewEncoder(stdout).Encode(output{Content: sealed.Armored, Fragment: sealed.Fragment})
}

func main() {
	if err := run(os.Stdin, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "sealpaste: %v\n", err)
		os.Exit(1)
	}
}
