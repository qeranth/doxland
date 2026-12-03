package payments_test

import (
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

func pay(t *testing.T, e *testenv.Env, orderID, charge string, stars int64) payments.StarsPaymentResult {
	t.Helper()
	res, err := e.Svc.StarsPayment(ctx, payments.StarsPaymentRequest{ChargeID: charge, OrderID: orderID, Payer: 777, Stars: stars,
		Source: "update"})
	if err != nil {
		t.Fatalf("payment %s: %v", charge, err)
	}
	return res
}

func refundID(t *testing.T, e *testenv.Env, charge string) string {
	t.Helper()
	var id string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT r.id FROM stars_refunds r JOIN stars_payments p ON p.id = r.stars_payment_id
        WHERE p.charge_id = $1`, charge).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

func paymentID(t *testing.T, e *testenv.Env, charge string) string {
	t.Helper()
	var id string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT id FROM stars_payments WHERE charge_id = $1`, charge).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

func TestPrecheckMatrix(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	o := create(t, e, starsReq(u, "rich", "site"))
	id := orderID(t, e, o.Ref)
	cases := []struct {
		req  payments.PrecheckRequest
		ok   bool
		code string
	}{
		{payments.PrecheckRequest{OrderID: id, Stars: 1000, Payer: 1, Origin: "site"}, true, ""},
		{payments.PrecheckRequest{OrderID: id, Stars: 999, Payer: 1, Origin: "site"}, false, "not_available"},
		{payments.PrecheckRequest{OrderID: id, Stars: 1000, Payer: 1, Origin: "bot"}, false, "not_available"},
		{payments.PrecheckRequest{OrderID: newUser(), Stars: 1000, Payer: 1, Origin: "site"}, false, "not_available"},
	}
	for i, c := range cases {
		ok, code, err := e.Svc.Precheck(ctx, c.req)
		if err != nil || ok != c.ok || code != c.code {
			t.Fatalf("case %d: %v %s %v", i, ok, code, err)
		}
	}
	if _, err := e.Svc.Freeze(ctx, u, "ban", adminActor); err != nil {
		t.Fatal(err)
	}
	if ok, code, _ := e.Svc.Precheck(ctx, cases[0].req); ok || code != "expired" {
		t.Fatalf("frozen account's order was cancelled, so expired: %v %s", ok, code)
	}
	u2 := newUser()
	o2 := create(t, e, starsReq(u2, "rich", "site"))
	id2 := orderID(t, e, o2.Ref)
	if err := e.Svc.SetRank(ctx, u2, "rich", "gift", adminActor); err != nil {
		t.Fatal(err)
	}
	if ok, code, _ := e.Svc.Precheck(ctx, payments.PrecheckRequest{OrderID: id2, Stars: 1000, Payer: 1, Origin: "site"}); ok || code != "not_available" {
		t.Fatalf("rank changed: %v %s", ok, code)
	}
	u3 := newUser()
	o3 := create(t, e, starsReq(u3, "rich", "site"))
	e.Clock.Advance(61 * time.Minute)
	if ok, code, _ := e.Svc.Precheck(ctx, payments.PrecheckRequest{OrderID: orderID(t, e, o3.Ref), Stars: 1000, Payer: 1, Origin: "site"}); ok || code != "expired" {
		t.Fatalf("expired: %v %s", ok, code)
	}
}

func TestStarsPaymentConcurrentReplays(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	o := create(t, e, starsReq(u, "elite", "site"))
	id := orderID(t, e, o.Ref)
	var wg sync.WaitGroup
	results := make([]payments.StarsPaymentResult, 5)
	errs := make([]error, 5)
	for i := range 5 {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			results[i], errs[i] = e.Svc.StarsPayment(ctx, payments.StarsPaymentRequest{ChargeID: "charge_A", OrderID: id, Payer: 9,
				Stars: 2500, Source: "update"})
		}(i)
	}
	wg.Wait()
	fresh := 0
	for i := range 5 {
		if errs[i] != nil || results[i].State != "credited" {
			t.Fatalf("replay %d: %+v %v", i, results[i], errs[i])
		}
		if !results[i].Duplicate {
			fresh++
		}
	}
	if fresh != 1 || rank(t, e, u) != "elite" || viewRef(t, e, o.Ref).State != "fulfilled" {
		t.Fatalf("fresh %d", fresh)
	}
	second := pay(t, e, id, "charge_B", 2500)
	if second.State != "auto_refund" {
		t.Fatalf("second payment of the same order: %s", second.State)
	}
	if outboxKinds(t, e)["stars.refund"] != 1 {
		t.Fatal("auto refund not queued")
	}
	checkInvariants(t, e)
	if err := e.Svc.StarsRefundResult(ctx, refundID(t, e, "charge_B"), "refunded", nil); err != nil {
		t.Fatal(err)
	}
	if err := e.Svc.StarsRefundResult(ctx, refundID(t, e, "charge_B"), "refunded", nil); err != nil {
		t.Fatal("result replay")
	}
	if rank(t, e, u) != "elite" {
		t.Fatal("an auto refund of a duplicate payment must keep the rank")
	}
	if _, err := e.Svc.StarsPayment(ctx, payments.StarsPaymentRequest{ChargeID: "orphan", OrderID: newUser(), Payer: 9, Stars: 1,
		Source: "update"}); code(err) != "unknown_order" {
		t.Fatalf("orphan: %v", err)
	}
	checkInvariants(t, e)
}

func TestStarsRefundsLIFO(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	rich := create(t, e, starsReq(u, "rich", "site"))
	pay(t, e, orderID(t, e, rich.Ref), "c_rich", 1000)
	up := create(t, e, starsReq(u, "upgrade", "site"))
	pay(t, e, orderID(t, e, up.Ref), "c_up", 1500)
	if rank(t, e, u) != "elite" {
		t.Fatal("upgrade")
	}
	if err := e.Svc.AdminStarsRefund(ctx, paymentID(t, e, "c_rich"), "customer", adminActor); code(err) != "refund_order_not_latest" {
		t.Fatalf("base of an active upgrade: %v", err)
	}
	if err := e.Svc.AdminStarsRefund(ctx, paymentID(t, e, "c_up"), "customer", adminActor); err != nil {
		t.Fatal(err)
	}
	if err := e.Svc.AdminStarsRefund(ctx, paymentID(t, e, "c_up"), "again", adminActor); code(err) != "refund_not_allowed" {
		t.Fatalf("double request: %v", err)
	}
	if err := e.Svc.StarsRefundResult(ctx, refundID(t, e, "c_up"), "failed", strp("tg_bad_request")); err != nil {
		t.Fatal(err)
	}
	if rank(t, e, u) != "elite" {
		t.Fatal("a failed refund must keep the rank")
	}
	if err := e.Svc.AdminStarsRefund(ctx, paymentID(t, e, "c_up"), "retry", adminActor); err != nil {
		t.Fatalf("retry after failure: %v", err)
	}
	if err := e.Svc.StarsRefundResult(ctx, refundID(t, e, "c_up"), "refunded", nil); err != nil {
		t.Fatal(err)
	}
	if rank(t, e, u) != "rich" || viewRef(t, e, up.Ref).State != "refunded" {
		t.Fatalf("after refund: %s", rank(t, e, u))
	}
	known, err := e.Svc.StarsRefunded(ctx, "c_rich")
	if err != nil || !known || rank(t, e, u) != "none" {
		t.Fatalf("external refund: %v %v %s", known, err, rank(t, e, u))
	}
	if known, _ := e.Svc.StarsRefunded(ctx, "c_rich"); !known {
		t.Fatal("replay of an external refund")
	}
	if known, err := e.Svc.StarsRefunded(ctx, "never-seen"); err != nil || known {
		t.Fatalf("unknown charge: %v %v", known, err)
	}
	var reviews int
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM review_items WHERE kind = 'stars_external_refund' AND state = 'auto'`).Scan(&reviews)
	if reviews != 1 {
		t.Fatalf("external refund reviews %d", reviews)
	}
	checkInvariants(t, e)
}

func TestBotOrderAndDailyLimit(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	o := create(t, e, starsReq(u, "rich", "bot"))
	if o.Origin != "bot" || len(e.Stars.Calls) != 0 || o.Stars.Link != nil {
		t.Fatal("bot orders need no link")
	}
	e.Stars.Fail = true
	s := create(t, e, starsReq(newUser(), "rich", "site"))
	if s.Stars.LinkState != "failed" || !s.Actions.StarsLink {
		t.Fatalf("failed link %+v", s.Stars)
	}
	e.Stars.Fail = false
	owner := ownerOf(t, e, s.Ref)
	if _, err := e.Svc.RetryStarsLink(ctx, owner, s.Ref, "user"); err != nil {
		t.Fatal(err)
	}
	if v := viewRef(t, e, s.Ref); v.Stars.LinkState != "ready" || v.Stars.Link == nil {
		t.Fatalf("retry %+v", v.Stars)
	}
	if _, err := e.Svc.RetryStarsLink(ctx, owner, s.Ref, "user"); code(err) != "invalid_transition" {
		t.Fatalf("retry when ready: %v", err)
	}
}

func ownerOf(t *testing.T, e *testenv.Env, ref string) string {
	t.Helper()
	var u string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT user_id::text FROM orders WHERE ref = $1`, ref).Scan(&u); err != nil {
		t.Fatal(err)
	}
	return u
}
