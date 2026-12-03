package reservations

import (
	"context"
	"errors"
	"math/big"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"doxland/pay/internal/db"
	"doxland/pay/internal/money"
)

var ErrCapacity = errors.New("reservations: no free slot")

func Pick(ctx context.Context, tx pgx.Tx, network, asset string, base, unit *big.Int, slots int64) (*big.Int, int64, error) {
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(8202, hashtext($1 || '.' || $2))`, network, asset); err != nil {
		return nil, 0, err
	}
	var k int64
	err := tx.QueryRow(ctx, `SELECT k FROM generate_series(1, $3::bigint) AS k
        EXCEPT
        SELECT ((amount_atomic - $4::numeric) / $5::numeric)::bigint FROM amount_reservations
        WHERE network = $1 AND asset = $2 AND released_at IS NULL
          AND amount_atomic > $4::numeric AND amount_atomic <= $4::numeric + $3::numeric * $5::numeric
          AND mod(amount_atomic - $4::numeric, $5::numeric) = 0
        ORDER BY 1 LIMIT 1`, network, asset, slots, base.String(), unit.String()).Scan(&k)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, 0, ErrCapacity
	}
	if err != nil {
		return nil, 0, err
	}
	return money.RequestedAmount(base, unit, k), k, nil
}

func Reserve(ctx context.Context, tx pgx.Tx, network, asset string, amount *big.Int, invoiceID string, at, quarantineUntil time.Time) error {
	_, err := tx.Exec(ctx, `INSERT INTO amount_reservations (network, asset, amount_atomic, invoice_id, reserved_at, quarantine_until)
        VALUES ($1, $2, $3::numeric, $4, $5, $6)`, network, asset, amount.String(), invoiceID, at, quarantineUntil)
	if db.IsUnique(err) {
		return ErrCapacity
	}
	return db.Op("reservations: reserve an amount", err)
}

func Sweep(ctx context.Context, q interface {
	Exec(context.Context, string, ...any) (pgconn.CommandTag, error)
}, at time.Time) error {
	_, err := q.Exec(ctx, `UPDATE amount_reservations SET released_at = $1 WHERE released_at IS NULL AND quarantine_until <= $1`, at)
	return db.Op("reservations: sweep released amounts", err)
}
