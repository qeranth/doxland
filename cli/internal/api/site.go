package api

import (
	"context"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"
	"strings"
)

const (
	MaxManifestBytes = 1 << 20
	MaxAssets        = 2048
	IntegrityPath    = "/build/integrity.json"
)

var (
	assetPath        = regexp.MustCompile(`^/build/assets/[A-Za-z0-9._-]{1,128}$`)
	hexDigest        = regexp.MustCompile(`^[0-9a-f]{64}$`)
	sriDigest        = regexp.MustCompile(`^sha384-[A-Za-z0-9+/]{64}$`)
	commitPattern    = regexp.MustCompile(`^[0-9a-f]{40}$`)
	releasePattern   = regexp.MustCompile(`^[0-9A-Za-z][0-9A-Za-z.+_-]{0,63}$`)
	ErrBadManifest   = errors.New("the integrity manifest is malformed")
	errNotRegistered = errors.New("the asset is not listed in the integrity manifest")
)

type IntegrityAsset struct {
	Path   string `json:"path"`
	SHA256 string `json:"sha256"`
	SRI    string `json:"sri"`
}

type Integrity struct {
	Version string           `json:"version"`
	Commit  string           `json:"commit"`
	BuiltAt string           `json:"built_at"`
	Assets  []IntegrityAsset `json:"assets"`
	Digest  string           `json:"digest"`
}

func AssetDigests(data []byte) (string, string) {
	sum := sha256.Sum256(data)
	sri := sha512.Sum384(data)
	return hex.EncodeToString(sum[:]), "sha384-" + base64.StdEncoding.EncodeToString(sri[:])
}

func (m Integrity) ComputedDigest() string {
	var b strings.Builder
	for _, a := range m.Assets {
		b.WriteString(a.SHA256 + " " + a.Path + "\n")
	}
	sum := sha256.Sum256([]byte(b.String()))
	return hex.EncodeToString(sum[:])
}

func (m Integrity) Lookup(path string) (IntegrityAsset, bool) {
	for _, a := range m.Assets {
		if a.Path == path {
			return a, true
		}
	}
	return IntegrityAsset{}, false
}

func ParseIntegrity(data []byte) (Integrity, error) {
	if len(data) > MaxManifestBytes {
		return Integrity{}, ErrBadManifest
	}
	var m Integrity
	dec := json.NewDecoder(strings.NewReader(string(data)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&m); err != nil {
		return Integrity{}, ErrBadManifest
	}
	if !releasePattern.MatchString(m.Version) || !commitPattern.MatchString(m.Commit) || !hexDigest.MatchString(m.Digest) ||
		len(m.Assets) == 0 || len(m.Assets) > MaxAssets {
		return Integrity{}, ErrBadManifest
	}
	for i, a := range m.Assets {
		if !assetPath.MatchString(a.Path) || !hexDigest.MatchString(a.SHA256) || !sriDigest.MatchString(a.SRI) ||
			(i > 0 && m.Assets[i-1].Path >= a.Path) {
			return Integrity{}, ErrBadManifest
		}
	}
	if m.ComputedDigest() != m.Digest {
		return Integrity{}, ErrBadManifest
	}
	return m, nil
}

func (c *Client) Integrity(ctx context.Context) (Integrity, error) {
	_, data, err := c.do(ctx, request{method: http.MethodGet, path: IntegrityPath, retry: retrySafe, raw: true})
	if err != nil {
		return Integrity{}, err
	}
	return ParseIntegrity(data)
}

func (c *Client) Asset(ctx context.Context, m Integrity, path string) ([]byte, error) {
	if _, ok := m.Lookup(path); !ok || !assetPath.MatchString(path) {
		return nil, errNotRegistered
	}
	_, data, err := c.do(ctx, request{method: http.MethodGet, path: path, retry: retrySafe, raw: true})
	return data, err
}
