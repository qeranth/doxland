package address

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"strings"
	"time"

	"golang.org/x/crypto/sha3"

	"doxland/pay/internal/base58"
	"doxland/pay/internal/bech32"
)

var ErrInvalid = errors.New("address: invalid")

const crockford = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"

func IsEVM(network string) bool {
	switch network {
	case "ethereum", "bsc", "polygon", "arbitrum", "base":
		return true
	}
	return false
}

func Keccak256(b ...[]byte) []byte {
	h := sha3.NewLegacyKeccak256()
	for _, p := range b {
		h.Write(p)
	}
	return h.Sum(nil)
}

func eip55(lowerHex string) string {
	hash := Keccak256([]byte(lowerHex))
	out := []byte(lowerHex)
	for i := range out {
		c := out[i]
		if c >= 'a' && c <= 'f' {
			nibble := hash[i/2]
			if i%2 == 0 {
				nibble >>= 4
			}
			if nibble&0x0f >= 8 {
				out[i] = c - 32
			}
		}
	}
	return "0x" + string(out)
}

func isHex(s string) bool {
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') {
			return false
		}
	}
	return true
}

func ParseEVM(s string) (string, error) {
	if len(s) != 42 || !strings.HasPrefix(s, "0x") || !isHex(s[2:]) {
		return "", ErrInvalid
	}
	body := s[2:]
	if body == strings.ToLower(body) || body == strings.ToUpper(body) {
		return "", ErrInvalid
	}
	canonical := eip55(strings.ToLower(body))
	if canonical != s {
		return "", ErrInvalid
	}
	return canonical, nil
}

func EVMFromBytes(b []byte) string {
	return eip55(hex.EncodeToString(b))
}

func EVMLowerFromHex(s string) (string, error) {
	s = strings.TrimPrefix(s, "0x")
	if len(s) != 40 || !isHex(s) {
		return "", ErrInvalid
	}
	return "0x" + strings.ToLower(s), nil
}

func ParseTron(s string) (string, error) {
	if len(s) != 34 {
		return "", ErrInvalid
	}
	payload, err := base58.CheckDecode(s)
	if err != nil || len(payload) != 21 || payload[0] != 0x41 {
		return "", ErrInvalid
	}
	return s, nil
}

func TronFromHex(s string) (string, error) {
	if len(s) != 42 || !isHex(s) || !strings.HasPrefix(s, "41") {
		return "", ErrInvalid
	}
	raw, _ := hex.DecodeString(s)
	return base58.CheckEncode(raw), nil
}

func TronHex(s string) (string, error) {
	payload, err := base58.CheckDecode(s)
	if err != nil || len(payload) != 21 || payload[0] != 0x41 {
		return "", ErrInvalid
	}
	return hex.EncodeToString(payload), nil
}

func ParseSolana(s string) (string, error) {
	if len(s) < 32 || len(s) > 44 {
		return "", ErrInvalid
	}
	raw, err := base58.Decode(s)
	if err != nil || len(raw) != 32 || base58.Encode(raw) != s {
		return "", ErrInvalid
	}
	return s, nil
}

func crc16xmodem(b []byte) uint16 {
	crc := uint16(0)
	for _, c := range b {
		crc ^= uint16(c) << 8
		for range 8 {
			if crc&0x8000 != 0 {
				crc = crc<<1 ^ 0x1021
			} else {
				crc <<= 1
			}
		}
	}
	return crc
}

const (
	tonBounceable    = 0x11
	tonNonBounceable = 0x51
	tonTestnet       = 0x80
)

func ParseTON(s string) (string, error) {
	if strings.HasPrefix(s, "0:") || strings.HasPrefix(s, "-1:") {
		wc, hash, ok := strings.Cut(s, ":")
		if !ok || wc != "0" || len(hash) != 64 || !isHex(hash) {
			return "", ErrInvalid
		}
		return "0:" + strings.ToLower(hash), nil
	}
	if len(s) != 48 {
		return "", ErrInvalid
	}
	norm := strings.NewReplacer("+", "-", "/", "_").Replace(s)
	raw, err := base64.RawURLEncoding.DecodeString(norm)
	if err != nil || len(raw) != 36 {
		return "", ErrInvalid
	}
	if binary.BigEndian.Uint16(raw[34:36]) != crc16xmodem(raw[:34]) {
		return "", ErrInvalid
	}
	tag := raw[0]
	if tag&tonTestnet != 0 || (tag != tonBounceable && tag != tonNonBounceable) {
		return "", ErrInvalid
	}
	if raw[1] != 0 {
		return "", ErrInvalid
	}
	return "0:" + hex.EncodeToString(raw[2:34]), nil
}

func TONFriendly(raw string, bounceable bool) (string, error) {
	canon, err := ParseTON(raw)
	if err != nil {
		return "", err
	}
	hash, _ := hex.DecodeString(canon[2:])
	buf := make([]byte, 36)
	buf[0] = tonNonBounceable
	if bounceable {
		buf[0] = tonBounceable
	}
	buf[1] = 0
	copy(buf[2:34], hash)
	binary.BigEndian.PutUint16(buf[34:36], crc16xmodem(buf[:34]))
	return base64.RawURLEncoding.EncodeToString(buf), nil
}

func ParseUTXO(network, s string) (string, error) {
	hrp := map[string]string{"bitcoin": "bc", "litecoin": "ltc"}[network]
	if hrp == "" || s != strings.ToLower(s) {
		return "", ErrInvalid
	}
	if _, program, err := bech32.DecodeSegwit(hrp, s); err != nil || len(program) != 20 {
		return "", ErrInvalid
	}
	return s, nil
}

func Canonical(network, s string) (string, error) {
	switch {
	case IsEVM(network):
		return ParseEVM(s)
	case network == "tron":
		return ParseTron(s)
	case network == "solana":
		return ParseSolana(s)
	case network == "ton":
		return ParseTON(s)
	case network == "bitcoin" || network == "litecoin":
		return ParseUTXO(network, s)
	}
	return "", ErrInvalid
}

func Display(network, canonical string) string {
	if network == "ton" {
		if f, err := TONFriendly(canonical, false); err == nil {
			return f
		}
	}
	return canonical
}

func Matching(network, canonical string) string {
	if IsEVM(network) {
		return strings.ToLower(canonical)
	}
	return canonical
}

func Crockford(b []byte) string {
	var sb strings.Builder
	acc, bits := uint32(0), uint(0)
	for _, c := range b {
		acc = acc<<8 | uint32(c)
		bits += 8
		for bits >= 5 {
			bits -= 5
			sb.WriteByte(crockford[acc>>bits&31])
		}
	}
	if bits > 0 {
		sb.WriteByte(crockford[acc<<(5-bits)&31])
	}
	return sb.String()
}

func Fingerprint(kind, scope, canonical string) string {
	sum := sha256.Sum256([]byte("doxland-pay-v1|" + kind + "|" + scope + "|" + canonical))
	s := Crockford(sum[:10])
	return s[0:4] + "-" + s[4:8] + "-" + s[8:12] + "-" + s[12:16]
}

func RowMAC(key []byte, table, id, network, canonical, state string, activatedAt *time.Time) []byte {
	act := ""
	if activatedAt != nil {
		act = activatedAt.UTC().Format("2006-01-02T15:04:05.000000Z")
	}
	m := hmac.New(sha256.New, key)
	m.Write([]byte("doxland-pay-row-v1|" + table + "|" + id + "|" + network + "|" + canonical + "|" + state + "|" + act))
	return m.Sum(nil)
}

func ParseTxID(network, s string) (string, error) {
	switch {
	case IsEVM(network):
		l := strings.ToLower(s)
		if len(l) != 66 || !strings.HasPrefix(l, "0x") || !isHex(l[2:]) {
			return "", ErrInvalid
		}
		return l, nil
	case network == "tron" || network == "bitcoin" || network == "litecoin":
		if len(s) != 64 || !isHex(s) || s != strings.ToLower(s) {
			return "", ErrInvalid
		}
		return s, nil
	case network == "solana":
		raw, err := base58.Decode(s)
		if err != nil || len(raw) != 64 || base58.Encode(raw) != s {
			return "", ErrInvalid
		}
		return s, nil
	case network == "ton":
		return ParseTONHash(s)
	}
	return "", ErrInvalid
}

func ParseTONHash(s string) (string, error) {
	if len(s) == 64 && isHex(s) {
		return strings.ToLower(s), nil
	}
	if len(s) == 44 {
		norm := strings.NewReplacer("+", "-", "/", "_").Replace(strings.TrimRight(s, "="))
		raw, err := base64.RawURLEncoding.DecodeString(norm)
		if err == nil && len(raw) == 32 {
			return hex.EncodeToString(raw), nil
		}
	}
	if len(s) == 43 {
		raw, err := base64.RawURLEncoding.DecodeString(s)
		if err == nil && len(raw) == 32 {
			return hex.EncodeToString(raw), nil
		}
	}
	return "", ErrInvalid
}
