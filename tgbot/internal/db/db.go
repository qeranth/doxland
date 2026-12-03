package db

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"math/big"
	"sync/atomic"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	LockLeader   = 8300
	LockTgUser   = 8301
	LockCaps     = 8302
	LockAudit    = 8303
	leaderRetry  = 5 * time.Second
	leaderHealth = 2 * time.Second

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

func code(err error) string {
	var pg *pgconn.PgError
	if errors.As(err, &pg) {
		return pg.Code
	}
	return ""
}

func outcomeOf(ctx context.Context, err error, attempts int) Outcome {
	switch c := code(err); {
	case err == nil && attempts > 1:
		return OutcomeRetried
	case err == nil:
		return OutcomeOK
	case errors.Is(err, context.Canceled) || errors.Is(ctx.Err(), context.Canceled):
		return OutcomeCancelled
	case errors.Is(err, context.DeadlineExceeded) || c == "57014" || c == "55P03":
		return OutcomeTimeout
	case Retryable(err):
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

func limits(ctx context.Context, tx pgx.Tx) error {
	_, err := tx.Exec(ctx, `SELECT set_config('lock_timeout', $1, true), set_config('statement_timeout', $2, true)`,
		LockTimeout, StatementTimeout)
	return Op("db: set the transaction limits", err)
}

func Op(op string, err error) error {
	if err == nil {
		return nil
	}
	return fmt.Errorf("%s: %w", op, err)
}

type Pool = pgxpool.Pool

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
	cfg.ConnConfig.RuntimeParams["application_name"] = "doxland-tgbot"
	cfg.ConnConfig.RuntimeParams["statement_timeout"] = "60s"
	cfg.ConnConfig.RuntimeParams["lock_timeout"] = "10s"
	cfg.ConnConfig.RuntimeParams["idle_in_transaction_session_timeout"] = "60s"
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, errors.New("db: cannot create the pool")
	}
	return pool, nil
}

func Retryable(err error) bool {
	var pg *pgconn.PgError
	if errors.As(err, &pg) {
		return pg.Code == "40001" || pg.Code == "40P01"
	}
	return false
}

func UniqueViolation(err error, constraint string) bool {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" {
		return constraint == "" || pg.ConstraintName == constraint
	}
	return false
}

func Tx(ctx context.Context, pool *pgxpool.Pool, fn func(pgx.Tx) error) error {
	return run(ctx, pool, "write", pgx.TxOptions{}, fn)
}

func ReadOnly(ctx context.Context, pool *pgxpool.Pool, fn func(pgx.Tx) error) error {
	return run(ctx, pool, "read", pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly}, fn)
}

func run(ctx context.Context, pool *pgxpool.Pool, mode string, opts pgx.TxOptions, fn func(pgx.Tx) error) error {
	start := time.Now()
	var err error
	attempts := 0
	for attempts < TxAttempts {
		attempts++
		err = pgx.BeginTxFunc(ctx, pool, opts, func(tx pgx.Tx) error {
			if err := limits(ctx, tx); err != nil {
				return err
			}
			return fn(tx)
		})
		if err == nil || !Retryable(err) || ctx.Err() != nil || attempts == TxAttempts || !pause(ctx, retryDelay(attempts-1)) {
			break
		}
	}
	observe(mode, outcomeOf(ctx, err, attempts), time.Since(start))
	return err
}

type Leader struct {
	pool    *pgxpool.Pool
	onState func(bool)
}

func NewLeader(pool *pgxpool.Pool, onState func(bool)) *Leader {
	return &Leader{pool: pool, onState: onState}
}

func (l *Leader) Run(ctx context.Context, lead func(context.Context)) {
	for ctx.Err() == nil {
		conn, ok := l.acquire(ctx)
		if !ok {
			select {
			case <-ctx.Done():
				return
			case <-time.After(leaderRetry):
			}
			continue
		}
		l.onState(true)
		leadCtx, cancel := context.WithCancel(ctx)
		done := make(chan struct{})
		go func() {
			defer close(done)
			defer cancel()
			lead(leadCtx)
		}()
		l.watch(leadCtx, conn, cancel)
		cancel()
		<-done
		l.onState(false)
		release(conn)
	}
}

func (l *Leader) acquire(ctx context.Context) (*pgxpool.Conn, bool) {
	conn, err := l.pool.Acquire(ctx)
	if err != nil {
		return nil, false
	}
	var ok bool
	if err := conn.QueryRow(ctx, "SELECT pg_try_advisory_lock($1, 0)", LockLeader).Scan(&ok); err != nil || !ok {
		conn.Release()
		return nil, false
	}
	return conn, true
}

func (l *Leader) watch(ctx context.Context, conn *pgxpool.Conn, cancel context.CancelFunc) {
	t := time.NewTicker(leaderHealth)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			pingCtx, pingCancel := context.WithTimeout(ctx, leaderHealth)
			err := conn.Ping(pingCtx)
			pingCancel()
			if err != nil && ctx.Err() == nil {
				cancel()
				return
			}
		}
	}
}

func release(conn *pgxpool.Conn) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if _, err := conn.Exec(ctx, "SELECT pg_advisory_unlock($1, 0)", LockLeader); err != nil {
		_ = conn.Conn().Close(ctx)
	}
	conn.Release()
}
