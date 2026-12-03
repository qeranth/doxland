package scenarios_test

import (
	"net/http"
	"sync"
	"testing"

	"doxland/pay/internal/testenv"
)

func (w *world) richViaCrypto(u actor, network, asset string) orderJSON {
	w.t.Helper()
	o := w.buy(u, "rich", network, asset)
	w.pay(o.last(), o.last().Amount, payOpt{})
	w.settle(network)
	w.expectOrder(u, o.Ref, "fulfilled")
	return o
}

func TestConcurrentCryptoUpgradesGrantOnce(t *testing.T) {
	w := newWorld(t, "tron", "solana")
	u := w.user()
	w.richViaCrypto(u, "tron", "USDT")
	a := w.buy(u, "upgrade", "tron", "USDT")
	b := w.buy(u, "upgrade", "solana", "USDC")
	if a.Price != 1500 || b.Price != 1500 {
		t.Fatalf("upgrade prices %d %d", a.Price, b.Price)
	}
	if _, r := w.create(u, orderBody("upgrade", "crypto", "tron", "TRX", false)); r.code() != "too_many_open_orders" {
		t.Fatalf("third open order: %d %s", r.status, r.body)
	}
	w.pay(a.last(), a.last().Amount, payOpt{})
	w.pay(b.last(), b.last().Amount, payOpt{})
	for _, n := range []string{"tron", "solana"} {
		if err := w.e.Chain.Mine(n, settleDepth(n)); err != nil {
			t.Fatal(err)
		}
	}
	var wg sync.WaitGroup
	for _, n := range []string{"tron", "solana", "tron", "solana"} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			w.e.Watchers[n].Poll(ctx)
		}()
	}
	wg.Wait()
	w.settle("tron", "solana")
	oa, ob := w.order(u, a.Ref), w.order(u, b.Ref)
	states := map[string]int{oa.State: 1}
	states[ob.State]++
	if states["fulfilled"] != 1 || states["credited"] != 1 {
		t.Fatalf("upgrade orders %s and %s", oa.State, ob.State)
	}
	w.expectAccount(u, "elite", 1500)
	if n := w.count(`SELECT count(*) FROM rank_grants WHERE kind = 'upgrade'`); n != 1 {
		t.Fatalf("upgrade grants %d", n)
	}
	if n := w.count(`SELECT count(*) FROM review_items WHERE kind = 'superseded'`); n != 1 {
		t.Fatalf("superseded reviews %d", n)
	}
	w.check()
}

func TestConcurrentCreditUpgradesSpendOnce(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	w.richViaCrypto(u, "tron", "USDT")
	stray := w.payTo("tron", testenv.TronAddr(), "USDT", "40000000")
	w.settle("tron")
	w.mustResolve(w.reviewFor(stray), map[string]any{"action": "to_credit", "user_id": u.id})
	w.expectAccount(u, "rich", 4000)
	var wg sync.WaitGroup
	codes := make([]reply, 6)
	for i := range codes {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_, codes[i] = w.create(u, orderBody("upgrade", "credit", nil, nil, false))
		}()
	}
	wg.Wait()
	created := 0
	for _, r := range codes {
		switch {
		case r.status == http.StatusCreated:
			created++
		case r.code() != "rank_not_eligible":
			t.Fatalf("concurrent credit upgrade: %d %s", r.status, r.body)
		}
	}
	if created != 1 {
		t.Fatalf("credit upgrades %d", created)
	}
	w.expectAccount(u, "elite", 2500)
	w.check()
}

func TestStarsAndCryptoUpgradeRace(t *testing.T) {
	w := newWorld(t, "ton")
	u := w.user()
	w.richViaCrypto(u, "ton", "TON")
	crypto := w.buy(u, "upgrade", "ton", "USDT")
	stars, r := w.create(u, orderBody("upgrade", "stars", nil, nil, false))
	if r.status != http.StatusCreated || stars.Price != 1500 {
		t.Fatalf("stars upgrade: %d %s", r.status, r.body)
	}
	id := w.orderID(stars.Ref)
	if ok := w.precheck(id, 1500, 77, "site"); ok != "" {
		t.Fatalf("precheck %s", ok)
	}
	w.pay(crypto.last(), crypto.last().Amount, payOpt{})
	if err := w.e.Chain.Mine("ton", settleDepth("ton")); err != nil {
		t.Fatal(err)
	}
	var wg sync.WaitGroup
	var paid starsResult
	wg.Add(2)
	go func() {
		defer wg.Done()
		w.e.Poll("ton")
	}()
	go func() {
		defer wg.Done()
		paid = w.starsPay("charge_race_1", id, 1500, 77)
	}()
	wg.Wait()
	w.settle("ton")
	co := w.order(u, crypto.Ref)
	switch paid.State {
	case "credited":
		if co.State != "credited" {
			t.Fatalf("stars won but the crypto upgrade is %s", co.State)
		}
		w.expectAccount(u, "elite", 1500)
	case "auto_refund":
		if co.State != "fulfilled" {
			t.Fatalf("crypto won but its order is %s", co.State)
		}
		w.completeRefund(true)
		w.expectAccount(u, "elite", 0)
	default:
		t.Fatalf("stars payment %+v", paid)
	}
	if n := w.count(`SELECT count(*) FROM rank_grants WHERE kind = 'upgrade' AND revoked_at IS NULL`); n != 1 {
		t.Fatalf("active upgrade grants %d", n)
	}
	w.check()
}

func TestUpgradeWhileBaseRefundIsPending(t *testing.T) {
	for _, orderFirst := range []bool{false, true} {
		t.Run(map[bool]string{false: "order after the request", true: "order before the request"}[orderFirst], func(t *testing.T) {
			w := newWorld(t, "tron")
			u := w.user()
			base, _ := w.create(u, orderBody("rich", "stars", nil, nil, false))
			if p := w.starsPay("charge_base_1", w.orderID(base.Ref), 1000, 91); p.State != "credited" {
				t.Fatalf("base %+v", p)
			}
			var up orderJSON
			if orderFirst {
				up = w.buy(u, "upgrade", "tron", "USDT")
			}
			payment := w.starsPaymentID("charge_base_1")
			if r := w.call(w.admin, http.MethodPost, "/admin/stars/"+payment+"/refund", map[string]any{"reason": "customer asked"}); r.status != http.StatusAccepted {
				t.Fatalf("refund request: %d %s", r.status, r.body)
			}
			if !orderFirst {
				if _, r := w.create(u, orderBody("upgrade", "crypto", "tron", "USDT", false)); r.code() != "rank_not_eligible" {
					t.Fatalf("upgrade while the base is being refunded: %d %s", r.status, r.body)
				}
				w.completeRefund(true)
				w.expectAccount(u, "none", 0)
				w.check()
				return
			}
			w.pay(up.last(), up.last().Amount, payOpt{})
			w.settle("tron")
			w.expectOrder(u, up.Ref, "credited")
			w.expectAccount(u, "rich", 1500)
			w.completeRefund(true)
			w.expectAccount(u, "none", 1500)
			w.check()
		})
	}
}
