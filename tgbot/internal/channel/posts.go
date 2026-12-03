package channel

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"slices"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/announce"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/render"
)

type BuildResult struct {
	Built bool
	Wait  time.Duration
}

type queuedRow struct {
	PasteID   string
	CountedAt time.Time
}

func (a *Announcer) queued(ctx context.Context) ([]queuedRow, error) {
	rows, err := a.Pool.Query(ctx, `SELECT paste_id, counted_at FROM announcements WHERE state = 'queued' AND message_id IS NULL
ORDER BY counted_at, paste_id LIMIT $1`, render.DigestMax)
	if err != nil {
		return nil, db.Op("channel: read queued announcements", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (queuedRow, error) {
		var q queuedRow
		err := r.Scan(&q.PasteID, &q.CountedAt)
		return q, err
	})
	return list, db.Op("channel: read queued announcements", err)
}

func (a *Announcer) postsLastHour(ctx context.Context, now time.Time) (int, time.Time, error) {
	var n int
	var oldest *time.Time
	err := a.Pool.QueryRow(ctx, `SELECT count(*), min(created_at) FROM channel_messages
WHERE created_at > $1 AND state <> 'vanished' AND chat_id = $2`, now.Add(-time.Hour), a.ChatID()).Scan(&n, &oldest)
	if err != nil {
		return 0, time.Time{}, db.Op("channel: count posts of the last hour", err)
	}
	if oldest == nil {
		return n, now, nil
	}
	return n, *oldest, nil
}

func (a *Announcer) Build(ctx context.Context) (BuildResult, error) {
	now := a.Now().UTC()
	list, err := a.queued(ctx)
	if err != nil || len(list) == 0 {
		return BuildResult{}, err
	}
	waited := now.Sub(list[0].CountedAt)
	digest := len(list) >= digestMin || len(list) >= 2 && waited > digestWait
	if !digest && waited < gatherWait {
		return BuildResult{Wait: gatherWait - waited}, nil
	}
	posts, oldest, err := a.postsLastHour(ctx, now)
	if err != nil {
		return BuildResult{}, err
	}
	if posts >= postsHour {
		return BuildResult{Wait: max(time.Second, oldest.Add(time.Hour).Sub(now))}, nil
	}
	chosen := list[:1]
	if digest {
		chosen = list
	}
	ids := make([]string, len(chosen))
	for i, q := range chosen {
		ids[i] = q.PasteID
	}
	facts, err := a.Core.Facts(ctx, ids)
	if err != nil {
		return BuildResult{}, err
	}
	authors := a.authors(ctx, facts)
	factsAt := a.Now().UTC()
	built := false
	err = db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		rows, err := tx.Query(ctx, "SELECT "+rowColumns+" FROM announcements WHERE paste_id = ANY($1) ORDER BY counted_at, paste_id FOR UPDATE", ids)
		if err != nil {
			return err
		}
		locked, err := pgx.CollectRows(rows, scanRow)
		if err != nil {
			return err
		}
		var keep []row
		for _, r := range locked {
			if r.State != announce.StateQueued || r.MessageID != nil {
				continue
			}
			if a.recheck(ctx, tx, r, facts[r.PasteID], authors, factsAt) {
				keep = append(keep, r)
			}
		}
		if len(keep) == 0 {
			return nil
		}
		msgID, err := a.createMessage(ctx, tx, keep, facts, authors, factsAt, nil)
		built = msgID != ""
		return err
	})
	if err != nil {
		return BuildResult{}, err
	}
	return BuildResult{Built: built}, nil
}

func (a *Announcer) recheck(ctx context.Context, tx pgx.Tx, r row, f *coreclient.Facts, authors map[string]render.Author, now time.Time) bool {
	d := announce.Decide(ToDecide(f), announce.State{State: r.State, PostedAt: r.PostedAt, ScanPendingSince: r.ScanPendingSince,
		RenderedHash: r.RenderedHash}, now, a.Config)
	if d.Action == announce.ActionSend {
		return true
	}
	if _, err := a.decideOne(ctx, tx, r, f, authors, now); err != nil {
		a.Log.Warn("recheck_failed", "code", "recheck_failed")
	}
	return false
}

func (a *Announcer) assemble(rows []row, facts map[string]*coreclient.Facts, authors map[string]render.Author) (render.Post, [][]byte, string, error) {
	r := a.renderer()
	items := make([]render.Item, len(rows))
	hashes := make([][]byte, len(rows))
	single := len(rows) == 1
	for i, x := range rows {
		f := facts[x.PasteID]
		if f == nil || f.Exists == nil || !*f.Exists {
			return render.Post{}, nil, "", errMissingFacts
		}
		items[i] = Item(f, authors)
		h, err := a.itemHash(items[i], single)
		if err != nil {
			return render.Post{}, nil, "", err
		}
		hashes[i] = h
	}
	if single {
		p, err := r.Single(items[0])
		return p, hashes, "single", err
	}
	p, err := r.Digest(items)
	return p, hashes, "digest", err
}

func (a *Announcer) createMessage(ctx context.Context, tx pgx.Tx, rows []row, facts map[string]*coreclient.Facts,
	authors map[string]render.Author, now time.Time, resendOf []string) (string, error) {
	post, hashes, kind, err := a.assemble(rows, facts, authors)
	if err != nil {
		return "", err
	}
	var floor int64
	if err := tx.QueryRow(ctx, "SELECT channel_floor_id FROM bot_state WHERE id = 1").Scan(&floor); err != nil {
		return "", err
	}
	var msgID string
	err = tx.QueryRow(ctx, `INSERT INTO channel_messages (chat_id, kind, state, items, rendered_hash, floor_message_id, created_at)
VALUES ($1, $2, 'sending', $3, $4, $5, $6) RETURNING id::text`, a.ChatID(), kind, len(rows), post.Hash[:], floor, now).Scan(&msgID)
	if err != nil {
		return "", err
	}
	for i, x := range rows {
		if _, err := tx.Exec(ctx, `UPDATE announcements SET message_id = $2, item_position = $3, rendered_hash = $4, updated_at = $5
WHERE paste_id = $1`, x.PasteID, msgID, i+1, hashes[i], now); err != nil {
			return "", err
		}
	}
	pl := payload(post, now)
	pl.ResendOf = resendOf
	_, err = ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindSend, Scope: ops.ScopeChannel, ChatID: a.ChatID(), MessageID: &msgID,
		IdemKey: "send:" + msgID, Payload: pl, ResendOf: resendOf}, now)
	return msgID, err
}

var ErrVanished = errors.New("channel: nothing left to send")

func (a *Announcer) messageRows(ctx context.Context, q interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}, msgID string, lock bool) ([]row, error) {
	query := "SELECT " + rowColumns + " FROM announcements WHERE message_id = $1 ORDER BY item_position, paste_id"
	if lock {
		query += " FOR UPDATE"
	}
	rows, err := q.Query(ctx, query, msgID)
	if err != nil {
		return nil, db.Op("channel: read the rows of a message", err)
	}
	list, err := pgx.CollectRows(rows, scanRow)
	return list, db.Op("channel: read the rows of a message", err)
}

func (a *Announcer) Revalidate(ctx context.Context, opID int64, msgID string, pl PostPayload) (PostPayload, error) {
	if a.Now().Sub(time.Unix(pl.FactsAt, 0)) <= FactsMaxAge {
		return pl, nil
	}
	current, err := a.messageRows(ctx, a.Pool, msgID, false)
	if err != nil {
		return pl, err
	}
	ids := make([]string, len(current))
	for i, r := range current {
		ids[i] = r.PasteID
	}
	if len(ids) == 0 {
		return pl, a.vanishUnsent(ctx, opID, msgID)
	}
	facts, err := a.Core.Facts(ctx, ids)
	if err != nil {
		return pl, err
	}
	authors := a.authors(ctx, facts)
	now := a.Now().UTC()
	out := pl
	err = db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		locked, err := a.messageRows(ctx, tx, msgID, true)
		if err != nil {
			return err
		}
		var keep []row
		for _, r := range locked {
			if r.State != announce.StateQueued {
				continue
			}
			if a.recheck(ctx, tx, r, facts[r.PasteID], authors, now) {
				keep = append(keep, r)
				continue
			}
			if _, err := tx.Exec(ctx, "UPDATE announcements SET message_id = NULL, item_position = NULL WHERE paste_id = $1", r.PasteID); err != nil {
				return err
			}
		}
		if len(keep) == 0 {
			return ErrVanished
		}
		post, hashes, kind, err := a.assemble(keep, facts, authors)
		if err != nil {
			return err
		}
		for i, x := range keep {
			if _, err := tx.Exec(ctx, "UPDATE announcements SET item_position = $2, rendered_hash = $3 WHERE paste_id = $1", x.PasteID, i+1, hashes[i]); err != nil {
				return err
			}
		}
		if _, err := tx.Exec(ctx, "UPDATE channel_messages SET kind = $2, items = $3, rendered_hash = $4 WHERE id = $1", msgID, kind, len(keep),
			post.Hash[:]); err != nil {
			return err
		}
		next := payload(post, now)
		next.ResendOf = pl.ResendOf
		sealed, err := ops.Reseal(ctx, tx, a.Keys, opID, next)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "UPDATE ops SET payload_sealed = $2 WHERE id = $1", opID, sealed); err != nil {
			return err
		}
		out = next
		return nil
	})
	if errors.Is(err, ErrVanished) {
		return pl, a.vanishUnsent(ctx, opID, msgID)
	}
	return out, err
}

func (a *Announcer) vanishUnsent(ctx context.Context, opID int64, msgID string) error {
	now := a.Now().UTC()
	err := db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		if _, err := tx.Exec(ctx, "UPDATE ops SET state = 'cancelled', lease_until = NULL, done_at = $2 WHERE id = $1", opID, now); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "UPDATE announcements SET message_id = NULL, item_position = NULL WHERE message_id = $1 AND state = 'queued'",
			msgID); err != nil {
			return err
		}
		_, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'vanished', ended_at = $2 WHERE id = $1 AND state = 'sending'", msgID, now)
		return err
	})
	if err != nil {
		return err
	}
	return ErrVanished
}

func (a *Announcer) Sent(ctx context.Context, tx pgx.Tx, msgID string, tgID int64, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'live', tg_message_id = $2, sent_at = $3 WHERE id = $1 AND state IN ('sending', 'ambiguous')",
		msgID, tgID, now); err != nil {
		return db.Op("channel: mark a message sent", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE announcements SET state = 'live', posted_at = $2, dirty = true, updated_at = $2
WHERE message_id = $1 AND state = 'queued'`, msgID, now); err != nil {
		return db.Op("channel: mark announcements live", err)
	}
	if _, err := tx.Exec(ctx, "UPDATE bot_state SET channel_floor_id = GREATEST(channel_floor_id, $1), updated_at = $2 WHERE id = 1", tgID, now); err != nil {
		return db.Op("channel: raise the channel floor", err)
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "sent")
	return nil
}

func (a *Announcer) Ambiguous(ctx context.Context, tx pgx.Tx, msgID, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'ambiguous' WHERE id = $1 AND state = 'sending'", msgID); err != nil {
		return db.Op("channel: mark a message ambiguous", err)
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "ambiguous")
	a.Metrics.Inc("doxland_tg_ambiguous_total", "detected")
	return nil
}

func (a *Announcer) SendFailed(ctx context.Context, tx pgx.Tx, msgID, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, `UPDATE announcements SET state = 'tracking', reason = NULL, message_id = NULL, item_position = NULL,
dirty = false, due_at = paste_created_at + $2 * interval '1 second', updated_at = $3 WHERE message_id = $1 AND state = 'queued'`,
		msgID, int64(a.Config.Window/time.Second), now); err != nil {
		return db.Op("channel: return announcements to tracking", err)
	}
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'vanished', ended_at = $2 WHERE id = $1 AND state = 'sending'", msgID, now); err != nil {
		return db.Op("channel: end a failed message", err)
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "failed")
	return nil
}

func (a *Announcer) retracted(ctx context.Context, tx pgx.Tx, msgID string, only []string, now time.Time) error {
	if only == nil {
		_, err := tx.Exec(ctx, `UPDATE announcements SET state = 'retracted', final_at = $2, dirty = false, due_at = NULL, updated_at = $2
WHERE message_id = $1 AND state IN ('live', 'retracting')`, msgID, now)
		return db.Op("channel: retract the announcements of a message", err)
	}
	_, err := tx.Exec(ctx, `UPDATE announcements SET state = 'retracted', final_at = $3, dirty = false, due_at = NULL, updated_at = $3
WHERE message_id = $1 AND state = 'retracting' AND paste_id = ANY($2)`, msgID, only, now)
	return db.Op("channel: retract chosen announcements", err)
}

func (a *Announcer) Edited(ctx context.Context, tx pgx.Tx, msgID, kind string, retracts []string, now time.Time) error {
	a.Metrics.Inc("doxland_tg_posts_total", kind, "edited")
	if len(retracts) == 0 {
		return nil
	}
	return a.retracted(ctx, tx, msgID, retracts, now)
}

func (a *Announcer) Deleted(ctx context.Context, tx pgx.Tx, msgID, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'deleted', ended_at = $2 WHERE id = $1 AND state IN ('live', 'ambiguous')",
		msgID, now); err != nil {
		return db.Op("channel: mark a message deleted", err)
	}
	if err := a.retracted(ctx, tx, msgID, nil, now); err != nil {
		return err
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "deleted")
	return nil
}

func (a *Announcer) Vanished(ctx context.Context, tx pgx.Tx, msgID, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'vanished', ended_at = $2 WHERE id = $1 AND ended_at IS NULL", msgID, now); err != nil {
		return db.Op("channel: mark a message vanished", err)
	}
	if err := a.retracted(ctx, tx, msgID, nil, now); err != nil {
		return err
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "vanished")
	return nil
}

func (a *Announcer) RemovedDone(ctx context.Context, tx pgx.Tx, msgID, kind string, now time.Time) error {
	if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'retracted', ended_at = $2 WHERE id = $1 AND state = 'live'", msgID, now); err != nil {
		return db.Op("channel: mark a message removed", err)
	}
	if err := a.retracted(ctx, tx, msgID, nil, now); err != nil {
		return err
	}
	a.Metrics.Inc("doxland_tg_posts_total", kind, "removed")
	return nil
}

func (a *Announcer) CannotDelete(ctx context.Context, tx pgx.Tx, msgID string, now time.Time) error {
	post := a.renderer().Removed()
	pl := payload(post, now)
	_, err := ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindEditRemoved, Scope: ops.ScopeChannel, ChatID: a.ChatID(), MessageID: &msgID,
		IdemKey: "removed:" + msgID, Payload: pl}, now)
	return err
}

func (a *Announcer) Resend(ctx context.Context, ambiguousID string) error {
	now := a.Now().UTC()
	return db.Tx(ctx, a.Pool, func(tx pgx.Tx) error {
		var state string
		if err := tx.QueryRow(ctx, "SELECT state FROM channel_messages WHERE id = $1 FOR UPDATE", ambiguousID).Scan(&state); err != nil {
			return err
		}
		if state != "ambiguous" {
			return nil
		}
		var exists bool
		if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM ops WHERE kind = 'send' AND resend_of @> ARRAY[$1::uuid])`, ambiguousID).
			Scan(&exists); err != nil {
			return err
		}
		if exists {
			return nil
		}
		_, _, prior, err := ops.Payload(ctx, tx, a.Keys, "send:"+ambiguousID, false)
		if err != nil {
			return err
		}
		var old PostPayload
		if err := json.Unmarshal(prior, &old); err != nil {
			return err
		}
		chain := append(slices.Clone(old.ResendOf), ambiguousID)
		rows, err := a.messageRows(ctx, tx, ambiguousID, true)
		if err != nil {
			return err
		}
		var floor int64
		if err := tx.QueryRow(ctx, "SELECT channel_floor_id FROM bot_state WHERE id = 1").Scan(&floor); err != nil {
			return err
		}
		kind := "single"
		if len(rows) > 1 {
			kind = "digest"
		}
		var msgID string
		hash, err := hex.DecodeString(old.Hash)
		if err != nil || len(hash) != 32 {
			return errors.New("channel: ambiguous payload without hash")
		}
		if len(rows) == 0 {
			return nil
		}
		if err := tx.QueryRow(ctx, `INSERT INTO channel_messages (chat_id, kind, state, items, rendered_hash, floor_message_id, created_at)
VALUES ($1, $2, 'sending', $3, $4, $5, $6) RETURNING id::text`, a.ChatID(), kind, len(rows), hash, floor, now).Scan(&msgID); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "UPDATE announcements SET message_id = $2, updated_at = $3 WHERE message_id = $1", ambiguousID, msgID, now); err != nil {
			return err
		}
		next := old
		next.ResendOf = chain
		next.Retracts = nil
		_, err = ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindSend, Scope: ops.ScopeChannel, ChatID: a.ChatID(), MessageID: &msgID,
			IdemKey: "send:" + msgID, Payload: next, ResendOf: chain}, now)
		return err
	})
}

type ProbePayload struct {
	Ambiguous string   `json:"ambiguous"`
	Candidate int64    `json:"candidate"`
	PasteIDs  []string `json:"paste_ids"`
}

type CleanupPayload struct {
	ChatID    int64 `json:"chat_id"`
	MessageID int64 `json:"message_id"`
}

func (a *Announcer) PlanProbes(ctx context.Context, tx pgx.Tx, chain []string, newest int64, probeChat int64, now time.Time) error {
	for _, amb := range chain {
		var floor *int64
		var state string
		if err := tx.QueryRow(ctx, "SELECT state, floor_message_id FROM channel_messages WHERE id = $1 FOR UPDATE", amb).Scan(&state, &floor); err != nil {
			return err
		}
		if state != "ambiguous" {
			continue
		}
		_, _, prior, err := ops.Payload(ctx, tx, a.Keys, "send:"+amb, false)
		if err != nil {
			return err
		}
		var pl PostPayload
		if err := json.Unmarshal(prior, &pl); err != nil {
			return err
		}
		low := int64(0)
		if floor != nil {
			low = *floor
		}
		rows, err := tx.Query(ctx, `SELECT g FROM generate_series($1::bigint + 1, $2::bigint - 1) g
WHERE NOT EXISTS (SELECT 1 FROM channel_messages m WHERE m.chat_id = $3 AND m.tg_message_id = g) LIMIT 11`, low, newest, a.ChatID())
		if err != nil {
			return err
		}
		cands, err := pgx.CollectRows(rows, pgx.RowTo[int64])
		if err != nil {
			return err
		}
		switch {
		case len(cands) == 0:
			a.Metrics.Inc("doxland_tg_ambiguous_total", "resolved_clean")
			if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'vanished', ended_at = $2 WHERE id = $1", amb, now); err != nil {
				return err
			}
		case len(cands) > 10 || probeChat == 0:
			a.Metrics.Inc("doxland_tg_ambiguous_total", "orphaned")
			a.Log.Error("ambiguous_orphaned", "code", "ambiguous_orphaned", "message", amb, "floor", low, "resend_id", newest)
			if _, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'orphaned', ended_at = $2 WHERE id = $1", amb, now); err != nil {
				return err
			}
		default:
			for _, c := range cands {
				ambID := amb
				if _, err := ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindProbe, Scope: ops.ScopeProbe, ChatID: probeChat, MessageID: &ambID,
					IdemKey: "probe:" + amb + ":" + strconv.FormatInt(c, 10), Payload: ProbePayload{Ambiguous: amb, Candidate: c, PasteIDs: pl.PasteIDs}}, now); err != nil {
					return err
				}
			}
		}
	}
	return nil
}

func (a *Announcer) ProbeFound(ctx context.Context, tx pgx.Tx, p ProbePayload, now time.Time) error {
	tag, err := tx.Exec(ctx, `UPDATE channel_messages SET tg_message_id = $2 WHERE id = $1 AND state = 'ambiguous' AND tg_message_id IS NULL
AND NOT EXISTS (SELECT 1 FROM channel_messages o WHERE o.chat_id = channel_messages.chat_id AND o.tg_message_id = $2)`, p.Ambiguous, p.Candidate)
	if err != nil {
		return db.Op("channel: record a found duplicate", err)
	}
	if tag.RowsAffected() == 0 {
		return nil
	}
	amb := p.Ambiguous
	if _, err := ops.Insert(ctx, tx, a.Keys, ops.Op{Kind: ops.KindDelete, Scope: ops.ScopeChannel, ChatID: a.ChatID(), MessageID: &amb,
		IdemKey: "delete:" + amb, Payload: PostPayload{PasteIDs: p.PasteIDs}}, now); err != nil {
		return db.Op("channel: queue the delete of a duplicate", err)
	}
	a.Metrics.Inc("doxland_tg_ambiguous_total", "resolved_duplicate")
	return nil
}

func (a *Announcer) ProbesSettled(ctx context.Context, tx pgx.Tx, ambiguousID string, now time.Time) error {
	var pending bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM ops WHERE message_id = $1 AND kind = 'probe' AND state IN ('queued', 'inflight'))`,
		ambiguousID).Scan(&pending); err != nil {
		return db.Op("channel: look for pending probes", err)
	}
	if pending {
		return nil
	}
	tag, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'vanished', ended_at = $2 WHERE id = $1 AND state = 'ambiguous' AND tg_message_id IS NULL",
		ambiguousID, now)
	if err != nil {
		return db.Op("channel: settle an ambiguous message", err)
	}
	if tag.RowsAffected() == 1 {
		a.Metrics.Inc("doxland_tg_ambiguous_total", "resolved_clean")
	}
	return nil
}

func (a *Announcer) AmbiguousMessages(ctx context.Context) ([]string, error) {
	rows, err := a.Pool.Query(ctx, "SELECT id::text FROM channel_messages WHERE state = 'ambiguous' AND tg_message_id IS NULL ORDER BY created_at LIMIT 20")
	if err != nil {
		return nil, db.Op("channel: list ambiguous messages", err)
	}
	list, err := pgx.CollectRows(rows, pgx.RowTo[string])
	return list, db.Op("channel: list ambiguous messages", err)
}
