package outbox

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"regexp"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/clock"
	"doxland/pay/internal/db"
	"doxland/pay/internal/sign"
)

const (
	Core        = "core"
	Tgbot       = "tgbot"
	RankPush    = "rank.push"
	Notify      = "notify"
	StarsRefund = "stars.refund"
	MaxAttempts = 50
	minIdem     = 8
	maxIdem     = 160
)

func Enqueue(ctx context.Context, tx pgx.Tx, at time.Time, target, kind, idem string, payload map[string]any) error {
	if n := utf8.RuneCountInString(idem); n < minIdem || n > maxIdem {
		return fmt.Errorf("outbox: enqueue %s: idempotency key of %d characters", kind, n)
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return fmt.Errorf("outbox: enqueue %s: encode the payload: %w", kind, err)
	}
	_, err = tx.Exec(ctx, `INSERT INTO outbox (target, kind, idem_key, payload, next_at, created_at)
        VALUES ($1, $2, $3, $4::jsonb, $5, $5) ON CONFLICT (idem_key) DO NOTHING`, target, kind, idem, string(body), at)
	if err != nil {
		return fmt.Errorf("outbox: enqueue %s: %w", kind, err)
	}
	return nil
}

type Deliverer interface {
	Do(ctx context.Context, method, path, rawQuery string, body []byte) (sign.Response, error)
}

type Relay struct {
	Pool     *pgxpool.Pool
	Core     Deliverer
	Tg       Deliverer
	Clock    clock.Clock
	Log      *slog.Logger
	Observed func(target, result string)
	Pushed   func(result string)
	Pruned   func(rows int64)
}

var uuidPattern = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)

type row struct {
	id       int64
	target   string
	kind     string
	payload  map[string]any
	attempts int
}

func Backoff(attempts int) time.Duration {
	if attempts < 1 {
		attempts = 1
	}
	d := 600 * time.Second
	if attempts <= 10 {
		d = min(600*time.Second, time.Duration(1<<(attempts-1))*time.Second)
	}
	var b [8]byte
	_, _ = rand.Read(b[:])
	half := d / 2
	if half <= 0 {
		return d
	}
	return half + time.Duration(binary.BigEndian.Uint64(b[:])%uint64(half+1))
}

func (r *Relay) Tick(ctx context.Context) error {
	now := r.Clock.Now()
	rows, err := r.Pool.Query(ctx, `SELECT id, target, kind, payload::text, attempts FROM outbox
        WHERE state = 'queued' AND next_at <= $1 ORDER BY next_at, id LIMIT 100`, now)
	if err != nil {
		return err
	}
	due, err := pgx.CollectRows(rows, func(cr pgx.CollectableRow) (row, error) {
		var x row
		var payload string
		if err := cr.Scan(&x.id, &x.target, &x.kind, &payload, &x.attempts); err != nil {
			return x, err
		}
		dec := json.NewDecoder(strings.NewReader(payload))
		dec.UseNumber()
		return x, dec.Decode(&x.payload)
	})
	if err != nil {
		return err
	}
	sem := make(chan struct{}, 8)
	var wg sync.WaitGroup
	for _, x := range due {
		sem <- struct{}{}
		wg.Add(1)
		go func(x row) {
			defer wg.Done()
			defer func() { <-sem }()
			r.deliver(ctx, x)
		}(x)
	}
	wg.Wait()
	return nil
}

type outcome struct {
	done       bool
	dead       bool
	code       string
	retryAfter time.Duration
}

func (r *Relay) deliver(ctx context.Context, x row) {
	callCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	method, path, body, client, err := r.request(x)
	var out outcome
	if err != nil {
		out = outcome{dead: true, code: "bad_payload"}
	} else {
		resp, err := client.Do(callCtx, method, path, "", body)
		out = classify(resp, err)
		if out.done && x.kind == RankPush {
			r.markPushed(ctx, x)
		}
	}
	result := "retry"
	now := r.Clock.Now()
	switch {
	case out.done:
		result = "done"
		_, err = r.Pool.Exec(ctx, `UPDATE outbox SET state = 'done', done_at = $2, attempts = attempts + 1, last_error = NULL
            WHERE id = $1 AND state = 'queued'`, x.id, now)
	case out.dead || x.attempts+1 >= MaxAttempts:
		result = "dead"
		_, err = r.Pool.Exec(ctx, `UPDATE outbox SET state = 'dead', done_at = $2, attempts = LEAST(attempts + 1, 100),
            last_error = $3 WHERE id = $1 AND state = 'queued'`, x.id, now, out.code)
		r.Log.Error("outbox_dead", "kind", x.kind, "target", x.target, "code", out.code)
	default:
		next := now.Add(max(Backoff(x.attempts+1), out.retryAfter))
		_, err = r.Pool.Exec(ctx, `UPDATE outbox SET attempts = attempts + 1, next_at = $2, last_error = $3
            WHERE id = $1 AND state = 'queued'`, x.id, next, out.code)
	}
	if err != nil {
		r.Log.Warn("outbox_update_failed", "kind", x.kind)
	}
	if r.Observed != nil {
		r.Observed(x.target, result)
	}
}

func classify(resp sign.Response, err error) outcome {
	if err != nil {
		return outcome{code: "transport"}
	}
	switch {
	case resp.Status >= 200 && resp.Status < 300:
		return outcome{done: true}
	case resp.Status == http.StatusRequestTimeout || resp.Status == http.StatusTooManyRequests || resp.Status == http.StatusServiceUnavailable:
		return outcome{code: fmt.Sprintf("http_%d", resp.Status), retryAfter: resp.RetryAfter}
	case resp.Status >= 400 && resp.Status < 500:
		return outcome{dead: true, code: fmt.Sprintf("http_%d", resp.Status)}
	}
	return outcome{code: fmt.Sprintf("http_%d", resp.Status)}
}

func str(m map[string]any, k string) (string, bool) {
	v, ok := m[k].(string)
	return v, ok
}

func num(m map[string]any, k string) (json.Number, bool) {
	v, ok := m[k].(json.Number)
	return v, ok
}

var errPayload = errors.New("outbox: payload")

func (r *Relay) request(x row) (string, string, []byte, Deliverer, error) {
	switch x.kind {
	case RankPush:
		user, ok1 := str(x.payload, "user_id")
		rank, ok2 := str(x.payload, "rank")
		version, ok3 := num(x.payload, "version")
		changed, ok4 := str(x.payload, "changed_at")
		if !ok1 || !ok2 || !ok3 || !ok4 {
			return "", "", nil, nil, errPayload
		}
		body := fmt.Sprintf(`{"rank":%q,"version":%s,"changed_at":%q}`, rank, version, changed)
		return http.MethodPut, "/internal/v1/accounts/" + user + "/rank", []byte(body), r.Core, nil
	case Notify:
		body, err := json.Marshal(x.payload)
		return http.MethodPost, "/internal/v1/notify", body, r.Tg, err
	case StarsRefund:
		body, err := json.Marshal(x.payload)
		return http.MethodPost, "/internal/v1/stars/refunds", body, r.Tg, err
	}
	return "", "", nil, nil, errPayload
}

func (r *Relay) markPushed(ctx context.Context, x row) {
	user, okUser := str(x.payload, "user_id")
	version, okVersion := num(x.payload, "version")
	v, err := version.Int64()
	if !okUser || !okVersion || err != nil || v < 1 || !uuidPattern.MatchString(user) {
		r.pushed("malformed")
		r.Log.Error("pushed_version_malformed", "kind", x.kind)
		return
	}
	tag, err := r.Pool.Exec(ctx, `UPDATE entitlements SET pushed_version = GREATEST(pushed_version, LEAST($2::bigint, version))
        WHERE user_id = $1`, user, v)
	switch {
	case err != nil:
		r.pushed("failed")
		r.Log.Warn("pushed_version_update_failed", "kind", db.Code(err))
	case tag.RowsAffected() == 0:
		r.pushed("missing")
	default:
		r.pushed("ok")
	}
}

func (r *Relay) pushed(result string) {
	if r.Pushed != nil {
		r.Pushed(result)
	}
}

const (
	pruneBatch   = 1000
	pruneBatches = 50
	keepDone     = 7 * 24 * time.Hour
	keepDead     = 90 * 24 * time.Hour
)

func (r *Relay) Prune(ctx context.Context) error {
	now := r.Clock.Now()
	for range pruneBatches {
		tag, err := r.Pool.Exec(ctx, `DELETE FROM outbox WHERE id IN (SELECT id FROM outbox
            WHERE (state = 'done' AND done_at < $1) OR (state = 'dead' AND done_at < $2) ORDER BY id LIMIT $3)`,
			now.Add(-keepDone), now.Add(-keepDead), pruneBatch)
		if err != nil {
			return fmt.Errorf("outbox: prune: %w", err)
		}
		if r.Pruned != nil {
			r.Pruned(tag.RowsAffected())
		}
		if tag.RowsAffected() < pruneBatch {
			return nil
		}
	}
	return nil
}

func (r *Relay) AntiEntropy(ctx context.Context, full bool) (int, error) {
	pushed := 0
	after := "00000000-0000-0000-0000-000000000000"
	for {
		q := `SELECT user_id::text, rank, version, changed_at FROM entitlements WHERE pushed_version < version AND user_id > $1::uuid
            ORDER BY user_id LIMIT 500`
		if full {
			q = `SELECT user_id::text, rank, version, changed_at FROM entitlements WHERE (rank <> 'none' OR version > 1) AND user_id > $1::uuid
                ORDER BY user_id LIMIT 500`
		}
		rows, err := r.Pool.Query(ctx, q, after)
		if err != nil {
			return pushed, err
		}
		type ent struct {
			user, rank string
			version    int64
			changed    time.Time
		}
		list, err := pgx.CollectRows(rows, func(cr pgx.CollectableRow) (ent, error) {
			var e ent
			err := cr.Scan(&e.user, &e.rank, &e.version, &e.changed)
			return e, err
		})
		if err != nil {
			return pushed, err
		}
		for _, e := range list {
			after = e.user
			callCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
			body := fmt.Sprintf(`{"rank":%q,"version":%d,"changed_at":%q}`, e.rank, e.version, e.changed.UTC().Format(time.RFC3339))
			resp, err := r.Core.Do(callCtx, http.MethodPut, "/internal/v1/accounts/"+e.user+"/rank", "", []byte(body))
			cancel()
			if err != nil || resp.Status != http.StatusOK {
				r.Log.Warn("rank_push_failed")
				continue
			}
			if _, err := r.Pool.Exec(ctx, `UPDATE entitlements SET pushed_version = GREATEST(pushed_version, LEAST($2::bigint, version))
                WHERE user_id = $1`, e.user, e.version); err != nil {
				return pushed, err
			}
			pushed++
		}
		if len(list) < 500 {
			return pushed, nil
		}
	}
}
