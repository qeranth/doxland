package updates

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/seal"
)

type Stored struct {
	UpdateID   int64
	Kind       string
	Lane       string
	Payload    []byte
	ReceivedAt time.Time
	Attempts   int
}

type Retry struct {
	Code string
}

func (r *Retry) Error() string {
	return "updates: retry " + r.Code
}

type Handler func(context.Context, Stored) error

type laneSpec struct {
	workers     int
	maxBackoff  time.Duration
	maxAttempts int
	lease       time.Duration
}

var lanes = map[string]laneSpec{
	LanePayment:     {workers: 2, maxBackoff: 300 * time.Second, maxAttempts: 50, lease: 60 * time.Second},
	LaneInteractive: {workers: 4, maxBackoff: 60 * time.Second, maxAttempts: 20, lease: 60 * time.Second},
	LaneBackground:  {workers: 1, maxBackoff: 60 * time.Second, maxAttempts: 20, lease: 60 * time.Second},
}

type Workers struct {
	Pool    *db.Pool
	Handle  Handler
	Metrics *metrics.Registry
	Log     *slog.Logger
	Now     func() time.Time
	Keys    *keystore.Store
	Ready   func() bool

	mu      sync.Mutex
	signals []chan struct{}
}

func (w *Workers) Wake() {
	w.mu.Lock()
	defer w.mu.Unlock()
	for _, c := range w.signals {
		select {
		case c <- struct{}{}:
		default:
		}
	}
}

func (w *Workers) Run(ctx context.Context) {
	var wg sync.WaitGroup
	for lane, spec := range lanes {
		for range spec.workers {
			signal := make(chan struct{}, 1)
			w.mu.Lock()
			w.signals = append(w.signals, signal)
			w.mu.Unlock()
			wg.Add(1)
			go func() {
				defer wg.Done()
				w.loop(ctx, lane, spec, signal)
			}()
		}
	}
	wg.Wait()
	w.mu.Lock()
	w.signals = nil
	w.mu.Unlock()
}

func (w *Workers) loop(ctx context.Context, lane string, spec laneSpec, signal chan struct{}) {
	idle := time.NewTimer(0)
	defer idle.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-signal:
		case <-idle.C:
		}
		if err := w.drain(ctx, lane, spec); err != nil && ctx.Err() == nil {
			w.Log.Warn("update_claim_failed", "code", "update_claim_failed", "lane", lane)
		}
		idle.Reset(time.Second)
	}
}

const finishTimeout = 5 * time.Second

const claimQuery = `UPDATE updates SET attempts = LEAST(attempts + 1, 50), next_at = $3
WHERE update_id = (
    SELECT u.update_id FROM updates u
    WHERE u.state = 'queued' AND u.lane = $1 AND u.next_at <= $2
      AND ($1 <> 'interactive' OR NOT EXISTS (
          SELECT 1 FROM updates p WHERE p.state = 'queued' AND p.lane = 'interactive' AND p.tg_tag = u.tg_tag
            AND p.update_id < u.update_id))
    ORDER BY u.next_at, u.update_id
    LIMIT 1
    FOR UPDATE SKIP LOCKED)
RETURNING update_id, kind, lane, payload_sealed, key_day, received_at, attempts`

func (w *Workers) drain(ctx context.Context, lane string, spec laneSpec) error {
	for ctx.Err() == nil {
		worked, err := w.one(ctx, lane, spec)
		if err != nil || !worked {
			return err
		}
	}
	return ctx.Err()
}

func (w *Workers) DrainAll(ctx context.Context) error {
	for _, lane := range []string{LanePayment, LaneInteractive, LaneBackground} {
		if err := w.drain(ctx, lane, lanes[lane]); err != nil {
			return err
		}
	}
	return nil
}

func (w *Workers) one(ctx context.Context, lane string, spec laneSpec) (bool, error) {
	if !w.Ready() {
		return false, nil
	}
	now := w.Now().UTC()
	var s Stored
	var sealed []byte
	var day time.Time
	err := w.Pool.QueryRow(ctx, claimQuery, lane, now, now.Add(spec.lease)).Scan(&s.UpdateID, &s.Kind, &s.Lane, &sealed, &day,
		&s.ReceivedAt, &s.Attempts)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	payload, err := w.Keys.OpenDay(ctx, w.Pool, day, seal.UpdatePayload, keystore.PayloadBinding("updates", s.UpdateID), sealed)
	if err != nil {
		return true, w.finish(ctx, s, spec, &Retry{Code: "sealed_payload"})
	}
	s.Payload = payload
	herr := w.Handle(ctx, s)
	clear(payload)
	return true, w.finish(ctx, s, spec, herr)
}

func (w *Workers) finish(parent context.Context, s Stored, spec laneSpec, herr error) error {
	ctx, cancel := context.WithTimeout(context.WithoutCancel(parent), finishTimeout)
	defer cancel()
	if err := w.settle(ctx, s, spec, herr); err != nil {
		return fmt.Errorf("updates: settle an update: %w", err)
	}
	return nil
}

func (w *Workers) settle(ctx context.Context, s Stored, spec laneSpec, herr error) error {
	now := w.Now().UTC()
	if herr == nil {
		w.Metrics.Inc("doxland_tg_updates_total", s.Kind, "done")
		_, err := w.Pool.Exec(ctx, "UPDATE updates SET state = 'done', done_at = $2, last_error = NULL WHERE update_id = $1", s.UpdateID, now)
		return err
	}
	code := "internal"
	var r *Retry
	if errors.As(herr, &r) && validCode(r.Code) {
		code = r.Code
	}
	if s.Attempts >= spec.maxAttempts {
		w.Metrics.Inc("doxland_tg_updates_total", s.Kind, "dead")
		w.Log.Error("update_dead", "code", "update_dead", "kind", s.Kind, "error", code)
		_, err := w.Pool.Exec(ctx, "UPDATE updates SET state = 'dead', done_at = $2, last_error = $3 WHERE update_id = $1", s.UpdateID, now, code)
		return err
	}
	w.Metrics.Inc("doxland_tg_updates_total", s.Kind, "retry")
	backoff := min(spec.maxBackoff, time.Duration(1<<min(s.Attempts-1, 20))*time.Second)
	_, err := w.Pool.Exec(ctx, "UPDATE updates SET next_at = $2, last_error = $3 WHERE update_id = $1", s.UpdateID, now.Add(backoff), code)
	return err
}

func validCode(c string) bool {
	if c == "" || len(c) > 64 || c[0] < 'a' || c[0] > 'z' {
		return false
	}
	for i := 0; i < len(c); i++ {
		if !(c[i] >= 'a' && c[i] <= 'z' || c[i] >= '0' && c[i] <= '9' || c[i] == '_') {
			return false
		}
	}
	return true
}

func Pending(ctx context.Context, pool *db.Pool) (map[string]int64, error) {
	rows, err := pool.Query(ctx, "SELECT lane, count(*) FROM updates WHERE state = 'queued' GROUP BY lane")
	if err != nil {
		return nil, err
	}
	out := map[string]int64{LanePayment: 0, LaneInteractive: 0, LaneBackground: 0}
	for rows.Next() {
		var lane string
		var n int64
		if err := rows.Scan(&lane, &n); err != nil {
			rows.Close()
			return nil, err
		}
		out[lane] = n
	}
	return out, rows.Err()
}

func Cleanup(ctx context.Context, pool *db.Pool, now time.Time) error {
	if _, err := pool.Exec(ctx, "DELETE FROM updates WHERE state = 'done' AND done_at < $1", now.Add(-7*24*time.Hour)); err != nil {
		return db.Op("updates: prune done updates", err)
	}
	_, err := pool.Exec(ctx, "DELETE FROM updates WHERE state = 'dead' AND done_at < $1", now.Add(-30*24*time.Hour))
	return db.Op("updates: prune dead updates", err)
}
