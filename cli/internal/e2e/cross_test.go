package e2e

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

var update = flag.Bool("update", false, "rewrite the Go cross-language fixture")

const crossNow = 1_800_000_000

type crossComment struct {
	Text     string `json:"text"`
	Expected string `json:"expected"`
	NonceHex string `json:"nonce_hex"`
	Armored  string `json:"armored"`
}

type crossCase struct {
	Name            string         `json:"name"`
	Mode            string         `json:"mode"`
	Fragment        string         `json:"fragment"`
	Passphrase      *string        `json:"passphrase"`
	MKiB            uint32         `json:"m_kib"`
	T               uint32         `json:"t"`
	PasteSaltHex    string         `json:"paste_salt_hex"`
	EnvelopeSaltHex string         `json:"envelope_salt_hex"`
	NoncePrefixHex  string         `json:"nonce_prefix_hex"`
	Previous        *string        `json:"previous"`
	Title           string         `json:"title"`
	Syntax          string         `json:"syntax"`
	ExpiresAt       uint64         `json:"expires_at"`
	BurnAfterRead   bool           `json:"burn_after_read"`
	Content         string         `json:"content"`
	ExpectedTitle   string         `json:"expected_title"`
	EnvelopeIDHex   string         `json:"envelope_id_hex"`
	Armored         string         `json:"armored"`
	ReviewToken     string         `json:"review_token"`
	Comments        []crossComment `json:"comments"`
}

type crossFile struct {
	Description string      `json:"description"`
	Producer    string      `json:"producer"`
	Now         uint64      `json:"now"`
	Cases       []crossCase `json:"cases"`
}

type crossSpec struct {
	name, mode, passphrase, previous, title, syntax, content string
	params                                                   ArgonParams
	expiresAt                                                uint64
	burn                                                     bool
	comments                                                 []string
}

func synthetic(name, field string, n int) []byte {
	out := make([]byte, 0, n+sha256.Size)
	for counter := byte(0); len(out) < n; counter++ {
		sum := sha256.Sum256([]byte("doxland cross-language fixture|go-v2|" + name + "|" + field + "|" + string(rune('a'+counter))))
		out = append(out, sum[:]...)
	}
	return out[:n]
}

func crossSpecs() []crossSpec {
	return []crossSpec{
		{name: "go_key_unicode", mode: "key", title: "  \u202bCLI notlar\u0131 \u2014 \u00e7\u0131kt\u0131  ", syntax: "text",
			content: "#!/bin/sh\r\necho 'merhaba'\r\n\tg\u00f6r\u00fcn\u00fcr \u2713 \U0001f600\n", comments: []string{"  ilk yorum \n", "second\nline"}},
		{name: "go_key_revision", mode: "key", previous: "go_key_unicode", title: "CLI notlar\u0131", syntax: "markdown",
			content: "# revised\n\nsecond revision from the Go client\n", comments: []string{"on the revision"}},
		{name: "go_key_two_chunks", mode: "key", syntax: "text", content: strings.Repeat("0123456789abcdef", ChunkLen/16) + "z"},
		{name: "go_key_passphrase", mode: "key_passphrase", passphrase: "C\u0327a\u0306r\u0131 \u015fifresi \u2713", params: ArgonParams{MKiB: ArgonMMinKiB, T: ArgonTMin},
			title: "two factors", syntax: "go", expiresAt: crossNow + 86_400, burn: true, content: "package main\n\nfunc main() {}\n"},
		{name: "go_passphrase_only", mode: "passphrase", passphrase: "a long passphrase from the go client", params: ArgonParams{MKiB: PassphraseOnlyMMinKiB, T: PassphraseOnlyTMin},
			syntax: "text", content: "only the passphrase protects this\n", comments: []string{"passphrase only comment"}},
	}
}

func buildCross(t testing.TB) crossFile {
	t.Helper()
	out := crossFile{
		Description: "Envelopes, comments and review tokens sealed by cli/internal/e2e (Go) from synthetic material: master keys, salts, nonce prefixes and comment nonces are the leading bytes of SHA-256 over 'doxland cross-language fixture|go-v2|' + name + '|' + field + '|' + a counter letter. The Rust reference and the TypeScript client open every case at now, reseal it byte for byte from the listed material and open every comment and review token. Regenerate with go test ./internal/e2e -run TestGoCrossLanguageFixture -update.",
		Producer:    "go",
		Now:         crossNow,
	}
	sealed := map[string][]byte{}
	for _, spec := range crossSpecs() {
		mode := modeOf(t, spec.mode)
		material := spec.name
		if spec.previous != "" {
			material = spec.previous
		}
		var salt [SaltLen]byte
		copy(salt[:], synthetic(material, "paste_salt", SaltLen))
		var master *MasterKey
		var pass *Passphrase
		var passText *string
		if mode != ModePassphrase {
			master = NewMasterKey([KeyLen]byte(synthetic(material, "master_key", KeyLen)))
		}
		if spec.passphrase != "" {
			text := spec.passphrase
			passText = &text
			pass = passphraseOf(t, passText)
		}
		key, err := CreatePasteKey(Protection{Mode: mode, Key: master, Passphrase: pass, Params: spec.params}, salt)
		if err != nil {
			t.Fatalf("%s: %v", spec.name, err)
		}
		var random EnvelopeRandom
		copy(random.EnvelopeSalt[:], synthetic(spec.name, "envelope_salt", SaltLen))
		copy(random.NoncePrefix[:], synthetic(spec.name, "nonce_prefix", NoncePrefixLen))
		envelope, err := key.Seal(PasteInput{Content: spec.content, Title: spec.title, Syntax: spec.syntax, ExpiresAt: spec.expiresAt, BurnAfterRead: spec.burn}, sealed[spec.previous], random)
		if err != nil {
			t.Fatalf("%s: seal: %v", spec.name, err)
		}
		opened, err := key.Open(envelope, crossNow)
		if err != nil {
			t.Fatalf("%s: open: %v", spec.name, err)
		}
		token, err := key.ReviewToken(envelope)
		if err != nil {
			t.Fatal(err)
		}
		fragment := PassphraseFragment(key.Anchor(), nil)
		if master != nil {
			fragment = KeyFragment(master, nil)
		}
		id := EnvelopeID(envelope)
		c := crossCase{
			Name: spec.name, Mode: spec.mode, Fragment: fragment, Passphrase: passText, MKiB: spec.params.MKiB, T: spec.params.T,
			PasteSaltHex: hexOf(salt[:]), EnvelopeSaltHex: hexOf(random.EnvelopeSalt[:]), NoncePrefixHex: hexOf(random.NoncePrefix[:]),
			Title: spec.title, Syntax: spec.syntax, ExpiresAt: spec.expiresAt, BurnAfterRead: spec.burn, Content: spec.content,
			ExpectedTitle: opened.Title, EnvelopeIDHex: hexOf(id[:]), Armored: Armor(envelope), ReviewToken: token.Encode(),
			Comments: []crossComment{},
		}
		if spec.previous != "" {
			previous := spec.previous
			c.Previous = &previous
		}
		for i, text := range spec.comments {
			var nonce [NonceLen]byte
			copy(nonce[:], synthetic(spec.name, "comment_nonce_"+string(rune('0'+i)), NonceLen))
			comment, err := key.SealComment(envelope, text, nonce)
			if err != nil {
				t.Fatal(err)
			}
			normalized, _ := NormalizeComment(text)
			c.Comments = append(c.Comments, crossComment{Text: text, Expected: normalized, NonceHex: hexOf(nonce[:]), Armored: Armor(comment)})
		}
		sealed[spec.name] = envelope
		out.Cases = append(out.Cases, c)
	}
	return out
}

func crossPath() string { return filepath.Join("testdata", "cli-envelopes-v2.json") }

func TestGoCrossLanguageFixture(t *testing.T) {
	built := buildCross(t)
	encoded, err := json.MarshalIndent(built, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	encoded = append(encoded, '\n')
	if *update {
		if err := os.WriteFile(crossPath(), encoded, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	committed, err := os.ReadFile(crossPath())
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(committed, encoded) {
		t.Fatal("testdata/cli-envelopes-v2.json is stale: run go test ./internal/e2e -run TestGoCrossLanguageFixture -update")
	}
	for _, c := range built.Cases {
		fragment, err := ParseFragment(c.Fragment)
		if err != nil {
			t.Fatal(err)
		}
		opened, err := OpenText(c.Armored, fragment, passphraseOf(t, c.Passphrase), crossNow)
		if err != nil || opened.V2.Content != c.Content || opened.V2.Title != c.ExpectedTitle {
			t.Fatalf("%s: %v", c.Name, err)
		}
		if _, err := OpenText(c.Armored, fragment, passphraseOf(t, c.Passphrase), c.ExpiresAt); c.ExpiresAt != 0 && err != ErrExpired {
			t.Fatalf("%s: expiry: %v", c.Name, err)
		}
	}
}

type browserFile struct {
	Producer string `json:"producer"`
	Now      uint64 `json:"now"`
	Cases    []struct {
		Name          string  `json:"name"`
		Fragment      string  `json:"fragment"`
		Passphrase    *string `json:"passphrase"`
		Title         string  `json:"title"`
		ExpectedTitle string  `json:"expected_title"`
		Syntax        string  `json:"syntax"`
		ExpiresAt     uint64  `json:"expires_at"`
		BurnAfterRead bool    `json:"burn_after_read"`
		Content       string  `json:"content"`
		Armored       string  `json:"armored"`
		ReviewToken   string  `json:"review_token"`
		Comments      []struct {
			Text     string `json:"text"`
			Expected string `json:"expected"`
			Armored  string `json:"armored"`
		} `json:"comments"`
		Revisions []struct {
			Content string `json:"content"`
			Armored string `json:"armored"`
		} `json:"revisions"`
	} `json:"cases"`
}

func randomOf(t *testing.T, armored string) (*PasteEnvelope, EnvelopeRandom) {
	t.Helper()
	raw, err := Dearmor(armored)
	if err != nil {
		t.Fatal(err)
	}
	env, err := ParsePaste(raw)
	if err != nil {
		t.Fatal(err)
	}
	return env, EnvelopeRandom{EnvelopeSalt: env.Header.EnvelopeSalt, NoncePrefix: env.Header.NoncePrefix}
}

func TestTypeScriptEnvelopesOpenAndReseal(t *testing.T) {
	data, err := os.ReadFile(filepath.Join("testdata", "browser-envelopes-v2.json"))
	if err != nil {
		t.Fatal(err)
	}
	var file browserFile
	if err := json.Unmarshal(data, &file); err != nil || file.Producer != "typescript" || len(file.Cases) < 4 {
		t.Fatalf("unexpected fixture: %v", err)
	}
	for _, c := range file.Cases {
		fragment, err := ParseFragment(c.Fragment)
		if err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		pass := passphraseOf(t, c.Passphrase)
		key, opened, raw, err := OpenWithKey(c.Armored, fragment, pass, file.Now)
		if err != nil || opened.Content != c.Content || opened.Title != c.ExpectedTitle || opened.Syntax != c.Syntax ||
			opened.ExpiresAt != c.ExpiresAt || opened.BurnAfterRead != c.BurnAfterRead {
			t.Fatalf("%s: open: %v", c.Name, err)
		}
		env, random := randomOf(t, c.Armored)
		fresh, err := CreatePasteKey(Protection{Mode: env.Header.Mode, Key: fragment.Key, Passphrase: pass, Params: env.Header.Argon}, env.Header.PasteSalt)
		if err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		in := PasteInput{Content: c.Content, Title: c.Title, Syntax: c.Syntax, ExpiresAt: c.ExpiresAt, BurnAfterRead: c.BurnAfterRead}
		resealed, err := fresh.Seal(in, nil, random)
		if err != nil || Armor(resealed) != c.Armored {
			t.Fatalf("%s: Go does not reseal the TypeScript envelope byte for byte: %v", c.Name, err)
		}
		chain := [][]byte{raw}
		previous := raw
		for i, rev := range c.Revisions {
			_, next := randomOf(t, rev.Armored)
			in.Content = rev.Content
			again, err := fresh.Seal(in, previous, next)
			if err != nil || Armor(again) != rev.Armored {
				t.Fatalf("%s: revision %d is not resealed byte for byte: %v", c.Name, i+1, err)
			}
			chain = append(chain, again)
			previous = again
		}
		if ids, err := key.VerifyHistory(chain); err != nil || len(ids) != len(chain) {
			t.Fatalf("%s: history: %v", c.Name, err)
		}
		for _, comment := range c.Comments {
			bytes, err := Dearmor(comment.Armored)
			if err != nil {
				t.Fatal(err)
			}
			got, err := key.OpenComment(bytes)
			if err != nil || got.Text != comment.Expected || got.PasteEnvelopeID != EnvelopeID(raw) {
				t.Fatalf("%s: comment: %v", c.Name, err)
			}
			parsed, _ := ParseComment(bytes)
			again, err := fresh.SealComment(raw, comment.Text, parsed.Header.Nonce)
			if err != nil || Armor(again) != comment.Armored {
				t.Fatalf("%s: comment not resealed byte for byte: %v", c.Name, err)
			}
		}
		token, err := ParseReviewToken(c.ReviewToken)
		if err != nil {
			t.Fatal(err)
		}
		if reviewed, err := ReviewPaste(token, raw); err != nil || reviewed.Content != c.Content {
			t.Fatalf("%s: review: %v", c.Name, err)
		}
		if mine, err := key.ReviewToken(raw); err != nil || mine.Encode() != c.ReviewToken {
			t.Fatalf("%s: review token differs: %v", c.Name, err)
		}
		key.Wipe()
	}
}
