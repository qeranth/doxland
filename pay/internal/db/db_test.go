package db_test

import (
	"context"
	"errors"
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/db"
	"doxland/pay/internal/testenv"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

type seen struct {
	mu       sync.Mutex
	outcomes []string
}

func (s *seen) record(mode string, outcome db.Outcome, _ time.Duration) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.outcomes = append(s.outcomes, mode+":"+string(outcome))
}

func (s *seen) last() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.outcomes) == 0 {
		return ""
	}
	return s.outcomes[len(s.outcomes)-1]
}

func watch(t *testing.T) *seen {
	s := &seen{}
	db.SetObserver(s.record)
	t.Cleanup(func() { db.SetObserver(func(string, db.Outcome, time.Duration) {}) })
	return s
}

func TestEveryTransactionCarriesLockAndStatementTimeouts(t *testing.T) {
	d := testenv.NewDB(t)
	s := watch(t)
	ctx := context.Background()
	for _, run := range []func(context.Context, db.Beginner, func(pgx.Tx) error) error{db.Tx, db.ReadOnly} {
		var lock, statement string
		if err := run(ctx, d.Runtime, func(tx pgx.Tx) error {
			return tx.QueryRow(ctx, `SELECT current_setting('lock_timeout'), current_setting('statement_timeout')`).Scan(&lock, &statement)
		}); err != nil {
			t.Fatal(err)
		}
		if lock != db.LockTimeout || statement != db.StatementTimeout {
			t.Fatalf("timeouts %q and %q", lock, statement)
		}
	}
	if s.last() != "read:ok" {
		t.Fatalf("outcome %q", s.last())
	}
}

func TestConflictsAreRetriedWithBackOffAndCounted(t *testing.T) {
	d := testenv.NewDB(t)
	s := watch(t)
	ctx := context.Background()
	calls := 0
	err := db.Tx(ctx, d.Runtime, func(pgx.Tx) error {
		calls++
		if calls < db.TxAttempts {
			return &pgconn.PgError{Code: "40001"}
		}
		return nil
	})
	if err != nil || calls != db.TxAttempts || s.last() != "write:retried" {
		t.Fatalf("calls %d, outcome %q, %v", calls, s.last(), err)
	}
	calls = 0
	err = db.Tx(ctx, d.Runtime, func(pgx.Tx) error {
		calls++
		return &pgconn.PgError{Code: "40P01"}
	})
	if db.Code(err) != "40P01" || calls != db.TxAttempts || s.last() != "write:conflict" {
		t.Fatalf("persistent deadlock: calls %d, outcome %q, %v", calls, s.last(), err)
	}
}

func TestOtherFailuresAreNotRetried(t *testing.T) {
	d := testenv.NewDB(t)
	s := watch(t)
	ctx := context.Background()
	calls := 0
	plain := errors.New("refused by the caller")
	if err := db.Tx(ctx, d.Runtime, func(pgx.Tx) error { calls++; return plain }); !errors.Is(err, plain) || calls != 1 ||
		s.last() != "write:error" {
		t.Fatalf("calls %d, outcome %q, %v", calls, s.last(), err)
	}
	err := db.Tx(ctx, d.Runtime, func(tx pgx.Tx) error {
		if _, err := tx.Exec(ctx, `SELECT set_config('statement_timeout', '50ms', true)`); err != nil {
			return err
		}
		_, err := tx.Exec(ctx, `SELECT pg_sleep(1)`)
		return err
	})
	if db.Code(err) != "57014" || s.last() != "write:timeout" {
		t.Fatalf("a slow statement: outcome %q, %v", s.last(), err)
	}
	cancelled, cancel := context.WithCancel(ctx)
	calls = 0
	err = db.Tx(cancelled, d.Runtime, func(pgx.Tx) error {
		calls++
		cancel()
		return &pgconn.PgError{Code: "40001"}
	})
	if err == nil || calls != 1 || s.last() != "write:cancelled" {
		t.Fatalf("a cancelled caller: calls %d, outcome %q, %v", calls, s.last(), err)
	}
}

func TestOpNamesTheOperationAndKeepsTheCause(t *testing.T) {
	if db.Op("payments: read an order", nil) != nil {
		t.Fatal("a nil error must stay nil")
	}
	cause := &pgconn.PgError{Code: "40001"}
	err := db.Op("payments: read an order", cause)
	if err.Error() != "payments: read an order: "+cause.Error() || db.Code(err) != "40001" || !errors.Is(err, cause) {
		t.Fatalf("wrapped error %q lost its cause", err)
	}
	if !errors.Is(db.Op("ranks: read the current rank", pgx.ErrNoRows), pgx.ErrNoRows) {
		t.Fatal("no-rows must stay detectable")
	}
}
