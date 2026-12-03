package bip32

import (
	"crypto/hmac"
	"crypto/pbkdf2"
	"crypto/sha512"
	"encoding/binary"
	"encoding/hex"
	"strings"
	"testing"

	"github.com/decred/dcrd/dcrec/secp256k1/v4"
)

const (
	mnemonic   = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
	bip84Zpub  = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs"
	bip84Addr0 = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"
	bip84Addr1 = "bc1qnjg0jd8228aq7egyzacy8cys3knf9xvrerkf9g"
	bip84Pub0  = "0330d54fd0dd420a6e5f8d3624f5f3482cae350f79d5f0753bf5beef9c2d91af3c"
	ltcAddr0   = "ltc1qjmxnz78nmc8nq77wuxh25n2es7rzm5c2rkk4wh"
)

type privNode struct {
	key   secp256k1.ModNScalar
	chain [32]byte
	pub   []byte
	fp    [4]byte
	depth byte
	child uint32
}

func master(t *testing.T) privNode {
	seed, err := pbkdf2.Key(sha512.New, mnemonic, []byte("mnemonic"), 2048, 64)
	if err != nil {
		t.Fatal(err)
	}
	m := hmac.New(sha512.New, []byte("Bitcoin seed"))
	m.Write(seed)
	sum := m.Sum(nil)
	var n privNode
	n.key.SetByteSlice(sum[:32])
	copy(n.chain[:], sum[32:])
	n.pub = pubOf(&n.key)
	return n
}

func pubOf(k *secp256k1.ModNScalar) []byte {
	b := k.Bytes()
	return secp256k1.PrivKeyFromBytes(b[:]).PubKey().SerializeCompressed()
}

func (n privNode) derive(i uint32) privNode {
	m := hmac.New(sha512.New, n.chain[:])
	if i >= hardened {
		kb := n.key.Bytes()
		m.Write([]byte{0})
		m.Write(kb[:])
	} else {
		m.Write(n.pub)
	}
	var idx [4]byte
	binary.BigEndian.PutUint32(idx[:], i)
	m.Write(idx[:])
	sum := m.Sum(nil)
	var il secp256k1.ModNScalar
	il.SetByteSlice(sum[:32])
	var out privNode
	out.key.Add2(&il, &n.key)
	copy(out.chain[:], sum[32:])
	out.pub = pubOf(&out.key)
	copy(out.fp[:], Hash160(n.pub)[:4])
	out.depth = n.depth + 1
	out.child = i
	return out
}

func (n privNode) xpub(version uint32) *ExtendedKey {
	k := &ExtendedKey{Version: version, Depth: n.depth, ParentFP: n.fp, ChildNumber: n.child, ChainCode: n.chain}
	copy(k.PubKey[:], n.pub)
	return k
}

func TestBIP84VectorFromMnemonic(t *testing.T) {
	acct := master(t).derive(hardened + 84).derive(hardened).derive(hardened)
	if got := acct.xpub(0x04B24746).Serialize(); got != bip84Zpub {
		t.Fatalf("account zpub %s", got)
	}
	k, err := Parse("bitcoin", bip84Zpub)
	if err != nil {
		t.Fatal(err)
	}
	d0, err := k.ReceiveAddress("bitcoin", 0)
	if err != nil || d0.Address != bip84Addr0 || d0.Index != 0 {
		t.Fatalf("index 0: %v %v", d0, err)
	}
	d1, err := k.ReceiveAddress("bitcoin", 1)
	if err != nil || d1.Address != bip84Addr1 {
		t.Fatalf("index 1: %v %v", d1, err)
	}
	priv0 := acct.derive(0).derive(0)
	if hex.EncodeToString(priv0.pub) != bip84Pub0 {
		t.Fatalf("private path pubkey %x", priv0.pub)
	}
	r, _ := k.Child(0)
	c0, _ := r.Child(0)
	if hex.EncodeToString(c0.PubKey[:]) != bip84Pub0 {
		t.Fatal("public path pubkey differs")
	}
	for i := uint32(0); i < 25; i++ {
		priv := acct.derive(0).derive(i)
		want, _ := P2WPKH("bitcoin", priv.pub)
		got, err := k.ReceiveAddress("bitcoin", i)
		if err != nil || got.Address != want {
			t.Fatalf("index %d: public %s private %s", i, got.Address, want)
		}
	}
}

func TestLitecoinVector(t *testing.T) {
	acct := master(t).derive(hardened + 84).derive(hardened + 2).derive(hardened)
	for _, v := range []uint32{0x019DA462, 0x01B26EF6, 0x04B24746} {
		s := acct.xpub(v).Serialize()
		k, err := Parse("litecoin", s)
		if err != nil {
			t.Fatalf("version %x: %v", v, err)
		}
		d, err := k.ReceiveAddress("litecoin", 0)
		if err != nil {
			t.Fatal(err)
		}
		want, _ := P2WPKH("litecoin", acct.derive(0).derive(0).pub)
		if d.Address != want || d.Address != ltcAddr0 {
			t.Fatalf("litecoin index 0: %s (private path %s)", d.Address, want)
		}
	}
}

func TestParseRefusals(t *testing.T) {
	acct := master(t).derive(hardened + 84).derive(hardened).derive(hardened)
	cases := map[string]string{
		"testnet vpub":        acct.xpub(0x045F1CF6).Serialize(),
		"testnet tpub":        acct.xpub(0x043587CF).Serialize(),
		"litecoin on bitcoin": acct.xpub(0x019DA462).Serialize(),
		"private version":     acct.xpub(0x04B2430C).Serialize(),
	}
	for name, s := range cases {
		if _, err := Parse("bitcoin", s); err == nil {
			t.Errorf("%s accepted", name)
		}
	}
	shallow := master(t).derive(hardened + 84).derive(hardened)
	if _, err := Parse("bitcoin", shallow.xpub(0x04B24746).Serialize()); err != ErrDepth {
		t.Errorf("depth 2 accepted: %v", err)
	}
	nonHardened := acct.xpub(0x04B24746)
	nonHardened.ChildNumber = 5
	if _, err := Parse("bitcoin", nonHardened.Serialize()); err != ErrDepth {
		t.Errorf("non-hardened account accepted: %v", err)
	}
	badKey := acct.xpub(0x04B24746)
	badKey.PubKey[0] = 0x04
	if _, err := Parse("bitcoin", badKey.Serialize()); err == nil {
		t.Error("uncompressed prefix accepted")
	}
	notOnCurve := acct.xpub(0x04B24746)
	for i := 1; i < 33; i++ {
		notOnCurve.PubKey[i] = 0xff
	}
	if _, err := Parse("bitcoin", notOnCurve.Serialize()); err == nil {
		t.Error("point off the curve accepted")
	}
	tampered := []byte(bip84Zpub)
	tampered[40] = map[bool]byte{true: 'a', false: 'b'}[tampered[40] != 'a']
	if _, err := Parse("bitcoin", string(tampered)); err == nil {
		t.Error("checksum failure accepted")
	}
	if _, err := Parse("dogecoin", bip84Zpub); err == nil {
		t.Error("unknown network accepted")
	}
	if _, err := (&ExtendedKey{}).Child(hardened); err != ErrInvalidChild {
		t.Error("hardened public derivation accepted")
	}
}

func TestScriptForAddress(t *testing.T) {
	s, err := ScriptForAddress("bitcoin", bip84Addr0)
	if err != nil || len(s) != 22 || s[0] != 0 || s[1] != 0x14 {
		t.Fatalf("script %x %v", s, err)
	}
	if _, err := ScriptForAddress("bitcoin", strings.Replace(bip84Addr0, "bc1", "tb1", 1)); err == nil {
		t.Fatal("testnet address accepted")
	}
}
