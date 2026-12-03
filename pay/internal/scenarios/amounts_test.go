package scenarios_test

import (
	"math/big"
	"net/http"
	"sync"
	"testing"

	"doxland/pay/internal/oracle"
	"doxland/pay/internal/testenv"
)

func TestNeighbouringAmountsNeverCrossCredit(t *testing.T) {
	w := newWorld(t, "tron")
	a, b := w.user(), w.user()
	oa := w.buy(a, "rich", "tron", "USDT")
	ob := w.buy(b, "rich", "tron", "USDT")
	ia, ib := oa.last(), ob.last()
	if d := new(big.Int).Sub(units(ib.Amount), units(ia.Amount)); d.Cmp(big.NewInt(1)) != 0 {
		t.Fatalf("neighbouring invoices %s and %s", ia.Amount, ib.Amount)
	}
	w.pay(ib, ib.Amount, payOpt{})
	w.pay(ia, ia.Amount, payOpt{})
	w.settle("tron")
	w.expectOrder(a, oa.Ref, "fulfilled")
	w.expectOrder(b, ob.Ref, "fulfilled")
	w.check()
	again := w.pay(ia, ia.Amount, payOpt{})
	stray := w.pay(ib, plus(ib.Amount, 1), payOpt{})
	w.settle("tron")
	for _, txid := range []string{again, stray} {
		item := w.reviewFor(txid)
		if item.Kind != "wrong_amount" {
			t.Fatalf("repeated or neighbouring amount %s: %s", txid, item.Kind)
		}
	}
	if item := w.reviewFor(stray); item.Suggestions[0].OrderRef != ob.Ref {
		t.Fatalf("closest suggestion %+v", item.Suggestions)
	}
	w.expectAccount(a, "rich", 0)
	w.expectAccount(b, "rich", 0)
	w.check()
}

func TestCancelledInvoiceAmountIsNotReusedWhilePaymentsCanArrive(t *testing.T) {
	for _, f := range []family{{"tron", "USDT", "", "amount"}, {"ethereum", "USDC", "", "amount"}, {"bsc", "BNB", "", "amount"}} {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			a, b := w.user(), w.user()
			oa := w.buy(a, "rich", f.network, f.asset)
			txid := w.pay(oa.last(), oa.last().Amount, payOpt{})
			w.ok(a, http.MethodPost, "/orders/"+oa.Ref+"/cancel", nil, nil)
			ob := w.buy(b, "rich", f.network, f.asset)
			if ob.last().Amount == oa.last().Amount {
				t.Fatalf("a cancelled invoice's amount %s went to the next invoice", ob.last().Amount)
			}
			w.settle(f.network)
			w.expectOrder(b, ob.Ref, "open")
			w.expectAccount(b, "none", 0)
			item := w.reviewFor(txid)
			if item.Kind != "late" || item.Suggestions[0].OrderRef != oa.Ref {
				t.Fatalf("payment to a cancelled invoice: %+v", item)
			}
			w.mustResolve(item, map[string]any{"action": "to_credit", "user_id": a.id})
			if _, credit := w.account(a); credit < 990 {
				t.Fatalf("credit %d", credit)
			}
			w.check()
		})
	}
}

func TestOverlappingBasesStayDistinct(t *testing.T) {
	w := newWorld(t, "tron")
	type buyer struct {
		u     actor
		order orderJSON
	}
	var buyers []buyer
	for i := range 12 {
		u := w.user()
		if r := w.call(w.admin, http.MethodPost, "/admin/accounts/"+u.id+"/rank", map[string]any{"rank": "rich", "reason": "scenario"}); r.status != http.StatusOK {
			t.Fatalf("rank set: %d %s", r.status, r.body)
		}
		credit := int64(10 + i)
		stray := w.payTo("tron", testenv.TronAddr(), "USDT", big.NewInt(credit*10000).String())
		w.settle("tron")
		w.mustResolve(w.reviewFor(stray), map[string]any{"action": "to_credit", "user_id": u.id})
		w.expectAccount(u, "rich", credit)
		buyers = append(buyers, buyer{u: u})
	}
	var wg sync.WaitGroup
	var mu sync.Mutex
	for i := range buyers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			o, r := w.create(buyers[i].u, orderBody("upgrade", "crypto", "tron", "TRX", true))
			mu.Lock()
			defer mu.Unlock()
			if r.status != http.StatusCreated {
				t.Errorf("upgrade order: %d %s", r.status, r.body)
				return
			}
			buyers[i].order = o
		}()
	}
	wg.Wait()
	if t.Failed() {
		t.FailNow()
	}
	rate, spread, err := oracle.Current(ctx, w.e.DB.Runtime, "TRX", w.e.Clock.Now())
	if err != nil {
		t.Fatal(err)
	}
	q := quote{rate: big.NewInt(rate), spread: int64(spread)}
	seen := map[string]bool{}
	for i, x := range buyers {
		inv := x.order.last()
		if want := int64(1500 - 10 - i); inv.DueCents != want {
			t.Fatalf("due %d want %d", inv.DueCents, want)
		}
		base := new(big.Int).Mul(big.NewInt(inv.DueCents), new(big.Int).Exp(big.NewInt(10), big.NewInt(12), nil))
		r := q.effective()
		base.Add(base, new(big.Int).Sub(r, big.NewInt(1))).Quo(base, r)
		if units(inv.Amount).Cmp(base) <= 0 || seen[inv.Amount] {
			t.Fatalf("amount %s (base %s) reused or not above its base", inv.Amount, base)
		}
		seen[inv.Amount] = true
	}
	for _, x := range buyers {
		w.pay(x.order.last(), x.order.last().Amount, payOpt{})
	}
	w.settle("tron")
	for _, x := range buyers {
		w.expectOrder(x.u, x.order.Ref, "fulfilled")
		w.expectAccount(x.u, "elite", 0)
	}
	w.check()
}
