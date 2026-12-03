package widget

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/links"
)

const (
	maxFields   = 10
	maxValue    = 512
	pastWindow  = 300 * time.Second
	futureSkew  = 30 * time.Second
	replayAfter = 600 * time.Second
	maxID       = int64(1) << 53
)

var (
	ErrInvalid = errors.New("widget: invalid")

	keyPattern      = regexp.MustCompile(`^[a-z_]{1,32}$`)
	hashPattern     = regexp.MustCompile(`^[0-9a-f]{64}$`)
	decimalPattern  = regexp.MustCompile(`^[1-9][0-9]{0,15}$`)
	usernamePattern = regexp.MustCompile(`^[A-Za-z0-9_]{4,32}$`)
)

type Verified struct {
	ID       int64
	Username string
	AuthDate time.Time
	Hash     []byte
}

func DataCheckString(fields map[string]string) string {
	keys := make([]string, 0, len(fields))
	for k := range fields {
		if k != "hash" {
			keys = append(keys, k)
		}
	}
	slices.Sort(keys)
	parts := make([]string, len(keys))
	for i, k := range keys {
		parts[i] = k + "=" + fields[k]
	}
	return strings.Join(parts, "\n")
}

func Sign(botToken string, fields map[string]string) string {
	secret := sha256.Sum256([]byte(botToken))
	m := hmac.New(sha256.New, secret[:])
	m.Write([]byte(DataCheckString(fields)))
	return hex.EncodeToString(m.Sum(nil))
}

func Verify(fields map[string]string, botToken string, now time.Time) (Verified, error) {
	if len(fields) > maxFields {
		return Verified{}, ErrInvalid
	}
	for k, v := range fields {
		if !keyPattern.MatchString(k) || len(v) > maxValue || strings.ContainsAny(v, "\n\x00") {
			return Verified{}, ErrInvalid
		}
	}
	id, okID := fields["id"]
	authDate, okDate := fields["auth_date"]
	hash, okHash := fields["hash"]
	if !okID || !okDate || !okHash || !hashPattern.MatchString(hash) {
		return Verified{}, ErrInvalid
	}
	want, err := hex.DecodeString(Sign(botToken, fields))
	if err != nil {
		return Verified{}, ErrInvalid
	}
	got, err := hex.DecodeString(hash)
	if err != nil || !hmac.Equal(want, got) {
		return Verified{}, ErrInvalid
	}
	if !decimalPattern.MatchString(authDate) {
		return Verified{}, ErrInvalid
	}
	ts, err := strconv.ParseInt(authDate, 10, 64)
	if err != nil {
		return Verified{}, ErrInvalid
	}
	at := time.Unix(ts, 0).UTC()
	if at.Before(now.Add(-pastWindow)) || at.After(now.Add(futureSkew)) {
		return Verified{}, ErrInvalid
	}
	if !decimalPattern.MatchString(id) {
		return Verified{}, ErrInvalid
	}
	uid, err := strconv.ParseInt(id, 10, 64)
	if err != nil || uid < 1 || uid > maxID {
		return Verified{}, ErrInvalid
	}
	username := fields["username"]
	if _, ok := fields["username"]; ok && !usernamePattern.MatchString(username) {
		return Verified{}, ErrInvalid
	}
	return Verified{ID: uid, Username: username, AuthDate: at, Hash: got}, nil
}

var (
	ErrAlreadyLinked = errors.New("widget: account already linked")
	ErrTelegramTaken = errors.New("widget: telegram account taken")
)

type Service struct {
	Pool     *db.Pool
	Links    *links.Service
	BotToken string
	Enabled  bool
	Now      func() time.Time
}

func (s *Service) Link(ctx context.Context, userID, username string, fields map[string]string, actor audit.Actor) (*links.Link, error) {
	now := s.Now().UTC()
	v, err := Verify(fields, s.BotToken, now)
	if err != nil {
		return nil, err
	}
	replay := sha256.Sum256(v.Hash)
	tgTag, err := s.Links.UserTag(ctx, v.ID)
	if err != nil {
		return nil, err
	}
	var out *links.Link
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		tag, err := tx.Exec(ctx, "INSERT INTO widget_replays (hash, expires_at) VALUES ($1, $2) ON CONFLICT (hash) DO NOTHING",
			replay[:], v.AuthDate.Add(replayAfter))
		if err != nil {
			return err
		}
		if tag.RowsAffected() != 1 {
			return ErrInvalid
		}
		if err := links.LockTg(ctx, tx, tgTag); err != nil {
			return err
		}
		existing, err := s.Links.ByUser(ctx, tx, userID)
		if err != nil {
			return err
		}
		if existing != nil {
			return ErrAlreadyLinked
		}
		other, err := s.Links.ByTelegram(ctx, tx, v.ID)
		if err != nil {
			return err
		}
		if other != nil {
			return ErrTelegramTaken
		}
		if err := s.Links.EnsureUser(ctx, tx, tgTag, v.ID, now); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, `INSERT INTO links (user_id, doxland_username, tg_tag, hidden, method, linked_at)
VALUES ($1, $2, $3, false, $4, $5)`, userID, username, tgTag, links.MethodWidget, now); err != nil {
			return err
		}
		if err := links.ReportLink(ctx, tx, userID, true, now); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "DELETE FROM link_tokens WHERE user_id = $1", userID); err != nil {
			return err
		}
		if err := links.MarkAuthorDirty(ctx, tx, userID, now, links.DirtyRecent); err != nil {
			return err
		}
		if err := audit.Append(ctx, tx, audit.Entry{Actor: actor, Action: "link.create", TargetType: "link", TargetID: userID,
			Details: map[string]any{"method": links.MethodWidget}}); err != nil {
			return err
		}
		out, err = s.Links.ByUser(ctx, tx, userID)
		return err
	})
	if err != nil && db.UniqueViolation(err, "") {
		return nil, ErrTelegramTaken
	}
	return out, err
}
