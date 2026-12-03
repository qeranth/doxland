package watcher_test

import (
	"context"
	"math/big"
	"testing"
	"time"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/chains/utxo"
	"doxland/pay/internal/config"
	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

func order(t *testing.T, e *testenv.Env, network, asset string) (string, payments.OrderView) {
	t.Helper()
	u := ids.UUIDv7(time.Now())
	res, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: u, Product: "rich", Method: "crypto", Network: &network,
		Asset: &asset, IdemKey: "watch-" + ids.OrderRef(), Origin: "site", Locale: "en"}, audit.Actor{Type: "user", ID: u, Name: "u"})
	if err != nil {
		t.Fatalf("order: %v", err)
	}
	v, _ := e.Svc.OrderByID(ctx, res.OrderID, false)
	return u, v
}

func state(t *testing.T, e *testenv.Env, ref string) string {
	t.Helper()
	v, err := e.Svc.OrderByRef(ctx, ref, nil, true)
	if err != nil {
		t.Fatal(err)
	}
	return v.State
}

func transfer(t *testing.T, e *testenv.Env, txid string) (string, string) {
	t.Helper()
	var st, match string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT state, match FROM transfers WHERE txid = $1 ORDER BY first_seen_at LIMIT 1`, txid).Scan(&st, &match); err != nil {
		t.Fatalf("transfer %s: %v", txid, err)
	}
	return st, match
}

func pay(t *testing.T, e *testenv.Env, network string, v payments.OrderView, to string) string {
	t.Helper()
	inv := v.Invoices[0]
	req := chain.TransferRequest{To: to, Asset: inv.Asset, Amount: inv.Amount, Memo: inv.TonComment, Reference: inv.SolReference}
	tr, err := e.Chain.AddTransfer(network, req)
	if err != nil {
		t.Fatal(err)
	}
	return tr.TxID
}

func clean(t *testing.T, e *testenv.Env) {
	t.Helper()
	r := &invariants.Runner{Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys}
	res, err := r.Run(ctx, audit.System)
	if err != nil || !res.OK {
		t.Fatalf("invariants: %+v %v", res.Violations, err)
	}
}

func TestEveryFamilyEndToEnd(t *testing.T) {
	cases := []struct {
		network, asset string
		finality       int64
		confirm        int
	}{
		{"ethereum", "USDT", 3, 3}, {"bsc", "BNB", 0, 15}, {"polygon", "USDC", 2, 32}, {"arbitrum", "ETH", 1, 1},
		{"base", "USDC", 1, 1}, {"tron", "TRX", 2, 2}, {"tron", "USDT", 2, 2}, {"solana", "SOL", 2, 2}, {"solana", "USDT", 1, 1},
		{"ton", "TON", 0, 2}, {"ton", "USDT", 0, 2}, {"litecoin", "LTC", 0, 6}, {"bitcoin", "BTC", 0, 2},
	}
	for _, c := range cases {
		t.Run(c.network+"."+c.asset, func(t *testing.T) {
			e := testenv.New(t)
			e.SetupNetworks(c.network)
			if err := e.Chain.SetFinality(c.network, c.finality); err != nil {
				t.Fatal(err)
			}
			_, v := order(t, e, c.network, c.asset)
			to := v.Invoices[0].Address
			if c.network == "ton" {
				to = testenv.TONAddr()
			}
			txid := pay(t, e, c.network, v, to)
			e.Poll(c.network)
			if st, m := transfer(t, e, txid); st != "seen" || m != "matched" {
				t.Fatalf("first sighting: %s %s", st, m)
			}
			if state(t, e, v.Ref) != "open" {
				t.Fatal("credited before finality")
			}
			if err := e.Chain.Mine(c.network, max(c.confirm, int(c.finality))+1); err != nil {
				t.Fatal(err)
			}
			e.RefreshPrices()
			e.Poll(c.network)
			if st := state(t, e, v.Ref); st != "fulfilled" {
				s, m := transfer(t, e, txid)
				t.Fatalf("after finality: %s (transfer %s %s, watcher %s)", st, s, m, e.Watchers[c.network].State())
			}
			clean(t, e)
		})
	}
}

func TestDisagreementBecomesDisputed(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	_, v := order(t, e, "tron", "USDT")
	txid := pay(t, e, "tron", v, v.Invoices[0].Address)
	if err := e.Chain.SetEndpoint("tron", "b", chain.EndpointRequest{Mode: "ok", Alter: []struct {
		TxID   string `json:"txid"`
		Amount string `json:"amount"`
	}{{TxID: txid, Amount: "1"}}}); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 20; i++ {
		e.Clock.Advance(20 * time.Minute)
		e.RefreshPrices()
		e.Poll("tron")
	}
	if state(t, e, v.Ref) == "fulfilled" {
		t.Fatal("credited while the lists disagree")
	}
	var disputed int
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM review_items WHERE kind = 'disputed' AND state = 'open'`).Scan(&disputed)
	if disputed != 1 {
		t.Fatalf("disputed reviews %d", disputed)
	}
	if err := e.Chain.SetEndpoint("tron", "b", chain.EndpointRequest{Mode: "ok"}); err != nil {
		t.Fatal(err)
	}
	e.Clock.Advance(31 * time.Minute)
	e.RefreshPrices()
	e.Poll("tron")
	if state(t, e, v.Ref) != "fulfilled" {
		t.Fatal("agreement did not credit")
	}
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM review_items WHERE kind = 'disputed' AND state = 'open'`).Scan(&disputed)
	if disputed != 0 {
		t.Fatal("the disputed item must close itself after agreement")
	}
	clean(t, e)
}

func TestPreFinalReorgOrphansAndReopens(t *testing.T) {
	for _, network := range []string{"ethereum", "bitcoin", "solana"} {
		t.Run(network, func(t *testing.T) {
			e := testenv.New(t)
			e.SetupNetworks(network)
			_ = e.Chain.SetFinality(network, 5)
			asset := map[string]string{"ethereum": "USDC", "bitcoin": "BTC", "solana": "SOL"}[network]
			_, v := order(t, e, network, asset)
			txid := pay(t, e, network, v, v.Invoices[0].Address)
			e.Poll(network)
			if st, _ := transfer(t, e, txid); st != "seen" {
				t.Fatalf("seen: %s", st)
			}
			if err := e.Chain.Reorg(network, 1, []string{txid}, nil); err != nil {
				t.Fatal(err)
			}
			e.Poll(network)
			e.Clock.Advance(11 * time.Minute)
			e.RefreshPrices()
			e.Poll(network)
			e.Poll(network)
			if st, _ := transfer(t, e, txid); st != "orphaned" {
				t.Fatalf("after the reorg: %s", st)
			}
			ov, _ := e.Svc.OrderByRef(ctx, v.Ref, nil, true)
			if ov.Invoices[0].State != "open" || ov.State != "open" {
				t.Fatalf("invoice %s order %s", ov.Invoices[0].State, ov.State)
			}
			clean(t, e)
		})
	}
}

func TestReorgDeeperThanWindowTakesWatcherDown(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("bitcoin")
	_, v := order(t, e, "bitcoin", "BTC")
	pay(t, e, "bitcoin", v, v.Invoices[0].Address)
	e.Poll("bitcoin")
	_ = e.Chain.Mine("bitcoin", 14)
	e.Poll("bitcoin")
	if err := e.Chain.Reorg("bitcoin", 15, nil, nil); err != nil {
		t.Fatal(err)
	}
	e.Poll("bitcoin")
	if st := e.Watchers["bitcoin"].State(); st != "down" {
		t.Fatalf("watcher %s", st)
	}
}

func TestPostFinalDisappearanceReverses(t *testing.T) {
	for _, network := range []string{"ethereum", "tron", "bitcoin"} {
		t.Run(network, func(t *testing.T) {
			e := testenv.New(t)
			e.SetupNetworks(network)
			asset := map[string]string{"ethereum": "USDT", "tron": "USDT", "bitcoin": "BTC"}[network]
			u, v := order(t, e, network, asset)
			txid := pay(t, e, network, v, v.Invoices[0].Address)
			_ = e.Chain.Mine(network, 3)
			e.Poll(network)
			if state(t, e, v.Ref) != "fulfilled" {
				t.Fatal("not fulfilled")
			}
			for _, ep := range []string{"a", "b"} {
				if err := e.Chain.SetEndpoint(network, ep, chain.EndpointRequest{Mode: "ok", Hide: []string{txid}}); err != nil {
					t.Fatal(err)
				}
			}
			e.Clock.Advance(16 * time.Minute)
			e.RefreshPrices()
			e.Poll(network)
			if st, _ := transfer(t, e, txid); st != "reversed" {
				t.Fatalf("transfer %s", st)
			}
			if state(t, e, v.Ref) != "reversed" {
				t.Fatal("order not reversed")
			}
			a, _ := e.Svc.Account(ctx, u)
			if a.Rank != nil {
				t.Fatal("rank kept after reversal")
			}
			var reviews int
			_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM review_items WHERE kind = 'post_final_reorg' AND state = 'open'`).Scan(&reviews)
			if reviews != 1 {
				t.Fatalf("post_final_reorg reviews %d", reviews)
			}
			clean(t, e)
		})
	}
}

func TestEVMNativeDetection(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("ethereum")
	addr := testenv.EVMAddr
	_, v := order(t, e, "ethereum", "ETH")
	for i := 0; i < 3; i++ {
		if _, err := e.Chain.AddTransfer("ethereum", chain.TransferRequest{To: addr, Asset: "ETH", Amount: "1000000000000000"}); err != nil {
			t.Fatal(err)
		}
		_ = e.Chain.Mine("ethereum", 3)
	}
	internal, err := e.Chain.AddTransfer("ethereum", chain.TransferRequest{To: addr, Asset: "ETH", Amount: "2000000000000000", Internal: true})
	if err != nil {
		t.Fatal(err)
	}
	paid := pay(t, e, "ethereum", v, addr)
	e.Poll("ethereum")
	var natives, unattributed int
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FILTER (WHERE position = 'tx:0'), count(*) FILTER (WHERE position = 'blk:0')
        FROM transfers WHERE network = 'ethereum'`).Scan(&natives, &unattributed)
	if natives != 4 || unattributed != 1 {
		t.Fatalf("several transfers in one poll: %d native, %d unattributed", natives, unattributed)
	}
	_ = e.Chain.Mine("ethereum", 2)
	e.Poll("ethereum")
	if state(t, e, v.Ref) != "fulfilled" {
		t.Fatal("native payment by exact amount")
	}
	var kind string
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT r.kind FROM review_items r JOIN transfers t ON t.id = r.transfer_id WHERE t.position = 'blk:0'`).Scan(&kind)
	if kind != "unattributed" || internal.TxID == paid {
		t.Fatalf("internal transfer review %q", kind)
	}
	from := addr
	if _, err := e.Chain.AddTransfer("ethereum", chain.TransferRequest{To: "0x0000000000000000000000000000000000000001", Asset: "ETH",
		Amount: "1", From: &from}); err != nil {
		t.Fatal(err)
	}
	_, v2 := order(t, e, "ethereum", "ETH")
	pay(t, e, "ethereum", v2, addr)
	_ = e.Chain.Mine("ethereum", 2)
	e.Poll("ethereum")
	if state(t, e, v2.Ref) != "fulfilled" {
		t.Fatal("nonce-change path missed the payment")
	}
	_ = e.Chain.Mine("ethereum", 300)
	_, v3 := order(t, e, "ethereum", "ETH")
	pay(t, e, "ethereum", v3, addr)
	for i := 0; i < 5 && state(t, e, v3.Ref) != "fulfilled"; i++ {
		_ = e.Chain.Mine("ethereum", 1)
		e.RefreshPrices()
		e.Poll("ethereum")
	}
	if state(t, e, v3.Ref) != "fulfilled" {
		var le *string
		var cur string
		_ = e.DB.Runtime.QueryRow(ctx, `SELECT last_error FROM watcher_state WHERE network = 'ethereum'`).Scan(&le)
		_ = e.DB.Runtime.QueryRow(ctx, `SELECT position || ' ' || state::text FROM chain_cursors WHERE network = 'ethereum' AND stream LIKE 'native:%'`).Scan(&cur)
		t.Fatalf("catch-up beyond 120 blocks: %v %s head %d", le, cur, e.Chain.Head("ethereum"))
	}
	clean(t, e)
}

func TestUTXOProofsRefuseTampering(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("bitcoin")
	_, v := order(t, e, "bitcoin", "BTC")
	txid := pay(t, e, "bitcoin", v, v.Invoices[0].Address)
	altered := new(big.Int)
	altered.SetString(v.Invoices[0].Amount, 10)
	altered.Add(altered, big.NewInt(1))
	alter := []struct {
		TxID   string `json:"txid"`
		Amount string `json:"amount"`
	}{{TxID: txid, Amount: altered.String()}}
	for _, ep := range []string{"a", "b"} {
		_ = e.Chain.SetEndpoint("bitcoin", ep, chain.EndpointRequest{Mode: "ok", Alter: alter})
	}
	e.Poll("bitcoin")
	_ = e.Chain.Mine("bitcoin", 3)
	e.Poll("bitcoin")
	if state(t, e, v.Ref) == "fulfilled" {
		t.Fatal("an amount the raw transaction does not carry was credited")
	}
	nw, _ := registry.NetworkByCode("bitcoin")
	strict := utxo.New(nw, e.Cfg.Registry, e.Watchers["bitcoin"].Chain.Lists(), config.ProductionMinBits["bitcoin"])
	if err := utxo.CheckHeader(make([]byte, 80), "00", nil, 0x207fffff); err == nil {
		t.Fatal("bad header accepted")
	}
	e.Watchers["bitcoin"].Chain = strict
	for _, ep := range []string{"a", "b"} {
		_ = e.Chain.SetEndpoint("bitcoin", ep, chain.EndpointRequest{Mode: "ok"})
	}
	e.Clock.Advance(time.Hour)
	e.RefreshPrices()
	e.Poll("bitcoin")
	if state(t, e, v.Ref) == "fulfilled" {
		t.Fatal("headers below the production floor were accepted")
	}
}

func TestChainResetNeedsRescan(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("ethereum")
	_ = e.Chain.Mine("ethereum", 200)
	e.Poll("ethereum")
	e.Chain.Reset()
	e.Poll("ethereum")
	if st := e.Watchers["ethereum"].State(); st != "down" {
		t.Fatalf("a chain that moved backwards beyond the window: %s", st)
	}
	if err := e.Watchers["ethereum"].Rescan(ctx, 1, "fake reset", audit.Operator("qa")); err != nil {
		t.Fatal(err)
	}
	e.Poll("ethereum")
	if st := e.Watchers["ethereum"].State(); st != "ok" {
		t.Fatalf("after rescan: %s", st)
	}
	_, v := order(t, e, "ethereum", "USDT")
	pay(t, e, "ethereum", v, v.Invoices[0].Address)
	_ = e.Chain.Mine("ethereum", 2)
	e.Poll("ethereum")
	if state(t, e, v.Ref) != "fulfilled" {
		t.Fatal("payment after rescan")
	}
}

func TestWatcherStateNamesEndpointListsAndNeverReportsNegativeFinality(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("litecoin")
	_ = e.Chain.SetEndpoint("litecoin", "b", chain.EndpointRequest{Mode: "error"})
	e.Poll("litecoin")
	ws, err := e.Svc.Watchers(ctx)
	if err != nil || len(ws) != 1 {
		t.Fatalf("watchers %+v %v", ws, err)
	}
	w := ws[0]
	if w.Finalized == nil || *w.Finalized != 0 || w.Head == nil || *w.Head < 1 {
		t.Fatalf("a young chain reported head %v finalized %v", w.Head, w.Finalized)
	}
	names := map[string]string{}
	for _, ep := range w.Endpoints {
		names[ep.Name] = ep.State
	}
	if len(names) != 2 || names["a"] != "ok" || (names["b"] != "down" && names["b"] != "benched") {
		t.Fatalf("endpoints %+v", w.Endpoints)
	}
}
