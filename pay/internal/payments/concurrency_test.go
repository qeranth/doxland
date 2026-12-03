package payments_test

import (
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

func TestConcurrentFinalityAndResolution(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	_ = e.Chain.SetFinality("tron", 5)
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
	txid := send(t, e, "tron", o.Invoices[0], o.Invoices[0].Amount, nil)
	e.Poll("tron")
	var transferID string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT id FROM transfers WHERE txid = $1`, txid).Scan(&transferID); err != nil {
		t.Fatal(err)
	}
	var wg sync.WaitGroup
	for range 5 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := e.Svc.Finalize(ctx, payments.FinalizeInput{TransferID: transferID, Confirmations: 20}); err != nil {
				t.Error(err)
			}
		}()
	}
	wg.Wait()
	var payments_, fulfils, grants int
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FILTER (WHERE kind = 'payment.crypto'), count(*) FILTER (WHERE kind = 'order.fulfil')
        FROM ledger_txns`).Scan(&payments_, &fulfils)
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM rank_grants`).Scan(&grants)
	if payments_ != 1 || fulfils != 1 || grants != 1 {
		t.Fatalf("payments %d fulfils %d grants %d", payments_, fulfils, grants)
	}
	stray := send(t, e, "tron", payments.InvoiceView{Address: testenv.TronAddr(), Asset: "USDT"}, "12345678", nil)
	_ = e.Chain.SetFinality("tron", 0)
	e.Chain.Mine("tron", 1)
	e.Poll("tron")
	_, item := reviewOf(t, e, stray)
	errs := make([]error, 5)
	for i := range 5 {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			errs[i] = e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "to_credit", UserID: &u, Reason: "match by mail"}, adminActor)
		}(i)
	}
	wg.Wait()
	ok := 0
	for _, err := range errs {
		if err == nil {
			ok++
		} else if code(err) != "stale" {
			t.Fatal(err)
		}
	}
	acct, _ := e.Svc.Account(ctx, u)
	if ok != 1 || acct.CreditCents != 1234 {
		t.Fatalf("resolutions %d credit %d", ok, acct.CreditCents)
	}
	checkInvariants(t, e)
}

func TestAdminCryptoRefund(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	giveCredit(t, e, u, 1000)
	req := starsReq(u, "rich", "site")
	req.Method = "credit"
	o := create(t, e, req)
	txid := strings.Repeat("ab", 32)
	refund := payments.CryptoRefund{Network: "tron", Asset: "USDT", Amount: "10000003", TxID: txid}
	if _, err := e.Svc.AdminOrderRefund(ctx, o.Ref, refund, "customer request", adminActor); err != nil {
		t.Fatal(err)
	}
	var recorded string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT amount_atomic::text FROM crypto_refunds WHERE txid = $1`, txid).Scan(&recorded); err != nil || recorded != "10000003" {
		t.Fatalf("the refund was recorded as %q atomic units: %v", recorded, err)
	}
	if viewRef(t, e, o.Ref).State != "refunded" || rank(t, e, u) != "none" {
		t.Fatal("refund did not revoke")
	}
	if _, err := e.Svc.AdminOrderRefund(ctx, o.Ref, refund, "again", adminActor); code(err) != "refund_not_allowed" {
		t.Fatalf("second refund: %v", err)
	}
	u2 := newUser()
	giveCredit(t, e, u2, 1000)
	r2 := starsReq(u2, "rich", "site")
	r2.Method = "credit"
	o2 := create(t, e, r2)
	if _, err := e.Svc.AdminOrderRefund(ctx, o2.Ref, refund, "same txid", adminActor); code(err) != "duplicate" {
		t.Fatalf("duplicate txid: %v", err)
	}
	bad := refund
	bad.TxID = strings.Repeat("cd", 32)
	for _, amount := range []string{"10.000001", "0", "010", "-5", "1e6", ""} {
		bad.Amount = amount
		if _, err := e.Svc.AdminOrderRefund(ctx, o2.Ref, bad, "x", adminActor); code(err) != "validation_failed" {
			t.Fatalf("refund amount %q is not atomic units: %v", amount, err)
		}
	}
	e.Clock.Advance(time.Second)
	checkInvariants(t, e)
}
