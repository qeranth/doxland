package seal_test

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"testing"

	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/testkit"
)

type vectors struct {
	Constants struct {
		Purposes []struct {
			ID     uint16 `json:"id"`
			Label  string `json:"label"`
			Pad    string `json:"pad"`
			Text   bool   `json:"text"`
			MaxLen int    `json:"max_len"`
			Domain int    `json:"domain"`
		} `json:"purposes"`
	} `json:"constants"`
	DXS1 []struct {
		Case    string `json:"case"`
		Purpose uint16 `json:"purpose"`
		Label   string `json:"label"`
		Key     string `json:"key"`
		KP      string `json:"k_p"`
		Nonce   string `json:"nonce"`
		Table   string `json:"table"`
		Column  string `json:"column"`
		Row     string `json:"row"`
		Version uint32 `json:"version"`
		Data    string `json:"data"`
		Record  string `json:"record"`
		AAD     string `json:"aad"`
		Sealed  string `json:"sealed"`
		DataLen int    `json:"data_len"`
		Rule    string `json:"data_rule"`
		Len     int    `json:"sealed_len"`
		SHA256  string `json:"sealed_sha256"`
	} `json:"dxs1"`
	DXW1 []struct {
		Name       string `json:"name"`
		KEK        string `json:"kek"`
		DEK        string `json:"dek"`
		Domain     byte   `json:"domain"`
		Ref        string `json:"ref"`
		Generation uint32 `json:"generation"`
		Nonce      string `json:"nonce"`
		Wrapped    string `json:"wrapped"`
	} `json:"dxw1"`
	Negative []struct {
		Case    string `json:"case"`
		Format  string `json:"format"`
		Error   string `json:"error"`
		Purpose uint16 `json:"purpose"`
		Key     string `json:"key"`
		Table   string `json:"table"`
		Column  string `json:"column"`
		Row     string `json:"row"`
		Version uint32 `json:"version"`
		Sealed  string `json:"sealed"`
		KEK     string `json:"kek"`
		Domain  byte   `json:"domain"`
		Ref     string `json:"ref"`
		Wrapped string `json:"wrapped"`
	} `json:"negative"`
	Tags struct {
		Keys         map[string]string `json:"keys"`
		TelegramUser []struct {
			ID  int64  `json:"tg_user_id"`
			Tag string `json:"tag"`
		} `json:"telegram_user"`
		Rendered []struct {
			Text string `json:"text"`
			Tag  string `json:"tag"`
		} `json:"rendered"`
		Subkeys []struct {
			Label      string `json:"label"`
			Purpose    string `json:"purpose"`
			PurposeKey string `json:"purpose_key"`
			Subkey     string `json:"subkey"`
		} `json:"subkeys"`
	} `json:"tags"`
}

func load(t *testing.T) *vectors {
	t.Helper()
	b, err := os.ReadFile("../../../docs/vectors/storage-v1.json")
	if err != nil {
		t.Fatal(err)
	}
	var v vectors
	if err := json.Unmarshal(b, &v); err != nil {
		t.Fatal(err)
	}
	return &v
}

func unhex(t *testing.T, s string) []byte {
	t.Helper()
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func registry(v *vectors) map[uint16]seal.Purpose {
	out := map[uint16]seal.Purpose{}
	for _, p := range v.Constants.Purposes {
		pad := seal.PadExact
		if p.Pad == "padme" {
			pad = seal.PadPadme
		}
		out[p.ID] = seal.Purpose{ID: p.ID, Label: p.Label, Pad: pad, Text: p.Text, Limit: p.MaxLen}
	}
	return out
}

func TestTelegramPurposesMatchTheRegistry(t *testing.T) {
	v := load(t)
	reg := registry(v)
	for _, p := range seal.Purposes {
		if reg[p.ID] != p {
			t.Errorf("purpose %#x: ours %+v, registry %+v", p.ID, p, reg[p.ID])
		}
	}
	domains := map[uint16]int{}
	for _, p := range v.Constants.Purposes {
		domains[p.ID] = p.Domain
	}
	if domains[seal.UpdatePayload.ID] != int(seal.DomainTgDay) || domains[seal.TgUserID.ID] != int(seal.DomainTgUser) {
		t.Fatal("domains differ from the registry")
	}
}

func TestEveryDXS1VectorReproduces(t *testing.T) {
	v := load(t)
	reg := registry(v)
	ours := 0
	for _, c := range v.DXS1 {
		p, ok := reg[c.Purpose]
		if !ok {
			t.Fatalf("%s: purpose %#x not in the registry", c.Case, c.Purpose)
		}
		key := unhex(t, c.Key)
		b := seal.Binding{Table: c.Table, Column: c.Column, Row: c.Row, Version: c.Version}
		data := unhex(t, c.Data)
		if c.Rule == "i mod 251" {
			data = make([]byte, c.DataLen)
			for i := range data {
				data[i] = byte(i % 251)
			}
		} else if kp, err := seal.PurposeKey(key, p); err != nil || !bytes.Equal(kp, unhex(t, c.KP)) {
			t.Fatalf("%s/%s: K_p differs", c.Label, c.Case)
		}
		sealed, err := seal.SealWithNonce(key, p, b, data, unhex(t, c.Nonce))
		if err != nil {
			t.Fatalf("%s/%s: %v", c.Label, c.Case, err)
		}
		if c.Rule != "" {
			sum := sha256.Sum256(sealed)
			if len(sealed) != c.Len || hex.EncodeToString(sum[:]) != c.SHA256 {
				t.Fatalf("%s/%s: sealed digest differs", c.Label, c.Case)
			}
		} else if !bytes.Equal(sealed, unhex(t, c.Sealed)) {
			t.Fatalf("%s/%s: sealed bytes differ", c.Label, c.Case)
		}
		got, err := seal.Open(key, p, b, sealed)
		if err != nil || !bytes.Equal(got, data) {
			t.Fatalf("%s/%s: open: %v", c.Label, c.Case, err)
		}
		if c.Purpose>>8 == 0x40 || c.Purpose>>8 == 0x41 {
			ours++
		}
	}
	if ours < 5 {
		t.Fatalf("only %d Telegram vectors", ours)
	}
}

func TestEveryNegativeVectorFails(t *testing.T) {
	v := load(t)
	reg := registry(v)
	n := 0
	for _, c := range v.Negative {
		switch c.Format {
		case "dxs1":
			p, ok := reg[c.Purpose]
			if !ok {
				t.Fatalf("%s: unknown purpose", c.Case)
			}
			if _, err := seal.Open(unhex(t, c.Key), p, seal.Binding{Table: c.Table, Column: c.Column, Row: c.Row, Version: c.Version},
				unhex(t, c.Sealed)); !errors.Is(err, seal.ErrAuth) {
				t.Errorf("dxs1 %s opened", c.Case)
			}
			n++
		case "dxw1":
			w := unhex(t, c.Wrapped)
			_, gerr := seal.WrappedGeneration(w)
			if c.Error == "format" && gerr == nil {
				t.Errorf("dxw1 %s parsed", c.Case)
			}
			if gerr == nil {
				if _, err := testkit.Unwrap(unhex(t, c.KEK), c.Domain, c.Ref, w); err == nil {
					t.Errorf("dxw1 %s unwrapped", c.Case)
				}
			}
			n++
		}
	}
	if n < 20 {
		t.Fatalf("only %d negative vectors checked", n)
	}
}

func TestDXW1VectorsReproduce(t *testing.T) {
	v := load(t)
	for _, c := range v.DXW1 {
		kek, dek := unhex(t, c.KEK), unhex(t, c.DEK)
		w := testkit.Wrap(kek, c.Generation, c.Domain, c.Ref, dek, unhex(t, c.Nonce))
		if !bytes.Equal(w, unhex(t, c.Wrapped)) {
			t.Fatalf("%s: wrapped bytes differ", c.Name)
		}
		g, err := seal.WrappedGeneration(w)
		if err != nil || g != c.Generation {
			t.Fatalf("%s: generation", c.Name)
		}
		got, err := testkit.Unwrap(kek, c.Domain, c.Ref, w)
		if err != nil || !bytes.Equal(got, dek) {
			t.Fatalf("%s: unwrap", c.Name)
		}
	}
}

func TestTelegramTagVectors(t *testing.T) {
	v := load(t)
	key := unhex(t, v.Tags.Keys["tg.ids"])
	tagger, err := seal.NewTagger(key)
	if err != nil {
		t.Fatal(err)
	}
	if len(v.Tags.TelegramUser) == 0 || len(v.Tags.Rendered) == 0 {
		t.Fatal("no Telegram tag vectors")
	}
	for _, c := range v.Tags.TelegramUser {
		if hex.EncodeToString(tagger.User(c.ID)) != c.Tag {
			t.Errorf("user tag of %d differs", c.ID)
		}
	}
	for _, c := range v.Tags.Rendered {
		if hex.EncodeToString(tagger.Rendered(c.Text)) != c.Tag {
			t.Errorf("rendered tag of %q differs", c.Text)
		}
	}
	for _, c := range v.Tags.Subkeys {
		got, err := seal.Subkey(unhex(t, c.PurposeKey), c.Purpose, c.Label)
		if err != nil || hex.EncodeToString(got) != c.Subkey {
			t.Errorf("subkey %s/%s differs", c.Purpose, c.Label)
		}
	}
}
