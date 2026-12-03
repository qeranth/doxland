package db

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"log/slog"
	"math/big"
	"sync/atomic"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

func Open(ctx context.Context, url string, maxConns int32) (*pgxpool.Pool, error) {
	cfg, err := pgxpool.ParseConfig(url)
	if err != nil {
		return nil, errors.New("db: invalid database url")
	}
	cfg.MaxConns = maxConns
	cfg.MinConns = 0
	cfg.MaxConnIdleTime = 5 * time.Minute
	cfg.HealthCheckPeriod = 30 * time.Second
	cfg.ConnConfig.ConnectTimeout = 5 * time.Second
	cfg.ConnConfig.RuntimeParams["application_name"] = "doxland-pay"
	cfg.ConnConfig.RuntimeParams["statement_timeout"] = "60s"
	cfg.ConnConfig.RuntimeParams["lock_timeout"] = "10s"
	cfg.ConnConfig.RuntimeParams["idle_in_transaction_session_timeout"] = "60s"
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, errors.New("db: cannot create pool")
	}
	return pool, nil
}

const (
	RollbackTimeout  = 5 * time.Second
	LockTimeout      = "5s"
	StatementTimeout = "30s"
	TxAttempts       = 3
	retryBase        = 20 * time.Millisecond
)

type Outcome string

const (
	OutcomeOK        Outcome = "ok"
	OutcomeRetried   Outcome = "retried"
	OutcomeConflict  Outcome = "conflict"
	OutcomeTimeout   Outcome = "timeout"
	OutcomeCancelled Outcome = "cancelled"
	OutcomeError     Outcome = "error"
)

type Observer func(mode string, outcome Outcome, elapsed time.Duration)

var observer atomic.Pointer[Observer]

func SetObserver(o Observer) {
	observer.Store(&o)
}

func observe(mode string, outcome Outcome, elapsed time.Duration) {
	if o := observer.Load(); o != nil {
		(*o)(mode, outcome, elapsed)
	}
}

func outcomeOf(ctx context.Context, err error, attempts int) Outcome {
	switch c := Code(err); {
	case err == nil && attempts > 1:
		return OutcomeRetried
	case err == nil:
		return OutcomeOK
	case errors.Is(err, context.Canceled) || errors.Is(ctx.Err(), context.Canceled):
		return OutcomeCancelled
	case errors.Is(err, context.DeadlineExceeded) || c == "57014" || c == "55P03":
		return OutcomeTimeout
	case retryable(err):
		return OutcomeConflict
	default:
		return OutcomeError
	}
}

func retryDelay(attempt int) time.Duration {
	full := retryBase << attempt
	n, err := rand.Int(rand.Reader, big.NewInt(int64(full)))
	if err != nil {
		return full
	}
	return full/2 + time.Duration(n.Int64())/2
}

func pause(ctx context.Context, d time.Duration) bool {
	t := time.NewTimer(d)
	defer t.Stop()
	select {
	case <-ctx.Done():
		return false
	case <-t.C:
		return true
	}
}

func Code(err error) string {
	var pg *pgconn.PgError
	if errors.As(err, &pg) {
		return pg.Code
	}
	return ""
}

func Constraint(err error) string {
	var pg *pgconn.PgError
	if errors.As(err, &pg) {
		return pg.ConstraintName
	}
	return ""
}

func IsUnique(err error) bool { return Code(err) == "23505" }

func Op(op string, err error) error {
	if err == nil {
		return nil
	}
	return fmt.Errorf("%s: %w", op, err)
}

func retryable(err error) bool {
	c := Code(err)
	return c == "40P01" || c == "40001"
}

type Beginner interface {
	BeginTx(ctx context.Context, opts pgx.TxOptions) (pgx.Tx, error)
}

func Tx(ctx context.Context, pool Beginner, fn func(pgx.Tx) error) error {
	return run(ctx, pool, "write", pgx.TxOptions{}, fn)
}

func ReadOnly(ctx context.Context, pool Beginner, fn func(pgx.Tx) error) error {
	return run(ctx, pool, "read", pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly}, fn)
}

func run(ctx context.Context, pool Beginner, mode string, opts pgx.TxOptions, fn func(pgx.Tx) error) error {
	start := time.Now()
	var err error
	attempts := 0
	for attempts < TxAttempts {
		attempts++
		err = once(ctx, pool, opts, fn)
		if err == nil || !retryable(err) || ctx.Err() != nil || attempts == TxAttempts || !pause(ctx, retryDelay(attempts-1)) {
			break
		}
	}
	observe(mode, outcomeOf(ctx, err, attempts), time.Since(start))
	return err
}

func once(ctx context.Context, pool Beginner, opts pgx.TxOptions, fn func(pgx.Tx) error) error {
	tx, err := pool.BeginTx(ctx, opts)
	if err != nil {
		return err
	}
	defer func() {
		rctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), RollbackTimeout)
		defer cancel()
		_ = tx.Rollback(rctx)
	}()
	if _, err := tx.Exec(ctx, `SELECT set_config('lock_timeout', $1, true), set_config('statement_timeout', $2, true)`,
		LockTimeout, StatementTimeout); err != nil {
		return err
	}
	if err := fn(tx); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

type Leader struct {
	URL     string
	Key     int64
	Log     *slog.Logger
	leading atomic.Bool
	known   atomic.Bool
}

func (l *Leader) Leading() bool { return l.leading.Load() }

func (l *Leader) Known() bool { return l.known.Load() }

func (l *Leader) Run(ctx context.Context, lead func(context.Context)) {
	for ctx.Err() == nil {
		l.attempt(ctx, lead)
		select {
		case <-ctx.Done():
		case <-time.After(5 * time.Second):
		}
	}
}

func (l *Leader) attempt(ctx context.Context, lead func(context.Context)) {
	connectCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	conn, err := pgx.Connect(connectCtx, l.URL)
	cancel()
	if err != nil {
		l.known.Store(false)
		l.Log.Warn("leader_connect_failed")
		return
	}
	defer conn.Close(context.WithoutCancel(ctx))
	var got bool
	if err := conn.QueryRow(ctx, `SELECT pg_try_advisory_lock(8200, $1)`, l.Key).Scan(&got); err != nil {
		l.known.Store(false)
		return
	}
	l.known.Store(true)
	if !got {
		return
	}
	l.leading.Store(true)
	defer l.leading.Store(false)
	l.Log.Info("leader_acquired")
	leadCtx, stop := context.WithCancel(ctx)
	done := make(chan struct{})
	go func() {
		defer close(done)
		lead(leadCtx)
	}()
	ticker := time.NewTicker(2 * time.Second)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			stop()
			<-done
			unlockCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
			_, _ = conn.Exec(unlockCtx, `SELECT pg_advisory_unlock(8200, $1)`, l.Key)
			cancel()
			return
		case <-done:
			stop()
			return
		case <-ticker.C:
			pingCtx, cancel := context.WithTimeout(ctx, 2*time.Second)
			err := conn.Ping(pingCtx)
			cancel()
			if err != nil && ctx.Err() == nil {
				l.Log.Warn("leader_lost")
				stop()
				<-done
				return
			}
		}
	}
}
