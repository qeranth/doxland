package sign

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"net/url"
	"slices"
	"strings"
	"unicode/utf8"
)

const (
	PrefixCore = "DOXLAND-HMAC-SHA256"
	PrefixPay  = "DOXLAND-PAY-HMAC-SHA256"
	PrefixTg   = "DOXLAND-TG-HMAC-SHA256"
)

var (
	ErrQuery          = errors.New("sign: query")
	ErrDuplicateQuery = errors.New("sign: duplicate query key")
	ErrPath           = errors.New("sign: path")
)

type Request struct {
	Prefix    string
	Method    string
	Path      string
	RawQuery  string
	Timestamp string
	Nonce     string
	KeyID     string
	Actor     string
	ActorName string
	ClientIP  string
	Body      []byte
}

func unreserved(c byte) bool {
	return c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '-' || c == '.' || c == '_' || c == '~'
}

func encode(s string) string {
	var sb strings.Builder
	for i := 0; i < len(s); i++ {
		c := s[i]
		if unreserved(c) {
			sb.WriteByte(c)
			continue
		}
		sb.WriteByte('%')
		sb.WriteByte("0123456789ABCDEF"[c>>4])
		sb.WriteByte("0123456789ABCDEF"[c&15])
	}
	return sb.String()
}

func decode(s string) (string, error) {
	if strings.Contains(s, "%") {
		for i := 0; i < len(s); i++ {
			if s[i] == '%' && (i+2 >= len(s) || !isHex(s[i+1]) || !isHex(s[i+2])) {
				return "", ErrQuery
			}
		}
	}
	v, err := url.PathUnescape(s)
	if err != nil || !utf8.ValidString(v) {
		return "", ErrQuery
	}
	return v, nil
}

func isHex(c byte) bool {
	return c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F'
}

type pair struct{ k, v string }

func ParseQuery(raw string) (map[string]string, string, error) {
	var pairs []pair
	seen := map[string]struct{}{}
	values := map[string]string{}
	for part := range strings.SplitSeq(raw, "&") {
		if part == "" {
			continue
		}
		k, v, _ := strings.Cut(part, "=")
		dk, err := decode(k)
		if err != nil {
			return nil, "", err
		}
		dv, err := decode(v)
		if err != nil {
			return nil, "", err
		}
		if _, dup := seen[dk]; dup {
			return nil, "", ErrDuplicateQuery
		}
		seen[dk] = struct{}{}
		values[dk] = dv
		pairs = append(pairs, pair{dk, dv})
	}
	slices.SortFunc(pairs, func(a, b pair) int {
		if c := strings.Compare(a.k, b.k); c != 0 {
			return c
		}
		return strings.Compare(a.v, b.v)
	})
	parts := make([]string, len(pairs))
	for i, p := range pairs {
		parts[i] = encode(p.k) + "=" + encode(p.v)
	}
	return values, strings.Join(parts, "&"), nil
}

func CheckPath(p string) error {
	lower := strings.ToLower(p)
	for _, bad := range []string{"%2f", "%5c", "%00", "//", "/./", "/../"} {
		if strings.Contains(lower, bad) {
			return ErrPath
		}
	}
	if !strings.HasPrefix(p, "/") || strings.HasSuffix(p, "/..") || strings.HasSuffix(p, "/.") {
		return ErrPath
	}
	return nil
}

func Canonical(r Request) (string, error) {
	if err := CheckPath(r.Path); err != nil {
		return "", err
	}
	_, cq, err := ParseQuery(r.RawQuery)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(r.Body)
	return strings.Join([]string{
		r.Prefix, strings.ToUpper(r.Method), r.Path, cq, r.Timestamp, r.Nonce, r.KeyID, r.Actor, r.ActorName, r.ClientIP,
		hex.EncodeToString(sum[:]),
	}, "\n"), nil
}

func Sign(key []byte, canonical string) string {
	m := hmac.New(sha256.New, key)
	m.Write([]byte(canonical))
	return hex.EncodeToString(m.Sum(nil))
}

func Verify(key []byte, canonical, signature string) bool {
	got, err := hex.DecodeString(signature)
	if err != nil || len(got) != 32 || signature != strings.ToLower(signature) {
		return false
	}
	m := hmac.New(sha256.New, key)
	m.Write([]byte(canonical))
	return hmac.Equal(got, m.Sum(nil))
}
