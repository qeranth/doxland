package scenarios_test

import (
	"math/big"
	"net/http"
	"testing"
	"time"

	"doxland/pay/internal/oracle"
	"doxland/pay/internal/registry"
)

type family struct {
	network, asset, other, key string
}

var families = []family{
	{"ethereum", "USDT", "USDC", "amount"},
	{"bsc", "BNB", "USDT", "amount"},
	{"polygon", "USDC", "POL", "amount"},
	{"arbitrum", "ETH", "USDC", "amount"},
	{"tron", "USDT", "TRX", "amount"},
	{"tron", "TRX", "USDT", "amount"},
	{"solana", "USDC", "SOL", "reference"},
	{"solana", "SOL", "USDT", "reference"},
	{"ton", "TON", "USDT", "comment"},
	{"ton", "USDT", "TON", "comment"},
	{"bitcoin", "BTC", "", "address"},
	{"litecoin", "LTC", "", "address"},
}

func (w *world) usdAmount(network, asset string, cents int64) string {
	w.t.Helper()
	a, _ := w.e.Cfg.Registry.Pair(network, asset)
	rate, _, err := oracle.Current(ctx, w.e.DB.Runtime, asset, w.e.Clock.Now())
	if err != nil {
		w.t.Fatalf("rate %s: %v", asset, err)
	}
	v := new(big.Int).Mul(big.NewInt(cents), new(big.Int).Exp(big.NewInt(10), big.NewInt(int64(a.Decimals+6)), nil))
	return v.Quo(v, big.NewInt(rate)).String()
}

func (w *world) resolutionValue(f family, asset, amount string, q *quote) int64 {
	w.t.Helper()
	a, _ := w.e.Cfg.Registry.Pair(f.network, asset)
	rate, spread, err := oracle.Current(ctx, w.e.DB.Runtime, asset, w.e.Clock.Now())
	if err != nil {
		w.t.Fatal(err)
	}
	now := quote{rate: big.NewInt(rate), spread: int64(spread)}
	r := now.effective()
	if q != nil && !a.Stable && q.effective().Cmp(r) < 0 {
		r = q.effective()
	}
	return valueAt(units(amount), a.Decimals, r)
}

func TestEveryFamilyExactOverUnderLateWrongAsset(t *testing.T) {
	for _, f := range families {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			w.exact(f)
			w.over(f)
			w.under(f)
			w.late(f)
			revenue := int64(-3000)
			if f.other != "" {
				w.wrongAsset(f)
				revenue -= 1000
			}
			if got := w.balance("revenue:usd:rich"); got != revenue {
				t.Fatalf("revenue %d, want %d", got, revenue)
			}
		})
	}
}

func (w *world) exact(f family) {
	w.t.Helper()
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	inv := o.last()
	if inv.DueCents != 1000 || inv.Amount == "" {
		w.t.Fatalf("invoice %+v", inv)
	}
	txid := w.pay(inv, inv.Amount, payOpt{})
	w.e.Poll(f.network)
	if st, m, _ := w.transfer(txid); st != "seen" || m != "matched" {
		w.t.Fatalf("exact payment seen as %s %s", st, m)
	}
	w.expectOrder(u, o.Ref, "open")
	w.expectAccount(u, "none", 0)
	w.settle(f.network)
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectAccount(u, "rich", 0)
	if st, _, v := w.transfer(txid); st != "final" || v == nil || *v != 1000 {
		w.t.Fatalf("exact payment final as %s value %v", st, v)
	}
	if got := kinds(w.ledgerKinds(o.Ref)...); got != kinds("payment.crypto", "order.fulfil") {
		w.t.Fatalf("ledger of an exact payment: %s", got)
	}
	w.settle(f.network)
	w.check()
}

func (w *world) over(f family) {
	w.t.Helper()
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	inv := o.last()
	q := w.quote(o.Ref, 1)
	if f.key != "amount" {
		sent := scale(inv.Amount, 13, 10)
		w.pay(inv, sent, payOpt{})
		w.settle(f.network)
		want := q.value(units(sent))
		w.expectOrder(u, o.Ref, "fulfilled")
		w.expectAccount(u, "rich", want-1000)
		if r := w.reviewOfOrder(o.Ref, "overpaid"); r.State != "auto" {
			w.t.Fatalf("overpaid review %s", r.State)
		}
		w.check()
		return
	}
	sent := scale(inv.Amount, 103, 100)
	txid := w.pay(inv, sent, payOpt{})
	w.settle(f.network)
	if st, m, _ := w.transfer(txid); st != "final" || m != "review" {
		w.t.Fatalf("overpayment by amount %s %s", st, m)
	}
	item := w.reviewFor(txid)
	if item.Kind != "wrong_amount" || len(item.Suggestions) == 0 || item.Suggestions[0].OrderRef != o.Ref {
		w.t.Fatalf("overpayment review %+v", item)
	}
	w.expectOrder(u, o.Ref, "open")
	w.check()
	want := w.resolutionValue(f, f.asset, sent, &q)
	w.mustResolve(item, map[string]any{"action": "credit_order", "order_ref": o.Ref})
	got := w.expectOrder(u, o.Ref, "fulfilled")
	if got.last().State != "paid" {
		w.t.Fatalf("invoice of a fully credited order is %s", got.last().State)
	}
	w.expectAccount(u, "rich", want-1000)
	if r := w.resolve(item, map[string]any{"action": "credit_order", "order_ref": o.Ref}); r.code() != "stale" {
		w.t.Fatalf("second resolution: %d %s", r.status, r.body)
	}
	w.check()
}

func (w *world) under(f family) {
	w.t.Helper()
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	inv := o.last()
	q := w.quote(o.Ref, 1)
	if f.key != "amount" {
		sent := scale(inv.Amount, 6, 10)
		w.pay(inv, sent, payOpt{})
		w.settle(f.network)
		funded := q.value(units(sent))
		got := w.expectOrder(u, o.Ref, "open")
		if got.Funded != funded || got.Due != 1000-funded || got.last().State != "open" {
			w.t.Fatalf("partly paid order funded %d due %d invoice %s, want %d", got.Funded, got.Due, got.last().State, funded)
		}
		w.advance(33 * time.Minute)
		w.sweep()
		got = w.expectOrder(u, o.Ref, "underpaid")
		if got.Review == nil || got.Review.Kind != "underpaid" || got.Review.State != "waiting_customer" || !got.Actions.Remainder {
			w.t.Fatalf("underpaid order %+v", got)
		}
		w.check()
		var rem struct {
			Order orderJSON `json:"order"`
		}
		w.ok(u, http.MethodPost, "/orders/"+o.Ref+"/remainder", map[string]any{"network": f.network, "asset": f.asset}, &rem)
		next := rem.Order.last()
		nw, _ := registry.NetworkByCode(f.network)
		due := max(1000-funded, nw.MinCents)
		if next.Seq != 2 || next.DueCents != due {
			w.t.Fatalf("remainder invoice %+v, want %d cents", next, due)
		}
		w.e.Poll(f.network)
		w.pay(next, next.Amount, payOpt{})
		w.settle(f.network)
		w.expectOrder(u, o.Ref, "fulfilled")
		w.expectAccount(u, "rich", due-(1000-funded))
		if r := w.reviewOfOrder(o.Ref, "underpaid"); r.State != "resolved" {
			w.t.Fatalf("underpaid review after the remainder: %s", r.State)
		}
		w.check()
		return
	}
	sent := scale(inv.Amount, 97, 100)
	txid := w.pay(inv, sent, payOpt{})
	w.settle(f.network)
	item := w.reviewFor(txid)
	if item.Kind != "wrong_amount" {
		w.t.Fatalf("underpayment by amount review %s", item.Kind)
	}
	want := w.resolutionValue(f, f.asset, sent, &q)
	w.mustResolve(item, map[string]any{"action": "to_credit", "user_id": u.id})
	w.expectAccount(u, "none", want)
	w.advance(33 * time.Minute)
	w.sweep()
	w.expectOrder(u, o.Ref, "expired")
	w.check()
	again, r := w.create(u, orderBody("rich", "crypto", f.network, f.asset, true))
	if r.status != http.StatusCreated {
		w.t.Fatalf("order with credit: %d %s", r.status, r.body)
	}
	if again.CreditApplied <= 0 || again.CreditApplied > want || again.last().DueCents != 1000-again.CreditApplied {
		w.t.Fatalf("credit applied %d of %d, due %d", again.CreditApplied, want, again.last().DueCents)
	}
	w.expectAccount(u, "none", want-again.CreditApplied)
	w.pay(again.last(), again.last().Amount, payOpt{})
	w.settle(f.network)
	w.expectOrder(u, again.Ref, "fulfilled")
	w.expectAccount(u, "rich", want-again.CreditApplied)
	w.check()
}

func (w *world) late(f family) {
	w.t.Helper()
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	inv := o.last()
	q := w.quote(o.Ref, 1)
	w.e.Poll(f.network)
	w.advance(33 * time.Minute)
	w.sweep()
	w.expectOrder(u, o.Ref, "expired")
	if w.order(u, o.Ref).last().State != "expired" {
		w.t.Fatal("invoice not expired")
	}
	txid := w.pay(inv, inv.Amount, payOpt{})
	w.settle(f.network)
	if st, m, _ := w.transfer(txid); st != "final" || m != "review" {
		w.t.Fatalf("late payment %s %s", st, m)
	}
	item := w.reviewFor(txid)
	if item.Kind != "late" || len(item.Suggestions) == 0 || item.Suggestions[0].OrderRef != o.Ref {
		w.t.Fatalf("late review %+v", item)
	}
	w.expectAccount(u, "none", 0)
	w.check()
	want := w.resolutionValue(f, f.asset, inv.Amount, &q)
	w.mustResolve(item, map[string]any{"action": "to_credit", "user_id": u.id})
	w.expectAccount(u, "none", want)
	w.check()
	var credit struct {
		Items []struct {
			Kind   string `json:"kind"`
			Amount int64  `json:"amount_cents"`
		} `json:"items"`
	}
	w.ok(u, http.MethodGet, "/account/credit", nil, &credit)
	if len(credit.Items) != 1 || credit.Items[0].Amount != want {
		w.t.Fatalf("credit history %+v", credit.Items)
	}
}

func (w *world) wrongAsset(f family) {
	w.t.Helper()
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	inv := o.last()
	sent := w.usdAmount(f.network, f.other, 1030)
	txid := w.pay(inv, sent, payOpt{asset: f.other})
	w.settle(f.network)
	if st, m, _ := w.transfer(txid); st != "final" || m != "review" {
		w.t.Fatalf("wrong asset %s %s", st, m)
	}
	item := w.reviewFor(txid)
	if item.Kind != "wrong_asset" {
		w.t.Fatalf("wrong asset review %+v", item)
	}
	found := false
	for _, s := range item.Suggestions {
		found = found || s.OrderRef == o.Ref
	}
	if !found {
		w.t.Fatalf("wrong asset suggestions %+v", item.Suggestions)
	}
	w.expectOrder(u, o.Ref, "open")
	w.check()
	want := w.resolutionValue(f, f.other, sent, nil)
	if want < 1000 || want > 1050 {
		w.t.Fatalf("wrong asset value %d", want)
	}
	w.mustResolve(item, map[string]any{"action": "credit_order", "order_ref": o.Ref})
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectAccount(u, "rich", want-1000)
	w.check()
}
