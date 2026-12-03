package updates

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/seal"
)

const (
	pollLimit    = 100
	PollTimeout  = 30
	conflictWait = 30 * time.Second
	errorWaitMax = 30 * time.Second
	sealedWait   = 2 * time.Second
	MaxPayload   = 8192
)

var ErrSealed = errors.New("updates: key service sealed")

type Intake struct {
	PollTimeout int
	Pool        *db.Pool
	Bot         *botapi.Client
	Metrics     *metrics.Registry
	Log         *slog.Logger
	Now         func() time.Time
	Wake        func()
	Keys        *keystore.Store
	Ready       func() bool
}

func (in *Intake) Store(ctx context.Context, tx pgx.Tx, list []Classified) (int, error) {
	now := in.Now().UTC()
	day := keystore.Day(now)
	tagger, err := in.Keys.Tagger(ctx)
	if err != nil {
		return 0, err
	}
	defer tagger.Wipe()
	stored := 0
	for _, c := range list {
		if len(c.Payload) > MaxPayload {
			c = Classified{UpdateID: c.UpdateID, Kind: KindIgnored, Lane: LaneBackground}
		}
		var exists bool
		if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM updates WHERE update_id = $1)", c.UpdateID).Scan(&exists); err != nil {
			return stored, err
		}
		if exists {
			in.Metrics.Inc("doxland_tg_updates_total", c.Kind, "duplicate")
			continue
		}
		state, done := "queued", (*time.Time)(nil)
		var sealed, userTag []byte
		if c.Kind == KindIgnored {
			state, done = "done", &now
		} else if sealed, err = in.Keys.SealDay(ctx, tx, day, seal.UpdatePayload, keystore.PayloadBinding("updates", c.UpdateID), c.Payload); err != nil {
			return stored, err
		}
		if c.TgUserID != nil {
			userTag = tagger.User(*c.TgUserID)
		}
		tag, err := tx.Exec(ctx, `INSERT INTO updates (update_id, kind, lane, tg_tag, payload_sealed, key_day, received_at, state, next_at, done_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $7, $9) ON CONFLICT (update_id) DO NOTHING`,
			c.UpdateID, c.Kind, c.Lane, userTag, sealed, day, now, state, done)
		if err != nil {
			return stored, err
		}
		if tag.RowsAffected() == 1 {
			stored++
			in.Metrics.Inc("doxland_tg_updates_total", c.Kind, "received")
		} else {
			in.Metrics.Inc("doxland_tg_updates_total", c.Kind, "duplicate")
		}
	}
	return stored, nil
}

func (in *Intake) Webhook(ctx context.Context, body []byte) error {
	if !in.Ready() {
		return ErrSealed
	}
	u, err := Decode(body)
	if err != nil {
		var probe struct {
			UpdateID *int64 `json:"update_id"`
		}
		if len(body) > MaxUpdateBytes || json.Unmarshal(body, &probe) != nil || probe.UpdateID == nil || *probe.UpdateID < 0 {
			return err
		}
		u = botapi.Update{UpdateID: *probe.UpdateID}
	}
	c := Classify(u)
	err = db.Tx(ctx, in.Pool, func(tx pgx.Tx) error {
		_, err := in.Store(ctx, tx, []Classified{c})
		return err
	})
	if err == nil {
		in.Wake()
	}
	return err
}

func (in *Intake) Poll(ctx context.Context) {
	if err := in.Bot.Call(ctx, "deleteWebhook", map[string]any{"drop_pending_updates": false}, nil); err != nil {
		in.Log.Warn("delete_webhook_failed", "code", "delete_webhook_failed", "kind", string(botapi.KindOf(err)))
	}
	wait := time.Second
	for ctx.Err() == nil {
		if !in.Ready() {
			sleep(ctx, sealedWait)
			continue
		}
		err := in.PollOnce(ctx)
		switch botapi.KindOf(err) {
		case botapi.KindOK:
			wait = time.Second
			continue
		case botapi.KindConflict:
			in.Log.Warn("poll_conflict", "code", "poll_conflict")
			sleep(ctx, conflictWait)
		case botapi.KindUnauthorized:
			return
		case botapi.KindRateLimited:
			sleep(ctx, time.Duration(botapi.AsError(err).RetryAfter)*time.Second+time.Second)
		default:
			if ctx.Err() == nil {
				in.Log.Warn("poll_failed", "code", "poll_failed", "kind", string(botapi.KindOf(err)))
			}
			sleep(ctx, wait)
			wait = min(wait*2, errorWaitMax)
		}
	}
}

func sleep(ctx context.Context, d time.Duration) {
	t := time.NewTimer(d)
	defer t.Stop()
	select {
	case <-ctx.Done():
	case <-t.C:
	}
}

var errOffset = errors.New("updates: offset regression")

func (in *Intake) PollOnce(ctx context.Context) error {
	var offset int64
	if err := in.Pool.QueryRow(ctx, "SELECT update_offset FROM bot_state WHERE id = 1").Scan(&offset); err != nil {
		return err
	}
	var raw []json.RawMessage
	if err := in.Bot.Call(ctx, "getUpdates", botapi.GetUpdates{Offset: offset, Limit: pollLimit, Timeout: in.PollTimeout,
		AllowedUpdates: botapi.AllowedUpdates}, &raw); err != nil {
		return err
	}
	in.Metrics.Set("doxland_tg_last_poll_ok_timestamp_seconds", float64(in.Now().Unix()))
	if len(raw) == 0 {
		return nil
	}
	list := make([]Classified, 0, len(raw))
	next := offset
	for _, r := range raw {
		u, err := Decode(r)
		if err != nil {
			var probe struct {
				UpdateID int64 `json:"update_id"`
			}
			if json.Unmarshal(r, &probe) != nil {
				continue
			}
			u = botapi.Update{UpdateID: probe.UpdateID}
		}
		if u.UpdateID < offset {
			continue
		}
		list = append(list, Classify(u))
		next = max(next, u.UpdateID+1)
	}
	if next < offset {
		return errOffset
	}
	err := db.Tx(ctx, in.Pool, func(tx pgx.Tx) error {
		if _, err := in.Store(ctx, tx, list); err != nil {
			return err
		}
		_, err := tx.Exec(ctx, "UPDATE bot_state SET update_offset = $1, updated_at = $2 WHERE id = 1 AND update_offset <= $1", next, in.Now().UTC())
		return err
	})
	if err == nil {
		in.Wake()
	}
	return err
}
