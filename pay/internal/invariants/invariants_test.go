package invariants_test

import (
	"context"
	"testing"
	"time"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

func seeded(t *testing.T) (*testenv.Env, string) {
	e := testenv.New(t)
	u := ids.UUIDv7(time.Now())
	res, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: u, Product: "rich", Method: "stars", IdemKey: "inv-" + ids.OrderRef(),
		Origin: "site", Locale: "en"}, audit.Actor{Type: "user", ID: u, Name: "user"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.StarsPayment(ctx, payments.StarsPaymentRequest{ChargeID: "c1", OrderID: res.OrderID, Payer: 1, Stars: 1000,
		Source: "update"}); err != nil {
		t.Fatal(err)
	}
	return e, u
}

func run(t *testing.T, e *testenv.Env) invariants.Result {
	t.Helper()
	r := &invariants.Runner{Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys}
	res, err := r.Run(ctx, audit.System)
	if err != nil {
		t.Fatal(err)
	}
	return res
}

func has(res invariants.Result, check int, code string) bool {
	for _, v := range res.Violations {
		if v.Check == check && v.Code == code {
			return true
		}
	}
	return false
}

func TestEachInvariantReportsItsBreakage(t *testing.T) {
	cases := []struct {
		name  string
		check int
		code  string
		sql   []string
	}{
		{"unbalanced", 1, "unbalanced", []string{`ALTER TABLE ledger_entries DISABLE TRIGGER ledger_entries_balanced;
            WITH t AS (INSERT INTO ledger_txns (kind, idem_key) VALUES ('payment.stars', 'payment.stars:broken') RETURNING id)
            INSERT INTO ledger_entries SELECT t.id, 1, (SELECT id FROM ledger_accounts WHERE code = 'receipts:stars'), 'XTR', 5 FROM t`}},
		{"balance", 2, "balance_mismatch", []string{`UPDATE ledger_balances SET balance = balance + 5 WHERE account_id = (SELECT id FROM ledger_accounts WHERE code = 'receipts:stars')`}},
		{"bounds", 2, "out_of_bounds", []string{`ALTER TABLE ledger_balances DISABLE TRIGGER ledger_balances_bounded`,
			`UPDATE ledger_balances SET balance = 7 WHERE account_id = (SELECT id FROM ledger_accounts WHERE code = 'revenue:xtr:rich')`}},
		{"order balance", 3, "order_balance", []string{`UPDATE orders SET state = 'open', settled_at = NULL`,
			`ALTER TABLE ledger_balances DISABLE TRIGGER ledger_balances_bounded`,
			`UPDATE ledger_balances SET balance = 3 WHERE account_id = (SELECT id FROM ledger_accounts WHERE kind = 'order')`}},
		{"grant", 4, "fulfil_without_grant", []string{`DELETE FROM rank_grants`}},
		{"stars payment", 5, "stars_payment_mismatch", []string{`ALTER TABLE ledger_txns DISABLE TRIGGER ledger_txns_no_change`,
			`ALTER TABLE ledger_entries DISABLE TRIGGER ledger_entries_no_change`,
			`DELETE FROM ledger_entries WHERE txn_id IN (SELECT id FROM ledger_txns WHERE kind = 'payment.stars')`,
			`DELETE FROM ledger_txns WHERE kind = 'payment.stars'`}},
		{"entitlement", 6, "rank_mismatch", []string{`UPDATE entitlements SET rank = 'elite'`}},
		{"revenue", 8, "revenue_mismatch", []string{`UPDATE orders SET price = 900`}},
		{"audit", 9, "audit_chain", []string{`ALTER TABLE audit DISABLE TRIGGER audit_no_change`, `UPDATE audit SET reason = 'edited' WHERE seq = (SELECT min(seq) FROM audit)`}},
		{"ledger without audit", 9, "ledger_without_audit", []string{`ALTER TABLE audit DISABLE TRIGGER audit_no_change`, `DELETE FROM audit WHERE action = 'stars.payment'`}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			e, _ := seeded(t)
			if res := run(t, e); !res.OK {
				t.Fatalf("clean state reports %+v", res.Violations)
			}
			for _, sql := range c.sql {
				if _, err := e.DB.Owner.Exec(ctx, sql); err != nil {
					t.Fatalf("%s: %v", sql, err)
				}
			}
			res := run(t, e)
			if res.OK || !has(res, c.check, c.code) {
				t.Fatalf("not reported: %+v", res.Violations)
			}
		})
	}
}

func TestFailClosedUntilAck(t *testing.T) {
	e, u := seeded(t)
	if _, err := e.DB.Owner.Exec(ctx, `UPDATE entitlements SET rank = 'elite'`); err != nil {
		t.Fatal(err)
	}
	res := run(t, e)
	if res.OK {
		t.Fatal("breakage not found")
	}
	u2 := ids.UUIDv7(time.Now())
	_, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: u2, Product: "rich", Method: "stars", IdemKey: "inv-" + ids.OrderRef(),
		Origin: "site", Locale: "en"}, audit.Actor{Type: "user", ID: u2, Name: "x"})
	if pe, ok := err.(*payments.Error); !ok || pe.Code != "payments_paused" || pe.Status != 503 {
		t.Fatalf("new order while paused: %v", err)
	}
	var pid string
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT id FROM stars_payments`).Scan(&pid)
	if err := e.Svc.AdminStarsRefund(ctx, pid, "x", audit.Actor{Type: "admin", ID: u, Name: "a"}); err == nil {
		t.Fatal("admin money action while paused")
	}
	r := &invariants.Runner{Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys}
	if err := r.Ack(ctx, res.RunID, "investigated", audit.Operator("qa")); err != nil {
		t.Fatal(err)
	}
	if err := r.Ack(ctx, res.RunID, "again", audit.Operator("qa")); err != invariants.ErrNoRun {
		t.Fatalf("double ack: %v", err)
	}
	if _, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: u2, Product: "rich", Method: "stars", IdemKey: "inv-" + ids.OrderRef(),
		Origin: "site", Locale: "en"}, audit.Actor{Type: "user", ID: u2, Name: "x"}); err != nil {
		t.Fatalf("after ack: %v", err)
	}
}

func TestMissingReservation(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := ids.UUIDv7(time.Now())
	network, asset := "tron", "USDT"
	if _, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: u, Product: "rich", Method: "crypto", Network: &network, Asset: &asset,
		IdemKey: "inv-" + ids.OrderRef(), Origin: "site", Locale: "en"}, audit.Actor{Type: "user", ID: u, Name: "u"}); err != nil {
		t.Fatal(err)
	}
	if res := run(t, e); !res.OK {
		t.Fatalf("clean: %+v", res.Violations)
	}
	if _, err := e.DB.Owner.Exec(ctx, `UPDATE amount_reservations SET released_at = reserved_at`); err != nil {
		t.Fatal(err)
	}
	if res := run(t, e); !has(res, 7, "missing_reservation") {
		t.Fatalf("not reported: %+v", res.Violations)
	}
}
