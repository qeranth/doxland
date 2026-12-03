package scenarios_test

import (
	"net/http"
	"testing"
	"time"

	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/registry"
)

var reorgFamilies = []family{
	{"ethereum", "USDT", "", "amount"},
	{"polygon", "POL", "", "amount"},
	{"tron", "USDT", "", "amount"},
	{"solana", "USDC", "", "reference"},
	{"ton", "TON", "", "comment"},
	{"bitcoin", "BTC", "", "address"},
	{"litecoin", "LTC", "", "address"},
}

func TestReorgDropsPaymentBeforeFinality(t *testing.T) {
	for _, f := range reorgFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.Poll(f.network)
			if got := w.order(u, o.Ref); got.last().State != "confirming" {
				t.Fatalf("invoice %s", got.last().State)
			}
			if err := w.e.Chain.Reorg(f.network, 1, []string{txid}, nil); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.advance(11 * time.Minute)
			w.e.Poll(f.network)
			if st, _, _ := w.transfer(txid); st != "orphaned" {
				t.Fatalf("dropped transfer is %s", st)
			}
			got := w.expectOrder(u, o.Ref, "open")
			if got.last().State != "open" || got.Funded != 0 {
				t.Fatalf("invoice after the orphan %s funded %d", got.last().State, got.Funded)
			}
			w.check()
			again := w.pay(o.last(), o.last().Amount, payOpt{})
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if st, _, v := w.transfer(again); st != "final" || *v != 1000 {
				t.Fatalf("second payment %s", st)
			}
			w.check()
		})
	}
}

func TestReorgMovesPaymentBeforeFinality(t *testing.T) {
	for _, f := range reorgFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.Poll(f.network)
			if err := w.e.Chain.Mine(f.network, 1); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			if err := w.e.Chain.Reorg(f.network, 2, nil, []string{txid}); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if w.recorded(txid) != 1 {
				t.Fatal("moved transfer recorded twice")
			}
			w.check()
		})
	}
}

func TestReorgAfterCreditingReverses(t *testing.T) {
	for _, f := range reorgFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if err := w.e.Chain.Reorg(f.network, settleDepth(f.network)+2, []string{txid}, nil); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.advance(16 * time.Minute)
			w.e.Poll(f.network)
			if st, _, _ := w.transfer(txid); st != "reversed" {
				t.Fatalf("transfer after a post-final reorg: %s", st)
			}
			w.expectOrder(u, o.Ref, "reversed")
			w.expectAccount(u, "none", 0)
			if got := kinds(w.ledgerKinds(o.Ref)...); got != kinds("payment.crypto", "order.fulfil", "order.unfulfil", "payment.reverse") {
				t.Fatalf("ledger after the reversal %s", got)
			}
			if r := w.reviewFor(txid); r.Kind != "post_final_reorg" || r.State != "open" {
				t.Fatalf("review %+v", r)
			}
			if w.balance("revenue:usd:rich") != 0 || w.balance("writeoff:reversal") != 0 {
				t.Fatal("revenue or write-off left after a clean reversal")
			}
			w.check()
		})
	}
}

func TestPostFinalReversalNeedsNoKeyService(t *testing.T) {
	f := reorgFamilies[1]
	w := newWorld(t, f.network)
	u := w.user()
	o := w.buy(u, "rich", f.network, f.asset)
	txid := w.pay(o.last(), o.last().Amount, payOpt{})
	w.settle(f.network)
	w.expectOrder(u, o.Ref, "fulfilled")
	w.e.Keyd.SetUnsealed(false)
	w.e.Keys.Keys.PollOnce(t.Context())
	if err := w.e.Chain.Reorg(f.network, settleDepth(f.network)+2, []string{txid}, nil); err != nil {
		t.Fatal(err)
	}
	w.e.Poll(f.network)
	w.advance(16 * time.Minute)
	w.e.Poll(f.network)
	if st, _, _ := w.transfer(txid); st != "reversed" {
		t.Fatalf("a post-final reorg was not reversed while the key service was sealed: %s", st)
	}
	if n := w.count(`SELECT count(*) FROM audit WHERE action = 'transfer.reverse' AND reason = '' AND reason_sealed IS NULL
        AND details->>'cause' = 'post_final_reorg'`); n != 1 {
		t.Fatalf("reversal audit rows with the cause in details: %d", n)
	}
	w.expectOrder(u, o.Ref, "reversed")
	w.check()
}

func TestReorgAfterOverpaidCreditWasSpent(t *testing.T) {
	w := newWorld(t, "solana")
	u := w.user()
	o := w.buy(u, "rich", "solana", "USDC")
	txid := w.pay(o.last(), "13000003", payOpt{})
	w.settle("solana")
	w.expectAccount(u, "rich", 300)
	up, r := w.create(u, orderBody("upgrade", "crypto", "solana", "USDT", true))
	if r.status != http.StatusCreated || up.CreditApplied != 300 {
		t.Fatalf("upgrade with credit: %d %s", r.status, r.body)
	}
	w.pay(up.last(), up.last().Amount, payOpt{})
	w.settle("solana")
	w.expectAccount(u, "elite", 0)
	if err := w.e.Chain.Reorg("solana", 2*settleDepth("solana")+2, []string{txid}, nil); err != nil {
		t.Fatal(err)
	}
	w.e.Poll("solana")
	w.advance(16 * time.Minute)
	w.e.Poll("solana")
	w.expectOrder(u, o.Ref, "reversed")
	w.expectOrder(u, up.Ref, "fulfilled")
	w.expectAccount(u, "none", 0)
	if got := w.balance("writeoff:reversal"); got != 300 {
		t.Fatalf("write-off %d, want the 300 cents of spent overpayment", got)
	}
	if got := w.balance("revenue:usd:rich"); got != 0 {
		t.Fatalf("rich revenue %d", got)
	}
	w.check()
}

func TestOperatorRescanRecoversRunningWatcher(t *testing.T) {
	for _, f := range []family{{"bitcoin", "BTC", "", "address"}, {"ethereum", "USDC", "", "amount"}} {
		t.Run(f.network, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			for range 3 {
				w.settle(f.network)
			}
			running := w.e.Watchers[f.network]
			w.e.Chain.Reset()
			running.Poll(ctx)
			if st := running.State(); (st == "down") != (f.network == "bitcoin") {
				t.Fatalf("watcher after a chain reset: %s", st)
			}
			w.e.Boot()
			if err := w.e.Watchers[f.network].Rescan(ctx, 1, "scenario chain reset", w.adminAudit()); err != nil {
				t.Fatal(err)
			}
			w.e.Watchers[f.network] = running
			w.mount()
			w.advance(time.Minute)
			running.Poll(ctx)
			if st := running.State(); st != "ok" {
				t.Fatalf("running watcher after the operator rescan: %s", st)
			}
			o := w.buy(u, "rich", f.network, f.asset)
			w.pay(o.last(), o.last().Amount, payOpt{})
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "fulfilled")
			w.check()
		})
	}
}

func (w *world) grow(network string, n int) {
	w.t.Helper()
	for range n {
		if err := w.e.Chain.Mine(network, 1); err != nil {
			w.t.Fatal(err)
		}
		w.e.Poll(network)
	}
}

func (w *world) minedAt(network, txid string) int64 {
	w.t.Helper()
	st, _ := w.e.Chain.State(network)
	for _, tr := range st["transfers"].([]map[string]any) {
		if tr["txid"] == txid {
			return tr["height"].(int64)
		}
	}
	w.t.Fatalf("%s is not on the %s chain", txid, network)
	return 0
}

func finalDepth(network string) int {
	nw, _ := registry.NetworkByCode(network)
	return int(max(nw.Confirmations, nw.MinDepth, 2)) + 1
}

func (w *world) block(txid string) (int64, string) {
	w.t.Helper()
	var h int64
	var hash string
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT block_height, block_hash FROM transfers WHERE txid = $1`, txid).Scan(&h, &hash); err != nil {
		w.t.Fatal(err)
	}
	return h, hash
}

func TestReorgAfterCreditingKeepsMinedAgainPayment(t *testing.T) {
	for _, f := range reorgFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.grow(f.network, finalDepth(f.network))
			w.expectOrder(u, o.Ref, "fulfilled")
			height, before := w.block(txid)
			if err := w.e.Chain.Reorg(f.network, int(w.e.Chain.Head(f.network)-height+1), nil, []string{txid}); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.advance(16 * time.Minute)
			w.e.Poll(f.network)
			if st, _, _ := w.transfer(txid); st != "final" {
				t.Fatalf("a payment mined again after a reorg became %s", st)
			}
			w.grow(f.network, finalDepth(f.network))
			w.advance(16 * time.Minute)
			w.e.Poll(f.network)
			moved, after := w.block(txid)
			if after == before {
				t.Fatal("the transfer still points at the replaced block")
			}
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if n := w.count(`SELECT count(*) FROM review_items WHERE kind = 'post_final_reorg'`); n != 0 {
				t.Fatalf("post-final reviews %d", n)
			}
			w.check()
			if err := w.e.Chain.Reorg(f.network, int(w.e.Chain.Head(f.network)-moved+1), []string{txid}, nil); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.advance(16 * time.Minute)
			w.e.Poll(f.network)
			w.expectOrder(u, o.Ref, "reversed")
			w.expectAccount(u, "none", 0)
			w.check()
		})
	}
}

func TestOrphanedPaymentMinedAgainIsCredited(t *testing.T) {
	for _, f := range reorgFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.Poll(f.network)
			hidden := chain.EndpointRequest{Mode: "ok", Hide: []string{txid}}
			_ = w.e.Chain.SetEndpoint(f.network, "a", hidden)
			_ = w.e.Chain.SetEndpoint(f.network, "b", hidden)
			w.e.Poll(f.network)
			w.advance(11 * time.Minute)
			w.e.Poll(f.network)
			if st, _, _ := w.transfer(txid); st != "orphaned" {
				t.Fatalf("transfer missing from both lists: %s", st)
			}
			_ = w.e.Chain.SetEndpoint(f.network, "a", chain.EndpointRequest{Mode: "ok"})
			_ = w.e.Chain.SetEndpoint(f.network, "b", chain.EndpointRequest{Mode: "ok"})
			if err := w.e.Chain.Reorg(f.network, int(w.e.Chain.Head(f.network)-w.minedAt(f.network, txid)+1), nil, []string{txid}); err != nil {
				t.Fatal(err)
			}
			w.e.Poll(f.network)
			w.settle(f.network)
			if st, m, v := w.transfer(txid); st != "final" || m != "matched" || v == nil || *v != 1000 {
				t.Fatalf("payment mined again after it was orphaned: %s %s", st, m)
			}
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			w.check()
		})
	}
}
