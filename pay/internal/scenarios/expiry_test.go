package scenarios_test

import (
	"net/http"
	"testing"
	"time"

	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/fakes/price"
)

func TestPaymentSeenBeforeExpiryFinalAfterIt(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	o := w.buy(u, "rich", "tron", "USDT")
	w.advance(29*time.Minute + 50*time.Second)
	w.pay(o.last(), o.last().Amount, payOpt{})
	w.e.Poll("tron")
	w.advance(10 * time.Minute)
	w.sweep()
	if got := w.order(u, o.Ref); got.State != "open" || got.last().State != "confirming" {
		t.Fatalf("confirming invoice swept: %s %s", got.State, got.last().State)
	}
	w.settle("tron")
	w.expectOrder(u, o.Ref, "fulfilled")
	w.check()
}

func TestBlockInsideGraceFirstSeenAfterExpiry(t *testing.T) {
	w := newWorld(t, "solana")
	u := w.user()
	o := w.buy(u, "rich", "solana", "USDC")
	w.advance(31 * time.Minute)
	w.pay(o.last(), o.last().Amount, payOpt{})
	w.advance(30 * time.Second)
	w.settle("solana")
	w.sweep()
	w.expectOrder(u, o.Ref, "fulfilled")
	w.check()
}

func TestOnTimePaymentDuringWatcherOutageAtExpiry(t *testing.T) {
	for _, f := range []family{{"tron", "USDT", "", "amount"}, {"ton", "TON", "", "comment"}, {"bitcoin", "BTC", "", "address"}} {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			down := chain.EndpointRequest{Mode: "down"}
			_ = w.e.Chain.SetEndpoint(f.network, "a", down)
			_ = w.e.Chain.SetEndpoint(f.network, "b", down)
			w.advance(25 * time.Minute)
			w.pay(o.last(), o.last().Amount, payOpt{})
			for range 6 {
				w.advance(5 * time.Minute)
				w.e.Poll(f.network)
				w.sweep()
			}
			if got := w.order(u, o.Ref); got.State != "open" {
				t.Fatalf("the sweeper expired an invoice the watcher could not see: %s", got.State)
			}
			ok := chain.EndpointRequest{Mode: "ok"}
			_ = w.e.Chain.SetEndpoint(f.network, "a", ok)
			_ = w.e.Chain.SetEndpoint(f.network, "b", ok)
			w.advance(10 * time.Minute)
			w.settle(f.network)
			w.sweep()
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			w.check()
		})
	}
}

func TestOutageNeverHoldsAnInvoiceForever(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	o := w.buy(u, "rich", "tron", "USDT")
	_ = w.e.Chain.SetEndpoint("tron", "a", chain.EndpointRequest{Mode: "down"})
	w.advance(30*time.Minute + 24*time.Hour + time.Minute)
	w.e.Poll("tron")
	w.sweep()
	w.expectOrder(u, o.Ref, "expired")
	w.check()
}

func TestPaymentAfterGraceIsLate(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	o := w.buy(u, "rich", "tron", "USDT")
	w.e.Poll("tron")
	w.advance(32*time.Minute + 10*time.Second)
	txid := w.pay(o.last(), o.last().Amount, payOpt{})
	w.settle("tron")
	if item := w.reviewFor(txid); item.Kind != "late" {
		t.Fatalf("payment after the grace: %s", item.Kind)
	}
	w.sweep()
	w.expectOrder(u, o.Ref, "expired")
	w.expectAccount(u, "none", 0)
	w.check()
}

func TestQuoteIsLockedWhilePricesMove(t *testing.T) {
	w := newWorld(t, "solana")
	u, late := w.user(), w.user()
	o := w.buy(u, "rich", "solana", "SOL")
	ol := w.buy(late, "rich", "solana", "SOL")
	q := w.quote(o.Ref, 1)
	for _, s := range price.Sources {
		w.e.Prices.Set(s, "SOL", "75.71", "ok")
	}
	w.advance(10 * time.Minute)
	sent := plus(o.last().Amount, 1000000)
	w.pay(o.last(), sent, payOpt{})
	w.settle("solana")
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectAccount(u, "rich", q.value(units(sent))-1000)
	w.advance(25 * time.Minute)
	w.sweep()
	txid := w.pay(ol.last(), ol.last().Amount, payOpt{})
	w.settle("solana")
	item := w.reviewFor(txid)
	if item.Kind != "late" {
		t.Fatalf("late %s", item.Kind)
	}
	ql := w.quote(ol.Ref, 1)
	f := family{network: "solana", asset: "SOL"}
	want := w.resolutionValue(f, "SOL", ol.last().Amount, &ql)
	if want >= 1000 || want < 450 {
		t.Fatalf("a late payment after the price halved must use the lower rate, got %d", want)
	}
	w.mustResolve(item, map[string]any{"action": "to_credit", "user_id": late.id})
	w.expectAccount(late, "none", want)
	w.check()
}

func TestPriceFeedOutage(t *testing.T) {
	w := newWorld(t, "tron")
	u, v := w.user(), w.user()
	o := w.buy(u, "rich", "tron", "TRX")
	stable := w.buy(v, "rich", "tron", "USDT")
	for _, s := range price.Sources {
		for _, a := range []string{"TRX", "USDT"} {
			w.e.Prices.Set(s, a, price.Defaults[a], "down")
		}
	}
	w.e.Clock.Advance(5 * time.Minute)
	_ = w.e.Oracle.Round(ctx)
	for _, asset := range []string{"TRX", "USDT"} {
		if _, r := w.create(w.user(), orderBody("rich", "crypto", "tron", asset, false)); r.status != http.StatusConflict {
			t.Fatalf("order without a price for %s: %d %s", asset, r.status, r.body)
		}
	}
	w.pay(o.last(), o.last().Amount, payOpt{})
	w.pay(stable.last(), stable.last().Amount, payOpt{})
	w.settle("tron")
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectOrder(v, stable.Ref, "fulfilled")
	stray := w.payTo("tron", o.last().Address, "TRX", "77000000")
	w.settle("tron")
	item := w.reviewFor(stray)
	if r := w.resolve(item, map[string]any{"action": "to_credit", "user_id": u.id}); r.status != http.StatusServiceUnavailable || r.code() != "price_unavailable" {
		t.Fatalf("resolution without a price: %d %s", r.status, r.body)
	}
	w.check()
}
