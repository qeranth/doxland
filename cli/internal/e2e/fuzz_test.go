package e2e

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

type verdictFile struct {
	Bases     map[string]string `json:"bases"`
	Envelopes []struct {
		Base    string            `json:"base"`
		Ops     []json.RawMessage `json:"ops"`
		Verdict string            `json:"verdict"`
	} `json:"envelopes"`
	Armor []struct {
		Ops []struct {
			At     int    `json:"at"`
			Delete int    `json:"delete"`
			Insert string `json:"insert"`
		} `json:"ops"`
		Verdict string `json:"verdict"`
	} `json:"armor"`
	Fragments []textVerdict `json:"fragments"`
	Tokens    []textVerdict `json:"tokens"`
	V1        []textVerdict `json:"v1"`
}

type textVerdict struct {
	Text    string `json:"text"`
	Verdict string `json:"verdict"`
}

var (
	verdictsOnce sync.Once
	verdicts     verdictFile
	verdictsErr  error
)

func loadVerdicts(tb testing.TB) *verdictFile {
	tb.Helper()
	verdictsOnce.Do(func() {
		data, err := os.ReadFile(filepath.Join("testdata", "rust-verdicts.json"))
		if err != nil {
			verdictsErr = err
			return
		}
		verdictsErr = json.Unmarshal(data, &verdicts)
	})
	if verdictsErr != nil {
		tb.Fatal(verdictsErr)
	}
	return &verdicts
}

func envelopeVerdict(b []byte) string {
	env, err := ValidateEnvelope(b)
	switch {
	case err != nil:
		return Code(err)
	case env.Paste != nil:
		return "paste"
	default:
		return "comment"
	}
}

func fragmentVerdict(text string) string {
	f, err := ParseFragment(text)
	if err != nil {
		return Code(err)
	}
	kind := map[SecretKind]string{SecretNone: "none", SecretV1: "v1", SecretKey: "key", SecretPassphrase: "passphrase"}[f.Kind]
	if f.Pin != nil {
		return kind + "+" + EncodeID(*f.Pin)
	}
	return kind
}

func tokenVerdict(text string) string {
	token, err := ParseReviewToken(text)
	switch {
	case err != nil:
		return Code(err)
	case token.IsPaste():
		return "paste"
	default:
		return "comment"
	}
}

func v1Verdict(text string) string {
	if err := ValidateV1(text); err != nil {
		return Code(err)
	}
	return "ok"
}

func (v *verdictFile) envelopeInputs(t testing.TB) [][]byte {
	t.Helper()
	out := make([][]byte, 0, len(v.Envelopes))
	for _, c := range v.Envelopes {
		base, err := Dearmor(v.Bases[c.Base])
		if err != nil {
			t.Fatalf("base %s: %v", c.Base, err)
		}
		out = append(out, apply(t, base, c.Ops))
	}
	return out
}

func TestParsersAgreeWithTheRustReference(t *testing.T) {
	v := loadVerdicts(t)
	if len(v.Envelopes) < 1000 || len(v.Fragments) < 300 || len(v.Tokens) < 200 || len(v.V1) < 200 || len(v.Armor) < 200 {
		t.Fatal("the verdict corpus is incomplete")
	}
	for i, input := range v.envelopeInputs(t) {
		if got := envelopeVerdict(input); got != v.Envelopes[i].Verdict {
			t.Errorf("envelope %d: Go says %s, Rust says %s", i, got, v.Envelopes[i].Verdict)
		}
	}
	for i, c := range v.Armor {
		text := v.Bases["comment"]
		for _, op := range c.Ops {
			text = text[:op.At] + op.Insert + text[op.At+op.Delete:]
		}
		got := ""
		if raw, err := Dearmor(text); err != nil {
			got = Code(err)
		} else {
			got = "ok:" + envelopeVerdict(raw)
		}
		if got != c.Verdict {
			t.Errorf("armor %d: Go says %s, Rust says %s", i, got, c.Verdict)
		}
	}
	for name, cases := range map[string]struct {
		items   []textVerdict
		verdict func(string) string
	}{
		"fragment": {v.Fragments, fragmentVerdict},
		"token":    {v.Tokens, tokenVerdict},
		"v1":       {v.V1, v1Verdict},
	} {
		for i, c := range cases.items {
			if got := cases.verdict(c.Text); got != c.Verdict {
				t.Errorf("%s %d %q: Go says %s, Rust says %s", name, i, c.Text, got, c.Verdict)
			}
		}
	}
}

func seedEnvelopes(f *testing.F) {
	f.Helper()
	data, err := os.ReadFile(filepath.Join("testdata", "rust-verdicts.json"))
	if err != nil {
		f.Fatal(err)
	}
	var v verdictFile
	if err := json.Unmarshal(data, &v); err != nil {
		f.Fatal(err)
	}
	for _, armored := range v.Bases {
		raw, err := Dearmor(armored)
		if err != nil {
			f.Fatal(err)
		}
		f.Add(raw)
		f.Add(raw[:len(raw)/2])
	}
	f.Add([]byte("DXE2\x02\x01"))
	f.Add([]byte("DXE2\x02\x02"))
	f.Add([]byte{})
}

func FuzzParseEnvelope(f *testing.F) {
	seedEnvelopes(f)
	f.Fuzz(func(t *testing.T, b []byte) {
		env, err := ValidateEnvelope(b)
		if err != nil {
			if PublicClass(err) != "failed" {
				t.Fatalf("structure error outside the failed class: %v", Code(err))
			}
			if _, perr := ParsePaste(b); perr == nil {
				t.Fatal("ParsePaste accepts what ValidateEnvelope refuses")
			}
			if _, cerr := ParseComment(b); cerr == nil {
				t.Fatal("ParseComment accepts what ValidateEnvelope refuses")
			}
			return
		}
		again, err := Dearmor(Armor(b))
		if err != nil || !bytes.Equal(again, b) {
			t.Fatal("armor does not round trip")
		}
		if env.Paste != nil {
			header := env.Paste.Header.Encode()
			if !bytes.Equal(header[:], env.Paste.HeaderBytes()) || len(b) != PasteFixedLen+BodyCiphertextLen(int(env.Paste.Header.BodyLen)) {
				t.Fatal("paste header does not re-encode")
			}
			if _, cerr := ParseComment(b); cerr == nil {
				t.Fatal("a paste envelope parsed as a comment")
			}
			return
		}
		header := env.Comment.Header.Encode()
		if !bytes.Equal(header[:], env.Comment.HeaderBytes()) {
			t.Fatal("comment header does not re-encode")
		}
		if _, perr := ParsePaste(b); perr == nil {
			t.Fatal("a comment envelope parsed as a paste")
		}
	})
}

func FuzzOpenText(f *testing.F) {
	s := load(f)
	for name, c := range s.cases {
		if len(s.envelopes[name]) < 8192 {
			f.Add(Armor(s.envelopes[name]), c.Fragment, "")
		}
	}
	f.Add("{}", "k=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8", "")
	f.Add("", "", "")
	key := NewMasterKey([KeyLen]byte{1, 2, 3})
	paste, err := CreatePasteKey(Protection{Mode: ModeKey, Key: key}, [SaltLen]byte{9})
	if err != nil {
		f.Fatal(err)
	}
	withMeminfo(f, "98304")
	f.Fuzz(func(t *testing.T, text, link, pass string) {
		fragment, err := ParseFragment(link)
		if err != nil {
			if err != ErrLink {
				t.Fatalf("fragment error %v", Code(err))
			}
			fragment = &Fragment{}
		}
		var passphrase *Passphrase
		if p, err := NewPassphrase(pass); err == nil {
			passphrase = p
		}
		if passphrase != nil && passphrase.chars > 64 {
			passphrase = nil
		}
		if _, err := OpenText(text, fragment, passphrase, 0); err != nil && PublicClass(err) == "" {
			t.Fatalf("untyped error %v", err)
		}
		if raw, err := Dearmor(text); err == nil {
			if _, err := paste.Open(raw, 0); err == nil {
				t.Fatal("a fuzzed envelope opened under an unrelated key")
			}
		}
	})
}

func FuzzFragment(f *testing.F) {
	for _, c := range loadVerdicts(f).Fragments {
		f.Add(c.Text)
	}
	f.Fuzz(func(t *testing.T, text string) {
		parsed, err := ParseFragment(text)
		if err != nil {
			if err != ErrLink {
				t.Fatalf("fragment error %v", Code(err))
			}
			return
		}
		switch parsed.Kind {
		case SecretKey:
			again, err := ParseFragment(KeyFragment(parsed.Key, parsed.Pin))
			if err != nil || again.Key.b != parsed.Key.b || (again.Pin == nil) != (parsed.Pin == nil) {
				t.Fatal("key fragment does not round trip")
			}
		case SecretPassphrase:
			again, err := ParseFragment(PassphraseFragment(*parsed.Anchor, parsed.Pin))
			if err != nil || *again.Anchor != *parsed.Anchor {
				t.Fatal("passphrase fragment does not round trip")
			}
		}
	})
}

func FuzzReviewTokenAndV1(f *testing.F) {
	v := loadVerdicts(f)
	for _, c := range v.Tokens {
		f.Add(c.Text)
	}
	for _, c := range v.V1 {
		f.Add(c.Text)
	}
	f.Fuzz(func(t *testing.T, text string) {
		if token, err := ParseReviewToken(text); err == nil {
			again, err := ParseReviewToken(token.Encode())
			if err != nil || again.Target() != token.Target() || again.Encode() != text {
				t.Fatal("review token does not round trip")
			}
		} else if err != ErrLink {
			t.Fatalf("token error %v", Code(err))
		}
		if err := ValidateV1(text); err != nil && PublicClass(err) != "failed" {
			t.Fatalf("v1 error %v", Code(err))
		}
		if strings.HasPrefix(text, "{") != IsV1(text) {
			t.Fatal("v1 dispatch differs from the leading brace")
		}
	})
}
