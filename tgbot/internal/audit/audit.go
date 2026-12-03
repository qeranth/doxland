package audit

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/jsonx"
)

const timeLayout = "2006-01-02T15:04:05.000000Z"

const (
	ActorSystem = "system"
	ActorUser   = "user"
	ActorAdmin  = "admin"
	ActorTg     = "tgbot_user"
	ActorPay    = "pay"
)

type Actor struct {
	Type string
	ID   string
	Name string
}

var System = Actor{Type: ActorSystem, ID: "tgbot", Name: "-"}

var PayService = Actor{Type: ActorPay, ID: "pay", Name: "-"}

func TelegramUser(tag string) Actor {
	return Actor{Type: ActorTg, ID: "tg:" + tag, Name: "-"}
}

type Entry struct {
	Actor      Actor
	Action     string
	TargetType string
	TargetID   string
	Reason     string
	Details    map[string]any
}

type Row struct {
	Seq        int64
	At         time.Time
	ActorType  string
	ActorID    string
	ActorName  string
	Action     string
	TargetType string
	TargetID   string
	Reason     string
	Details    map[string]any
	PrevHash   []byte
	Hash       []byte
}

func object(at time.Time, e Entry) map[string]any {
	details := e.Details
	if details == nil {
		details = map[string]any{}
	}
	return map[string]any{
		"action":      e.Action,
		"actor_id":    e.Actor.ID,
		"actor_name":  e.Actor.Name,
		"actor_type":  e.Actor.Type,
		"at":          at.UTC().Format(timeLayout),
		"details":     details,
		"reason":      e.Reason,
		"target_id":   e.TargetID,
		"target_type": e.TargetType,
	}
}

func Chain(prev []byte, canonical []byte) []byte {
	h := sha256.New()
	h.Write(prev)
	h.Write(canonical)
	return h.Sum(nil)
}

func Append(ctx context.Context, tx pgx.Tx, e Entry) error {
	if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock($1, 0)", db.LockAudit); err != nil {
		return err
	}
	prev := make([]byte, 32)
	err := tx.QueryRow(ctx, "SELECT hash FROM audit ORDER BY seq DESC LIMIT 1").Scan(&prev)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return err
	}
	at := time.Now().UTC().Truncate(time.Microsecond)
	obj := object(at, e)
	canonical, err := jsonx.Canonical(obj)
	if err != nil {
		return err
	}
	hash := Chain(prev, canonical)
	details, err := jsonx.Canonical(obj["details"])
	if err != nil {
		return err
	}
	_, err = tx.Exec(ctx, `INSERT INTO audit (at, actor_type, actor_id, actor_name, action, target_type, target_id, reason, details, prev_hash, hash)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::jsonb, $10, $11)`,
		at, e.Actor.Type, e.Actor.ID, e.Actor.Name, e.Action, e.TargetType, e.TargetID, e.Reason, string(details), prev, hash)
	return err
}

type Verification struct {
	OK          bool
	Checked     int64
	FirstBadSeq *int64
}

func Verify(ctx context.Context, pool *db.Pool) (Verification, error) {
	var out Verification
	err := db.ReadOnly(ctx, pool, func(tx pgx.Tx) error {
		rows, err := tx.Query(ctx, `SELECT seq, at, actor_type, actor_id, actor_name, action, target_type, target_id, reason, details::text, prev_hash, hash
FROM audit ORDER BY seq`)
		if err != nil {
			return err
		}
		defer rows.Close()
		prev := make([]byte, 32)
		out.OK = true
		for rows.Next() {
			var r Row
			var details string
			if err := rows.Scan(&r.Seq, &r.At, &r.ActorType, &r.ActorID, &r.ActorName, &r.Action, &r.TargetType, &r.TargetID,
				&r.Reason, &details, &r.PrevHash, &r.Hash); err != nil {
				return err
			}
			out.Checked++
			ok := bytes.Equal(r.PrevHash, prev)
			if ok {
				d, err := decodeDetails(details)
				if err != nil {
					ok = false
				} else {
					canonical, err := jsonx.Canonical(object(r.At, Entry{Actor: Actor{Type: r.ActorType, ID: r.ActorID, Name: r.ActorName},
						Action: r.Action, TargetType: r.TargetType, TargetID: r.TargetID, Reason: r.Reason, Details: d}))
					ok = err == nil && bytes.Equal(Chain(prev, canonical), r.Hash)
				}
			}
			if !ok {
				seq := r.Seq
				out.OK = false
				out.FirstBadSeq = &seq
				return nil
			}
			prev = r.Hash
		}
		return rows.Err()
	})
	return out, err
}

func decodeDetails(s string) (map[string]any, error) {
	dec := json.NewDecoder(bytes.NewReader([]byte(s)))
	dec.UseNumber()
	var m map[string]any
	if err := dec.Decode(&m); err != nil {
		return nil, fmt.Errorf("audit: decode the details of an entry: %w", err)
	}
	return m, nil
}

func List(ctx context.Context, pool *db.Pool, before int64, limit int) ([]Row, error) {
	rows, err := pool.Query(ctx, `SELECT seq, at, actor_type, actor_id, actor_name, action, target_type, target_id, reason, details::text, prev_hash, hash
FROM audit WHERE seq < $1 ORDER BY seq DESC LIMIT $2`, before, limit)
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, func(r pgx.CollectableRow) (Row, error) {
		var out Row
		var details string
		if err := r.Scan(&out.Seq, &out.At, &out.ActorType, &out.ActorID, &out.ActorName, &out.Action, &out.TargetType,
			&out.TargetID, &out.Reason, &details, &out.PrevHash, &out.Hash); err != nil {
			return out, err
		}
		d, err := decodeDetails(details)
		out.Details = d
		return out, err
	})
}
