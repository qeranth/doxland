package e2e

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"unicode/utf8"
)

const now = 1_800_000_000

func testKey(t testing.TB, seed byte) *PasteKey {
	t.Helper()
	key, err := CreatePasteKey(Protection{Mode: ModeKey, Key: NewMasterKey([KeyLen]byte{seed, 1})}, [SaltLen]byte{seed, 2})
	if err != nil {
		t.Fatal(err)
	}
	return key
}

func testRandom(seed byte) EnvelopeRandom {
	return EnvelopeRandom{EnvelopeSalt: [SaltLen]byte{seed, 3}, NoncePrefix: [NoncePrefixLen]byte{seed, 4}}
}

func mustSeal(t testing.TB, key *PasteKey, content string, previous []byte, seed byte) []byte {
	t.Helper()
	out, err := key.Seal(PasteInput{Content: content, Title: "t", Syntax: "text"}, previous, testRandom(seed))
	if err != nil {
		t.Fatalf("seal: %v", err)
	}
	return out
}

func withMeminfo(t testing.TB, availableKiB string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "meminfo")
	if err := os.WriteFile(path, []byte("MemTotal: 999999999 kB\nMemAvailable: "+availableKiB+" kB\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	previous := meminfoPath
	meminfoPath = path
	t.Cleanup(func() { meminfoPath = previous })
}

func TestRoundTripInEveryMode(t *testing.T) {
	master := NewMasterKey([KeyLen]byte{7})
	pass, err := NewPassphrase("correct horse battery staple")
	if err != nil {
		t.Fatal(err)
	}
	protections := []Protection{
		{Mode: ModeKey, Key: master},
		{Mode: ModeKeyPassphrase, Key: master, Passphrase: pass, Params: ArgonParams{MKiB: ArgonMMinKiB, T: ArgonTMin}},
		{Mode: ModePassphrase, Passphrase: pass, Params: ArgonParams{MKiB: PassphraseOnlyMMinKiB, T: PassphraseOnlyTMin}},
	}
	contents := []string{"", "x", strings.Repeat("\u015f", 2048), strings.Repeat("a", ChunkLen+1), "line\r\n\ttab \u2713 \U0001f600"}
	for _, p := range protections {
		key, err := CreatePasteKey(p, [SaltLen]byte{byte(p.Mode), 9})
		if err != nil {
			t.Fatalf("%v: %v", p.Mode, err)
		}
		for i, content := range contents {
			envelope, err := key.Seal(PasteInput{Content: content, Title: "  Ti\u202etle  ", Syntax: "go", ExpiresAt: now + 1, BurnAfterRead: i%2 == 0}, nil, testRandom(byte(i+1)))
			if err != nil {
				t.Fatalf("%v: seal: %v", p.Mode, err)
			}
			if len(envelope) != PasteFixedLen+BodyCiphertextLen(BodyLen(len(content))) {
				t.Fatalf("%v: envelope length %d", p.Mode, len(envelope))
			}
			env, err := ParsePaste(envelope)
			if err != nil {
				t.Fatal(err)
			}
			var secret Secret
			switch p.Mode {
			case ModeKey:
				secret = Secret{Key: master, Passphrase: pass}
			case ModeKeyPassphrase:
				secret = Secret{Key: master, Passphrase: pass}
			case ModePassphrase:
				anchor := key.Anchor()
				secret = Secret{Passphrase: pass, Anchor: &anchor}
			}
			derived, err := DerivePasteKey(&env.Header, secret)
			if err != nil {
				t.Fatalf("%v: derive: %v", p.Mode, err)
			}
			opened, err := derived.Open(envelope, now)
			if err != nil {
				t.Fatalf("%v: open: %v", p.Mode, err)
			}
			if opened.Content != content || opened.Title != "Title" || opened.Syntax != "go" || opened.BurnAfterRead != (i%2 == 0) || opened.ExpiresAt != now+1 {
				t.Fatalf("%v: opened values differ", p.Mode)
			}
			if _, err := derived.Open(envelope, now+1); err != ErrExpired {
				t.Fatalf("%v: expiry: %v", p.Mode, err)
			}
		}
	}
}

func TestEveryByteOfAnEnvelopeIsAuthenticated(t *testing.T) {
	key := testKey(t, 1)
	envelope := mustSeal(t, key, "secret", nil, 1)
	for i := range envelope {
		flipped := bytes.Clone(envelope)
		flipped[i] ^= 0x01 << (i % 8)
		if _, err := key.Open(flipped, now); err == nil || PublicClass(err) != "failed" {
			t.Fatalf("byte %d: %v", i, err)
		}
	}
	for _, cut := range []int{1, 16, 17, 4000} {
		if _, err := key.Open(envelope[:len(envelope)-cut], now); err == nil {
			t.Fatalf("truncated by %d", cut)
		}
		if _, err := key.Open(append(bytes.Clone(envelope), make([]byte, cut)...), now); err == nil {
			t.Fatalf("extended by %d", cut)
		}
	}
}

func TestChunksCannotBeReorderedOrMoved(t *testing.T) {
	key := testKey(t, 2)
	envelope := mustSeal(t, key, strings.Repeat("ab", ChunkLen), nil, 2)
	chunk := ChunkLen + TagLen
	swapped := bytes.Clone(envelope)
	first := bytes.Clone(swapped[PasteFixedLen : PasteFixedLen+chunk])
	copy(swapped[PasteFixedLen:], swapped[PasteFixedLen+chunk:PasteFixedLen+2*chunk])
	copy(swapped[PasteFixedLen+chunk:], first)
	if _, err := key.Open(swapped, now); err != ErrDecrypt {
		t.Fatalf("swapped chunks: %v", err)
	}
	other := mustSeal(t, key, strings.Repeat("ab", ChunkLen), nil, 3)
	moved := bytes.Clone(envelope)
	copy(moved[PasteFixedLen:PasteFixedLen+chunk], other[PasteFixedLen:PasteFixedLen+chunk])
	if _, err := key.Open(moved, now); err != ErrDecrypt {
		t.Fatalf("chunk from another envelope: %v", err)
	}
}

func TestRevisionChainsAndHistory(t *testing.T) {
	key := testKey(t, 3)
	first := mustSeal(t, key, "v0", nil, 1)
	second := mustSeal(t, key, "v1", first, 2)
	third := mustSeal(t, key, "v2", second, 3)
	envFirst, _ := ParsePaste(first)
	envSecond, _ := ParsePaste(second)
	envThird, _ := ParsePaste(third)
	if !envSecond.Follows(envFirst) || !envThird.Follows(envSecond) || envThird.Follows(envFirst) {
		t.Fatal("follows relation is wrong")
	}
	ids, err := key.VerifyHistory([][]byte{first, nil, third})
	if err != nil || ids[1] == nil || *ids[1] != EnvelopeID(second) {
		t.Fatalf("gap attestation: %v", err)
	}
	for name, list := range map[string][][]byte{
		"reordered":       {first, third, second},
		"skipped":         {first, third},
		"no root":         {second, third},
		"current removed": {first, second, nil},
		"empty":           {},
	} {
		if _, err := key.VerifyHistory(list); err != ErrHistory {
			t.Fatalf("%s: %v", name, err)
		}
	}
	if _, err := testKey(t, 4).Seal(PasteInput{Content: "x", Syntax: "text"}, first, testRandom(5)); err != ErrDecrypt {
		t.Fatalf("revision under another key: %v", err)
	}
}

func TestCommentsBindToTheirPasteAndRevision(t *testing.T) {
	key := testKey(t, 5)
	envelope := mustSeal(t, key, "body", nil, 1)
	comment, err := key.SealComment(envelope, "  nice \n", [NonceLen]byte{1})
	if err != nil {
		t.Fatal(err)
	}
	opened, err := key.OpenComment(comment)
	if err != nil || opened.Text != "nice" || opened.PasteEnvelopeID != EnvelopeID(envelope) {
		t.Fatalf("comment round trip: %v", err)
	}
	if _, err := testKey(t, 6).OpenComment(comment); err != ErrDecrypt {
		t.Fatalf("comment moved to another paste: %v", err)
	}
	for i := range comment {
		flipped := bytes.Clone(comment)
		flipped[i] ^= 0x80
		if _, err := key.OpenComment(flipped); err == nil {
			t.Fatalf("comment byte %d", i)
		}
	}
	for _, bad := range []string{"", " \n\t ", "a\x00b", "a\u202eb", "a\u0085b", strings.Repeat("x", CommentMaxChars+1), "\xff"} {
		if _, err := key.SealComment(envelope, bad, [NonceLen]byte{1}); err != ErrComment {
			t.Fatalf("comment %q: %v", bad, err)
		}
	}
	if _, err := key.SealComment(envelope, "ok", [NonceLen]byte{}); err != ErrRandom {
		t.Fatalf("zero nonce: %v", err)
	}
}

func TestReviewTokensCarryOnlyReadKeys(t *testing.T) {
	master := NewMasterKey([KeyLen]byte{0x42, 0x42, 0x42})
	pass, _ := NewPassphrase("second factor words")
	key, err := CreatePasteKey(Protection{Mode: ModeKeyPassphrase, Key: master, Passphrase: pass, Params: ArgonParams{MKiB: ArgonMMinKiB, T: ArgonTMin}}, [SaltLen]byte{8})
	if err != nil {
		t.Fatal(err)
	}
	first := mustSeal(t, key, "reported", nil, 1)
	second := mustSeal(t, key, "edited", first, 2)
	token, err := key.ReviewToken(first)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(token.b, master.b[:]) || bytes.Contains(token.b, key.ikm) || bytes.Contains(token.b, pass.b) {
		t.Fatal("the review token contains a secret")
	}
	if opened, err := ReviewPaste(token, first); err != nil || opened.Content != "reported" {
		t.Fatalf("review: %v", err)
	}
	if _, err := ReviewPaste(token, second); err != ErrDecrypt {
		t.Fatalf("token on another revision: %v", err)
	}
	comment, _ := key.SealComment(second, "look", [NonceLen]byte{2})
	commentToken, err := key.CommentReviewToken(comment)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := ReviewPaste(commentToken, first); err != ErrLink {
		t.Fatalf("comment token on a paste: %v", err)
	}
	if _, err := ReviewComment(token, comment); err != ErrLink {
		t.Fatalf("paste token on a comment: %v", err)
	}
	if len(token.Encode()) != 178 || len(commentToken.Encode()) != 92 {
		t.Fatal("token text lengths")
	}
}

func TestInputsAreValidatedBeforeSealing(t *testing.T) {
	key := testKey(t, 9)
	cases := []struct {
		in   PasteInput
		r    EnvelopeRandom
		want error
	}{
		{PasteInput{Content: "a\x00b", Syntax: "text"}, testRandom(1), ErrContent},
		{PasteInput{Content: "\xff", Syntax: "text"}, testRandom(1), ErrContent},
		{PasteInput{Content: strings.Repeat("a", ContentMaxBytes+1), Syntax: "text"}, testRandom(1), ErrContent},
		{PasteInput{Content: "ok", Syntax: "Text"}, testRandom(1), ErrSyntax},
		{PasteInput{Content: "ok", Syntax: ""}, testRandom(1), ErrSyntax},
		{PasteInput{Content: "ok", Syntax: "c-sharp"}, testRandom(1), ErrSyntax},
		{PasteInput{Content: "ok", Syntax: "text", ExpiresAt: ExpiresAtMax + 1}, testRandom(1), ErrExpiry},
		{PasteInput{Content: "ok", Syntax: "text", Title: strings.Repeat("t", TitleMaxChars+1)}, testRandom(1), ErrTitle},
		{PasteInput{Content: "ok", Syntax: "text", Title: strings.Repeat("\u015f", TitleMaxBytes/2+1)}, testRandom(1), ErrTitle},
		{PasteInput{Content: "ok", Syntax: "text", Title: "\xff"}, testRandom(1), ErrTitle},
		{PasteInput{Content: "ok", Syntax: "text"}, EnvelopeRandom{NoncePrefix: [NoncePrefixLen]byte{1}}, ErrRandom},
		{PasteInput{Content: "ok", Syntax: "text"}, EnvelopeRandom{EnvelopeSalt: [SaltLen]byte{1}}, ErrRandom},
	}
	for i, c := range cases {
		if _, err := key.Seal(c.in, nil, c.r); err != c.want {
			t.Errorf("case %d: %v, want %v", i, Code(err), Code(c.want))
		}
	}
	if _, err := CreatePasteKey(Protection{Mode: ModeKey, Key: NewMasterKey([KeyLen]byte{1})}, [SaltLen]byte{}); err != ErrRandom {
		t.Fatalf("zero paste salt: %v", err)
	}
	short, _ := NewPassphrase("eleven char")
	if _, err := CreatePasteKey(Protection{Mode: ModePassphrase, Passphrase: short, Params: PassphraseOnlyDefault}, [SaltLen]byte{1}); err != ErrPassphraseShort {
		t.Fatalf("short passphrase: %v", err)
	}
	long, _ := NewPassphrase("twelve chars")
	for _, params := range []ArgonParams{{MKiB: 65_536, T: 3}, {MKiB: 131_072, T: 2}, {MKiB: 131_073, T: 3}, {MKiB: 1_048_576, T: 5}} {
		if _, err := CreatePasteKey(Protection{Mode: ModePassphrase, Passphrase: long, Params: params}, [SaltLen]byte{1}); err != ErrParams {
			t.Fatalf("params %v: %v", params, err)
		}
	}
	if _, err := CreatePasteKey(Protection{Mode: ModeKeyPassphrase, Key: NewMasterKey([KeyLen]byte{1})}, [SaltLen]byte{1}); err != ErrParams {
		t.Fatalf("missing passphrase: %v", err)
	}
	if _, err := CreatePasteKey(Protection{Mode: Mode(4)}, [SaltLen]byte{1}); err != ErrParams {
		t.Fatalf("unknown mode: %v", err)
	}
}

func TestTitlesFollowTheServerRules(t *testing.T) {
	cases := map[string]string{
		"  a\u202eb\u0007c\u00a0":       "abc",
		"e\u0301":                       "\u00e9",
		"\ufeffbom":                     "\ufeffbom",
		"\u3000ideographic space\u3000": "ideographic space",
		"":                              "",
	}
	for in, want := range cases {
		if got, err := NormalizeTitle(in); err != nil || got != want {
			t.Errorf("%q: %q %v", in, got, err)
		}
	}
	if _, err := NormalizeTitle(strings.Repeat("\U0001f600", TitleMaxChars)); err != nil {
		t.Fatal(err)
	}
	if _, err := NormalizeTitle(strings.Repeat(" ", TitleMaxBytes*16+1)); err != ErrTitle {
		t.Fatalf("oversized raw title: %v", err)
	}
}

func TestPassphrasesAreNormalisedAndBounded(t *testing.T) {
	composed, _ := NewPassphrase("caf\u00e9")
	decomposed, _ := NewPassphrase("cafe\u0301")
	if !bytes.Equal(composed.b, decomposed.b) || composed.Chars() != 4 {
		t.Fatal("NFC equivalence")
	}
	for _, bad := range []string{"", strings.Repeat("a", PassphraseMaxBytes+1), strings.Repeat("\u00e9", 513), "\xff\xfe", strings.Repeat("a", PassphraseMaxBytes*4+1)} {
		if _, err := NewPassphrase(bad); err != ErrPassphrase {
			t.Fatalf("passphrase of %d bytes: %v", len(bad), err)
		}
	}
	if _, err := NewPassphrase(strings.Repeat("a", PassphraseMaxBytes)); err != nil {
		t.Fatal(err)
	}
	if got := composed.String() + NewMasterKey([KeyLen]byte{1}).String() + testKey(t, 1).String(); strings.Contains(got, "caf") {
		t.Fatal("secrets leak through String")
	}
}

func TestArgonRefusesWhatTheMachineCannotAfford(t *testing.T) {
	pass, _ := NewPassphrase("a long enough passphrase")
	withMeminfo(t, "98304")
	params := ArgonParams{MKiB: 65_536, T: 3}
	if _, err := CreatePasteKey(Protection{Mode: ModeKeyPassphrase, Key: NewMasterKey([KeyLen]byte{1}), Passphrase: pass, Params: params}, [SaltLen]byte{1}); err != ErrMemory {
		t.Fatalf("64 MiB with 96 MiB available: %v", err)
	}
	if out, err := stretch(pass, make([]byte, SaltLen), ArgonParams{MKiB: ArgonMMinKiB, T: ArgonTMin}); err != nil || len(out) != KeyLen {
		t.Fatalf("32 MiB with 96 MiB available: %v", err)
	}
	withMeminfo(t, "garbage")
	if !affordable(ArgonMMaxKiB) {
		t.Fatal("an unreadable meminfo must not block")
	}
}

func TestRandomValuesAreFreshAndNonZero(t *testing.T) {
	seen := map[string]bool{}
	for range 64 {
		key, err := RandomMasterKey()
		if err != nil {
			t.Fatal(err)
		}
		salt, _ := RandomPasteSalt()
		r, _ := NewEnvelopeRandom()
		nonce, _ := RandomCommentNonce()
		for _, part := range [][]byte{key.b[:], salt[:], r.EnvelopeSalt[:], r.NoncePrefix[:], nonce[:]} {
			if isZero(part) || seen[string(part)] {
				t.Fatal("random value repeated or zero")
			}
			seen[string(part)] = true
		}
	}
}

func TestErrorsNeverCarryData(t *testing.T) {
	all := []*Error{ErrTooLarge, ErrTruncated, ErrMagic, ErrVersion, ErrKind, ErrMode, ErrKDF, ErrChain, ErrRandom, ErrSize, ErrField,
		ErrTrailing, ErrEncoding, ErrDecrypt, ErrHistory, ErrContent, ErrTitle, ErrSyntax, ErrExpiry, ErrComment, ErrPassphrase,
		ErrPassphraseShort, ErrParams, ErrLink, ErrKeyMissing, ErrPassphraseRequired, ErrMemory, ErrExpired, ErrEntropy}
	publics := map[string]bool{"failed": true, "no_key": true, "bad_link": true, "need_passphrase": true, "bad_input": true, "no_memory": true, "expired": true, "unavailable": true}
	codes := map[string]bool{}
	for _, e := range all {
		if !publics[e.Public()] || codes[e.Code()] || !utf8.ValidString(e.Error()) || e.Error() == "" {
			t.Fatalf("error %s", e.Code())
		}
		codes[e.Code()] = true
	}
	for _, e := range all {
		if e.Public() == "failed" && e.Error() != failedText {
			t.Fatalf("%s distinguishes a failure", e.Code())
		}
	}
}

func TestSealNewAndNextVerifyTheirOwnOutput(t *testing.T) {
	pass, _ := NewPassphrase("a long enough passphrase for tests")
	for _, c := range []struct {
		mode   Mode
		pass   *Passphrase
		params ArgonParams
	}{
		{ModeKey, nil, ArgonParams{}},
		{ModeKeyPassphrase, pass, ArgonParams{MKiB: ArgonMMinKiB, T: ArgonTMin}},
		{ModePassphrase, pass, ArgonParams{MKiB: PassphraseOnlyMMinKiB, T: PassphraseOnlyTMin}},
	} {
		in := PasteInput{Content: "first", Title: "t", Syntax: "go", ExpiresAt: now + 60}
		sealed, err := SealNew(c.mode, c.pass, c.params, in, now)
		if err != nil {
			t.Fatalf("%v: %v", c.mode, err)
		}
		fragment, err := ParseFragment(sealed.Fragment)
		if err != nil {
			t.Fatal(err)
		}
		key, opened, raw, err := OpenWithKey(sealed.Armored, fragment, c.pass, now)
		if err != nil || opened.Content != "first" || opened.ID != sealed.EnvelopeID {
			t.Fatalf("%v: reopen: %v", c.mode, err)
		}
		next, err := SealNext(key, raw, PasteInput{Content: "second", Syntax: "text"}, now)
		if err != nil {
			t.Fatalf("%v: next: %v", c.mode, err)
		}
		_, again, _, err := OpenWithKey(next.Armored, fragment, c.pass, now)
		if err != nil || again.Content != "second" || again.Revision != 1 || again.Parent != sealed.EnvelopeID {
			t.Fatalf("%v: next reopen: %v", c.mode, err)
		}
		if needs, err := NeedsPassphrase(sealed.Armored); err != nil || needs != (c.mode != ModeKey) {
			t.Fatalf("%v: needs passphrase: %v", c.mode, err)
		}
	}
	if _, err := SealNew(ModeKey, nil, ArgonParams{}, PasteInput{Content: strings.Repeat("a", SiteContentMaxBytes+1), Syntax: "text"}, now); err != ErrContent {
		t.Fatalf("site limit: %v", err)
	}
	if _, err := SealNew(ModeKey, nil, ArgonParams{}, PasteInput{Content: strings.Repeat("a", SiteContentMaxBytes), Syntax: "text"}, now); err != nil {
		t.Fatalf("largest site content: %v", err)
	}
}
