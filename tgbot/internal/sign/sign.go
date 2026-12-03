package sign

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	PrefixCore = "DOXLAND-HMAC-SHA256"
	PrefixPay  = "DOXLAND-PAY-HMAC-SHA256"
	PrefixTg   = "DOXLAND-TG-HMAC-SHA256"

	HeaderKeyID     = "X-Doxland-Key-Id"
	HeaderTimestamp = "X-Doxland-Timestamp"
	HeaderNonce     = "X-Doxland-Nonce"
	HeaderActor     = "X-Doxland-Actor"
	HeaderActorName = "X-Doxland-Actor-Name"
	HeaderClientIP  = "X-Doxland-Client-Ip"
	HeaderSignature = "X-Doxland-Signature"
	HeaderDeadline  = "X-Doxland-Deadline"
)

var (
	ErrQuery     = errors.New("sign: malformed query")
	ErrDuplicate = errors.New("sign: duplicate query key")
)

func CanonicalQuery(raw string) (string, error) {
	if raw == "" {
		return "", nil
	}
	type pair struct{ k, v string }
	var pairs []pair
	seen := map[string]bool{}
	for part := range strings.SplitSeq(raw, "&") {
		if part == "" {
			continue
		}
		k, v, _ := strings.Cut(part, "=")
		dk, err := decode(k)
		if err != nil {
			return "", ErrQuery
		}
		dv, err := decode(v)
		if err != nil {
			return "", ErrQuery
		}
		if seen[dk] {
			return "", ErrDuplicate
		}
		seen[dk] = true
		pairs = append(pairs, pair{encode(dk), encode(dv)})
	}
	slices.SortFunc(pairs, func(a, b pair) int {
		if c := strings.Compare(a.k, b.k); c != 0 {
			return c
		}
		return strings.Compare(a.v, b.v)
	})
	parts := make([]string, len(pairs))
	for i, p := range pairs {
		parts[i] = p.k + "=" + p.v
	}
	return strings.Join(parts, "&"), nil
}

func unhex(c byte) (byte, bool) {
	switch {
	case c >= '0' && c <= '9':
		return c - '0', true
	case c >= 'a' && c <= 'f':
		return c - 'a' + 10, true
	case c >= 'A' && c <= 'F':
		return c - 'A' + 10, true
	}
	return 0, false
}

func decode(s string) (string, error) {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] != '%' {
			b.WriteByte(s[i])
			continue
		}
		if i+2 >= len(s) {
			return "", ErrQuery
		}
		hi, ok1 := unhex(s[i+1])
		lo, ok2 := unhex(s[i+2])
		if !ok1 || !ok2 {
			return "", ErrQuery
		}
		b.WriteByte(hi<<4 | lo)
		i += 2
	}
	out := b.String()
	if !utf8.ValidString(out) {
		return "", ErrQuery
	}
	return out, nil
}

func Encode(s string) string {
	return encode(s)
}

func encode(s string) string {
	const upper = "0123456789ABCDEF"
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '-' || c == '.' || c == '_' || c == '~' {
			b.WriteByte(c)
			continue
		}
		b.WriteByte('%')
		b.WriteByte(upper[c>>4])
		b.WriteByte(upper[c&15])
	}
	return b.String()
}

func PathOK(path string) bool {
	if !strings.HasPrefix(path, "/") {
		return false
	}
	lower := strings.ToLower(path)
	for _, bad := range []string{"%2f", "%5c", "%00", "//", "/./", "/../"} {
		if strings.Contains(lower, bad) {
			return false
		}
	}
	return !strings.HasSuffix(path, "/.") && !strings.HasSuffix(path, "/..")
}

func BodyHash(body []byte) string {
	sum := sha256.Sum256(body)
	return hex.EncodeToString(sum[:])
}

type Fields struct {
	Prefix    string
	Method    string
	Path      string
	Query     string
	Timestamp string
	Nonce     string
	KeyID     string
	Actor     string
	ActorName string
	ClientIP  string
	BodyHash  string
}

func (f Fields) Canonical() string {
	return strings.Join([]string{f.Prefix, f.Method, f.Path, f.Query, f.Timestamp, f.Nonce, f.KeyID, f.Actor, f.ActorName,
		f.ClientIP, f.BodyHash}, "\n")
}

func MAC(key []byte, canonical string) []byte {
	m := hmac.New(sha256.New, key)
	m.Write([]byte(canonical))
	return m.Sum(nil)
}

func Equal(key []byte, canonical string, signatureHex string) bool {
	if len(signatureHex) != 64 {
		return false
	}
	got, err := hex.DecodeString(signatureHex)
	if err != nil || hex.EncodeToString(got) != signatureHex {
		return false
	}
	return hmac.Equal(MAC(key, canonical), got)
}

func Nonce() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic(err)
	}
	return base64.RawURLEncoding.EncodeToString(b[:])
}

type Signer struct {
	Prefix    string
	KeyID     string
	Key       []byte
	Actor     string
	ActorName string
}

func (s Signer) Apply(h http.Header, method, path, rawQuery string, body []byte, now time.Time, deadline time.Time) error {
	cq, err := CanonicalQuery(rawQuery)
	if err != nil {
		return err
	}
	f := Fields{
		Prefix:    s.Prefix,
		Method:    strings.ToUpper(method),
		Path:      path,
		Query:     cq,
		Timestamp: strconv.FormatInt(now.Unix(), 10),
		Nonce:     Nonce(),
		KeyID:     s.KeyID,
		Actor:     s.Actor,
		ActorName: s.ActorName,
		ClientIP:  "-",
		BodyHash:  BodyHash(body),
	}
	h.Set(HeaderKeyID, f.KeyID)
	h.Set(HeaderTimestamp, f.Timestamp)
	h.Set(HeaderNonce, f.Nonce)
	h.Set(HeaderActor, f.Actor)
	h.Set(HeaderActorName, f.ActorName)
	h.Set(HeaderClientIP, f.ClientIP)
	h.Set(HeaderSignature, hex.EncodeToString(MAC(s.Key, f.Canonical())))
	if !deadline.IsZero() {
		h.Set(HeaderDeadline, strconv.FormatInt(deadline.UnixMilli(), 10))
	}
	return nil
}
