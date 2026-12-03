package legacy

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/seal"
)

const SealVersion = 6

var ErrKeydRequired = errors.New("legacy: rows need sealing and the key service is not available")

type Sealer struct {
	Store *keystore.Store
	Now   func() time.Time
}

func (s *Sealer) Hook(ctx context.Context, tx pgx.Tx) error {
	var pending int64
	if err := tx.QueryRow(ctx, `SELECT (SELECT count(*) FROM users) + (SELECT count(*) FROM updates) + (SELECT count(*) FROM ops)
+ (SELECT count(*) FROM pay_reports) + (SELECT count(*) FROM link_tokens WHERE claimed_by IS NOT NULL)
+ (SELECT count(*) FROM invoice_links WHERE tg_user_id IS NOT NULL)`).Scan(&pending); err != nil {
		return err
	}
	if pending == 0 {
		return nil
	}
	if s == nil || s.Store == nil {
		return ErrKeydRequired
	}
	tagger, err := s.Store.Tagger(ctx)
	if err != nil {
		return ErrKeydRequired
	}
	defer tagger.Wipe()
	now := s.Now().UTC()
	for _, step := range []func(context.Context, pgx.Tx, *seal.Tagger, time.Time) error{s.users, relink, s.updates, s.ops, s.reports} {
		if err := step(ctx, tx, tagger, now); err != nil {
			return err
		}
	}
	return nil
}

func (s *Sealer) users(ctx context.Context, tx pgx.Tx, tagger *seal.Tagger, _ time.Time) error {
	type user struct {
		id       int64
		username *string
	}
	rows, err := tx.Query(ctx, "SELECT tg_user_id, username FROM users ORDER BY tg_user_id")
	if err != nil {
		return err
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (user, error) {
		var u user
		return u, r.Scan(&u.id, &u.username)
	})
	if err != nil {
		return err
	}
	for _, u := range list {
		tag := tagger.User(u.id)
		sealedID, err := s.Store.SealUser(ctx, tx, tag, seal.TgUserID, keystore.UserIDBinding(tag), seal.UserIDRecord(u.id))
		if err != nil {
			return err
		}
		var sealedName, nameTag []byte
		if u.username != nil {
			if sealedName, err = s.Store.SealUser(ctx, tx, tag, seal.TgUsername, keystore.UsernameBinding(tag, 0), []byte(*u.username)); err != nil {
				return err
			}
			nameTag = tagger.Username(*u.username)
		}
		if _, err := tx.Exec(ctx, `UPDATE users SET tag = $2, tg_user_id_sealed = $3, username_sealed = $4, username_tag = $5,
username_v = 0 WHERE tg_user_id = $1`, u.id, tag, sealedID, sealedName, nameTag); err != nil {
			return err
		}
	}
	return nil
}

func relink(ctx context.Context, tx pgx.Tx, tagger *seal.Tagger, _ time.Time) error {
	for _, q := range []struct{ sel, upd string }{
		{"SELECT DISTINCT tg_user_id FROM links", "UPDATE links SET tg_tag = $2 WHERE tg_user_id = $1"},
		{"SELECT DISTINCT claimed_by FROM link_tokens WHERE claimed_by IS NOT NULL", "UPDATE link_tokens SET claimed_tag = $2 WHERE claimed_by = $1"},
		{"SELECT DISTINCT tg_user_id FROM invoice_links WHERE tg_user_id IS NOT NULL", "UPDATE invoice_links SET tg_tag = $2 WHERE tg_user_id = $1"},
		{"SELECT DISTINCT tg_user_id FROM updates WHERE tg_user_id IS NOT NULL", "UPDATE updates SET tg_tag = $2 WHERE tg_user_id = $1"},
		{"SELECT DISTINCT chat_id FROM ops WHERE scope = 'private'", "UPDATE ops SET chat_tag = $2 WHERE scope = 'private' AND chat_id = $1"},
	} {
		rows, err := tx.Query(ctx, q.sel)
		if err != nil {
			return err
		}
		ids, err := pgx.CollectRows(rows, pgx.RowTo[int64])
		if err != nil {
			return err
		}
		for _, id := range ids {
			if _, err := tx.Exec(ctx, q.upd, id, tagger.User(id)); err != nil {
				return err
			}
		}
	}
	return nil
}

type row struct {
	id      int64
	kind    string
	payload string
	at      time.Time
	done    *time.Time
}

func collect(ctx context.Context, tx pgx.Tx, sql string) ([]row, error) {
	rows, err := tx.Query(ctx, sql)
	if err != nil {
		return nil, db.Op("legacy: read rows to seal", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (row, error) {
		var x row
		return x, r.Scan(&x.id, &x.kind, &x.payload, &x.at, &x.done)
	})
	return list, db.Op("legacy: read rows to seal", err)
}

func (s *Sealer) sealed(ctx context.Context, tx pgx.Tx, p seal.Purpose, table string, x row, now time.Time) ([]byte, time.Time, error) {
	day := keystore.Day(x.at)
	if x.done != nil && now.Sub(*x.done) > keystore.PayloadKeep {
		return nil, day, nil
	}
	b, err := s.Store.SealDay(ctx, tx, day, p, keystore.PayloadBinding(table, x.id), []byte(x.payload))
	return b, day, err
}

func (s *Sealer) updates(ctx context.Context, tx pgx.Tx, _ *seal.Tagger, now time.Time) error {
	list, err := collect(ctx, tx, "SELECT update_id, kind, payload::text, received_at, done_at FROM updates ORDER BY update_id")
	if err != nil {
		return err
	}
	for _, x := range list {
		b, day, err := s.sealed(ctx, tx, seal.UpdatePayload, "updates", x, now)
		if err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, "UPDATE updates SET payload_sealed = $2, key_day = $3 WHERE update_id = $1", x.id, b, day); err != nil {
			return db.Op("legacy: store a sealed update", err)
		}
	}
	return nil
}

func (s *Sealer) ops(ctx context.Context, tx pgx.Tx, _ *seal.Tagger, now time.Time) error {
	list, err := collect(ctx, tx, "SELECT id, kind, payload::text, created_at, done_at FROM ops ORDER BY id")
	if err != nil {
		return err
	}
	for _, x := range list {
		b, day, err := s.sealed(ctx, tx, seal.OpPayload, "ops", x, now)
		if err != nil {
			return err
		}
		var fields struct {
			ResendOf []string          `json:"resend_of"`
			Retracts []json.RawMessage `json:"retracts"`
		}
		var chain []string
		_ = json.Unmarshal([]byte(x.payload), &fields)
		if x.kind == "send" && len(fields.ResendOf) > 0 {
			chain = fields.ResendOf
		}
		if _, err := tx.Exec(ctx, "UPDATE ops SET payload_sealed = $2, key_day = $3, resend_of = $4::uuid[], retracts = $5 WHERE id = $1", x.id,
			b, day, chain, x.kind == "edit" && len(fields.Retracts) > 0); err != nil {
			return err
		}
	}
	return nil
}

func (s *Sealer) reports(ctx context.Context, tx pgx.Tx, _ *seal.Tagger, now time.Time) error {
	list, err := collect(ctx, tx, "SELECT id, kind, payload::text, created_at, done_at FROM pay_reports ORDER BY id")
	if err != nil {
		return err
	}
	for _, x := range list {
		b, day, err := s.sealed(ctx, tx, seal.PayReportPayload, "pay_reports", x, now)
		if err != nil {
			return err
		}
		var outcome *string
		if x.kind == "refund_result" {
			var p struct {
				Outcome string `json:"outcome"`
			}
			if json.Unmarshal([]byte(x.payload), &p) == nil && p.Outcome != "" {
				outcome = &p.Outcome
			}
		}
		if _, err := tx.Exec(ctx, "UPDATE pay_reports SET payload_sealed = $2, key_day = $3, outcome = $4 WHERE id = $1", x.id, b, day,
			outcome); err != nil {
			return err
		}
	}
	return nil
}
