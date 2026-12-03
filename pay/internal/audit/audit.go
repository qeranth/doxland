package audit

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/db"
)

type Actor struct {
	Type string
	ID   string
	Name string
}

var (
	System = Actor{Type: "system", ID: "pay", Name: "-"}
	Tgbot  = Actor{Type: "tgbot", ID: "tgbot", Name: "-"}
)

func Operator(name string) Actor {
	if name == "" || len(name) > 64 {
		name = "operator"
	}
	return Actor{Type: "operator", ID: "operator", Name: name}
}

type Entry struct {
	Action     string
	TargetType string
	TargetID   string
	Reason     string
	Details    map[string]any
}

var (
	ErrCanonical = errors.New("audit: value not representable")
	ErrNoSealer  = errors.New("audit: a reason needs the sealer")
)

type SealFunc func(ctx context.Context, tx pgx.Tx, at time.Time, prevHash []byte, reason string) ([]byte, error)

const TimeLayout = "2006-01-02T15:04:05.000000Z"

func Canonical(v any) ([]byte, error) {
	var buf bytes.Buffer
	if err := write(&buf, v); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func writeString(buf *bytes.Buffer, s string) error {
	if !utf8.ValidString(s) {
		return ErrCanonical
	}
	buf.WriteByte('"')
	for _, r := range s {
		switch {
		case r == 0:
			return ErrCanonical
		case r == '"':
			buf.WriteString(`\"`)
		case r == '\\':
			buf.WriteString(`\\`)
		case r == '\n':
			buf.WriteString(`\n`)
		case r == '\r':
			buf.WriteString(`\r`)
		case r == '\t':
			buf.WriteString(`\t`)
		case r == '\b':
			buf.WriteString(`\b`)
		case r == '\f':
			buf.WriteString(`\f`)
		case r < 0x20:
			fmt.Fprintf(buf, `\u%04x`, r)
		default:
			buf.WriteRune(r)
		}
	}
	buf.WriteByte('"')
	return nil
}

func write(buf *bytes.Buffer, v any) error {
	switch x := v.(type) {
	case nil:
		buf.WriteString("null")
	case bool:
		buf.WriteString(strconv.FormatBool(x))
	case string:
		return writeString(buf, x)
	case int:
		buf.WriteString(strconv.Itoa(x))
	case int32:
		buf.WriteString(strconv.FormatInt(int64(x), 10))
	case int64:
		buf.WriteString(strconv.FormatInt(x, 10))
	case json.Number:
		if _, err := strconv.ParseInt(string(x), 10, 64); err != nil {
			return ErrCanonical
		}
		buf.WriteString(string(x))
	case []string:
		items := make([]any, len(x))
		for i, s := range x {
			items[i] = s
		}
		return write(buf, items)
	case []int64:
		items := make([]any, len(x))
		for i, n := range x {
			items[i] = n
		}
		return write(buf, items)
	case []any:
		buf.WriteByte('[')
		for i, item := range x {
			if i > 0 {
				buf.WriteByte(',')
			}
			if err := write(buf, item); err != nil {
				return err
			}
		}
		buf.WriteByte(']')
	case map[string]any:
		keys := make([]string, 0, len(x))
		for k := range x {
			keys = append(keys, k)
		}
		slices.Sort(keys)
		buf.WriteByte('{')
		for i, k := range keys {
			if i > 0 {
				buf.WriteByte(',')
			}
			if err := writeString(buf, k); err != nil {
				return err
			}
			buf.WriteByte(':')
			if err := write(buf, x[k]); err != nil {
				return err
			}
		}
		buf.WriteByte('}')
	default:
		return ErrCanonical
	}
	return nil
}

func hashRow(prev []byte, at time.Time, a Actor, e Entry, sealed []byte) ([]byte, []byte, error) {
	details := e.Details
	if details == nil {
		details = map[string]any{}
	}
	obj := map[string]any{
		"action": e.Action, "actor_id": a.ID, "actor_name": a.Name, "actor_type": a.Type,
		"at": at.UTC().Format(TimeLayout), "details": details, "reason": e.Reason,
		"target_id": e.TargetID, "target_type": e.TargetType,
	}
	if sealed != nil {
		obj["reason"] = ""
		obj["reason_sealed"] = hex.EncodeToString(sealed)
	}
	canon, err := Canonical(obj)
	if err != nil {
		return nil, nil, err
	}
	detailsJSON, err := Canonical(details)
	if err != nil {
		return nil, nil, err
	}
	h := sha256.New()
	h.Write(prev)
	h.Write(canon)
	return h.Sum(nil), detailsJSON, nil
}

func Append(ctx context.Context, tx pgx.Tx, at time.Time, a Actor, e Entry, seal SealFunc) error {
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(8203, 0)`); err != nil {
		return fmt.Errorf("audit: lock the chain: %w", err)
	}
	prev := make([]byte, 32)
	err := tx.QueryRow(ctx, `SELECT hash FROM audit ORDER BY seq DESC LIMIT 1`).Scan(&prev)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return fmt.Errorf("audit: read the chain head: %w", err)
	}
	at = at.UTC().Truncate(time.Microsecond)
	var sealed []byte
	if e.Reason != "" {
		if seal == nil {
			return ErrNoSealer
		}
		if sealed, err = seal(ctx, tx, at, prev, e.Reason); err != nil {
			return fmt.Errorf("audit: seal the reason: %w", err)
		}
	}
	hash, details, err := hashRow(prev, at, a, e, sealed)
	if err != nil {
		return err
	}
	reason := e.Reason
	if sealed != nil {
		reason = ""
	}
	_, err = tx.Exec(ctx, `INSERT INTO audit (at, actor_type, actor_id, actor_name, action, target_type, target_id, reason,
        reason_sealed, details, prev_hash, hash) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::jsonb, $11, $12)`,
		at, a.Type, a.ID, a.Name, e.Action, e.TargetType, e.TargetID, reason, sealed, string(details), prev, hash)
	if err != nil {
		return fmt.Errorf("audit: append: %w", err)
	}
	return nil
}

type Row struct {
	Seq        int64
	At         time.Time
	Actor      Actor
	Action     string
	TargetType string
	TargetID   string
	Reason     string
	Sealed     []byte
	Details    map[string]any
	PrevHash   []byte
	Hash       []byte
}

func scanRow(r pgx.Row) (Row, error) {
	var row Row
	var details string
	err := r.Scan(&row.Seq, &row.At, &row.Actor.Type, &row.Actor.ID, &row.Actor.Name, &row.Action, &row.TargetType,
		&row.TargetID, &row.Reason, &row.Sealed, &details, &row.PrevHash, &row.Hash)
	if err != nil {
		return row, db.Op("audit: scan a row", err)
	}
	dec := json.NewDecoder(strings.NewReader(details))
	dec.UseNumber()
	if err := dec.Decode(&row.Details); err != nil {
		return row, db.Op("audit: decode the details of a row", err)
	}
	return row, nil
}

const selectRow = `SELECT seq, at, actor_type, actor_id, actor_name, action, target_type, target_id, reason, reason_sealed,
    details::text, prev_hash, hash FROM audit`

type VerifyResult struct {
	OK         bool
	Checked    int64
	FirstBad   *int64
	LastHash   []byte
	LedgerRefs map[int64]bool
}

func Verify(ctx context.Context, tx pgx.Tx) (VerifyResult, error) {
	res := VerifyResult{OK: true, LedgerRefs: map[int64]bool{}}
	prev := make([]byte, 32)
	after := int64(0)
	for {
		rows, err := tx.Query(ctx, selectRow+` WHERE seq > $1 ORDER BY seq LIMIT 1000`, after)
		if err != nil {
			return res, err
		}
		batch, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (Row, error) { return scanRow(r) })
		if err != nil {
			return res, err
		}
		if len(batch) == 0 {
			break
		}
		for _, row := range batch {
			after = row.Seq
			res.Checked++
			if res.OK {
				want, _, err := hashRow(prev, row.At, row.Actor, Entry{Action: row.Action, TargetType: row.TargetType,
					TargetID: row.TargetID, Reason: row.Reason, Details: row.Details}, row.Sealed)
				if err != nil || !bytes.Equal(row.PrevHash, prev) || !bytes.Equal(row.Hash, want) {
					res.OK = false
					seq := row.Seq
					res.FirstBad = &seq
				}
			}
			prev = row.Hash
			if refs, ok := row.Details["ledger"].([]any); ok {
				for _, r := range refs {
					if n, ok := r.(json.Number); ok {
						if id, err := n.Int64(); err == nil {
							res.LedgerRefs[id] = true
						}
					}
				}
			}
		}
	}
	res.LastHash = prev
	return res, nil
}

func List(ctx context.Context, q interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}, before int64, limit int) ([]Row, error) {
	rows, err := q.Query(ctx, selectRow+` WHERE seq < $1 ORDER BY seq DESC LIMIT $2`, before, limit)
	if err != nil {
		return nil, db.Op("audit: list", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (Row, error) { return scanRow(r) })
	return list, db.Op("audit: list", err)
}
