package stars

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"regexp"
	"strconv"
	"strings"
	"time"
)

const payloadDomain = "doxland-stars-v1|"

var (
	ErrPayload = errors.New("stars: invalid payload")

	payloadPattern = regexp.MustCompile(`^s1\.[A-Za-z0-9_-]{22}\.[0-9]{10}\.[A-Za-z0-9_-]{22}$`)
	uuidPattern    = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
)

func uuidBytes(id string) ([]byte, error) {
	if !uuidPattern.MatchString(id) {
		return nil, ErrPayload
	}
	return hex.DecodeString(strings.ReplaceAll(id, "-", ""))
}

func uuidString(b []byte) string {
	h := hex.EncodeToString(b)
	return h[0:8] + "-" + h[8:12] + "-" + h[12:16] + "-" + h[16:20] + "-" + h[20:32]
}

func mac(key []byte, botID int64, orderID, userID string, stars int64, expires int64) []byte {
	m := hmac.New(sha256.New, key)
	m.Write([]byte(payloadDomain + strconv.FormatInt(botID, 10) + "|" + orderID + "|" + userID + "|" + strconv.FormatInt(stars, 10) + "|" +
		strconv.FormatInt(expires, 10)))
	return m.Sum(nil)[:16]
}

func Payload(key []byte, botID int64, orderID, userID string, stars int64, expires time.Time) (string, error) {
	raw, err := uuidBytes(orderID)
	if err != nil || !uuidPattern.MatchString(userID) {
		return "", ErrPayload
	}
	exp := expires.Unix()
	if exp < 1000000000 || exp > 9999999999 {
		return "", ErrPayload
	}
	return "s1." + base64.RawURLEncoding.EncodeToString(raw) + "." + strconv.FormatInt(exp, 10) + "." +
		base64.RawURLEncoding.EncodeToString(mac(key, botID, orderID, userID, stars, exp)), nil
}

type Parsed struct {
	OrderID string
	Expires time.Time
	MAC     []byte
}

func Parse(p string) (Parsed, error) {
	if len(p) != 59 || !payloadPattern.MatchString(p) {
		return Parsed{}, ErrPayload
	}
	parts := strings.Split(p, ".")
	raw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil || len(raw) != 16 || base64.RawURLEncoding.EncodeToString(raw) != parts[1] {
		return Parsed{}, ErrPayload
	}
	exp, err := strconv.ParseInt(parts[2], 10, 64)
	if err != nil {
		return Parsed{}, ErrPayload
	}
	m, err := base64.RawURLEncoding.DecodeString(parts[3])
	if err != nil || len(m) != 16 || base64.RawURLEncoding.EncodeToString(m) != parts[3] {
		return Parsed{}, ErrPayload
	}
	return Parsed{OrderID: uuidString(raw), Expires: time.Unix(exp, 0).UTC(), MAC: m}, nil
}

func (p Parsed) Verify(key []byte, botID int64, userID string, stars int64) bool {
	return hmac.Equal(p.MAC, mac(key, botID, p.OrderID, userID, stars, p.Expires.Unix()))
}
