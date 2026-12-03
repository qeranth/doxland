package channel

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log/slog"
	"slices"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/announce"
	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/render"
	"doxland/tgbot/internal/rpc"
)

const (
	decideBatch   = 100
	FeedInterval  = 30 * time.Second
	resyncAfter   = 10 * time.Minute
	gatherWait    = 10 * time.Second
	digestWait    = 60 * time.Second
	digestMin     = 3
	recentPages   = 200
	authorHour    = 3
	authorDay     = 12
	networkHour   = 5
	networkDay    = 20
	channelHour   = 120
	postsHour     = 30
	FactsMaxAge   = 30 * time.Second
	retentionDays = 90
	refreshOlder  = 1800
)

type Announcer struct {
	Pool       *db.Pool
	Core       *coreclient.Client
	Links      *links.Service
	Bot        *botapi.Client
	Catalog    *i18n.Catalog
	Config     announce.Config
	Base       string
	Locale     string
	ChatID     func() int64
	Metrics    *metrics.Registry
	Log        *slog.Logger
	Now        func() time.Time
	WakeSender func()
	Enabled    bool
	Keys       *keystore.Store

	signal    chan struct{}
	feedLog   throttle
	decideLog throttle
}

type throttle struct {
	mu    sync.Mutex
	last  time.Time
	count int
}

func (t *throttle) report(log *slog.Logger, msg string, err error, now time.Time) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.count++
	if now.Sub(t.last) < time.Minute {
		return
	}
	log.Warn(msg, "code", msg, "error", errorClass(err), "failures", t.count)
	t.last, t.count = now, 0
}

func (t *throttle) recovered(log *slog.Logger, msg string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if !t.last.IsZero() {
		log.Info(msg, "code", msg)
		t.last, t.count = time.Time{}, 0
	}
}

func errorClass(err error) string {
	if c := rpc.CodeOf(err); c != "" {
		return c
	}
	if errors.Is(err, coreclient.ErrMalformed) {
		return "malformed"
	}
	if errors.Is(err, context.DeadlineExceeded) || errors.Is(err, context.Canceled) {
		return "timeout"
	}
	return "database"
}

func (a *Announcer) Init() {
	a.signal = make(chan struct{}, 1)
}

func (a *Announcer) Wake() {
	select {
	case a.signal <- struct{}{}:
	default:
	}
}

func (a *Announcer) renderer() render.Renderer {
	return render.Renderer{Catalog: a.Catalog, Locale: a.Locale, Base: a.Base, Tag: a.renderedTag}
}

func (a *Announcer) renderedTag(canonical []byte) ([32]byte, error) {
	var out [32]byte
	t, err := a.Keys.Tagger(context.Background())
	if err != nil {
		return out, err
	}
	defer t.Wipe()
	copy(out[:], t.Rendered(string(canonical)))
	return out, nil
}

func ToDecide(f *coreclient.Facts) announce.Facts {
	if f == nil || f.Exists == nil || !*f.Exists {
		return announce.Facts{Exists: false}
	}
	out := announce.Facts{
		Exists:        true,
		Status:        *f.Status,
		Visibility:    *f.Visibility,
		Encrypted:     *f.Encrypted,
		HasPassword:   *f.HasPassword,
		BurnAfterRead: *f.BurnAfterRead,
		MaxViews:      f.MaxViews != nil,
		Purpose:       f.Purpose != nil,
		CreatedAt:     f.Created,
		ExpiresAt:     f.Expires,
		Verdict:       verdict(f),
		BlockingFlags: len(f.BlockingFlags),
		OpenReports:   int(*f.OpenReports),
		SevereReports: int(*f.SevereReports),
		Suppressed:    *f.Suppressed,
	}
	if f.Author != nil {
		out.AuthorBanned = *f.Author.Banned
		out.AuthorRestricted = *f.Author.Restricted
	}
	return out
}

func verdict(f *coreclient.Facts) string {
	if f.PhotosHeld != nil && *f.PhotosHeld > 0 && *f.Verdict != "flagged" {
		return "pending"
	}
	return *f.Verdict
}

func Item(f *coreclient.Facts, authors map[string]render.Author) render.Item {
	it := render.Item{PasteID: f.PasteID, Author: render.Author{Kind: render.AuthorGuest}}
	if f.Title != nil {
		it.Title = *f.Title
	}
	if f.Kind != nil {
		it.Kind = *f.Kind
	}
	if f.Lang != nil {
		it.Lang = *f.Lang
	}
	if f.LineCount != nil {
		it.Lines = *f.LineCount
	}
	if f.SizeBytes != nil {
		it.Size = *f.SizeBytes
	}
	if f.Photos != nil {
		it.Photos = *f.Photos
	}
	if f.Author != nil {
		if d, ok := authors[f.Author.UserID]; ok {
			it.Author = d
		} else {
			it.Author = render.Author{Kind: render.AuthorProfile, Username: f.Author.Username}
		}
		if f.Author.Rank != nil {
			it.Rank = *f.Author.Rank
		}
	}
	return it
}

func (a *Announcer) itemHash(it render.Item, single bool) ([]byte, error) {
	r := a.renderer()
	var p render.Post
	var err error
	if single {
		p, err = r.Single(it)
	} else {
		p, err = r.Digest([]render.Item{it})
	}
	if err != nil {
		return nil, err
	}
	return p.Hash[:], nil
}

type PostPayload struct {
	Text     string                      `json:"text"`
	Keyboard botapi.InlineKeyboardMarkup `json:"keyboard"`
	PasteIDs []string                    `json:"paste_ids"`
	Retracts []string                    `json:"retracts,omitempty"`
	ResendOf []string                    `json:"resend_of,omitempty"`
	FactsAt  int64                       `json:"facts_at,omitempty"`
	Hash     string                      `json:"hash"`
}

func payload(p render.Post, factsAt time.Time) PostPayload {
	ids := p.PasteIDs
	if ids == nil {
		ids = []string{}
	}
	return PostPayload{Text: p.Text, Keyboard: p.Keyboard, PasteIDs: ids, FactsAt: factsAt.Unix(), Hash: hex.EncodeToString(p.Hash[:])}
}

func (a *Announcer) FeedLoop(ctx context.Context) {
	if !a.Enabled {
		a.Log.Info("feed_off", "code", "feed_off")
		return
	}
	t := time.NewTimer(0)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
		full, err := a.FeedOnce(ctx)
		next := FeedInterval
		switch {
		case err != nil && ctx.Err() == nil:
			a.feedLog.report(a.Log, "feed_failed", err, a.Now())
		case err == nil:
			a.feedLog.recovered(a.Log, "feed_recovered")
			if full {
				next = 0
			}
		}
		t.Reset(next)
	}
}

func (a *Announcer) FeedOnce(ctx context.Context) (bool, error) {
	var after int64
	if err := a.Pool.QueryRow(ctx, "SELECT feed_after FROM bot_state WHERE id = 1").Scan(&after); err != nil {
		return false, err
	}
	feed, err := a.Core.Feed(ctx, after, coreclient.FeedPage)
	if err != nil {
		return false, err
	}
	if *feed.Gap {
		a.Log.Warn("channel_gap", "code", "channel_gap")
		return false, a.Resync(ctx)
	}
	if err := a.applyFeed(ctx, feed, after); err != nil {
		return false, err
	}
	return len(feed.Items) == coreclient.FeedPage, nil
}

func (a *Announcer) applyFeed(ctx context.Context, feed coreclient.Feed, after int64) error {
	now := a.Now().UTC()
	err := db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		for _, it := range feed.Items {
			if err := a.applyItem(ctx, tx, it, now); err != nil {
				return err
			}
		}
		_, err := tx.Exec(ctx, "UPDATE bot_state SET feed_after = $1, feed_synced_at = $2, updated_at = $2 WHERE id = 1 AND feed_after = $3",
			*feed.Tail, now, after)
		return err
	})
	if err != nil {
		return err
	}
	lag := 0.0
	if n := len(feed.Items); n > 0 {
		if at, err := time.Parse(time.RFC3339, feed.Items[n-1].At); err == nil {
			lag = max(0, now.Sub(at).Seconds())
		}
		a.Wake()
	}
	a.Metrics.Set("doxland_tg_feed_lag_seconds", lag)
	return nil
}

func (a *Announcer) applyItem(ctx context.Context, tx pgx.Tx, it coreclient.FeedItem, now time.Time) error {
	if it.UserID != nil {
		return markUser(ctx, tx, *it.UserID, now)
	}
	at, err := time.Parse(time.RFC3339, it.At)
	if err != nil {
		return err
	}
	if it.Cause == "created" || it.Cause == "edited" {
		_, err = tx.Exec(ctx, `INSERT INTO announcements (paste_id, state, paste_created_at, dirty, updated_at)
VALUES ($1, 'tracking', $2, true, $3)
ON CONFLICT (paste_id) DO UPDATE SET dirty = true, updated_at = $3
WHERE announcements.state IN ('tracking', 'queued', 'live')`, *it.PasteID, at.UTC(), now)
		return err
	}
	_, err = tx.Exec(ctx, `UPDATE announcements SET dirty = true, updated_at = $2 WHERE paste_id = $1 AND state IN ('tracking', 'queued', 'live')`,
		*it.PasteID, now)
	return err
}

func markUser(ctx context.Context, tx pgx.Tx, userID string, now time.Time) error {
	return links.MarkAuthorDirty(ctx, tx, userID, now, links.DirtyAll)
}

func (a *Announcer) Resync(ctx context.Context) error {
	now := a.Now().UTC()
	if err := db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		_, err := tx.Exec(ctx, `UPDATE announcements SET dirty = true, updated_at = $1
WHERE state IN ('tracking', 'queued') OR (state = 'live' AND posted_at > $2)`, now, now.Add(-links.RecentWindow))
		return err
	}); err != nil {
		return err
	}
	since := now.Add(-a.Config.Window)
	if back := now.Add(-coreclient.RecentMaxBack); since.Before(back) {
		since = back
	}
	cursor := ""
	for range recentPages {
		page, err := a.Core.Recent(ctx, since, cursor, coreclient.RecentLimit)
		if err != nil {
			return err
		}
		if err := db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
			for _, r := range page.Items {
				created, err := time.Parse(time.RFC3339, r.CreatedAt)
				if err != nil {
					return err
				}
				if _, err := tx.Exec(ctx, `INSERT INTO announcements (paste_id, state, paste_created_at, dirty, updated_at)
VALUES ($1, 'tracking', $2, true, $3) ON CONFLICT (paste_id) DO NOTHING`, r.PasteID, created.UTC(), now); err != nil {
					return err
				}
			}
			return nil
		}); err != nil {
			return err
		}
		if page.Next == nil {
			break
		}
		cursor = *page.Next
	}
	for {
		var after int64
		if err := a.Pool.QueryRow(ctx, "SELECT feed_after FROM bot_state WHERE id = 1").Scan(&after); err != nil {
			return err
		}
		feed, err := a.Core.Feed(ctx, after, coreclient.FeedPage)
		if err != nil {
			return err
		}
		if err := a.applyFeed(ctx, feed, after); err != nil {
			return err
		}
		if len(feed.Items) < coreclient.FeedPage {
			break
		}
	}
	a.Wake()
	return nil
}

func (a *Announcer) NeedsResync(ctx context.Context) (bool, error) {
	var synced *time.Time
	if err := a.Pool.QueryRow(ctx, "SELECT feed_synced_at FROM bot_state WHERE id = 1").Scan(&synced); err != nil {
		return false, db.Op("channel: read the feed sync time", err)
	}
	return synced == nil || a.Now().Sub(*synced) > resyncAfter, nil
}

func (a *Announcer) DecideLoop(ctx context.Context) {
	t := time.NewTimer(0)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-a.signal:
		case <-t.C:
		}
		for ctx.Err() == nil {
			n, err := a.DecideOnce(ctx)
			if err != nil {
				if ctx.Err() == nil {
					a.decideLog.report(a.Log, "decide_failed", err, a.Now())
				}
				break
			}
			a.decideLog.recovered(a.Log, "decide_recovered")
			if n < decideBatch {
				break
			}
		}
		t.Reset(time.Second)
	}
}

type row struct {
	PasteID          string
	State            string
	UpdatedAt        time.Time
	PostedAt         *time.Time
	ScanPendingSince *time.Time
	RenderedHash     []byte
	MessageID        *string
	ItemPosition     *int16
	CountedAt        *time.Time
	IdentityChanged  bool
}

const rowColumns = `paste_id, state, updated_at, posted_at, scan_pending_since, rendered_hash, message_id::text, item_position, counted_at,
identity_changed`

func scanRow(r pgx.CollectableRow) (row, error) {
	var x row
	err := r.Scan(&x.PasteID, &x.State, &x.UpdatedAt, &x.PostedAt, &x.ScanPendingSince, &x.RenderedHash, &x.MessageID, &x.ItemPosition,
		&x.CountedAt, &x.IdentityChanged)
	return x, err
}

func (a *Announcer) candidates(ctx context.Context, now time.Time) (map[string]time.Time, error) {
	rows, err := a.Pool.Query(ctx, `
(SELECT paste_id, updated_at FROM announcements
  WHERE dirty AND final_at IS NULL AND state IN ('tracking', 'queued', 'live') AND (state <> 'queued' OR message_id IS NULL)
    AND (state = 'live' OR $3)
  ORDER BY updated_at LIMIT $2)
UNION
(SELECT paste_id, updated_at FROM announcements
  WHERE state IN ('tracking', 'queued', 'live') AND due_at <= $1 AND (state <> 'queued' OR message_id IS NULL)
    AND (state = 'live' OR $3)
  ORDER BY due_at LIMIT $2)`, now, decideBatch, a.Enabled)
	if err != nil {
		return nil, err
	}
	out := map[string]time.Time{}
	for rows.Next() {
		var id string
		var at time.Time
		if err := rows.Scan(&id, &at); err != nil {
			rows.Close()
			return nil, err
		}
		if len(out) < decideBatch {
			out[id] = at
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(out) == 0 {
		return out, nil
	}
	ids := make([]string, 0, len(out))
	for id := range out {
		ids = append(ids, id)
	}
	sib, err := a.Pool.Query(ctx, `SELECT s.paste_id, s.updated_at FROM announcements c
JOIN announcements s ON s.message_id = c.message_id AND s.state = 'live'
WHERE c.paste_id = ANY($1) AND c.state = 'live' AND c.message_id IS NOT NULL`, ids)
	if err != nil {
		return nil, err
	}
	for sib.Next() {
		var id string
		var at time.Time
		if err := sib.Scan(&id, &at); err != nil {
			sib.Close()
			return nil, err
		}
		if _, ok := out[id]; !ok {
			out[id] = at
		}
	}
	return out, sib.Err()
}

func (a *Announcer) DecideOnce(ctx context.Context) (int, error) {
	now := a.Now().UTC()
	cands, err := a.candidates(ctx, now)
	if err != nil || len(cands) == 0 {
		return 0, err
	}
	ids := make([]string, 0, len(cands))
	for id := range cands {
		ids = append(ids, id)
	}
	slices.Sort(ids)
	facts, err := a.Core.Facts(ctx, ids)
	if err != nil {
		return 0, err
	}
	authors := a.authors(ctx, facts)
	factsAt := a.Now().UTC()
	err = db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		rows, err := tx.Query(ctx, "SELECT "+rowColumns+" FROM announcements WHERE paste_id = ANY($1) ORDER BY paste_id FOR UPDATE", ids)
		if err != nil {
			return err
		}
		list, err := pgx.CollectRows(rows, scanRow)
		if err != nil {
			return err
		}
		touched := map[string]bool{}
		for _, r := range list {
			if !r.UpdatedAt.Equal(cands[r.PasteID]) {
				continue
			}
			if r.State == announce.StateQueued && r.MessageID != nil {
				continue
			}
			f := facts[r.PasteID]
			msg, err := a.decideOne(ctx, tx, r, f, authors, factsAt)
			if err != nil {
				return err
			}
			if msg != "" {
				touched[msg] = true
			}
		}
		for msg := range touched {
			if err := a.planMessage(ctx, tx, msg, facts, authors, factsAt); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		return 0, err
	}
	a.WakeSender()
	return len(ids), nil
}

func (a *Announcer) caps(ctx context.Context, tx pgx.Tx, author, network *string, now time.Time) (bool, error) {
	if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock($1, 0)", db.LockCaps); err != nil {
		return false, err
	}
	var ah, ad, nh, nd, ch int64
	err := tx.QueryRow(ctx, `SELECT
    count(*) FILTER (WHERE author_user_id = $1 AND counted_at > $4),
    count(*) FILTER (WHERE author_user_id = $1),
    count(*) FILTER (WHERE network_tag = $2 AND counted_at > $4),
    count(*) FILTER (WHERE network_tag = $2),
    count(*) FILTER (WHERE counted_at > $4)
FROM announcements WHERE counted_at > $3 AND state IN ('queued', 'live', 'retracting', 'retracted')`,
		author, network, now.Add(-24*time.Hour), now.Add(-time.Hour)).Scan(&ah, &ad, &nh, &nd, &ch)
	if err != nil {
		return false, err
	}
	exceeded := ch >= channelHour
	if author != nil {
		exceeded = exceeded || ah >= authorHour || ad >= authorDay
	}
	if network != nil {
		exceeded = exceeded || nh >= networkHour || nd >= networkDay
	}
	return exceeded, nil
}

func (a *Announcer) freshHash(f *coreclient.Facts, authors map[string]render.Author, single bool) []byte {
	if f == nil || f.Exists == nil || !*f.Exists {
		return nil
	}
	h, err := a.itemHash(Item(f, authors), single)
	if err != nil {
		return nil
	}
	return h
}

func (a *Announcer) messageKind(ctx context.Context, tx pgx.Tx, id string) (string, error) {
	var kind string
	err := tx.QueryRow(ctx, "SELECT kind FROM channel_messages WHERE id = $1", id).Scan(&kind)
	return kind, db.Op("channel: read a message kind", err)
}

func (a *Announcer) decideOne(ctx context.Context, tx pgx.Tx, r row, f *coreclient.Facts, authors map[string]render.Author, now time.Time) (string, error) {
	df := ToDecide(f)
	st := announce.State{State: r.State, PostedAt: r.PostedAt, ScanPendingSince: r.ScanPendingSince, RenderedHash: r.RenderedHash,
		IdentityChanged: r.IdentityChanged}
	if r.State == announce.StateLive && r.MessageID != nil {
		kind, err := a.messageKind(ctx, tx, *r.MessageID)
		if err != nil {
			return "", err
		}
		st.FreshHash = a.freshHash(f, authors, kind == "single")
		if st.FreshHash == nil {
			st.FreshHash = r.RenderedHash
		}
	}
	d := announce.Decide(df, st, now, a.Config)
	var author, network *string
	if f != nil && f.Author != nil {
		author = &f.Author.UserID
	}
	if f != nil {
		network = f.NetworkTag
	}
	if d.Action == announce.ActionAnnounce {
		exceeded, err := a.caps(ctx, tx, author, network, now)
		if err != nil {
			return "", err
		}
		if exceeded {
			st.CapsExceeded = true
			d = announce.Decide(df, st, now, a.Config)
		}
	}
	a.Metrics.Inc("doxland_tg_announcements_total", d.Action, reasonLabel(d.Reason))
	var created *time.Time
	if df.Exists {
		created = &df.CreatedAt
	}
	var reason *string
	if d.Reason != "" {
		reason = &d.Reason
	}
	var final *time.Time
	if d.Final() {
		final = &now
	}
	switch d.Action {
	case announce.ActionNone:
		return "", nil
	case announce.ActionRetract:
		_, err := tx.Exec(ctx, `UPDATE announcements SET state = 'retracting', reason = $2, dirty = false, identity_changed = false, due_at = NULL,
updated_at = $3 WHERE paste_id = $1`, r.PasteID, reason, now)
		if r.MessageID == nil {
			return "", err
		}
		return *r.MessageID, err
	case announce.ActionEdit:
		_, err := tx.Exec(ctx, `UPDATE announcements SET rendered_hash = $2, dirty = false, identity_changed = false, due_at = $3,
scan_pending_since = NULL, reason = NULL, updated_at = $4 WHERE paste_id = $1`, r.PasteID, st.FreshHash, d.DueAt, now)
		if r.MessageID == nil {
			return "", err
		}
		return *r.MessageID, err
	case announce.ActionKeep:
		_, err := tx.Exec(ctx, `UPDATE announcements SET dirty = false, identity_changed = identity_changed AND $6, due_at = $2,
scan_pending_since = $3, reason = $4, updated_at = $5 WHERE paste_id = $1`, r.PasteID, d.DueAt, d.ScanPendingSince, reason, now,
			d.Reason == announce.ReasonScanPending)
		return "", err
	case announce.ActionAnnounce:
		_, err := tx.Exec(ctx, `UPDATE announcements SET state = 'queued', reason = NULL, counted_at = $2, due_at = NULL, dirty = false,
paste_created_at = COALESCE($3, paste_created_at), author_user_id = $4, network_tag = $5, updated_at = $2 WHERE paste_id = $1`,
			r.PasteID, now, created, author, network)
		return "", err
	case announce.ActionSend:
		_, err := tx.Exec(ctx, `UPDATE announcements SET dirty = false, due_at = NULL, reason = NULL, updated_at = $2 WHERE paste_id = $1`,
			r.PasteID, now)
		return "", err
	}
	_, err := tx.Exec(ctx, `UPDATE announcements SET state = $2, reason = $3, due_at = $4, final_at = $5, dirty = false,
paste_created_at = COALESCE($6, paste_created_at), author_user_id = COALESCE($7, author_user_id), network_tag = COALESCE($8, network_tag), updated_at = $9 WHERE paste_id = $1`,
		r.PasteID, d.State, reason, d.DueAt, final, created, author, network, now)
	return "", err
}

func reasonLabel(r string) string {
	if r == "" {
		return "none"
	}
	return r
}

type item struct {
	PasteID  string
	Position int16
	State    string
}

func (a *Announcer) planMessage(ctx context.Context, tx pgx.Tx, msgID string, facts map[string]*coreclient.Facts,
	authors map[string]render.Author, now time.Time) error {
	var kind, state string
	var tgID *int64
	var hash []byte
	err := tx.QueryRow(ctx, "SELECT kind, state, tg_message_id, rendered_hash FROM channel_messages WHERE id = $1 FOR UPDATE", msgID).
		Scan(&kind, &state, &tgID, &hash)
	if err != nil {
		return err
	}
	rows, err := tx.Query(ctx, `SELECT paste_id, item_position, state FROM announcements WHERE message_id = $1 ORDER BY item_position, paste_id`, msgID)
	if err != nil {
		return err
	}
	items, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (item, error) {
		var it item
		var pos *int16
		err := r.Scan(&it.PasteID, &pos, &it.State)
		if pos != nil {
			it.Position = *pos
		}
		return it, err
	})
	if err != nil {
		return err
	}
	var retracting []string
	live := 0
	for _, it := range items {
		switch it.State {
		case announce.StateRetracting:
			retracting = append(retracting, it.PasteID)
		case announce.StateLive:
			live++
		}
	}
	if state != "live" || tgID == nil {
		if len(retracting) > 0 && state != "sending" && state != "ambiguous" {
			_, err := tx.Exec(ctx, `UPDATE announcements SET state = 'retracted', final_at = $2, updated_at = $2
WHERE message_id = $1 AND state = 'retracting'`, msgID, now)
			return err
		}
		return nil
	}
	chat := a.ChatID()
	if kind == "single" || live == 0 {
		if len(retracting) == 0 {
			if kind == "single" {
				return a.planEdit(ctx, tx, msgID, chat, kind, items, facts, authors, hash, nil, now)
			}
			return nil
		}
		if err := a.cancelEdits(ctx, tx, msgID, now); err != nil {
			return err
		}
		_, err := ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindDelete, Scope: ops.ScopeChannel, ChatID: chat, MessageID: &msgID,
			IdemKey: "delete:" + msgID, Payload: PostPayload{PasteIDs: []string{}, Retracts: retracting}, Retracts: len(retracting) > 0}, now)
		return err
	}
	return a.planEdit(ctx, tx, msgID, chat, kind, items, facts, authors, hash, retracting, now)
}

var errMissingFacts = errors.New("channel: facts missing for a live digest item")

func (a *Announcer) planEdit(ctx context.Context, tx pgx.Tx, msgID string, chat int64, kind string, items []item,
	facts map[string]*coreclient.Facts, authors map[string]render.Author, current []byte, retracting []string, now time.Time) error {
	r := a.renderer()
	var post render.Post
	var err error
	if kind == "single" {
		if len(items) != 1 {
			return nil
		}
		f := facts[items[0].PasteID]
		if f == nil || f.Exists == nil || !*f.Exists {
			return errMissingFacts
		}
		post, err = r.Single(Item(f, authors))
	} else {
		list := make([]render.Item, 0, len(items))
		for _, it := range items {
			if it.State != announce.StateLive {
				list = append(list, render.Item{PasteID: it.PasteID, Removed: true})
				continue
			}
			f := facts[it.PasteID]
			if f == nil || f.Exists == nil || !*f.Exists {
				return errMissingFacts
			}
			ri := Item(f, authors)
			list = append(list, ri)
			h, err := a.itemHash(ri, false)
			if err != nil {
				return err
			}
			if _, err := tx.Exec(ctx, "UPDATE announcements SET rendered_hash = $2 WHERE paste_id = $1", it.PasteID, h); err != nil {
				return err
			}
		}
		post, err = r.Digest(list)
	}
	if err != nil {
		return err
	}
	if slices.Equal(post.Hash[:], current) && len(retracting) == 0 {
		return nil
	}
	carried, err := a.cancelEditsCollect(ctx, tx, msgID, now)
	if err != nil {
		return err
	}
	for _, id := range carried {
		if !slices.Contains(retracting, id) {
			retracting = append(retracting, id)
		}
	}
	pl := payload(post, now)
	pl.Retracts = retracting
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET rendered_hash = $2 WHERE id = $1", msgID, post.Hash[:]); err != nil {
		return err
	}
	idem := "edit:" + msgID + ":" + hex.EncodeToString(post.Hash[:])
	inserted, err := ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindEdit, Scope: ops.ScopeChannel, ChatID: chat, MessageID: &msgID,
		IdemKey: idem, Payload: pl, Retracts: len(pl.Retracts) > 0}, now)
	if err != nil || inserted {
		return err
	}
	var opID int64
	err = tx.QueryRow(ctx, "SELECT id FROM ops WHERE idem_key = $1 AND state IN ('done', 'cancelled', 'failed') FOR UPDATE", idem).Scan(&opID)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	sealed, err := ops.Reseal(ctx, tx, a.Keys, opID, pl)
	if err != nil {
		return err
	}
	_, err = tx.Exec(ctx, `UPDATE ops SET state = 'queued', payload_sealed = $2, retracts = $3, attempts = 0, not_before = $4, done_at = NULL,
last_error = NULL WHERE id = $1`, opID, sealed, len(pl.Retracts) > 0, now)
	return err
}

func (a *Announcer) cancelEdits(ctx context.Context, tx pgx.Tx, msgID string, now time.Time) error {
	_, err := a.cancelEditsCollect(ctx, tx, msgID, now)
	return err
}

func (a *Announcer) cancelEditsCollect(ctx context.Context, tx pgx.Tx, msgID string, now time.Time) ([]string, error) {
	type cancelled struct {
		id     int64
		day    time.Time
		sealed []byte
	}
	rows, err := tx.Query(ctx, `UPDATE ops SET state = 'cancelled', done_at = $2
WHERE message_id = $1 AND kind = 'edit' AND state = 'queued' RETURNING id, key_day, payload_sealed`, msgID, now)
	if err != nil {
		return nil, err
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (cancelled, error) {
		var c cancelled
		return c, r.Scan(&c.id, &c.day, &c.sealed)
	})
	if err != nil {
		return nil, err
	}
	var out []string
	for _, c := range list {
		p, err := ops.Open(ctx, tx, a.Keys, c.id, c.day, c.sealed)
		if err != nil {
			return nil, err
		}
		var pl PostPayload
		if json.Unmarshal(p, &pl) == nil {
			for _, id := range pl.Retracts {
				if !slices.Contains(out, id) {
					out = append(out, id)
				}
			}
		}
	}
	return out, nil
}

func (a *Announcer) Retention(ctx context.Context, now time.Time) error {
	cutoff := now.Add(-retentionDays * 24 * time.Hour)
	if _, err := a.Pool.Exec(ctx, `DELETE FROM announcements WHERE final_at < $1 AND state IN ('retracted', 'skipped', 'dropped')`, cutoff); err != nil {
		return db.Op("channel: prune finished announcements", err)
	}
	_, err := a.Pool.Exec(ctx, `DELETE FROM channel_messages m WHERE m.ended_at < $1
AND NOT EXISTS (SELECT 1 FROM announcements a WHERE a.message_id = m.id)
AND NOT EXISTS (SELECT 1 FROM ops o WHERE o.message_id = m.id)`, cutoff)
	return db.Op("channel: prune ended messages", err)
}

func (a *Announcer) Gauges(ctx context.Context) error {
	rows, err := a.Pool.Query(ctx, "SELECT state, count(*) FROM announcements GROUP BY state")
	if err != nil {
		return err
	}
	counts := map[string]int64{}
	for rows.Next() {
		var state string
		var n int64
		if err := rows.Scan(&state, &n); err != nil {
			rows.Close()
			return err
		}
		counts[state] = n
	}
	if err := rows.Err(); err != nil {
		return err
	}
	for _, st := range []string{announce.StateTracking, announce.StateQueued, announce.StateLive, announce.StateRetracting,
		announce.StateRetracted, announce.StateSkipped, announce.StateDropped} {
		a.Metrics.Set("doxland_tg_announcements", float64(counts[st]), st)
	}
	return nil
}

func (a *Announcer) RefreshLinked(ctx context.Context, pace time.Duration) error {
	type linked struct {
		tag, sealed []byte
	}
	rows, err := a.Pool.Query(ctx, `SELECT u.tag, u.tg_user_id_sealed FROM users u WHERE u.tag IN (
SELECT l.tg_tag FROM links l
WHERE EXISTS (SELECT 1 FROM announcements an WHERE an.author_user_id = l.user_id AND an.state = 'live' AND an.posted_at > $1)
UNION
(SELECT l.tg_tag FROM links l JOIN users u ON u.tag = l.tg_tag
WHERE NOT l.hidden AND NOT u.blocked_bot
  AND EXISTS (SELECT 1 FROM announcements an WHERE an.author_user_id = l.user_id AND an.state = 'live' AND an.posted_at <= $1)
ORDER BY u.username_seen_at NULLS FIRST, l.tg_tag LIMIT $2))`, a.Now().UTC().Add(-links.RecentWindow), refreshOlder)
	if err != nil {
		return err
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (linked, error) {
		var l linked
		return l, r.Scan(&l.tag, &l.sealed)
	})
	if err != nil {
		return err
	}
	for _, l := range list {
		id, err := a.Links.OpenID(ctx, a.Pool, l.tag, l.sealed)
		if err != nil {
			return err
		}
		a.refresh(ctx, id)
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(pace):
		}
	}
	return nil
}
