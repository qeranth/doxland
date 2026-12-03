package address

import (
	"encoding/base64"
	"encoding/hex"
	"strings"
	"testing"
	"time"

	"doxland/pay/internal/base58"
	"doxland/pay/internal/bech32"
)

func TestEIP55(t *testing.T) {
	valid := []string{
		"0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
		"0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
		"0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
		"0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
	}
	for _, a := range valid {
		got, err := ParseEVM(a)
		if err != nil || got != a {
			t.Errorf("%s: %s %v", a, got, err)
		}
		if Matching("ethereum", got) != strings.ToLower(a) {
			t.Error("matching form")
		}
		if EVMFromBytes(mustHex(t, strings.ToLower(a[2:]))) != a {
			t.Error("from bytes")
		}
	}
	invalid := []string{
		strings.ToLower(valid[0]), "0x" + strings.ToUpper(valid[0][2:]),
		"0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeD", "5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed00",
		"0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAe", "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAedd",
		"0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeg",
	}
	for _, a := range invalid {
		if _, err := ParseEVM(a); err == nil {
			t.Errorf("%s accepted", a)
		}
	}
}

func mustHex(t *testing.T, s string) []byte {
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestTron(t *testing.T) {
	a := "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"
	if _, err := ParseTron(a); err != nil {
		t.Fatal(err)
	}
	h, err := TronHex(a)
	if err != nil || h != "41a614f803b6fd780986a42c78ec9c7f77e6ded13c" {
		t.Fatalf("hex %s %v", h, err)
	}
	back, err := TronFromHex(h)
	if err != nil || back != a {
		t.Fatal("from hex")
	}
	wrongVersion := base58.CheckEncode(append([]byte{0x42}, mustHex(t, h[2:])...))
	for _, bad := range []string{"TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6u", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6", wrongVersion, "0x" + h[2:]} {
		if _, err := ParseTron(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}

func TestSolana(t *testing.T) {
	for _, a := range []string{"EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", "11111111111111111111111111111111"} {
		if _, err := ParseSolana(a); err != nil {
			t.Errorf("%s: %v", a, err)
		}
	}
	for _, bad := range []string{"EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1vv", "0PjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", "1111111111111111111111111111111"} {
		if _, err := ParseSolana(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}

func TestTON(t *testing.T) {
	friendly := "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs"
	raw, err := ParseTON(friendly)
	if err != nil || raw != "0:b113a994b5024a16719f69139328eb759596c38a25f59028b146fecdc3621dfe" {
		t.Fatalf("raw %s %v", raw, err)
	}
	nb, err := TONFriendly(raw, false)
	if err != nil || !strings.HasPrefix(nb, "UQ") || len(nb) != 48 {
		t.Fatalf("non-bounceable %s", nb)
	}
	b, _ := TONFriendly(raw, true)
	if b != friendly {
		t.Fatalf("bounceable %s", b)
	}
	for _, form := range []string{nb, friendly, strings.ToUpper(raw[:2]) + strings.ToUpper(raw[2:]), strings.NewReplacer("-", "+", "_", "/").Replace(friendly)} {
		got, err := ParseTON(form)
		if err != nil || got != raw {
			t.Errorf("%s -> %s %v", form, got, err)
		}
	}
	tampered := []byte(friendly)
	tampered[10] = 'A'
	testnet := mustFriendly(t, raw, 0x91)
	masterchain := "-1:" + raw[2:]
	wc1 := mustFriendlyWC(t, raw, 1)
	for _, bad := range []string{string(tampered), testnet, masterchain, wc1, "0:" + raw[3:], friendly[:47]} {
		if _, err := ParseTON(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
	if Display("ton", raw) != nb {
		t.Error("display form is not non-bounceable")
	}
}

func mustFriendly(t *testing.T, raw string, tag byte) string {
	f, _ := TONFriendly(raw, true)
	b := decodeFriendly(t, f)
	b[0] = tag
	return reencode(b)
}

func mustFriendlyWC(t *testing.T, raw string, wc byte) string {
	f, _ := TONFriendly(raw, true)
	b := decodeFriendly(t, f)
	b[1] = wc
	return reencode(b)
}

func decodeFriendly(t *testing.T, f string) []byte {
	b, err := hexFromB64(f)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestBIP173(t *testing.T) {
	v, program, err := bech32.DecodeSegwit("bc", "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4")
	if err != nil || v != 0 || hex.EncodeToString(program) != "751e76e8199196d454941c45d1b3a323f1433bd6" {
		t.Fatalf("p2wpkh vector %x %v", program, err)
	}
	if _, _, err := bech32.DecodeSegwit("tb", "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7"); err != nil {
		t.Fatalf("p2wsh vector %v", err)
	}
	enc, _ := bech32.EncodeSegwit("bc", 0, program)
	if enc != "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4" {
		t.Fatalf("encode %s", enc)
	}
	for _, bad := range []string{
		"tc1qw508d6qejxtdg4y5r3zarvary0c5xw7kg3g4ty",
		"bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5",
		"BC13W508D6QEJXTDG4Y5R3ZARVARY0C5XW7KN40WF2",
		"bc1rw5uspcuh",
		"bc10w508d6qejxtdg4y5r3zarvary0c5xw7kw508d6qejxtdg4y5r3zarvary0c5xw7kw5rljs90",
		"BC1QR508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4",
		"tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sL5k7",
		"bc1zw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
		"bc1gmk9yu",
	} {
		hrp := "bc"
		if strings.HasPrefix(strings.ToLower(bad), "tb") {
			hrp = "tb"
		}
		if _, _, err := bech32.DecodeSegwit(hrp, bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
	if _, err := ParseUTXO("bitcoin", "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4"); err == nil {
		t.Error("uppercase stored form accepted")
	}
	if _, err := ParseUTXO("litecoin", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"); err == nil {
		t.Error("bitcoin address accepted for litecoin")
	}
}

func TestFingerprintAndMAC(t *testing.T) {
	fp := Fingerprint("address", "tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t")
	if fp != Fingerprint("address", "tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t") || len(fp) != 19 {
		t.Fatal("unstable fingerprint")
	}
	if fp != "90AZ-YEX0-VRBW-6XFQ" {
		t.Fatalf("pinned fingerprint changed: %s", fp)
	}
	if Fingerprint("xpub", "tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t") == fp {
		t.Fatal("kind not bound")
	}
	at := time.Date(2026, 11, 3, 10, 0, 0, 123456000, time.UTC)
	key := make([]byte, 32)
	m1 := RowMAC(key, "receiving_addresses", "id", "tron", "T", "active", &at)
	if string(m1) == string(RowMAC(key, "receiving_addresses", "id", "tron", "T", "retired", &at)) {
		t.Fatal("state not bound")
	}
	if string(m1) == string(RowMAC(key, "receiving_addresses", "id", "tron", "T", "active", nil)) {
		t.Fatal("activation not bound")
	}
}

func TestTxIDs(t *testing.T) {
	h := strings.Repeat("ab", 32)
	if v, err := ParseTxID("ethereum", "0x"+strings.ToUpper(h)); err != nil || v != "0x"+h {
		t.Error("evm")
	}
	if _, err := ParseTxID("tron", strings.ToUpper(h)); err == nil {
		t.Error("uppercase tron accepted")
	}
	if _, err := ParseTxID("solana", base58.Encode(make([]byte, 63))); err == nil {
		t.Error("63-byte signature accepted")
	}
	sig := base58.Encode(append([]byte{1}, make([]byte, 63)...))
	if _, err := ParseTxID("solana", sig); err != nil {
		t.Error("solana signature refused")
	}
	if v, err := ParseTxID("ton", hexToB64URL(t, h)); err != nil || v != h {
		t.Errorf("ton base64 %s %v", v, err)
	}
	if _, err := ParseTxID("bitcoin", h[:62]); err == nil {
		t.Error("short txid accepted")
	}
}

func hexFromB64(f string) ([]byte, error) {
	return base64.RawURLEncoding.DecodeString(f)
}

func reencode(b []byte) string {
	return base64.RawURLEncoding.EncodeToString(b)
}

func hexToB64URL(t *testing.T, h string) string {
	return base64.URLEncoding.EncodeToString(mustHex(t, h))
}
