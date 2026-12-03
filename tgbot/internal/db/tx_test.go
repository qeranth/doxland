package db_test

import (
	"context"
	"errors"
	"sync"
	"testing"
	"time"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/testkit"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

type outcomes struct {
	mu   sync.Mutex
	seen []string
}

func (o *outcomes) record(mode string, outcome db.Outcome, _ time.Duration) {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.seen = append(o.seen, mode+":"+string(outcome))
}

func (o *outcomes) last() string {
	o.mu.Lock()
	defer o.mu.Unlock()
	if len(o.seen) == 0 {
		return ""
	}
	return o.seen[len(o.seen)-1]
}

func TestTransactionsCarryTimeoutsRetryConflictsAndReportOutcomes(t *testing.T) {
	pool := testkit.Migrated(t).Pool
	o := &outcomes{}
	db.SetObserver(o.record)
	t.Cleanup(func() { db.SetObserver(func(string, db.Outcome, time.Duration) {}) })
	ctx := context.Background()
	var lock, statement string
	if err := db.ReadOnly(ctx, pool, func(tx pgx.Tx) error {
		return tx.QueryRow(ctx, `SELECT current_setting('lock_timeout'), current_setting('statement_timeout')`).Scan(&lock, &statement)
	}); err != nil || lock != db.LockTimeout || statement != db.StatementTimeout || o.last() != "read:ok" {
		t.Fatalf("timeouts %q %q, outcome %q, %v", lock, statement, o.last(), err)
	}
	calls := 0
	if err := db.Tx(ctx, pool, func(pgx.Tx) error {
		if calls++; calls < db.TxAttempts {
			return &pgconn.PgError{Code: "40001"}
		}
		return nil
	}); err != nil || calls != db.TxAttempts || o.last() != "write:retried" {
		t.Fatalf("a passing retry: calls %d, outcome %q, %v", calls, o.last(), err)
	}
	calls = 0
	if err := db.Tx(ctx, pool, func(pgx.Tx) error { calls++; return &pgconn.PgError{Code: "40P01"} }); !db.Retryable(err) ||
		calls != db.TxAttempts || o.last() != "write:conflict" {
		t.Fatalf("a persistent conflict: calls %d, outcome %q, %v", calls, o.last(), err)
	}
	plain := errors.New("refused by the caller")
	calls = 0
	if err := db.Tx(ctx, pool, func(pgx.Tx) error { calls++; return plain }); !errors.Is(err, plain) || calls != 1 || o.last() != "write:error" {
		t.Fatalf("a plain error: calls %d, outcome %q, %v", calls, o.last(), err)
	}
	err := db.Tx(ctx, pool, func(tx pgx.Tx) error {
		if _, err := tx.Exec(ctx, `SELECT set_config('statement_timeout', '50ms', true)`); err != nil {
			return err
		}
		_, err := tx.Exec(ctx, `SELECT pg_sleep(1)`)
		return err
	})
	if err == nil || o.last() != "write:timeout" {
		t.Fatalf("a slow statement: outcome %q, %v", o.last(), err)
	}
	cancelled, cancel := context.WithCancel(ctx)
	calls = 0
	if err := db.Tx(cancelled, pool, func(pgx.Tx) error {
		calls++
		cancel()
		return &pgconn.PgError{Code: "40001"}
	}); err == nil || calls != 1 || o.last() != "write:cancelled" {
		t.Fatalf("a cancelled caller: calls %d, outcome %q, %v", calls, o.last(), err)
	}
}
