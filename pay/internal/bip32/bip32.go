package bip32

import (
	"crypto/hmac"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/binary"
	"errors"

	"github.com/decred/dcrd/dcrec/secp256k1/v4"
	"golang.org/x/crypto/ripemd160"

	"doxland/pay/internal/base58"
	"doxland/pay/internal/bech32"
)

var (
	ErrInvalid      = errors.New("bip32: invalid extended public key")
	ErrVersion      = errors.New("bip32: version not accepted for the network")
	ErrDepth        = errors.New("bip32: not an account-level key")
	ErrInvalidChild = errors.New("bip32: invalid child")
)

const hardened = uint32(0x80000000)

var versions = map[string][]uint32{
	"bitcoin":  {0x0488B21E, 0x04B24746},
	"litecoin": {0x019DA462, 0x01B26EF6, 0x04B24746},
}

var hrps = map[string]string{"bitcoin": "bc", "litecoin": "ltc"}

type ExtendedKey struct {
	Version     uint32
	Depth       byte
	ParentFP    [4]byte
	ChildNumber uint32
	ChainCode   [32]byte
	PubKey      [33]byte
}

func Parse(network, s string) (*ExtendedKey, error) {
	allowed, ok := versions[network]
	if !ok {
		return nil, ErrVersion
	}
	payload, err := base58.CheckDecode(s)
	if err != nil || len(payload) != 78 {
		return nil, ErrInvalid
	}
	k := &ExtendedKey{
		Version:     binary.BigEndian.Uint32(payload[0:4]),
		Depth:       payload[4],
		ChildNumber: binary.BigEndian.Uint32(payload[9:13]),
	}
	copy(k.ParentFP[:], payload[5:9])
	copy(k.ChainCode[:], payload[13:45])
	copy(k.PubKey[:], payload[45:78])
	accepted := false
	for _, v := range allowed {
		if v == k.Version {
			accepted = true
		}
	}
	if !accepted {
		return nil, ErrVersion
	}
	if k.Depth != 3 || k.ChildNumber < hardened {
		return nil, ErrDepth
	}
	if k.PubKey[0] != 0x02 && k.PubKey[0] != 0x03 {
		return nil, ErrInvalid
	}
	if _, err := secp256k1.ParsePubKey(k.PubKey[:]); err != nil {
		return nil, ErrInvalid
	}
	return k, nil
}

func (k *ExtendedKey) Serialize() string {
	buf := make([]byte, 78)
	binary.BigEndian.PutUint32(buf[0:4], k.Version)
	buf[4] = k.Depth
	copy(buf[5:9], k.ParentFP[:])
	binary.BigEndian.PutUint32(buf[9:13], k.ChildNumber)
	copy(buf[13:45], k.ChainCode[:])
	copy(buf[45:78], k.PubKey[:])
	return base58.CheckEncode(buf)
}

func (k *ExtendedKey) Child(i uint32) (*ExtendedKey, error) {
	if i >= hardened {
		return nil, ErrInvalidChild
	}
	mac := hmac.New(sha512.New, k.ChainCode[:])
	mac.Write(k.PubKey[:])
	var idx [4]byte
	binary.BigEndian.PutUint32(idx[:], i)
	mac.Write(idx[:])
	sum := mac.Sum(nil)
	var il secp256k1.ModNScalar
	if overflow := il.SetByteSlice(sum[:32]); overflow {
		return nil, ErrInvalidChild
	}
	parent, err := secp256k1.ParsePubKey(k.PubKey[:])
	if err != nil {
		return nil, ErrInvalid
	}
	var point, parentJ, result secp256k1.JacobianPoint
	secp256k1.ScalarBaseMultNonConst(&il, &point)
	parent.AsJacobian(&parentJ)
	secp256k1.AddNonConst(&point, &parentJ, &result)
	if (result.X.IsZero() && result.Y.IsZero()) || result.Z.IsZero() {
		return nil, ErrInvalidChild
	}
	result.ToAffine()
	child := secp256k1.NewPublicKey(&result.X, &result.Y)
	out := &ExtendedKey{Version: k.Version, Depth: k.Depth + 1, ChildNumber: i}
	copy(out.ParentFP[:], Hash160(k.PubKey[:])[:4])
	copy(out.ChainCode[:], sum[32:])
	copy(out.PubKey[:], child.SerializeCompressed())
	return out, nil
}

func Hash160(b []byte) []byte {
	s := sha256.Sum256(b)
	r := ripemd160.New()
	r.Write(s[:])
	return r.Sum(nil)
}

func P2WPKH(network string, pubKey []byte) (string, error) {
	hrp, ok := hrps[network]
	if !ok {
		return "", ErrVersion
	}
	return bech32.EncodeSegwit(hrp, 0, Hash160(pubKey))
}

type Derived struct {
	Index   uint32
	Address string
}

func (k *ExtendedKey) ReceiveAddress(network string, from uint32) (Derived, error) {
	receive, err := k.Child(0)
	if err != nil {
		return Derived{}, err
	}
	for i := from; i < hardened; i++ {
		child, err := receive.Child(i)
		if errors.Is(err, ErrInvalidChild) {
			continue
		}
		if err != nil {
			return Derived{}, err
		}
		addr, err := P2WPKH(network, child.PubKey[:])
		if err != nil {
			return Derived{}, err
		}
		return Derived{Index: i, Address: addr}, nil
	}
	return Derived{}, ErrInvalidChild
}

func ScriptForAddress(network, addr string) ([]byte, error) {
	hrp, ok := hrps[network]
	if !ok {
		return nil, ErrVersion
	}
	_, program, err := bech32.DecodeSegwit(hrp, addr)
	if err != nil || len(program) != 20 {
		return nil, ErrInvalid
	}
	return append([]byte{0x00, 0x14}, program...), nil
}
