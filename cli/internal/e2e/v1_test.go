package e2e

import (
	"crypto/aes"
	"crypto/cipher"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type v1Vectors struct {
	Vectors []struct {
		Name           string  `json:"name"`
		FragmentKeyHex string  `json:"fragment_key_hex"`
		Fragment       string  `json:"fragment"`
		Passphrase     *string `json:"passphrase"`
		AESKeyHex      string  `json:"aes_key_hex"`
		AAD            string  `json:"aad"`
		IVHex          string  `json:"iv_hex"`
		Plaintext      string  `json:"plaintext"`
		Envelope       string  `json:"envelope"`
	} `json:"vectors"`
}

type v1Fixture struct {
	Producer string `json:"producer"`
	Cases    []struct {
		Name       string  `json:"name"`
		Key        string  `json:"key"`
		Passphrase *string `json:"passphrase"`
		Plaintext  string  `json:"plaintext"`
		Envelope   string  `json:"envelope"`
	} `json:"cases"`
}

func loadV1(t *testing.T) v1Vectors {
	t.Helper()
	var v v1Vectors
	readVectors(t, "e2e.json", &v)
	if len(v.Vectors) != 3 {
		t.Fatalf("expected 3 v1 vectors, got %d", len(v.Vectors))
	}
	return v
}

func v1Key(t *testing.T, fragment string) *MasterKey {
	t.Helper()
	f, err := ParseFragment(fragment)
	if err != nil || f.Kind != SecretV1 {
		t.Fatalf("v1 fragment %q: %v", fragment, err)
	}
	return f.Key
}

func TestV1VectorsOpen(t *testing.T) {
	for _, v := range loadV1(t).Vectors {
		key := v1Key(t, v.Fragment)
		if hexOf(key.b[:]) != v.FragmentKeyHex {
			t.Fatalf("%s: key bytes differ", v.Name)
		}
		got, err := OpenV1(v.Envelope, key, passphraseOf(t, v.Passphrase))
		if err != nil || got != v.Plaintext {
			t.Fatalf("%s: %v", v.Name, err)
		}
		needs, err := V1NeedsPassphrase(v.Envelope)
		if err != nil || needs != (v.Passphrase != nil) {
			t.Fatalf("%s: passphrase detection: %v", v.Name, err)
		}
	}
}

func TestV1FixturesFromBrowserAndOldCLIOpen(t *testing.T) {
	for name, producer := range map[string]string{"browser-envelopes.json": "typescript", "cli-envelopes.json": "go"} {
		data, err := os.ReadFile(filepath.Join("testdata", name))
		if err != nil {
			t.Fatal(err)
		}
		var f v1Fixture
		if err := json.Unmarshal(data, &f); err != nil || f.Producer != producer || len(f.Cases) == 0 {
			t.Fatalf("%s: unexpected fixture: %v", name, err)
		}
		for _, c := range f.Cases {
			key, err := ParseMasterKey(c.Key)
			if err != nil {
				t.Fatal(err)
			}
			got, err := OpenV1(c.Envelope, key, passphraseOf(t, c.Passphrase))
			if err != nil || got != c.Plaintext {
				t.Fatalf("%s/%s: %v", name, c.Name, err)
			}
		}
	}
}

func TestV1WrongSecretsAndTampering(t *testing.T) {
	vs := loadV1(t).Vectors
	plain, protected := vs[0], vs[1]
	key := v1Key(t, protected.Fragment)
	if _, err := OpenV1(protected.Envelope, key, nil); err != ErrPassphraseRequired {
		t.Fatalf("missing passphrase: %v", err)
	}
	wrong, _ := NewPassphrase("correct horse battery stapler")
	if _, err := OpenV1(protected.Envelope, key, wrong); err != ErrDecrypt {
		t.Fatalf("wrong passphrase: %v", err)
	}
	if _, err := OpenV1(plain.Envelope, key, nil); err != ErrDecrypt {
		t.Fatalf("wrong key: %v", err)
	}
	downgraded := strings.Replace(protected.Envelope, KDFPBKDF2, KDFNone, 1)
	if _, err := OpenV1(downgraded, key, nil); err != ErrDecrypt {
		t.Fatalf("kdf downgrade: %v", err)
	}
	env, err := parseV1(plain.Envelope)
	if err != nil {
		t.Fatal(err)
	}
	plainKey := v1Key(t, plain.Fragment)
	for bit := range len(env.ct) * 8 {
		flipped := *env
		flipped.ct = append([]byte(nil), env.ct...)
		flipped.ct[bit/8] ^= 1 << (bit % 8)
		text := `{"v":1,"kdf":"none","salt":"` + encode(env.salt) + `","iv":"` + encode(env.iv[:]) + `","ct":"` + encode(flipped.ct) + `"}`
		if _, err := OpenV1(text, plainKey, nil); err != ErrDecrypt {
			t.Fatalf("bit %d: %v", bit, err)
		}
	}
}

func TestV1InvalidUTF8PlaintextFails(t *testing.T) {
	v := loadV1(t).Vectors[0]
	env, err := parseV1(v.Envelope)
	if err != nil {
		t.Fatal(err)
	}
	block, err := aes.NewCipher(unhex(t, v.AESKeyHex))
	if err != nil {
		t.Fatal(err)
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		t.Fatal(err)
	}
	forged := gcm.Seal(nil, env.iv[:], []byte{0xff, 0xfe, 0x41}, []byte(v.AAD))
	text := `{"v":1,"kdf":"none","salt":"` + encode(env.salt) + `","iv":"` + encode(env.iv[:]) + `","ct":"` + encode(forged) + `"}`
	if _, err := OpenV1(text, v1Key(t, v.Fragment), nil); err != ErrDecrypt {
		t.Fatalf("invalid UTF-8 plaintext: %v", err)
	}
}

func TestV1ParsingIsCanonical(t *testing.T) {
	good := `{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}`
	if err := ValidateV1(good); err != nil {
		t.Fatal(err)
	}
	cases := []struct {
		text string
		want error
	}{
		{strings.Replace(good, `"v":1`, `"v":2`, 1), ErrMagic},
		{strings.Replace(good, `{"v":1,`, `{ "v":1,`, 1), ErrMagic},
		{strings.Replace(good, "none", "scrypt", 1), ErrKDF},
		{strings.Replace(good, `,"salt"`, `, "salt"`, 1), ErrField},
		{strings.Replace(good, `"ct":"AAAAAAAAAAAAAAAAAAAAAA"`, `"ct":"AAAA"`, 1), ErrSize},
		{strings.Replace(good, `AAAAAAAAAAAAAAAAAAAAAA","iv`, `AAAAAAAAAAAAAAAAAAAAAB","iv`, 1), ErrEncoding},
		{strings.Replace(good, `AAAAAAAAAAAAAAAAAAAAAA","iv`, `AAAAAAAAAAAAAAAAAAAAA","iv`, 1), ErrField},
		{strings.Replace(good, `"salt":"AAAAAAAAAAAAAAAAAAAAAA"`, `"salt":"AAAA"`, 1), ErrField},
		{`{"v":1,"kdf":"none","salt":"AAAA`, ErrTruncated},
		{`{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAA`, ErrTruncated},
		{strings.Replace(good, `"salt":"AAAAAAAAAAAAAAAAAAAAAA"`, "\"salt\":\"AAAAAAAAAAAAAAAAAAAAA\u00e9\"", 1), ErrTruncated},
		{strings.Replace(good, `"ct":"AAAAAAAAAAAAAAAAAAAAAA"`, `"ct":"AAAAAAAAAAAAAAAAAAAAAA="`, 1), ErrEncoding},
		{strings.Replace(good, `"ct":"AAAAAAAAAAAAAAAAAAAAAA"`, "\"ct\":\"AAAAAAAAAAA\nAAAAAAAAAAA\"", 1), ErrEncoding},
		{good + " ", ErrField},
		{strings.Replace(good, `"}`, `","x":"y"}`, 1), ErrEncoding},
		{"{" + strings.Repeat("A", V1EnvelopeMaxBytes), ErrTooLarge},
		{"", ErrMagic},
	}
	for _, c := range cases {
		if err := ValidateV1(c.text); err != c.want {
			t.Errorf("%q: %v, want %v", c.text[:min(len(c.text), 60)], Code(err), Code(c.want))
		}
	}
}

func TestDispatchNeverCrossesVersions(t *testing.T) {
	s := load(t)
	v := loadV1(t).Vectors[0]
	v2link, err := ParseFragment(s.cases["key_one_byte"].Fragment)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := OpenText(v.Envelope, v2link, nil, 0); err != ErrDecrypt {
		t.Fatalf("v1 text with a v2 link: %v", err)
	}
	v1link, err := ParseFragment(v.Fragment)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := OpenText(Armor(s.envelopes["key_one_byte"]), v1link, nil, 0); err != ErrDecrypt {
		t.Fatalf("v2 text with a v1 link: %v", err)
	}
	if _, err := OpenText(v.Envelope, &Fragment{}, nil, 0); err != ErrKeyMissing {
		t.Fatalf("v1 text without a key: %v", err)
	}
}
