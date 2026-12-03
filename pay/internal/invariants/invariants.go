package invariants

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/db"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/ranks"
)

type Violation struct {
	Check int    `json:"check"`
	Code  string `json:"code"`
	Ref   string `json:"ref"`
}

type Result struct {
	RunID      int64            `json:"run_id"`
	OK         bool             `json:"ok"`
	Checked    map[string]int64 `json:"checked"`
	Violations []Violation      `json:"violations"`
}

const maxViolations = 200

type checker struct {
	ctx  context.Context
	tx   pgx.Tx
	res  *Result
	seen map[string]bool
}

func (c *checker) add(check int, code, ref string) {
	key := strconv.Itoa(check) + "|" + code + "|" + ref
	if c.seen[key] || len(c.res.Violations) >= maxViolations {
		return
	}
	c.seen[key] = true
	c.res.Violations = append(c.res.Violations, Violation{Check: check, Code: code, Ref: ref})
}

func (c *checker) rows(check int, code, sql string, args ...any) error {
	rows, err := c.tx.Query(c.ctx, sql, args...)
	if err != nil {
		return fmt.Errorf("invariants: check %d %s: %w", check, code, err)
	}
	refs, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return fmt.Errorf("invariants: check %d %s: %w", check, code, err)
	}
	for _, r := range refs {
		c.add(check, code, r)
	}
	return nil
}

func (c *checker) count(name, sql string) error {
	var n int64
	if err := c.tx.QueryRow(c.ctx, sql).Scan(&n); err != nil {
		return fmt.Errorf("invariants: count %s: %w", name, err)
	}
	c.res.Checked[name] = n
	return nil
}

func Check(ctx context.Context, tx pgx.Tx) (Result, error) {
	res := Result{OK: true, Checked: map[string]int64{}, Violations: []Violation{}}
	c := &checker{ctx: ctx, tx: tx, res: &res, seen: map[string]bool{}}
	steps := []func() error{
		func() error { return c.count("ledger_txns", `SELECT count(*) FROM ledger_txns`) },
		func() error {
			return c.rows(1, "unbalanced", `SELECT txn_id::text FROM ledger_entries GROUP BY txn_id, currency HAVING sum(amount) <> 0
                UNION SELECT t.id::text FROM ledger_txns t LEFT JOIN ledger_entries e ON e.txn_id = t.id GROUP BY t.id HAVING count(e.txn_id) < 2`)
		},
		func() error { return c.count("ledger_accounts", `SELECT count(*) FROM ledger_accounts`) },
		func() error {
			return c.rows(2, "balance_mismatch", `SELECT a.code FROM ledger_accounts a LEFT JOIN ledger_balances b ON b.account_id = a.id
                LEFT JOIN (SELECT account_id, sum(amount) AS total FROM ledger_entries GROUP BY account_id) s ON s.account_id = a.id
                WHERE b.account_id IS NULL OR b.balance <> COALESCE(s.total, 0) OR b.currency <> a.currency
                   OR b.lower_bound IS DISTINCT FROM a.lower_bound OR b.upper_bound IS DISTINCT FROM a.upper_bound`)
		},
		func() error {
			return c.rows(2, "out_of_bounds", `SELECT a.code FROM ledger_accounts a JOIN ledger_balances b ON b.account_id = a.id
                WHERE (b.lower_bound IS NOT NULL AND b.balance < b.lower_bound) OR (b.upper_bound IS NOT NULL AND b.balance > b.upper_bound)`)
		},
		func() error { return c.count("orders", `SELECT count(*) FROM orders`) },
		func() error {
			return c.rows(3, "order_balance", `SELECT o.ref FROM orders o
                LEFT JOIN ledger_accounts a ON a.order_id = o.id AND a.kind = 'order'
                LEFT JOIN ledger_balances b ON b.account_id = a.id
                WHERE (o.state IN ('open', 'underpaid', 'review') AND COALESCE(b.balance, 0) > 0)
                   OR (o.state NOT IN ('open', 'underpaid', 'review') AND COALESCE(b.balance, 0) + COALESCE((SELECT sum(p.stars)
                        FROM stars_payments p WHERE p.order_id = o.id AND p.state = 'auto_refund'), 0) <> 0)`)
		},
		func() error {
			return c.rows(4, "grant_without_fulfil", `SELECT o.ref FROM rank_grants g JOIN orders o ON o.id = g.order_id
                WHERE NOT EXISTS (SELECT 1 FROM ledger_txns t WHERE t.idem_key = 'order.fulfil:' || o.id)`)
		},
		func() error {
			return c.rows(4, "fulfil_without_grant", `SELECT o.ref FROM ledger_txns t JOIN orders o ON o.id = t.order_id
                WHERE t.kind = 'order.fulfil' AND (SELECT count(*) FROM rank_grants g WHERE g.order_id = o.id) <> 1`)
		},
		func() error {
			return c.rows(4, "fulfilled_incomplete", `SELECT o.ref FROM orders o WHERE o.state = 'fulfilled'
                AND (NOT EXISTS (SELECT 1 FROM rank_grants g WHERE g.order_id = o.id AND g.revoked_at IS NULL)
                     OR NOT EXISTS (SELECT 1 FROM ledger_txns t WHERE t.idem_key = 'order.fulfil:' || o.id))`)
		},
		func() error {
			return c.rows(4, "purchase_grant_without_order", `SELECT g.id::text FROM rank_grants g LEFT JOIN orders o ON o.id = g.order_id
                WHERE g.kind IN ('purchase', 'upgrade') AND (o.id IS NULL OR o.user_id <> g.user_id OR o.rank_to <> g.rank)`)
		},
		func() error {
			return c.rows(4, "unsold_with_grant", `SELECT o.ref FROM orders o WHERE o.state IN ('credited', 'expired', 'cancelled')
                AND (EXISTS (SELECT 1 FROM rank_grants g WHERE g.order_id = o.id)
                     OR EXISTS (SELECT 1 FROM ledger_txns t WHERE t.idem_key = 'order.fulfil:' || o.id))`)
		},
		func() error { return c.count("transfers", `SELECT count(*) FROM transfers`) },
		func() error {
			return c.rows(5, "payment_mismatch", `WITH pc AS (
                SELECT x.transfer_id, count(*) OVER (PARTITION BY x.transfer_id) AS n, e.amount FROM ledger_txns x
                JOIN ledger_entries e ON e.txn_id = x.id JOIN ledger_accounts a ON a.id = e.account_id
                WHERE x.kind = 'payment.crypto' AND a.kind = 'receipts')
                SELECT t.id::text FROM transfers t LEFT JOIN pc ON pc.transfer_id = t.id
                WHERE (pc.transfer_id IS NOT NULL AND (pc.n <> 1 OR t.state NOT IN ('final', 'reversed')
                        OR pc.amount IS DISTINCT FROM t.value_cents OR t.match NOT IN ('matched', 'review')))
                   OR (pc.transfer_id IS NULL AND t.state IN ('final', 'reversed') AND t.match = 'matched' AND COALESCE(t.value_cents, 0) > 0)
                   OR (pc.transfer_id IS NULL AND t.match = 'review' AND t.value_cents IS NOT NULL AND t.value_cents > 0
                        AND EXISTS (SELECT 1 FROM review_items r WHERE r.transfer_id = t.id AND r.resolution IN ('to_credit', 'credit_order')))`)
		},
		func() error {
			return c.rows(5, "stars_payment_mismatch", `SELECT p.id::text FROM stars_payments p
                WHERE (SELECT count(*) FROM ledger_txns t WHERE t.stars_payment_id = p.id AND t.kind = 'payment.stars') <> 1`)
		},
		func() error { return c.count("entitlements", `SELECT count(*) FROM entitlements`) },
		func() error { return checkEntitlements(c) },
		func() error {
			return c.count("invoices_live", `SELECT count(*) FROM invoices WHERE state IN ('open', 'confirming')`)
		},
		func() error {
			return c.rows(7, "missing_reservation", `SELECT i.id::text FROM invoices i WHERE i.state IN ('open', 'confirming')
                AND i.network NOT IN ('bitcoin', 'litecoin')
                AND NOT EXISTS (SELECT 1 FROM amount_reservations r WHERE r.invoice_id = i.id AND r.released_at IS NULL
                                AND r.amount_atomic = i.amount_atomic)`)
		},
		func() error {
			return c.rows(7, "duplicate_reservation", `SELECT network || '.' || asset || ':' || amount_atomic::text FROM amount_reservations
                WHERE released_at IS NULL GROUP BY network, asset, amount_atomic HAVING count(*) > 1`)
		},
		func() error {
			return c.rows(8, "revenue_mismatch", `WITH expected AS (
                SELECT 'revenue:' || lower(currency) || ':' || product AS code, sum(price) AS total FROM orders
                WHERE state = 'fulfilled' GROUP BY currency, product)
                SELECT a.code FROM ledger_accounts a JOIN ledger_balances b ON b.account_id = a.id
                LEFT JOIN expected x ON x.code = a.code WHERE a.kind = 'revenue' AND -b.balance <> COALESCE(x.total, 0)`)
		},
		func() error { return checkAudit(c) },
	}
	for _, step := range steps {
		if err := step(); err != nil {
			return res, err
		}
	}
	res.OK = len(res.Violations) == 0
	return res, nil
}

func checkEntitlements(c *checker) error {
	rows, err := c.tx.Query(c.ctx, `SELECT u.user_id::text, e.rank, COALESCE(e.pushed_version <= e.version, true),
        COALESCE(array_agg(g.rank || ':' || g.kind) FILTER (WHERE g.id IS NOT NULL), '{}')
        FROM (SELECT user_id FROM entitlements UNION SELECT user_id FROM rank_grants) u
        LEFT JOIN entitlements e ON e.user_id = u.user_id
        LEFT JOIN rank_grants g ON g.user_id = u.user_id AND g.revoked_at IS NULL
        GROUP BY u.user_id, e.rank, e.pushed_version, e.version`)
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var user string
		var rank *string
		var pushedOK bool
		var active []string
		if err := rows.Scan(&user, &rank, &pushedOK, &active); err != nil {
			return err
		}
		var grants []ranks.Grant
		for _, a := range active {
			for i := 0; i < len(a); i++ {
				if a[i] == ':' {
					grants = append(grants, ranks.Grant{Rank: a[:i], Kind: a[i+1:], Active: true})
					break
				}
			}
		}
		want := ranks.Effective(grants)
		have := ranks.None
		if rank != nil {
			have = *rank
		}
		if want != have {
			c.add(6, "rank_mismatch", user)
		}
		if !pushedOK {
			c.add(6, "pushed_version", user)
		}
	}
	return rows.Err()
}

func checkAudit(c *checker) error {
	res, err := audit.Verify(c.ctx, c.tx)
	if err != nil {
		return err
	}
	c.res.Checked["audit"] = res.Checked
	if !res.OK {
		c.add(9, "audit_chain", strconv.FormatInt(*res.FirstBad, 10))
	}
	rows, err := c.tx.Query(c.ctx, `SELECT id FROM ledger_txns ORDER BY id`)
	if err != nil {
		return err
	}
	ledgerIDs, err := pgx.CollectRows(rows, pgx.RowTo[int64])
	if err != nil {
		return err
	}
	for _, id := range ledgerIDs {
		if !res.LedgerRefs[id] {
			c.add(9, "ledger_without_audit", strconv.FormatInt(id, 10))
		}
	}
	return nil
}

type Runner struct {
	Pool    *pgxpool.Pool
	Clock   clock.Clock
	Keys    *keystore.Store
	Observe func(Result, time.Time)
}

func (r *Runner) Run(ctx context.Context, actor audit.Actor) (Result, error) {
	started := r.Clock.Now()
	var res Result
	err := db.ReadOnly(ctx, r.Pool, func(tx pgx.Tx) error {
		var err error
		res, err = Check(ctx, tx)
		return err
	})
	if err != nil {
		return res, err
	}
	checked, _ := json.Marshal(res.Checked)
	violations, _ := json.Marshal(res.Violations)
	finished := r.Clock.Now()
	err = db.Tx(ctx, r.Pool, func(tx pgx.Tx) error {
		if err := tx.QueryRow(ctx, `INSERT INTO invariant_runs (started_at, finished_at, ok, checked, violations)
            VALUES ($1, $2, $3, $4::jsonb, $5::jsonb) RETURNING id`, started, finished, res.OK, string(checked), string(violations)).Scan(&res.RunID); err != nil {
			return err
		}
		if res.OK {
			return nil
		}
		return audit.Append(ctx, tx, finished, actor, audit.Entry{Action: "invariants.violation", TargetType: "invariants",
			TargetID: strconv.FormatInt(res.RunID, 10), Details: map[string]any{"violations": int64(len(res.Violations))}}, r.Keys.AuditSealer())
	})
	if err == nil && r.Observe != nil {
		r.Observe(res, finished)
	}
	return res, err
}

var ErrNoRun = errors.New("invariants: no unacknowledged failed run with that id")

func (r *Runner) Ack(ctx context.Context, runID int64, reason string, actor audit.Actor) error {
	return db.Tx(ctx, r.Pool, func(tx pgx.Tx) error {
		now := r.Clock.Now()
		id := strconv.FormatInt(runID, 10)
		sealed, err := r.Keys.SealReason(ctx, tx, now, "invariant_runs", "ack_reason", id, reason)
		if err != nil {
			return fmt.Errorf("invariants: seal the acknowledgement: %w", err)
		}
		tag, err := tx.Exec(ctx, `UPDATE invariant_runs SET acknowledged_at = $2, acknowledged_by = $3, ack_reason_sealed = $4
            WHERE id = $1 AND NOT ok AND acknowledged_at IS NULL`, runID, now, actor.Name, sealed)
		if err != nil {
			return fmt.Errorf("invariants: acknowledge run: %w", err)
		}
		if tag.RowsAffected() == 0 {
			return ErrNoRun
		}
		return audit.Append(ctx, tx, now, actor, audit.Entry{Action: "invariants.ack", TargetType: "invariants",
			TargetID: id, Reason: reason}, r.Keys.AuditSealer())
	})
}
