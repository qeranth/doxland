package keystore

import (
	"context"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/keyd"
	"doxland/pay/internal/seal"
)

const (
	RewrapEvery   = 10 * time.Minute
	ResealEvery   = time.Minute
	rewrapBatch   = 256
	rewrapBudget  = 30 * time.Second
	resealBatch   = 200
	resealBudget  = 20 * time.Second
	busyBackoffLo = 10 * time.Second
	busyBackoffHi = 5 * time.Minute
)

type wrappedKey struct {
	ref     string
	wrapped []byte
}

type RewrapReport struct {
	Moved     int64
	Skipped   int64
	Failed    int64
	Remaining map[uint32]int64
}

func (s *Store) Rewrap(ctx context.Context, pool *pgxpool.Pool) (RewrapReport, error) {
	report := RewrapReport{Remaining: map[uint32]int64{}}
	current, err := s.Keys.CurrentGen(ctx)
	if err != nil {
		return report, fmt.Errorf("keystore: rewrap: current generation: %w", err)
	}
	deadline := time.Now().Add(rewrapBudget)
	for time.Now().Before(deadline) {
		rows, err := pool.Query(ctx, "SELECT ref, wrapped FROM object_keys WHERE domain = $1 AND gen < $2 ORDER BY gen, ref LIMIT $3",
			int16(seal.DomainPayMonth), int32(current), rewrapBatch)
		if err != nil {
			return report, fmt.Errorf("keystore: rewrap: select: %w", err)
		}
		list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (wrappedKey, error) {
			var k wrappedKey
			return k, r.Scan(&k.ref, &k.wrapped)
		})
		if err != nil {
			return report, fmt.Errorf("keystore: rewrap: scan: %w", err)
		}
		if len(list) == 0 {
			break
		}
		items := make([]keyd.Item, len(list))
		for i, k := range list {
			items[i] = keyd.Item{Domain: seal.DomainPayMonth, Ref: k.ref, Wrapped: k.wrapped}
		}
		results, err := s.Keys.Rewrap(ctx, items)
		if err != nil {
			return report, fmt.Errorf("keystore: rewrap: %w", err)
		}
		moved := int64(0)
		for i, r := range results {
			if r.Status != keyd.StatusOK {
				report.Failed++
				continue
			}
			gen, err := seal.WrappedGeneration(r.Key)
			if err != nil {
				return report, fmt.Errorf("keystore: rewrap: answer: %w", err)
			}
			ct, err := pool.Exec(ctx, "UPDATE object_keys SET wrapped = $3, gen = $4 WHERE domain = $5 AND ref = $1 AND wrapped = $2",
				list[i].ref, list[i].wrapped, r.Key, int32(gen), int16(seal.DomainPayMonth))
			if err != nil {
				return report, fmt.Errorf("keystore: rewrap: update: %w", err)
			}
			if ct.RowsAffected() == 1 {
				moved++
			} else {
				report.Skipped++
			}
		}
		report.Moved += moved
		if moved == 0 {
			break
		}
	}
	for gen := uint32(1); gen < current; gen++ {
		var n int64
		if err := pool.QueryRow(ctx, "SELECT count(*) FROM object_keys WHERE gen = $1 AND domain = $2", int32(gen),
			int16(seal.DomainPayMonth)).Scan(&n); err != nil {
			return report, fmt.Errorf("keystore: rewrap: count generation %d: %w", gen, err)
		}
		report.Remaining[gen] = n
		if err := s.Keys.GenUsage(ctx, gen, seal.DomainPayMonth, uint64(n)); err != nil {
			if st, ok := keyd.StatusOf(err); ok && (st == keyd.StatusUnknownGeneration || st == keyd.StatusRetiredGeneration) {
				continue
			}
			return report, fmt.Errorf("keystore: rewrap: report generation %d: %w", gen, err)
		}
	}
	return report, nil
}

func RewrapDelay(err error, failures int) time.Duration {
	if st, ok := keyd.StatusOf(err); ok && st == keyd.StatusBusy {
		return min(busyBackoffHi, busyBackoffLo<<min(failures, 5))
	}
	return RewrapEvery
}

type column struct {
	table, idCol, plain, sealed, at string
}

var resealColumns = []column{
	{"price_sets", "version::text", "reason", "reason_sealed", "created_at"},
	{"account_state", "user_id::text", "frozen_reason", "frozen_reason_sealed", "frozen_at"},
	{"rank_grants", "id::text", "grant_reason", "grant_reason_sealed", "granted_at"},
	{"rank_grants", "id::text", "revoke_reason", "revoke_reason_sealed", "revoked_at"},
	{"network_switches", "network", "reason", "reason_sealed", "updated_at"},
	{"receiving_addresses", "id::text", "reason", "reason_sealed", "created_at"},
	{"xpubs", "id::text", "reason", "reason_sealed", "created_at"},
	{"stars_refunds", "id::text", "reason", "reason_sealed", "created_at"},
	{"crypto_refunds", "id::text", "reason", "reason_sealed", "created_at"},
	{"review_items", "id::text", "resolution_reason", "resolution_reason_sealed", "resolved_at"},
	{"invariant_runs", "id::text", "ack_reason", "ack_reason_sealed", "acknowledged_at"},
}

type ResealReport struct {
	Sealed    int64
	Skipped   int64
	Remaining int64
}

type plainRow struct {
	id   string
	text string
	at   time.Time
}

func (s *Store) Reseal(ctx context.Context, pool *pgxpool.Pool) (ResealReport, error) {
	var report ResealReport
	deadline := time.Now().Add(resealBudget)
	for _, c := range resealColumns {
		for time.Now().Before(deadline) {
			n, skipped, err := s.resealBatch(ctx, pool, c)
			report.Sealed += n
			report.Skipped += skipped
			if err != nil {
				return report, err
			}
			if n+skipped < resealBatch {
				break
			}
		}
	}
	for _, c := range resealColumns {
		var n int64
		if err := pool.QueryRow(ctx, "SELECT count(*) FROM "+c.table+" WHERE "+c.plain+" IS NOT NULL").Scan(&n); err != nil {
			return report, fmt.Errorf("keystore: reseal: count %s.%s: %w", c.table, c.plain, err)
		}
		report.Remaining += n
	}
	return report, nil
}

func (s *Store) resealBatch(ctx context.Context, pool *pgxpool.Pool, c column) (int64, int64, error) {
	rows, err := pool.Query(ctx, "SELECT "+c.idCol+", "+c.plain+", COALESCE("+c.at+", now()) FROM "+c.table+
		" WHERE "+c.plain+" IS NOT NULL AND "+c.sealed+" IS NULL LIMIT $1", resealBatch)
	if err != nil {
		return 0, 0, fmt.Errorf("keystore: reseal: select %s.%s: %w", c.table, c.plain, err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (plainRow, error) {
		var x plainRow
		return x, r.Scan(&x.id, &x.text, &x.at)
	})
	if err != nil {
		return 0, 0, fmt.Errorf("keystore: reseal: scan %s.%s: %w", c.table, c.plain, err)
	}
	var sealedN, skipped int64
	for _, x := range list {
		if !ValidReason(x.text) {
			skipped++
			continue
		}
		err := pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error {
			sealed, err := s.SealReason(ctx, tx, x.at, c.table, c.plain, x.id, x.text)
			if err != nil {
				return err
			}
			ct, err := tx.Exec(ctx, "UPDATE "+c.table+" SET "+c.sealed+" = $2, "+c.plain+" = NULL WHERE "+c.idCol+" = $1 AND "+c.plain+
				" = $3 AND "+c.sealed+" IS NULL", x.id, sealed, x.text)
			if err != nil {
				return err
			}
			if ct.RowsAffected() == 1 {
				sealedN++
			} else {
				skipped++
			}
			return nil
		})
		if err != nil {
			return sealedN, skipped, fmt.Errorf("keystore: reseal %s.%s: %w", c.table, c.plain, err)
		}
	}
	return sealedN, skipped, nil
}
