package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"
	"slices"
)

const RankUnknown Rank = "unknown"

const (
	maxQuota        = 1_000_000
	maxQuotaWindow  = 86_400
	maxRevisions    = 100
	maxCollections  = 1_000
	maxItems        = 500
	maxBioChars     = 500
	maxPins         = 5
	minContentBytes = 1024
)

var (
	Ranks        = []string{"rich", "elite"}
	Tiers        = []string{"guest", "user", "rich", "elite"}
	Expiries     = []string{"10m", "1h", "1d", "1w", "1M", "1y", "never"}
	APIClasses   = []string{"paste_create", "paste_read", "list", "search", "paste_edit"}
	powModes     = []string{"required", "none"}
	usernameRule = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	ErrNoKey     = errors.New("doxland whoami with an account needs an API key")
	errBadTiers  = errors.New("the server sent malformed tier limits")
	errBadMe     = errors.New("the server sent a malformed account summary")
)

type Rank string

func (r *Rank) UnmarshalJSON(data []byte) error {
	if bytes.Equal(bytes.TrimSpace(data), []byte("null")) {
		*r = ""
		return nil
	}
	var s string
	if json.Unmarshal(data, &s) != nil || !slices.Contains(Ranks, s) {
		*r = RankUnknown
		return nil
	}
	*r = Rank(s)
	return nil
}

func (r Rank) MarshalJSON() ([]byte, error) { return optional(string(r)) }

func (r Rank) Badge() string {
	switch r {
	case "":
		return ""
	case RankUnknown:
		return "[?]"
	default:
		return "[" + string(r) + "]"
	}
}

type Quota struct {
	Q int64 `json:"q"`
	W int64 `json:"w"`
	B int64 `json:"b"`
}

func (q Quota) valid() bool {
	return q.Q >= 1 && q.Q <= maxQuota && q.W >= 1 && q.W <= maxQuotaWindow && q.B >= 1 && q.B <= q.Q
}

type Tier struct {
	Tier            string           `json:"tier"`
	ContentBytes    int64            `json:"content_bytes"`
	Expiries        []string         `json:"expiries"`
	DefaultExpiry   string           `json:"default_expiry"`
	Pow             string           `json:"pow"`
	PasteCreate     Quota            `json:"paste_create"`
	Revisions       int              `json:"revisions"`
	Collections     int              `json:"collections"`
	CollectionItems int              `json:"collection_items"`
	API             map[string]Quota `json:"api"`
	BioChars        int              `json:"bio_chars"`
	Pins            int              `json:"pins"`
}

func (t Tier) Valid() bool {
	if !slices.Contains(Tiers, t.Tier) || t.ContentBytes < minContentBytes || t.ContentBytes > MaxContentBytes ||
		!slices.Contains(powModes, t.Pow) || !t.PasteCreate.valid() || !validExpiries(t.Expiries) ||
		!slices.Contains(t.Expiries, t.DefaultExpiry) {
		return false
	}
	if t.Revisions < 0 || t.Revisions > maxRevisions || t.Collections < 0 || t.Collections > maxCollections ||
		t.CollectionItems < 0 || t.CollectionItems > maxItems || t.BioChars < 0 || t.BioChars > maxBioChars ||
		t.Pins < 0 || t.Pins > maxPins {
		return false
	}
	if (t.Tier == "guest") != (t.API == nil) {
		return false
	}
	for class, q := range t.API {
		if !slices.Contains(APIClasses, class) || !q.valid() {
			return false
		}
	}
	return len(t.API) == 0 || len(t.API) == len(APIClasses)
}

func validExpiries(list []string) bool {
	if len(list) == 0 || len(list) > len(Expiries) {
		return false
	}
	seen := map[string]bool{}
	for _, e := range list {
		if !slices.Contains(Expiries, e) || seen[e] {
			return false
		}
		seen[e] = true
	}
	return true
}

type Me struct {
	Username string `json:"username"`
	Rank     Rank   `json:"rank"`
	Tier     Tier   `json:"tier"`
}

func (c *Client) Me(ctx context.Context) (Me, error) {
	if !c.HasKey() {
		return Me{}, ErrNoKey
	}
	var out Me
	if err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/me", retry: retrySafe}, &out); err != nil {
		return Me{}, err
	}
	if !usernameRule.MatchString(out.Username) || !out.Tier.Valid() || out.Tier.Tier == "guest" {
		return Me{}, errBadMe
	}
	return out, nil
}

func (c *Client) RankTiers(ctx context.Context) ([]Tier, error) {
	var out struct {
		Tiers []Tier `json:"tiers"`
	}
	if err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/ranks", retry: retrySafe}, &out); err != nil {
		return nil, err
	}
	if len(out.Tiers) != len(Tiers) {
		return nil, errBadTiers
	}
	for i, t := range out.Tiers {
		if t.Tier != Tiers[i] || !t.Valid() {
			return nil, errBadTiers
		}
	}
	return out.Tiers, nil
}

type FieldsMeta struct {
	ContentLimit int64
	Expiries     []string
}

func parseFieldsMeta(raw json.RawMessage) *FieldsMeta {
	if len(raw) == 0 {
		return nil
	}
	var in struct {
		Content *struct {
			Limit int64 `json:"limit"`
		} `json:"content"`
		Expiry *struct {
			Allowed []string `json:"allowed"`
		} `json:"expiry"`
	}
	if json.Unmarshal(raw, &in) != nil {
		return nil
	}
	out := &FieldsMeta{}
	if in.Content != nil && in.Content.Limit >= minContentBytes && in.Content.Limit <= MaxContentBytes {
		out.ContentLimit = in.Content.Limit
	}
	if in.Expiry != nil && validExpiries(in.Expiry.Allowed) {
		out.Expiries = in.Expiry.Allowed
	}
	if out.ContentLimit == 0 && out.Expiries == nil {
		return nil
	}
	return out
}
