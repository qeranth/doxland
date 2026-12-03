package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
	"time"

	"doxland/cli/internal/e2e"
)

func seal(t *testing.T, in string) output {
	t.Helper()
	var out bytes.Buffer
	if err := run(strings.NewReader(in), &out); err != nil {
		t.Fatal(err)
	}
	var got output
	if err := json.Unmarshal(out.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	return got
}

func open(t *testing.T, got output, passphrase string) *e2e.OpenedPaste {
	t.Helper()
	f, err := e2e.ParseFragment(got.Fragment)
	if err != nil {
		t.Fatal(err)
	}
	var p *e2e.Passphrase
	if passphrase != "" {
		if p, err = e2e.NewPassphrase(passphrase); err != nil {
			t.Fatal(err)
		}
	}
	opened, err := e2e.OpenText(got.Content, f, p, uint64(time.Now().Unix()))
	if err != nil {
		t.Fatal(err)
	}
	return opened.V2
}

func TestSealedPastesOpenWithTheirLink(t *testing.T) {
	got := seal(t, `{"content":"meeting at 10\n","title":"notes","syntax_hint":"plain","expires_at":0,"burn_after_read":false,"passphrase":""}`)
	if strings.Contains(got.Content, "meeting") || strings.Contains(got.Content, "notes") {
		t.Fatal("the envelope carries plaintext")
	}
	p := open(t, got, "")
	if p.Content != "meeting at 10\n" || p.Title != "notes" || p.Syntax != "plain" {
		t.Fatalf("opened %+v", p)
	}
	locked := seal(t, `{"content":"secret","title":"","syntax_hint":"auto","expires_at":0,"burn_after_read":true,"passphrase":"correct horse battery"}`)
	if q := open(t, locked, "correct horse battery"); q.Content != "secret" || !q.BurnAfterRead {
		t.Fatalf("opened %+v", q)
	}
	f, _ := e2e.ParseFragment(locked.Fragment)
	if _, err := e2e.OpenText(locked.Content, f, nil, uint64(time.Now().Unix())); err == nil {
		t.Fatal("a passphrase paste opened without its passphrase")
	}
}

func TestRefusesMalformedInput(t *testing.T) {
	for _, in := range []string{``, `[]`, `{"content":"x","password":"y"}`, `{"content":1}`} {
		if err := run(strings.NewReader(in), &bytes.Buffer{}); err == nil {
			t.Errorf("%q accepted", in)
		}
	}
}
