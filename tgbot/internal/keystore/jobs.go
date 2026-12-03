package keystore

import (
	"context"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
)

const (
	RewrapEvery  = 10 * time.Minute
	rewrapBatch  = 256
	rewrapBudget = 30 * time.Second
)

var domains = []seal.Domain{seal.DomainTgDay, seal.DomainTgUser}

type wrappedKey struct {
	domain  int16
	ref     string
	wrapped []byte
}

func (s *Store) Rewrap(ctx context.Context, pool *pgxpool.Pool) (int64, error) {
	current, err := s.Keys.CurrentGen(ctx)
	if err != nil {
		return 0, err
	}
	deadline := time.Now().Add(rewrapBudget)
	for time.Now().Before(deadline) {
		rows, err := pool.Query(ctx, "SELECT domain, ref, wrapped FROM object_keys WHERE gen < $1 ORDER BY gen, domain, ref LIMIT $2",
			int32(current), rewrapBatch)
		if err != nil {
			return 0, err
		}
		list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (wrappedKey, error) {
			var k wrappedKey
			return k, r.Scan(&k.domain, &k.ref, &k.wrapped)
		})
		if err != nil || len(list) == 0 {
			if err != nil {
				return 0, err
			}
			break
		}
		items := make([]keyd.Item, len(list))
		for i, k := range list {
			items[i] = keyd.Item{Domain: seal.Domain(k.domain), Ref: k.ref, Wrapped: k.wrapped}
		}
		results, err := s.Keys.Rewrap(ctx, items)
		if err != nil {
			return 0, err
		}
		moved := 0
		for i, r := range results {
			if r.Status != keyd.StatusOK {
				continue
			}
			gen, err := seal.WrappedGeneration(r.Key)
			if err != nil {
				return 0, err
			}
			ct, err := pool.Exec(ctx, "UPDATE object_keys SET wrapped = $4, gen = $5 WHERE domain = $1 AND ref = $2 AND wrapped = $3",
				list[i].domain, list[i].ref, list[i].wrapped, r.Key, int32(gen))
			if err != nil {
				return 0, err
			}
			moved += int(ct.RowsAffected())
		}
		if moved == 0 {
			break
		}
	}
	for gen := uint32(1); gen < current; gen++ {
		for _, d := range domains {
			var n int64
			if err := pool.QueryRow(ctx, "SELECT count(*) FROM object_keys WHERE gen = $1 AND domain = $2", int32(gen), int16(d)).Scan(&n); err != nil {
				return 0, err
			}
			if err := s.Keys.GenUsage(ctx, gen, d, uint64(n)); err != nil {
				if st, ok := keyd.StatusOf(err); ok && (st == keyd.StatusUnknownGeneration || st == keyd.StatusRetiredGeneration) {
					continue
				}
				return 0, err
			}
		}
	}
	var remaining int64
	err = pool.QueryRow(ctx, "SELECT count(*) FROM object_keys WHERE gen < $1", int32(current)).Scan(&remaining)
	return remaining, err
}

func Retention(ctx context.Context, pool *pgxpool.Pool, now time.Time, idleUsers time.Duration) error {
	keep := now.Add(-PayloadKeep)
	for _, q := range []string{
		"UPDATE updates SET payload_sealed = NULL WHERE state <> 'queued' AND done_at < $1 AND payload_sealed IS NOT NULL",
		"UPDATE ops SET payload_sealed = NULL WHERE state IN ('done', 'failed', 'cancelled') AND done_at < $1 AND payload_sealed IS NOT NULL",
		"UPDATE pay_reports SET payload_sealed = NULL WHERE state <> 'queued' AND done_at < $1 AND payload_sealed IS NOT NULL",
	} {
		if _, err := pool.Exec(ctx, q, keep); err != nil {
			return err
		}
	}
	if _, err := pool.Exec(ctx, `WITH gone AS (
    DELETE FROM users u WHERE u.last_seen_at < $1 AND NOT EXISTS (SELECT 1 FROM links l WHERE l.tg_tag = u.tag)
    RETURNING encode(u.tag, 'hex') AS ref)
DELETE FROM object_keys k USING gone WHERE k.domain = $2 AND k.ref = gone.ref`, now.Add(-idleUsers), int16(seal.DomainTgUser)); err != nil {
		return err
	}
	if _, err := pool.Exec(ctx, `DELETE FROM object_keys k WHERE k.domain = $1 AND k.ref < $2
AND NOT EXISTS (SELECT 1 FROM updates x WHERE x.key_day = k.ref::date AND x.payload_sealed IS NOT NULL)
AND NOT EXISTS (SELECT 1 FROM ops x WHERE x.key_day = k.ref::date AND x.payload_sealed IS NOT NULL)
AND NOT EXISTS (SELECT 1 FROM pay_reports x WHERE x.key_day = k.ref::date AND x.payload_sealed IS NOT NULL)`,
		int16(seal.DomainTgDay), DayRef(now.Add(-DayKeyKeep))); err != nil {
		return err
	}
	_, err := pool.Exec(ctx, `DELETE FROM object_keys k WHERE k.domain = $1 AND NOT EXISTS (SELECT 1 FROM users u WHERE encode(u.tag, 'hex') = k.ref)
AND k.created_at < $2`, int16(seal.DomainTgUser), now.Add(-time.Hour))
	return err
}
