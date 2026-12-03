package seal

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"strings"
	"testing"
	"unicode/utf8"

	"golang.org/x/crypto/chacha20poly1305"
)

func label(s string) []byte {
	h := sha256.Sum256([]byte(s))
	return h[:]
}

var (
	dek     = label("dek")
	nonce   = label("nonce")[:NonceSize]
	binding = Binding{Table: "tg.ops", Column: "payload", Row: "42", Version: 0}
)

func TestPadme(t *testing.T) {
	cases := map[int]int{0: 0, 1: 1, 2: 2, 3: 3, 7: 7, 8: 8, 9: 10, 64: 64, 65: 72, 68: 72, 100: 104, 1000: 1024, 4096: 4096, 4097: 4352,
		1 << 20: 1 << 20, 1<<20 + 1: 1<<20 + 1<<15}
	for in, want := range cases {
		if got := Padme(in); got != want {
			t.Errorf("Padme(%d) = %d, want %d", in, got, want)
		}
	}
	for n := 2; n < 70000; n++ {
		p := Padme(n)
		if p < n || Padme(p) != p || float64(p-n)/float64(n) > 0.125 {
			t.Fatalf("Padme(%d) = %d is not a fixed point or overshoots", n, p)
		}
	}
}

func TestRoundTripEveryPurpose(t *testing.T) {
	for _, p := range Purposes {
		for _, n := range []int{0, 1, 8, 59, 60, 61, 64, 65, p.Limit} {
			if n > p.Limit {
				continue
			}
			data := bytes.Repeat([]byte("a"), n)
			out, err := Seal(dek, p, binding, data)
			if err != nil {
				t.Fatalf("%s/%d: seal: %v", p.Label, n, err)
			}
			if want := HeaderSize + recordSize(p, n) + TagSize; len(out) != want {
				t.Fatalf("%s/%d: length %d, want %d", p.Label, n, len(out), want)
			}
			got, err := Open(dek, p, binding, out)
			if err != nil || !bytes.Equal(got, data) {
				t.Fatalf("%s/%d: open: %v", p.Label, n, err)
			}
			if id, ok := PurposeOf(out); !ok || id != p.ID {
				t.Fatalf("%s: PurposeOf = %x", p.Label, id)
			}
		}
	}
}

func TestPaddingHidesShortLengths(t *testing.T) {
	a, _ := SealWithNonce(dek, OpPayload, binding, []byte("x"), nonce)
	b, _ := SealWithNonce(dek, OpPayload, binding, []byte(strings.Repeat("y", 60)), nonce)
	if len(a) != len(b) || len(a) != HeaderSize+64+TagSize {
		t.Fatalf("short records must share one size: %d %d", len(a), len(b))
	}
	c, _ := SealWithNonce(dek, OpPayload, binding, []byte(strings.Repeat("z", 61)), nonce)
	if len(c) != HeaderSize+72+TagSize {
		t.Fatalf("61 data bytes must pad to 72: %d", len(c))
	}
	e, _ := SealWithNonce(dek, TgUserID, binding, UserIDRecord(7), nonce)
	if len(e) != HeaderSize+12+TagSize {
		t.Fatalf("exact purposes are not padded: %d", len(e))
	}
}

func TestNoncesAreFresh(t *testing.T) {
	a, _ := Seal(dek, OpPayload, binding, []byte("same"))
	b, _ := Seal(dek, OpPayload, binding, []byte("same"))
	if bytes.Equal(a, b) || bytes.Equal(a[7:HeaderSize], b[7:HeaderSize]) {
		t.Fatal("two seals of one input must differ")
	}
}

func TestEveryBindingComponentIsAuthenticated(t *testing.T) {
	out, err := SealWithNonce(dek, OpPayload, binding, []byte(`{"method":"sendMessage"}`), nonce)
	if err != nil {
		t.Fatal(err)
	}
	variants := []Binding{
		{Table: "tg.updates", Column: binding.Column, Row: binding.Row},
		{Table: binding.Table, Column: "payload_sealed", Row: binding.Row},
		{Table: binding.Table, Column: binding.Column, Row: "43"},
		{Table: binding.Table, Column: binding.Column, Row: binding.Row, Version: 1},
		{Table: "tg.ops" + "payload", Column: "", Row: binding.Row},
		{Table: "tg.op", Column: "spayload", Row: binding.Row},
	}
	for i, v := range variants {
		if _, err := Open(dek, OpPayload, v, out); !errors.Is(err, ErrAuth) {
			t.Errorf("variant %d opened", i)
		}
	}
	if _, err := Open(label("other"), OpPayload, binding, out); !errors.Is(err, ErrAuth) {
		t.Error("another key opened the record")
	}
	if _, err := Open(dek, UpdatePayload, binding, out); !errors.Is(err, ErrAuth) {
		t.Error("another purpose opened the record")
	}
	other := OpPayload
	other.Label = "op_payload2"
	if _, err := Open(dek, other, binding, out); !errors.Is(err, ErrAuth) {
		t.Error("another purpose label opened the record")
	}
	for i := range out {
		for _, bit := range []byte{0x01, 0x80} {
			c := bytes.Clone(out)
			c[i] ^= bit
			if _, err := Open(dek, OpPayload, binding, c); !errors.Is(err, ErrAuth) {
				t.Fatalf("flipping bit %x of byte %d was not detected", bit, i)
			}
		}
	}
	if _, err := Open(dek, OpPayload, binding, out[:len(out)-1]); !errors.Is(err, ErrAuth) {
		t.Error("truncated record opened")
	}
	if _, err := Open(dek, OpPayload, binding, append(bytes.Clone(out), 0)); !errors.Is(err, ErrAuth) {
		t.Error("extended record opened")
	}
}

func forge(t *testing.T, p Purpose, record []byte) []byte {
	t.Helper()
	key, err := PurposeKey(dek, p)
	if err != nil {
		t.Fatal(err)
	}
	header := append([]byte(MagicSealed), Version, byte(p.ID>>8), byte(p.ID))
	header = append(header, nonce...)
	return sealRaw(t, key, header, record)
}

func sealRaw(t *testing.T, key, header, record []byte) []byte {
	t.Helper()
	aead, err := chacha20poly1305.NewX(key)
	if err != nil {
		t.Fatal(err)
	}
	return aead.Seal(bytes.Clone(header), header[7:HeaderSize], record, aad(header, binding))
}

func TestOpenChecksTheRecordAfterAuthentication(t *testing.T) {
	bad := make([]byte, 64)
	binary.BigEndian.PutUint32(bad, 3)
	copy(bad[4:], "abc")
	bad[40] = 1
	if _, err := Open(dek, OpPayload, binding, forge(t, OpPayload, bad)); !errors.Is(err, ErrAuth) {
		t.Error("non-zero padding accepted")
	}
	long := make([]byte, 64)
	binary.BigEndian.PutUint32(long, 61)
	if _, err := Open(dek, OpPayload, binding, forge(t, OpPayload, long)); !errors.Is(err, ErrAuth) {
		t.Error("length beyond the record accepted")
	}
	wrongSize := make([]byte, 72)
	binary.BigEndian.PutUint32(wrongSize, 3)
	if _, err := Open(dek, OpPayload, binding, forge(t, OpPayload, wrongSize)); !errors.Is(err, ErrAuth) {
		t.Error("a record padded to the wrong size accepted")
	}
	invalid := make([]byte, 64)
	binary.BigEndian.PutUint32(invalid, 2)
	invalid[4], invalid[5] = 0xff, 0xfe
	if _, err := Open(dek, OpPayload, binding, forge(t, OpPayload, invalid)); !errors.Is(err, ErrAuth) {
		t.Error("invalid UTF-8 accepted in a text purpose")
	}
	good := make([]byte, 64)
	binary.BigEndian.PutUint32(good, 3)
	copy(good[4:], "abc")
	if got, err := Open(dek, OpPayload, binding, forge(t, OpPayload, good)); err != nil || string(got) != "abc" {
		t.Errorf("a valid forged record must open: %v", err)
	}
}

func TestSealRefusesBadInput(t *testing.T) {
	if _, err := Seal(make([]byte, 32), OpPayload, binding, []byte("x")); !errors.Is(err, ErrInput) {
		t.Error("all-zero key accepted")
	}
	if _, err := Seal(dek[:16], OpPayload, binding, []byte("x")); !errors.Is(err, ErrInput) {
		t.Error("short key accepted")
	}
	if _, err := SealWithNonce(dek, OpPayload, binding, []byte("x"), make([]byte, NonceSize)); !errors.Is(err, ErrInput) {
		t.Error("all-zero nonce accepted")
	}
	if _, err := Seal(dek, OpPayload, binding, []byte{0xff}); !errors.Is(err, ErrInput) {
		t.Error("invalid UTF-8 sealed")
	}
	if _, err := Seal(dek, TgUsername, binding, []byte(strings.Repeat("a", 129))); !errors.Is(err, ErrInput) {
		t.Error("data beyond the column limit sealed")
	}
	if _, err := Seal(dek, OpPayload, Binding{Table: "tg.ops", Column: "payload"}, []byte("x")); !errors.Is(err, ErrInput) {
		t.Error("an empty row id accepted")
	}
	zero, _ := SealWithNonce(dek, OpPayload, binding, []byte("x"), nonce)
	copy(zero[7:HeaderSize], make([]byte, NonceSize))
	if _, err := Open(dek, OpPayload, binding, zero); !errors.Is(err, ErrAuth) {
		t.Error("all-zero nonce opened")
	}
}

func TestWrappedGeneration(t *testing.T) {
	w := append([]byte(MagicWrapped), Version, 0, 0, 0, 7)
	w = append(w, label("n")[:NonceSize]...)
	w = append(w, make([]byte, KeySize+TagSize)...)
	if g, err := WrappedGeneration(w); err != nil || g != 7 {
		t.Fatalf("generation %d %v", g, err)
	}
	for i, bad := range [][]byte{w[:80], append(bytes.Clone(w), 0), append([]byte("DXW2"), w[4:]...),
		append(append([]byte(MagicWrapped), 2), w[5:]...), append(append(append([]byte(MagicWrapped), Version), 0, 0, 0, 0), w[9:]...)} {
		if _, err := WrappedGeneration(bad); err == nil {
			t.Errorf("case %d accepted", i)
		}
	}
	zeroNonce := bytes.Clone(w)
	copy(zeroNonce[9:33], make([]byte, NonceSize))
	if _, err := WrappedGeneration(zeroNonce); err == nil {
		t.Error("all-zero nonce accepted")
	}
}

func TestTags(t *testing.T) {
	a, err := NewTagger(label("tg.ids"))
	if err != nil {
		t.Fatal(err)
	}
	b, _ := NewTagger(label("tg.ids-other"))
	if !bytes.Equal(a.User(42), a.Clone().User(42)) || bytes.Equal(a.User(42), a.User(43)) || bytes.Equal(a.User(42), b.User(42)) {
		t.Fatal("user tags must be deterministic per key and differ per id and key")
	}
	if len(a.User(42)) != 32 || bytes.Equal(a.User(42), a.Rendered(string(UserIDRecord(42)))) {
		t.Fatal("tags of different labels must differ")
	}
	if !bytes.Equal(a.Username("Doxland_Bot"), a.Username("doxland_bot")) {
		t.Fatal("username tags ignore case")
	}
	c := a.Clone()
	a.Wipe()
	if bytes.Equal(c.User(1), a.User(1)) {
		t.Fatal("a wiped tagger must not share key memory with its clones")
	}
	if _, err := NewTagger(make([]byte, 32)); err == nil {
		t.Fatal("all-zero purpose key accepted")
	}
	id, ok := UserIDFromRecord(UserIDRecord(1234567890))
	if !ok || id != 1234567890 {
		t.Fatal("user id record round trip")
	}
	if _, ok := UserIDFromRecord(UserIDRecord(0)); ok {
		t.Fatal("zero user id accepted")
	}
}

func FuzzOpenSealed(f *testing.F) {
	out, _ := SealWithNonce(dek, OpPayload, binding, []byte(`{"a":1}`), nonce)
	f.Add(out)
	f.Add([]byte("DXS1"))
	f.Fuzz(func(t *testing.T, b []byte) {
		got, err := Open(dek, OpPayload, binding, b)
		if err == nil && (!utf8.Valid(got) || len(got) > OpPayload.Limit) {
			t.Fatal("opened an invalid record")
		}
		if err != nil && !errors.Is(err, ErrAuth) {
			t.Fatalf("unexpected error class %v", err)
		}
	})
}
