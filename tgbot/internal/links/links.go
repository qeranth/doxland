package links

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"hash/fnv"
	"regexp"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/seal"
)

const (
	TokenTTL      = 600 * time.Second
	UnlinkWindow  = 10 * time.Minute
	FreshFor      = time.Hour
	RecentWindow  = 7 * 24 * time.Hour
	MethodDeep    = "deep_link"
	MethodWidget  = "widget"
	claimIDBytes  = 16
	tokenBytes    = 32
	tokenParamLen = 46
	actorTagLen   = 12
)

var (
	ErrAlreadyLinked = errors.New("links: account already linked")
	ErrNotLinked     = errors.New("links: not linked")
	ErrTelegramTaken = errors.New("links: telegram account linked to another account")

	tokenParam      = regexp.MustCompile(`^lk_[A-Za-z0-9_-]{43}$`)
	claimIDPattern  = regexp.MustCompile(`^[A-Za-z0-9_-]{22}$`)
	usernamePattern = regexp.MustCompile(`^[A-Za-z0-9_]{4,32}$`)
	languagePattern = regexp.MustCompile(`^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8}){0,3}$`)
)

type Service struct {
	Pool        *db.Pool
	Store       *keystore.Store
	Pepper      []byte
	BotUsername func() string
	Now         func() time.Time
	OnUsername  func()
}

func ActorTag(tag []byte) string {
	return hex.EncodeToString(tag)[:actorTagLen]
}

func (s *Service) UserTag(ctx context.Context, tgUserID int64) ([]byte, error) {
	t, err := s.Store.Tagger(ctx)
	if err != nil {
		return nil, err
	}
	defer t.Wipe()
	return t.User(tgUserID), nil
}

func lastSeen(now time.Time) time.Time {
	return keystore.Day(now)
}

func (s *Service) tokenHash(token string) []byte {
	m := hmac.New(sha256.New, s.Pepper)
	m.Write([]byte(token))
	return m.Sum(nil)
}

func random(n int) string {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return base64.RawURLEncoding.EncodeToString(b)
}

func UserKey(tag []byte) int32 {
	h := fnv.New32a()
	h.Write(tag)
	return int32(h.Sum32())
}

func LockTg(ctx context.Context, tx pgx.Tx, tag []byte) error {
	_, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock($1, $2)", db.LockTgUser, UserKey(tag))
	return db.Op("links: lock a telegram user", err)
}

type Token struct {
	DeepLink  string
	ExpiresAt time.Time
}

func (s *Service) IssueToken(ctx context.Context, userID, username string, actor audit.Actor) (Token, error) {
	now := s.Now().UTC().Truncate(time.Microsecond)
	token := random(tokenBytes)
	expires := now.Add(TokenTTL)
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		var linked bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM links WHERE user_id = $1)", userID).Scan(&linked); err != nil {
			return err
		}
		if linked {
			return ErrAlreadyLinked
		}
		if _, err := tx.Exec(ctx, "DELETE FROM link_tokens WHERE user_id = $1", userID); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, `INSERT INTO link_tokens (token_hash, user_id, doxland_username, created_at, expires_at)
VALUES ($1, $2, $3, $4, $5)`, s.tokenHash(token), userID, username, now, expires); err != nil {
			return err
		}
		return audit.Append(ctx, tx, audit.Entry{Actor: actor, Action: "link.token", TargetType: "link_token", TargetID: userID,
			Details: map[string]any{"expires_in": int64(TokenTTL / time.Second)}})
	})
	if err != nil {
		return Token{}, err
	}
	return Token{DeepLink: "https://t.me/" + s.BotUsername() + "?start=lk_" + token, ExpiresAt: expires}, nil
}

type ClaimOutcome int

const (
	ClaimInvalid ClaimOutcome = iota
	ClaimAlready
	ClaimOtherAccount
	ClaimConfirm
)

type Claim struct {
	Outcome  ClaimOutcome
	ClaimID  string
	Username string
}

func IsTokenParam(param string) bool {
	return len(param) == tokenParamLen && tokenParam.MatchString(param)
}

func (s *Service) Claim(ctx context.Context, tgUserID int64, param string) (Claim, error) {
	if !IsTokenParam(param) {
		return Claim{Outcome: ClaimInvalid}, nil
	}
	hash := s.tokenHash(param[3:])
	now := s.Now().UTC()
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return Claim{}, err
	}
	var out Claim
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		out = Claim{Outcome: ClaimInvalid}
		if err := LockTg(ctx, tx, tag); err != nil {
			return err
		}
		var username string
		var expires time.Time
		var claimed []byte
		err := tx.QueryRow(ctx, `SELECT doxland_username, expires_at, claimed_tag FROM link_tokens WHERE token_hash = $1 FOR UPDATE`, hash).
			Scan(&username, &expires, &claimed)
		if errors.Is(err, pgx.ErrNoRows) {
			return nil
		}
		if err != nil {
			return err
		}
		if !now.Before(expires) || claimed != nil {
			return nil
		}
		var linkedTo string
		err = tx.QueryRow(ctx, "SELECT doxland_username FROM links WHERE tg_tag = $1", tag).Scan(&linkedTo)
		switch {
		case err == nil && linkedTo == username:
			out = Claim{Outcome: ClaimAlready, Username: linkedTo}
			return nil
		case err == nil:
			out = Claim{Outcome: ClaimOtherAccount}
			return nil
		case !errors.Is(err, pgx.ErrNoRows):
			return err
		}
		claimID := random(claimIDBytes)
		if _, err := tx.Exec(ctx, `UPDATE link_tokens SET claim_id = $2, claimed_tag = $3, claimed_at = $4 WHERE token_hash = $1`,
			hash, claimID, tag, now); err != nil {
			return err
		}
		out = Claim{Outcome: ClaimConfirm, ClaimID: claimID, Username: username}
		return nil
	})
	return out, err
}

type ConfirmOutcome int

const (
	ConfirmInvalid ConfirmOutcome = iota
	ConfirmAccountTaken
	ConfirmOtherAccount
	ConfirmDone
	ConfirmCancelled
)

type Confirmation struct {
	Outcome  ConfirmOutcome
	UserID   string
	Username string
}

func (s *Service) Confirm(ctx context.Context, tgUserID int64, claimID string, accept bool) (Confirmation, error) {
	if !claimIDPattern.MatchString(claimID) {
		return Confirmation{Outcome: ConfirmInvalid}, nil
	}
	now := s.Now().UTC()
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return Confirmation{}, err
	}
	var out Confirmation
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		out = Confirmation{Outcome: ConfirmInvalid}
		if err := LockTg(ctx, tx, tag); err != nil {
			return err
		}
		var hash []byte
		var userID, username string
		var expires time.Time
		var claimedBy []byte
		err := tx.QueryRow(ctx, `SELECT token_hash, user_id::text, doxland_username, expires_at, claimed_tag FROM link_tokens
WHERE claim_id = $1 FOR UPDATE`, claimID).Scan(&hash, &userID, &username, &expires, &claimedBy)
		if errors.Is(err, pgx.ErrNoRows) {
			return nil
		}
		if err != nil {
			return err
		}
		if !now.Before(expires) || !hmac.Equal(claimedBy, tag) {
			return nil
		}
		if !accept {
			if _, err := tx.Exec(ctx, "DELETE FROM link_tokens WHERE token_hash = $1", hash); err != nil {
				return err
			}
			out = Confirmation{Outcome: ConfirmCancelled, UserID: userID, Username: username}
			return nil
		}
		var taken bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM links WHERE user_id = $1)", userID).Scan(&taken); err != nil {
			return err
		}
		if taken {
			out = Confirmation{Outcome: ConfirmAccountTaken}
			return nil
		}
		var other bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM links WHERE tg_tag = $1)", tag).Scan(&other); err != nil {
			return err
		}
		if other {
			out = Confirmation{Outcome: ConfirmOtherAccount}
			return nil
		}
		if err := s.EnsureUser(ctx, tx, tag, tgUserID, now); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, `INSERT INTO links (user_id, doxland_username, tg_tag, hidden, method, linked_at)
VALUES ($1, $2, $3, false, $4, $5)`, userID, username, tag, MethodDeep, now); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "DELETE FROM link_tokens WHERE token_hash = $1", hash); err != nil {
			return err
		}
		if err := MarkAuthorDirty(ctx, tx, userID, now, DirtyRecent); err != nil {
			return err
		}
		if err := ReportLink(ctx, tx, userID, true, now); err != nil {
			return err
		}
		out = Confirmation{Outcome: ConfirmDone, UserID: userID, Username: username}
		return audit.Append(ctx, tx, audit.Entry{Actor: audit.TelegramUser(ActorTag(tag)), Action: "link.create", TargetType: "link",
			TargetID: userID, Details: map[string]any{"method": MethodDeep}})
	})
	if err != nil && db.UniqueViolation(err, "") {
		return Confirmation{Outcome: ConfirmOtherAccount}, nil
	}
	return out, err
}

type DirtyScope int

const (
	DirtyRecent DirtyScope = iota
	DirtyAll
	DirtyIdentity
)

func MarkAuthorDirty(ctx context.Context, tx pgx.Tx, userID string, now time.Time, scope DirtyScope) error {
	q := `UPDATE announcements SET dirty = true, updated_at = $2, identity_changed = identity_changed OR ($5 AND state = 'live')
WHERE author_user_id = $1 AND state IN ('tracking', 'queued', 'live') AND (state <> 'live' OR NOT $3 OR posted_at > $4)`
	_, err := tx.Exec(ctx, q, userID, now, scope == DirtyRecent, now.Add(-RecentWindow), scope == DirtyIdentity)
	return db.Op("links: mark an author's announcements dirty", err)
}

type Link struct {
	UserID       string
	Username     string
	TgTag        []byte
	TgUserID     int64
	Hidden       bool
	Method       string
	LinkedAt     time.Time
	TgUsername   *string
	SeenAt       *time.Time
	BlockedBot   bool
	Locale       *string
	LanguageCode *string
}

const linkColumns = `l.user_id::text, l.doxland_username, l.tg_tag, u.tg_user_id_sealed, l.hidden, l.method, l.linked_at,
u.username_sealed, u.username_v, u.username_seen_at, u.blocked_bot, u.locale_override, u.language_code`

func (s *Service) scanLink(ctx context.Context, q keystore.Reader, row pgx.Row) (*Link, error) {
	var l Link
	var sealedID, sealedName []byte
	var version int32
	err := row.Scan(&l.UserID, &l.Username, &l.TgTag, &sealedID, &l.Hidden, &l.Method, &l.LinkedAt, &sealedName, &version, &l.SeenAt,
		&l.BlockedBot, &l.Locale, &l.LanguageCode)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if l.TgUserID, err = s.OpenID(ctx, q, l.TgTag, sealedID); err != nil {
		return nil, err
	}
	if sealedName != nil {
		name, err := s.Store.OpenUser(ctx, q, l.TgTag, seal.TgUsername, keystore.UsernameBinding(l.TgTag, version), sealedName)
		if err != nil {
			return nil, err
		}
		v := string(name)
		l.TgUsername = &v
	}
	return &l, nil
}

var ErrSealedID = errors.New("links: sealed telegram id does not match its tag")

func (s *Service) OpenID(ctx context.Context, q keystore.Reader, tag, sealedID []byte) (int64, error) {
	rec, err := s.Store.OpenUser(ctx, q, tag, seal.TgUserID, keystore.UserIDBinding(tag), sealedID)
	if err != nil {
		return 0, err
	}
	id, ok := seal.UserIDFromRecord(rec)
	if !ok {
		return 0, ErrSealedID
	}
	want, err := s.UserTag(ctx, id)
	if err != nil {
		return 0, err
	}
	if !hmac.Equal(want, tag) {
		return 0, ErrSealedID
	}
	return id, nil
}

func (s *Service) ByUser(ctx context.Context, q keystore.Reader, userID string) (*Link, error) {
	return s.scanLink(ctx, q, q.QueryRow(ctx, "SELECT "+linkColumns+" FROM links l JOIN users u ON u.tag = l.tg_tag WHERE l.user_id = $1",
		userID))
}

func (s *Service) ByTelegram(ctx context.Context, q keystore.Reader, tgUserID int64) (*Link, error) {
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return nil, err
	}
	return s.scanLink(ctx, q, q.QueryRow(ctx, "SELECT "+linkColumns+" FROM links l JOIN users u ON u.tag = l.tg_tag WHERE l.tg_tag = $1", tag))
}

func (s *Service) EnsureUser(ctx context.Context, tx pgx.Tx, tag []byte, tgUserID int64, now time.Time) error {
	var exists bool
	if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM users WHERE tag = $1)", tag).Scan(&exists); err != nil {
		return db.Op("links: look up a telegram user", err)
	}
	if exists {
		return nil
	}
	sealedID, err := s.Store.SealUser(ctx, tx, tag, seal.TgUserID, keystore.UserIDBinding(tag), seal.UserIDRecord(tgUserID))
	if err != nil {
		return err
	}
	_, err = tx.Exec(ctx, `INSERT INTO users (tag, tg_user_id_sealed, first_seen_at, last_seen_at) VALUES ($1, $2, $3, $4)
ON CONFLICT (tag) DO NOTHING`, tag, sealedID, now, lastSeen(now))
	return db.Op("links: create a telegram user", err)
}

func (s *Service) Pending(ctx context.Context, userID string) (*time.Time, error) {
	var expires time.Time
	err := s.Pool.QueryRow(ctx, "SELECT expires_at FROM link_tokens WHERE user_id = $1 AND expires_at > $2",
		userID, s.Now().UTC()).Scan(&expires)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, db.Op("links: read a pending token", err)
	}
	return &expires, nil
}

func ShownHandle(l *Link, now time.Time) (string, bool) {
	if l == nil || l.Hidden || l.BlockedBot || l.TgUsername == nil || l.SeenAt == nil || now.Sub(*l.SeenAt) > FreshFor {
		return "", false
	}
	return *l.TgUsername, true
}

func (s *Service) Unlink(ctx context.Context, userID string, actor audit.Actor, reason string) (*Link, error) {
	var removed *Link
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		l, err := s.ByUser(ctx, tx, userID)
		if err != nil {
			return err
		}
		if l == nil {
			return ErrNotLinked
		}
		if err := LockTg(ctx, tx, l.TgTag); err != nil {
			return err
		}
		if err := s.remove(ctx, tx, l, actor, reason); err != nil {
			return err
		}
		removed = l
		return nil
	})
	return removed, err
}

func (s *Service) UnlinkTelegram(ctx context.Context, tgUserID int64, messageDate time.Time) (*Link, error) {
	now := s.Now().UTC()
	if now.Sub(messageDate) > UnlinkWindow || messageDate.After(now.Add(time.Minute)) {
		return nil, ErrNotLinked
	}
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return nil, err
	}
	var removed *Link
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		if err := LockTg(ctx, tx, tag); err != nil {
			return err
		}
		l, err := s.ByTelegram(ctx, tx, tgUserID)
		if err != nil {
			return err
		}
		if l == nil {
			return ErrNotLinked
		}
		if err := s.remove(ctx, tx, l, audit.TelegramUser(ActorTag(tag)), ""); err != nil {
			return err
		}
		removed = l
		return nil
	})
	return removed, err
}

func ReportLink(ctx context.Context, tx pgx.Tx, userID string, linked bool, now time.Time) error {
	_, err := tx.Exec(ctx, `INSERT INTO notify_links (user_id, linked, queued_at, attempts, next_at) VALUES ($1, $2, $3, 0, $3)
ON CONFLICT (user_id) DO UPDATE SET linked = EXCLUDED.linked, queued_at = EXCLUDED.queued_at, attempts = 0, next_at = EXCLUDED.next_at`,
		userID, linked, now)
	return db.Op("links: queue a link report", err)
}

func (s *Service) remove(ctx context.Context, tx pgx.Tx, l *Link, actor audit.Actor, reason string) error {
	if _, err := tx.Exec(ctx, "DELETE FROM links WHERE user_id = $1", l.UserID); err != nil {
		return db.Op("links: remove a link", err)
	}
	if err := ReportLink(ctx, tx, l.UserID, false, s.Now().UTC()); err != nil {
		return err
	}
	if err := MarkAuthorDirty(ctx, tx, l.UserID, s.Now().UTC(), DirtyIdentity); err != nil {
		return err
	}
	return audit.Append(ctx, tx, audit.Entry{Actor: actor, Action: "link.remove", TargetType: "link", TargetID: l.UserID, Reason: reason,
		Details: map[string]any{"method": l.Method}})
}

func (s *Service) SetHidden(ctx context.Context, userID string, hidden bool, actor audit.Actor) (*Link, error) {
	var out *Link
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		l, err := s.ByUser(ctx, tx, userID)
		if err != nil {
			return err
		}
		if l == nil {
			return ErrNotLinked
		}
		out, err = s.setHidden(ctx, tx, l, hidden, actor)
		return err
	})
	return out, err
}

func (s *Service) SetHiddenTelegram(ctx context.Context, tgUserID int64, hidden bool) (*Link, error) {
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return nil, err
	}
	var out *Link
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		if err := LockTg(ctx, tx, tag); err != nil {
			return err
		}
		l, err := s.ByTelegram(ctx, tx, tgUserID)
		if err != nil {
			return err
		}
		if l == nil {
			return ErrNotLinked
		}
		out, err = s.setHidden(ctx, tx, l, hidden, audit.TelegramUser(ActorTag(tag)))
		return err
	})
	return out, err
}

func (s *Service) setHidden(ctx context.Context, tx pgx.Tx, l *Link, hidden bool, actor audit.Actor) (*Link, error) {
	if _, err := tx.Exec(ctx, "SELECT 1 FROM links WHERE user_id = $1 FOR UPDATE", l.UserID); err != nil {
		return nil, err
	}
	if l.Hidden == hidden {
		return l, nil
	}
	if _, err := tx.Exec(ctx, "UPDATE links SET hidden = $2 WHERE user_id = $1", l.UserID, hidden); err != nil {
		return nil, err
	}
	scope := DirtyRecent
	if hidden {
		scope = DirtyIdentity
	}
	if err := MarkAuthorDirty(ctx, tx, l.UserID, s.Now().UTC(), scope); err != nil {
		return nil, err
	}
	action := "link.show"
	if hidden {
		action = "link.hide"
	}
	l.Hidden = hidden
	return l, audit.Append(ctx, tx, audit.Entry{Actor: actor, Action: action, TargetType: "link", TargetID: l.UserID})
}

func (s *Service) Erase(ctx context.Context, userID string, actor audit.Actor) error {
	return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		l, err := s.ByUser(ctx, tx, userID)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "DELETE FROM link_tokens WHERE user_id = $1", userID); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "DELETE FROM invoice_links WHERE user_id = $1", userID); err != nil {
			return err
		}
		if l == nil {
			return nil
		}
		if err := LockTg(ctx, tx, l.TgTag); err != nil {
			return err
		}
		return s.remove(ctx, tx, l, actor, "erase")
	})
}

type From struct {
	ID           int64
	Username     string
	LanguageCode string
}

func cleanUsername(u string) *string {
	if !usernamePattern.MatchString(u) {
		return nil
	}
	return &u
}

func cleanLanguage(l string) *string {
	if !languagePattern.MatchString(l) {
		return nil
	}
	return &l
}

type Refresh struct {
	Locale       *string
	LanguageCode *string
}

func (s *Service) Touch(ctx context.Context, from From) (Refresh, error) {
	return s.touch(ctx, from, true)
}

func (s *Service) RefreshHandle(ctx context.Context, tgUserID int64, username string) error {
	_, err := s.touch(ctx, From{ID: tgUserID, Username: username}, false)
	return err
}

func (s *Service) touch(ctx context.Context, from From, interaction bool) (Refresh, error) {
	var out Refresh
	run := func() error {
		return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
			r, err := s.TouchTx(ctx, tx, from, interaction)
			out = r
			return err
		})
	}
	err := run()
	if err != nil && db.UniqueViolation(err, "users_username_tag") {
		err = run()
	}
	return out, err
}

func (s *Service) TouchTx(ctx context.Context, tx pgx.Tx, from From, interaction bool) (Refresh, error) {
	now := s.Now().UTC()
	t, err := s.Store.Tagger(ctx)
	if err != nil {
		return Refresh{}, err
	}
	defer t.Wipe()
	tag := t.User(from.ID)
	if err := LockTg(ctx, tx, tag); err != nil {
		return Refresh{}, err
	}
	username := cleanUsername(from.Username)
	language := cleanLanguage(from.LanguageCode)
	var nameTag []byte
	if username != nil {
		nameTag = t.Username(*username)
		rows, err := tx.Query(ctx, `UPDATE users SET username_sealed = NULL, username_tag = NULL, username_v = username_v + 1
WHERE username_tag = $1 AND tag <> $2 RETURNING tag`, nameTag, tag)
		if err != nil {
			return Refresh{}, err
		}
		stale, err := pgx.CollectRows(rows, pgx.RowTo[[]byte])
		if err != nil {
			return Refresh{}, err
		}
		for _, other := range stale {
			if err := s.handleChanged(ctx, tx, other, now, false, true); err != nil {
				return Refresh{}, err
			}
		}
	}
	var previous []byte
	var version int32
	var existed bool
	err = tx.QueryRow(ctx, "SELECT username_tag, username_v FROM users WHERE tag = $1 FOR UPDATE", tag).Scan(&previous, &version)
	switch {
	case err == nil:
		existed = true
	case !errors.Is(err, pgx.ErrNoRows):
		return Refresh{}, err
	}
	changed := !bytes.Equal(previous, nameTag)
	if existed && changed {
		version++
	}
	var sealedName []byte
	if username != nil && (!existed || changed) {
		if sealedName, err = s.Store.SealUser(ctx, tx, tag, seal.TgUsername, keystore.UsernameBinding(tag, version), []byte(*username)); err != nil {
			return Refresh{}, err
		}
	}
	var out Refresh
	switch {
	case !existed:
		sealedID, err := s.Store.SealUser(ctx, tx, tag, seal.TgUserID, keystore.UserIDBinding(tag), seal.UserIDRecord(from.ID))
		if err != nil {
			return Refresh{}, err
		}
		err = tx.QueryRow(ctx, `INSERT INTO users (tag, tg_user_id_sealed, username_sealed, username_tag, username_v, username_seen_at,
language_code, first_seen_at, last_seen_at)
VALUES ($1, $2, $3, $4, 0, $5, $6, $5, $7) RETURNING locale_override, language_code`, tag, sealedID, sealedName, nameTag, now, language,
			lastSeen(now)).Scan(&out.Locale, &out.LanguageCode)
		if err != nil {
			return Refresh{}, err
		}
	case changed:
		err = tx.QueryRow(ctx, `UPDATE users SET username_sealed = $2, username_tag = $3, username_v = $4, username_seen_at = $5,
language_code = CASE WHEN $6 THEN $7 ELSE language_code END,
last_seen_at = CASE WHEN $6 THEN $8 ELSE last_seen_at END,
blocked_bot = CASE WHEN $6 THEN false ELSE blocked_bot END
WHERE tag = $1 RETURNING locale_override, language_code`, tag, sealedName, nameTag, version, now, interaction, language, lastSeen(now)).
			Scan(&out.Locale, &out.LanguageCode)
	default:
		err = tx.QueryRow(ctx, `UPDATE users SET username_seen_at = $2,
language_code = CASE WHEN $3 THEN $4 ELSE language_code END,
last_seen_at = CASE WHEN $3 THEN $5 ELSE last_seen_at END,
blocked_bot = CASE WHEN $3 THEN false ELSE blocked_bot END
WHERE tag = $1 RETURNING locale_override, language_code`, tag, now, interaction, language, lastSeen(now)).Scan(&out.Locale, &out.LanguageCode)
	}
	if err != nil {
		return Refresh{}, err
	}
	if existed && changed {
		if err := s.handleChanged(ctx, tx, tag, now, true, previous != nil); err != nil {
			return Refresh{}, err
		}
	}
	return out, nil
}

func (s *Service) handleChanged(ctx context.Context, tx pgx.Tx, tag []byte, now time.Time, own, hadHandle bool) error {
	var userID string
	err := tx.QueryRow(ctx, "SELECT user_id::text FROM links WHERE tg_tag = $1", tag).Scan(&userID)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	scope := DirtyRecent
	if hadHandle {
		scope = DirtyIdentity
	}
	if err := MarkAuthorDirty(ctx, tx, userID, now, scope); err != nil {
		return err
	}
	if s.OnUsername != nil {
		s.OnUsername()
	}
	reason := "renamed"
	if !own {
		reason = "taken_by_other"
	}
	return audit.Append(ctx, tx, audit.Entry{Actor: audit.System, Action: "link.username", TargetType: "link", TargetID: userID,
		Details: map[string]any{"change": reason}})
}

func (s *Service) SetBlocked(ctx context.Context, tgUserID int64) error {
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return err
	}
	return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		return s.SetBlockedTx(ctx, tx, tag)
	})
}

func (s *Service) SetBlockedTx(ctx context.Context, tx pgx.Tx, tag []byte) error {
	ct, err := tx.Exec(ctx, "UPDATE users SET blocked_bot = true WHERE tag = $1 AND NOT blocked_bot", tag)
	if err != nil {
		return db.Op("links: mark the bot blocked", err)
	}
	if ct.RowsAffected() == 0 {
		return nil
	}
	var userID string
	err = tx.QueryRow(ctx, "SELECT user_id::text FROM links WHERE tg_tag = $1", tag).Scan(&userID)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return db.Op("links: read the link of a blocking user", err)
	}
	return MarkAuthorDirty(ctx, tx, userID, s.Now().UTC(), DirtyRecent)
}

func (s *Service) SetLocale(ctx context.Context, tgUserID int64, locale *string) error {
	tag, err := s.UserTag(ctx, tgUserID)
	if err != nil {
		return err
	}
	_, err = s.Pool.Exec(ctx, "UPDATE users SET locale_override = $2 WHERE tag = $1", tag, locale)
	return db.Op("links: set the bot language", err)
}
