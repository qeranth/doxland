package coreclient

import (
	"context"
	"errors"
	"regexp"
	"slices"
	"strconv"
	"time"

	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/rpc"
)

const (
	FeedPage      = 500
	FactsBatch    = 100
	MaxPhotos     = 32
	RecentLimit   = 100
	RecentMaxBack = 48 * time.Hour
)

var (
	ErrMalformed = errors.New("coreclient: malformed response")

	pasteIDPattern  = regexp.MustCompile(`^[0-9A-Za-z]{12}$`)
	uuidPattern     = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
	usernamePattern = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	tagPattern      = regexp.MustCompile(`^[0-9a-f]{16}$`)
	cursorPattern   = regexp.MustCompile(`^[A-Za-z0-9_-]{16,200}$`)

	causes = []string{"created", "edited", "status", "deleted", "flag", "verdict", "report", "suppression", "rank", "ban", "restriction",
		"photo"}
	userCauses    = []string{"rank", "ban", "restriction"}
	statuses      = []string{"active", "hidden", "removed", "deleted"}
	visibilities  = []string{"public", "unlisted", "private"}
	kinds         = []string{"text", "code", "mixed", "data", "log", "diff", "markdown", "art"}
	verdicts      = []string{"clean", "flagged", "incomplete", "pending"}
	blockingTypes = []string{"personal_data", "secret_leak", "malicious_link", "spam", "blocked_hash_match"}
)

type Client struct {
	rpc *rpc.Client
}

func New(r *rpc.Client) *Client {
	return &Client{rpc: r}
}

type FeedItem struct {
	Seq     int64   `json:"seq"`
	PasteID *string `json:"paste_id"`
	UserID  *string `json:"user_id"`
	Cause   string  `json:"cause"`
	At      string  `json:"at"`
}

type Feed struct {
	Items []FeedItem `json:"items"`
	Tail  *int64     `json:"tail"`
	Gap   *bool      `json:"gap"`
}

func (c *Client) Feed(ctx context.Context, after int64, limit int) (Feed, error) {
	var f Feed
	err := c.rpc.Get(ctx, "/internal/v1/channel/feed", rpc.Query{{"after", strconv.FormatInt(after, 10)}, {"limit", strconv.Itoa(limit)}}, &f)
	if err != nil {
		return Feed{}, err
	}
	if f.Tail == nil || f.Gap == nil || *f.Tail < after || len(f.Items) > limit || f.Items == nil {
		return Feed{}, ErrMalformed
	}
	last := after
	for _, it := range f.Items {
		if it.Seq <= last || it.Seq > *f.Tail || !slices.Contains(causes, it.Cause) {
			return Feed{}, ErrMalformed
		}
		last = it.Seq
		user := slices.Contains(userCauses, it.Cause)
		if user {
			if it.UserID == nil || it.PasteID != nil || !uuidPattern.MatchString(*it.UserID) {
				return Feed{}, ErrMalformed
			}
		} else if it.PasteID == nil || it.UserID != nil || !pasteIDPattern.MatchString(*it.PasteID) {
			return Feed{}, ErrMalformed
		}
		if _, err := time.Parse(time.RFC3339, it.At); err != nil {
			return Feed{}, ErrMalformed
		}
	}
	return f, nil
}

type Author struct {
	UserID     string  `json:"user_id"`
	Username   string  `json:"username"`
	Rank       *string `json:"rank"`
	Banned     *bool   `json:"banned"`
	Restricted *bool   `json:"restricted"`
}

type Facts struct {
	PasteID       string   `json:"paste_id"`
	Exists        *bool    `json:"exists"`
	Status        *string  `json:"status"`
	Visibility    *string  `json:"visibility"`
	Encrypted     *bool    `json:"encrypted"`
	HasPassword   *bool    `json:"has_password"`
	BurnAfterRead *bool    `json:"burn_after_read"`
	MaxViews      *int64   `json:"max_views"`
	Purpose       *string  `json:"purpose"`
	CreatedAt     *string  `json:"created_at"`
	ExpiresAt     *string  `json:"expires_at"`
	Revision      *int64   `json:"revision"`
	Title         *string  `json:"title"`
	Kind          *string  `json:"kind"`
	Lang          *string  `json:"lang"`
	LineCount     *int64   `json:"line_count"`
	SizeBytes     *int64   `json:"size_bytes"`
	Author        *Author  `json:"author"`
	NetworkTag    *string  `json:"network_tag"`
	Verdict       *string  `json:"verdict"`
	BlockingFlags []string `json:"blocking_flags"`
	OpenReports   *int64   `json:"open_reports"`
	SevereReports *int64   `json:"severe_reports"`
	Suppressed    *bool    `json:"suppressed"`
	Photos        *int64   `json:"photos"`
	PhotosHeld    *int64   `json:"photos_held"`

	Created time.Time  `json:"-"`
	Expires *time.Time `json:"-"`
}

func (f *Facts) validate(id string) error {
	if f.PasteID != id || f.Exists == nil {
		return ErrMalformed
	}
	if !*f.Exists {
		if f.Status != nil || f.Visibility != nil || f.Encrypted != nil || f.Title != nil || f.Author != nil ||
			f.CreatedAt != nil || f.Verdict != nil || f.BlockingFlags != nil || f.Suppressed != nil {
			return ErrMalformed
		}
		return nil
	}
	if f.Status == nil || !slices.Contains(statuses, *f.Status) || f.Visibility == nil || !slices.Contains(visibilities, *f.Visibility) ||
		f.Encrypted == nil || f.HasPassword == nil || f.BurnAfterRead == nil || f.CreatedAt == nil || f.Revision == nil ||
		f.Title == nil || f.Verdict == nil || !slices.Contains(verdicts, *f.Verdict) || f.BlockingFlags == nil ||
		f.OpenReports == nil || f.SevereReports == nil || f.Suppressed == nil {
		return ErrMalformed
	}
	if f.MaxViews != nil && *f.MaxViews < 1 || *f.Revision < 1 || *f.Revision > 100 || *f.OpenReports < 0 ||
		*f.SevereReports < 0 || *f.SevereReports > *f.OpenReports || len(*f.Title) > 4096 {
		return ErrMalformed
	}
	if f.Purpose != nil && *f.Purpose != "bio" {
		return ErrMalformed
	}
	created, err := time.Parse(time.RFC3339, *f.CreatedAt)
	if err != nil {
		return ErrMalformed
	}
	f.Created = created.UTC()
	if f.ExpiresAt != nil {
		e, err := time.Parse(time.RFC3339, *f.ExpiresAt)
		if err != nil {
			return ErrMalformed
		}
		e = e.UTC()
		f.Expires = &e
	}
	if f.Kind != nil && !slices.Contains(kinds, *f.Kind) {
		return ErrMalformed
	}
	if f.Lang != nil && *f.Lang != "und" && !config.IsLocale(*f.Lang) {
		return ErrMalformed
	}
	if f.LineCount != nil && *f.LineCount < 0 || f.SizeBytes != nil && (*f.SizeBytes < 0 || *f.SizeBytes > 2<<20) {
		return ErrMalformed
	}
	if f.NetworkTag != nil && !tagPattern.MatchString(*f.NetworkTag) {
		return ErrMalformed
	}
	if f.Photos != nil && (*f.Photos < 0 || *f.Photos > MaxPhotos) || f.PhotosHeld != nil && (*f.PhotosHeld < 0 || *f.PhotosHeld > MaxPhotos) {
		return ErrMalformed
	}
	seen := map[string]bool{}
	for _, t := range f.BlockingFlags {
		if !slices.Contains(blockingTypes, t) || seen[t] {
			return ErrMalformed
		}
		seen[t] = true
	}
	if a := f.Author; a != nil {
		if !uuidPattern.MatchString(a.UserID) || !usernamePattern.MatchString(a.Username) || a.Banned == nil || a.Restricted == nil {
			return ErrMalformed
		}
		if a.Rank != nil && *a.Rank != "rich" && *a.Rank != "elite" {
			return ErrMalformed
		}
	}
	return nil
}

func (c *Client) Facts(ctx context.Context, ids []string) (map[string]*Facts, error) {
	out := make(map[string]*Facts, len(ids))
	for start := 0; start < len(ids); start += FactsBatch {
		batch := ids[start:min(start+FactsBatch, len(ids))]
		var resp struct {
			Items []*Facts `json:"items"`
		}
		if err := c.rpc.Post(ctx, "/internal/v1/channel/facts", map[string]any{"paste_ids": batch}, &resp); err != nil {
			return nil, err
		}
		if len(resp.Items) != len(batch) {
			return nil, ErrMalformed
		}
		for i, f := range resp.Items {
			if f == nil {
				return nil, ErrMalformed
			}
			if err := f.validate(batch[i]); err != nil {
				return nil, err
			}
			out[batch[i]] = f
		}
	}
	return out, nil
}

type Recent struct {
	PasteID   string `json:"paste_id"`
	CreatedAt string `json:"created_at"`
}

type RecentPage struct {
	Items []Recent `json:"items"`
	Next  *string  `json:"next"`
}

func (c *Client) Recent(ctx context.Context, since time.Time, after string, limit int) (RecentPage, error) {
	q := rpc.Query{{"since", since.UTC().Format(time.RFC3339)}, {"limit", strconv.Itoa(limit)}}
	if after != "" {
		q = append(q, [2]string{"after", after})
	}
	var p RecentPage
	if err := c.rpc.Get(ctx, "/internal/v1/channel/recent", q, &p); err != nil {
		return RecentPage{}, err
	}
	if p.Items == nil || len(p.Items) > limit || p.Next != nil && !cursorPattern.MatchString(*p.Next) {
		return RecentPage{}, ErrMalformed
	}
	for _, it := range p.Items {
		if !pasteIDPattern.MatchString(it.PasteID) {
			return RecentPage{}, ErrMalformed
		}
		if _, err := time.Parse(time.RFC3339, it.CreatedAt); err != nil {
			return RecentPage{}, ErrMalformed
		}
	}
	return p, nil
}
