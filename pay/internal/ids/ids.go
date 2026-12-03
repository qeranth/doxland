package ids

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"regexp"
	"strings"
	"time"

	"doxland/pay/internal/address"
)

var (
	uuidPattern  = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
	refPattern   = regexp.MustCompile(`^[0-9a-hjkmnp-tv-z]{16}$`)
	idemPattern  = regexp.MustCompile(`^[A-Za-z0-9_-]{16,64}$`)
	noncePattern = regexp.MustCompile(`^[A-Za-z0-9_-]{22}$`)
)

func UUIDv7(now time.Time) string {
	var b [16]byte
	ms := uint64(now.UnixMilli())
	b[0] = byte(ms >> 40)
	b[1] = byte(ms >> 32)
	b[2] = byte(ms >> 24)
	b[3] = byte(ms >> 16)
	b[4] = byte(ms >> 8)
	b[5] = byte(ms)
	if _, err := rand.Read(b[6:]); err != nil {
		panic(err)
	}
	b[6] = b[6]&0x0f | 0x70
	b[8] = b[8]&0x3f | 0x80
	return FormatUUID(b[:])
}

func FormatUUID(b []byte) string {
	h := hex.EncodeToString(b)
	return h[0:8] + "-" + h[8:12] + "-" + h[12:16] + "-" + h[16:20] + "-" + h[20:32]
}

func UUIDBytes(s string) ([]byte, bool) {
	if !IsUUID(s) {
		return nil, false
	}
	b, err := hex.DecodeString(strings.ReplaceAll(s, "-", ""))
	return b, err == nil
}

func IsUUID(s string) bool { return uuidPattern.MatchString(s) }

func IsRef(s string) bool { return refPattern.MatchString(s) }

func IsIdempotencyKey(s string) bool { return idemPattern.MatchString(s) }

func IsNonce(s string) bool { return noncePattern.MatchString(s) }

func Random(n int) []byte {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return b
}

func OrderRef() string {
	return strings.ToLower(address.Crockford(Random(10)))
}

func DisplayRef(ref string) string {
	if len(ref) != 16 {
		return ref
	}
	return ref[0:4] + "-" + ref[4:8] + "-" + ref[8:12] + "-" + ref[12:16]
}

func TONComment() string {
	return "dx" + strings.ToLower(address.Crockford(Random(10)))
}

func Nonce() string {
	return base64.RawURLEncoding.EncodeToString(Random(16))
}

func Hash(parts ...string) []byte {
	h := sha256.New()
	for _, p := range parts {
		var l [4]byte
		binary.BigEndian.PutUint32(l[:], uint32(len(p)))
		h.Write(l[:])
		h.Write([]byte(p))
	}
	return h.Sum(nil)
}
