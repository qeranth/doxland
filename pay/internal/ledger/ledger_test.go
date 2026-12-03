package ledger_test

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/db"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/testenv"
)

const user = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"

func post(t *testing.T, d *testenv.DB, p ledger.Posting) (int64, bool, error) {
	t.Helper()
	var id int64
	var created bool
	err := db.Tx(context.Background(), d.Runtime, func(tx pgx.Tx) error {
		var err error
		id, created, err = ledger.Post(context.Background(), tx, time.Now(), p)
		return err
	})
	return id, created, err
}

func TestPostingIdempotentAndBalanced(t *testing.T) {
	d := testenv.NewDB(t)
	p := ledger.Posting{Kind: "payment.crypto", IdemKey: "payment.crypto:test-1", Currency: "USD",
		Lines: []ledger.Line{ledger.L(ledger.Receipts("tron", "USDT"), 1000), ledger.L(ledger.CreditCode(user), -1000)}}
	id, created, err := post(t, d, p)
	if err != nil || !created {
		t.Fatalf("%v %v", created, err)
	}
	again, created, err := post(t, d, p)
	if err != nil || created || again != id {
		t.Fatalf("replay: %d %v %v", again, created, err)
	}
	b, _ := ledger.Credit(context.Background(), d.Runtime, user)
	if b != 1000 {
		t.Fatalf("credit %d", b)
	}
	if _, _, err := post(t, d, ledger.Posting{Kind: "payment.crypto", IdemKey: "payment.crypto:unbalanced", Currency: "USD",
		Lines: []ledger.Line{ledger.L(ledger.Receipts("tron", "USDT"), 10), ledger.L(ledger.CreditCode(user), -9)}}); err != ledger.ErrUnbalanced {
		t.Fatalf("unbalanced: %v", err)
	}
	if _, _, err := post(t, d, ledger.Posting{Kind: "payment.stars", IdemKey: "payment.stars:x", Currency: "XTR",
		Lines: []ledger.Line{ledger.L(ledger.ReceiptsStars, 10), ledger.L(ledger.CreditCode(user), -10)}}); err != ledger.ErrCurrency {
		t.Fatalf("currency: %v", err)
	}
}

func TestBoundsAtCommit(t *testing.T) {
	d := testenv.NewDB(t)
	_, _, err := post(t, d, ledger.Posting{Kind: "credit.refund", IdemKey: "credit.refund:overdraw", Currency: "USD",
		Lines: []ledger.Line{ledger.L(ledger.CreditCode(user), 500), ledger.L(ledger.Refunds("tron", "USDT"), -500)}})
	if err == nil || !strings.Contains(err.Error(), "out of bounds") {
		t.Fatalf("overdraw: %v", err)
	}
	var n int
	_ = d.Runtime.QueryRow(context.Background(), `SELECT count(*) FROM ledger_txns`).Scan(&n)
	if n != 0 {
		t.Fatal("a refused posting left rows")
	}
}

func TestTriggersRefuseDirectWrites(t *testing.T) {
	d := testenv.NewDB(t)
	ctx := context.Background()
	id, _, err := post(t, d, ledger.Posting{Kind: "payment.crypto", IdemKey: "payment.crypto:seed", Currency: "USD",
		Lines: []ledger.Line{ledger.L(ledger.Receipts("tron", "USDT"), 700), ledger.L(ledger.CreditCode(user), -700)}})
	if err != nil {
		t.Fatal(err)
	}
	var receipts, credit int64
	_ = d.Runtime.QueryRow(ctx, `SELECT id FROM ledger_accounts WHERE code = $1`, ledger.Receipts("tron", "USDT")).Scan(&receipts)
	_ = d.Runtime.QueryRow(ctx, `SELECT id FROM ledger_accounts WHERE code = $1`, ledger.CreditCode(user)).Scan(&credit)
	cases := map[string]func(tx pgx.Tx) error{
		"late entry": func(tx pgx.Tx) error {
			_, err := tx.Exec(ctx, `INSERT INTO ledger_entries (txn_id, line, account_id, currency, amount) VALUES ($1, 9, $2, 'USD', 1)`, id, receipts)
			return err
		},
		"single entry": func(tx pgx.Tx) error {
			var txn int64
			if err := tx.QueryRow(ctx, `INSERT INTO ledger_txns (kind, idem_key) VALUES ('payment.crypto', 'payment.crypto:single') RETURNING id`).Scan(&txn); err != nil {
				return err
			}
			_, err := tx.Exec(ctx, `INSERT INTO ledger_entries (txn_id, line, account_id, currency, amount) VALUES ($1, 1, $2, 'USD', 5)`, txn, receipts)
			return err
		},
		"currency mismatch": func(tx pgx.Tx) error {
			var txn int64
			if err := tx.QueryRow(ctx, `INSERT INTO ledger_txns (kind, idem_key) VALUES ('payment.crypto', 'payment.crypto:cur') RETURNING id`).Scan(&txn); err != nil {
				return err
			}
			_, err := tx.Exec(ctx, `INSERT INTO ledger_entries (txn_id, line, account_id, currency, amount) VALUES ($1, 1, $2, 'XTR', 5), ($1, 2, $3, 'XTR', -5)`,
				txn, receipts, credit)
			return err
		},
		"update entry": func(tx pgx.Tx) error {
			_, err := tx.Exec(ctx, `UPDATE ledger_entries SET amount = 1 WHERE txn_id = $1`, id)
			return err
		},
		"delete txn": func(tx pgx.Tx) error {
			_, err := tx.Exec(ctx, `DELETE FROM ledger_txns WHERE id = $1`, id)
			return err
		},
	}
	for name, fn := range cases {
		if err := pgx.BeginFunc(ctx, d.Runtime, fn); err == nil {
			t.Errorf("%s accepted", name)
		}
	}
	for name, sql := range map[string]string{"owner update": `UPDATE ledger_entries SET amount = 2`,
		"owner truncate": `TRUNCATE ledger_txns CASCADE`, "owner delete": `DELETE FROM ledger_entries`} {
		if _, err := d.Owner.Exec(ctx, sql); err == nil {
			t.Errorf("%s accepted", name)
		}
	}
}
