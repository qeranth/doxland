package e2e

import (
	"encoding/base64"
	"encoding/binary"
	"math/bits"
)

var b64 = base64.RawURLEncoding.Strict()

func isB64URL(text string) bool {
	for i := 0; i < len(text); i++ {
		c := text[i]
		if !(c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '-' || c == '_') {
			return false
		}
	}
	return true
}

func encode(b []byte) string { return b64.EncodeToString(b) }

func decodeExact(text string, n int) ([]byte, bool) {
	if len(text) != ArmoredLen(n) || !isB64URL(text) {
		return nil, false
	}
	out, err := b64.DecodeString(text)
	if err != nil || len(out) != n {
		return nil, false
	}
	return out, true
}

func decodeBounded(text string, maxChars int) ([]byte, bool) {
	if len(text) > maxChars || !isB64URL(text) {
		return nil, false
	}
	out, err := b64.DecodeString(text)
	return out, err == nil
}

func Armor(envelope []byte) string { return encode(envelope) }

func Dearmor(text string) ([]byte, error) {
	if len(text) > ArmorMaxChars {
		return nil, ErrTooLarge
	}
	if !isB64URL(text) {
		return nil, ErrEncoding
	}
	out, err := b64.DecodeString(text)
	if err != nil {
		return nil, ErrEncoding
	}
	if len(out) > PasteEnvelopeMax {
		return nil, ErrTooLarge
	}
	return out, nil
}

func isZero(b []byte) bool {
	var acc byte
	for _, v := range b {
		acc |= v
	}
	return acc == 0
}

func wipe(b []byte) { clear(b) }

func u32(b []byte, at int) uint32 { return binary.BigEndian.Uint32(b[at : at+4]) }

func Padme(n int) int {
	if n < 2 {
		return n
	}
	exponent := bits.Len(uint(n)) - 1
	significant := bits.Len(uint(exponent))
	mask := 1<<(exponent-significant) - 1
	return (n + mask) &^ mask
}

func BodyLen(contentLen int) int { return Padme(max(contentLen, BodyMinLen)) }

func CommentBodyLen(textLen int) int { return Padme(max(textLen+2, CommentBodyMinLen)) }

func isBodyLen(n int) bool { return n >= BodyMinLen && n <= ContentMaxBytes && Padme(n) == n }

func isCommentBodyLen(n int) bool {
	return n >= CommentBodyMinLen && n <= CommentBodyMaxLen && Padme(n) == n
}

func ChunkCount(bodyLen int) int { return (bodyLen + ChunkLen - 1) / ChunkLen }

func BodyCiphertextLen(bodyLen int) int { return bodyLen + TagLen*ChunkCount(bodyLen) }
