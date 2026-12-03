package core

import (
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"time"
)

const (
	Prefix       = "DOXLAND-HMAC-SHA256"
	Actor        = "service:cards"
	responseCap  = 64 << 10
	callTimeout  = 1500 * time.Millisecond
	dialTimeout  = 500 * time.Millisecond
	maxLines     = 14
	maxBanner    = 8
	maxLineBytes = 72 * 4
)

var (
	ErrNotFound    = errors.New("core: not eligible")
	ErrUnavailable = errors.New("core: unavailable")
	ErrMalformed   = errors.New("core: malformed answer")

	PasteID  = regexp.MustCompile(`^[0-9A-Za-z]{12}$`)
	Username = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	rankName = regexp.MustCompile(`^[a-z]{1,12}$`)
	kindName = regexp.MustCompile(`^[a-z]{1,16}$`)
)

type Client struct {
	Base  *url.URL
	KeyID string
	Key   []byte
	Now   func() time.Time
	HTTP  *http.Client
}

func NewHTTP() *http.Client {
	return &http.Client{
		Timeout: callTimeout,
		Transport: &http.Transport{Proxy: nil, DialContext: (&net.Dialer{Timeout: dialTimeout}).DialContext, MaxIdleConns: 16,
			MaxIdleConnsPerHost: 16, IdleConnTimeout: 60 * time.Second, ResponseHeaderTimeout: callTimeout, DisableCompression: true},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
}

func nonce() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic(err)
	}
	return base64.RawURLEncoding.EncodeToString(b[:])
}

func Canonical(method, path, timestamp, nonce, keyID string, body []byte) string {
	sum := sha256.Sum256(body)
	return strings.Join([]string{Prefix, method, path, "", timestamp, nonce, keyID, Actor, "-", "-", hex.EncodeToString(sum[:])}, "\n")
}

func Sign(key []byte, canonical string) string {
	m := hmac.New(sha256.New, key)
	m.Write([]byte(canonical))
	return hex.EncodeToString(m.Sum(nil))
}

func (c *Client) get(ctx context.Context, path string, out any) error {
	u := *c.Base
	u.Path = path
	u.RawQuery = ""
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, u.String(), nil)
	if err != nil {
		return ErrUnavailable
	}
	ts := strconv.FormatInt(c.Now().Unix(), 10)
	n := nonce()
	h := req.Header
	h.Set("X-Doxland-Key-Id", c.KeyID)
	h.Set("X-Doxland-Timestamp", ts)
	h.Set("X-Doxland-Nonce", n)
	h.Set("X-Doxland-Actor", Actor)
	h.Set("X-Doxland-Actor-Name", "-")
	h.Set("X-Doxland-Client-Ip", "-")
	h.Set("X-Doxland-Signature", Sign(c.Key, Canonical(http.MethodGet, path, ts, n, c.KeyID, nil)))
	if d, ok := ctx.Deadline(); ok {
		h.Set("X-Doxland-Deadline", strconv.FormatInt(d.UnixMilli(), 10))
	}
	h.Set("Accept", "application/json")
	resp, err := c.HTTP.Do(req)
	if err != nil {
		return ErrUnavailable
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, responseCap+1))
	switch {
	case err != nil || len(data) > responseCap:
		return ErrUnavailable
	case resp.StatusCode == http.StatusNotFound:
		return ErrNotFound
	case resp.StatusCode != http.StatusOK:
		return ErrUnavailable
	case !strings.HasPrefix(resp.Header.Get("Content-Type"), "application/json"):
		return ErrMalformed
	}
	dec := json.NewDecoder(strings.NewReader(string(data)))
	if err := dec.Decode(out); err != nil {
		return ErrMalformed
	}
	return nil
}

type Paste struct {
	ID      string   `json:"id"`
	Title   *string  `json:"title"`
	Author  *string  `json:"author"`
	Rank    *string  `json:"rank"`
	Kind    string   `json:"kind"`
	Lines   []string `json:"lines"`
	Created string   `json:"created_at"`
}

type User struct {
	Username string   `json:"username"`
	Rank     *string  `json:"rank"`
	Banner   []string `json:"banner"`
	Joined   string   `json:"joined"`
}

func lines(list []string, n int) bool {
	if len(list) > n {
		return false
	}
	for _, l := range list {
		if len(l) > maxLineBytes {
			return false
		}
	}
	return true
}

func optional(s *string, re *regexp.Regexp) bool {
	return s == nil || re.MatchString(*s)
}

func parseTime(s string) (time.Time, error) {
	if t, err := time.Parse(time.RFC3339, s); err == nil {
		return t, nil
	}
	return time.Parse(time.DateOnly, s)
}

func (c *Client) Paste(ctx context.Context, id string) (*Paste, time.Time, error) {
	if !PasteID.MatchString(id) {
		return nil, time.Time{}, ErrNotFound
	}
	var p Paste
	if err := c.get(ctx, "/internal/v1/cards/pastes/"+id, &p); err != nil {
		return nil, time.Time{}, err
	}
	created, err := parseTime(p.Created)
	if err != nil || p.ID != id || !lines(p.Lines, maxLines) || !optional(p.Author, Username) || !optional(p.Rank, rankName) ||
		!kindName.MatchString(p.Kind) || p.Title != nil && len(*p.Title) > 1024 {
		return nil, time.Time{}, ErrMalformed
	}
	return &p, created, nil
}

func (c *Client) User(ctx context.Context, username string) (*User, time.Time, error) {
	if !Username.MatchString(username) {
		return nil, time.Time{}, ErrNotFound
	}
	var u User
	if err := c.get(ctx, "/internal/v1/cards/users/"+username, &u); err != nil {
		return nil, time.Time{}, err
	}
	joined, err := parseTime(u.Joined)
	if err != nil || u.Username != username || !lines(u.Banner, maxBanner) || !optional(u.Rank, rankName) {
		return nil, time.Time{}, ErrMalformed
	}
	return &u, joined, nil
}
