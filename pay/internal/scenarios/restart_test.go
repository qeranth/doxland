package scenarios_test

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"

	"doxland/pay/internal/testenv"
	"doxland/pay/internal/watcher"
)

var crashFamilies = []family{
	{"ethereum", "USDC", "", "amount"},
	{"base", "ETH", "", "amount"},
	{"tron", "USDT", "", "amount"},
	{"tron", "TRX", "", "amount"},
	{"solana", "SOL", "", "reference"},
	{"solana", "USDT", "", "reference"},
	{"ton", "TON", "", "comment"},
	{"ton", "USDT", "", "comment"},
	{"bitcoin", "BTC", "", "address"},
}

func TestCrashAfterScanBeforeRecordLosesNoPayment(t *testing.T) {
	for _, f := range crashFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			clear := w.fault("transfers")
			w.e.Poll(f.network)
			clear()
			if n := w.recorded(txid); n != 0 {
				t.Fatalf("recorded %d times during the fault", n)
			}
			w.restart()
			w.settle(f.network)
			w.settle(f.network)
			if w.recorded(txid) != 1 {
				t.Fatal("the payment seen before the crash was never recorded")
			}
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			w.check()
		})
	}
}

func TestCrashInsideMoneyTransactionsCommitsOnce(t *testing.T) {
	for _, table := range []string{"ledger_entries", "rank_grants", "entitlements", "outbox", "audit"} {
		t.Run(table, func(t *testing.T) {
			w := newWorld(t, "tron")
			u := w.user()
			o := w.buy(u, "rich", "tron", "USDT")
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.Poll("tron")
			if st, m, _ := w.transfer(txid); st != "seen" || m != "matched" {
				t.Fatalf("before the crash %s %s", st, m)
			}
			clear := w.fault(table)
			w.settle("tron")
			clear()
			if st, _, _ := w.transfer(txid); st != "seen" {
				t.Fatalf("a failed finalisation left the transfer %s", st)
			}
			if k := w.ledgerKinds(o.Ref); len(k) != 0 {
				t.Fatalf("a failed finalisation left ledger rows %v", k)
			}
			w.expectOrder(u, o.Ref, "open")
			w.check()
			w.restart()
			w.settle("tron")
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if got := kinds(w.ledgerKinds(o.Ref)...); got != kinds("payment.crypto", "order.fulfil") {
				t.Fatalf("ledger after the restart %s", got)
			}
			if n := w.count(`SELECT count(*) FROM outbox WHERE kind = 'rank.push'`); n != 1 {
				t.Fatalf("rank pushes %d", n)
			}
			w.check()
		})
	}
}

func TestOverlappingLeadersFinaliseOnce(t *testing.T) {
	w := newWorld(t, "polygon")
	users := make([]actor, 4)
	refs := make([]string, 4)
	for i := range users {
		users[i] = w.user()
		o := w.buy(users[i], "rich", "polygon", []string{"USDT", "USDC", "POL", "USDT"}[i])
		refs[i] = o.Ref
		w.pay(o.last(), o.last().Amount, payOpt{})
	}
	old := w.e.Watchers["polygon"]
	w.restart()
	fresh := w.e.Watchers["polygon"]
	if err := w.e.Chain.Mine("polygon", settleDepth("polygon")); err != nil {
		t.Fatal(err)
	}
	var wg sync.WaitGroup
	for _, x := range []*watcher.Watcher{old, fresh, old, fresh} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			x.Poll(ctx)
		}()
	}
	wg.Wait()
	w.settle("polygon")
	for i, u := range users {
		w.expectOrder(u, refs[i], "fulfilled")
		w.expectAccount(u, "rich", 0)
	}
	if n := w.count(`SELECT count(*) FROM transfers`); n != 4 {
		t.Fatalf("transfers %d", n)
	}
	w.check()
}

func duplicateItems(network string) func(http.ResponseWriter, *http.Request, http.Handler) {
	return func(rw http.ResponseWriter, r *http.Request, next http.Handler) {
		if !strings.HasPrefix(r.URL.Path, "/"+network+"/") {
			next.ServeHTTP(rw, r)
			return
		}
		rec := httptest.NewRecorder()
		next.ServeHTTP(rec, r)
		body := rec.Body.Bytes()
		var v any
		dec := json.NewDecoder(bytes.NewReader(body))
		dec.UseNumber()
		if rec.Code == http.StatusOK && dec.Decode(&v) == nil {
			if out, err := json.Marshal(doubleLists(v)); err == nil {
				body = out
			}
		}
		for k, vals := range rec.Header() {
			rw.Header()[k] = vals
		}
		rw.Header().Del("Content-Length")
		rw.WriteHeader(rec.Code)
		_, _ = io.Copy(rw, bytes.NewReader(body))
	}
}

var listKeys = map[string]bool{"result": true, "data": true, "transactions": true, "jetton_transfers": true}

func doubleLists(v any) any {
	switch x := v.(type) {
	case map[string]any:
		for k, e := range x {
			switch inner := e.(type) {
			case []any:
				if listKeys[k] {
					x[k] = append(inner, inner...)
				}
			case map[string]any:
				x[k] = doubleLists(inner)
			}
		}
	case []any:
		return append(x, x...)
	}
	return v
}

func TestDuplicateDeliveriesCreditOnce(t *testing.T) {
	for _, f := range []family{{"ethereum", "USDT", "", "amount"}, {"tron", "USDT", "", "amount"}, {"tron", "TRX", "", "amount"},
		{"ton", "TON", "", "comment"}, {"bitcoin", "BTC", "", "address"}} {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			txid := w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.FilterChain(duplicateItems(f.network))
			w.e.Poll(f.network)
			w.e.Poll(f.network)
			w.e.FilterChain(nil)
			w.settle(f.network)
			if n := w.recorded(txid); n != 1 {
				t.Fatalf("recorded %d rows", n)
			}
			w.expectOrder(u, o.Ref, "fulfilled")
			var height int64
			if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT block_height FROM transfers WHERE txid = $1`, txid).Scan(&height); err != nil {
				t.Fatal(err)
			}
			if err := w.e.Watchers[f.network].Rescan(ctx, max(height-1, 1), "scenario", w.adminAudit()); err != nil {
				t.Fatal(err)
			}
			w.settle(f.network)
			w.settle(f.network)
			if n := w.recorded(txid); n != 1 {
				t.Fatalf("recorded %d rows after a rescan", n)
			}
			w.expectAccount(u, "rich", 0)
			w.check()
		})
	}
}

func TestOrderCreationReplaysAnswerOneOrder(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	body := orderBody("rich", "crypto", "tron", "USDT", false)
	var wg sync.WaitGroup
	refs := make([]string, 8)
	statuses := make([]int, 8)
	for i := range refs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			o, r := w.create(u, body)
			refs[i], statuses[i] = o.Ref, r.status
		}()
	}
	wg.Wait()
	created := 0
	for i, ref := range refs {
		if ref == "" || ref != refs[0] {
			t.Fatalf("replay %d answered %q (%d)", i, ref, statuses[i])
		}
		if statuses[i] == http.StatusCreated {
			created++
		}
	}
	if created != 1 || w.count(`SELECT count(*) FROM orders`) != 1 || w.count(`SELECT count(*) FROM invoices`) != 1 {
		t.Fatalf("created %d", created)
	}
	changed := orderBody("elite", "crypto", "tron", "USDT", false)
	changed["idempotency_key"] = body["idempotency_key"]
	if _, r := w.create(u, changed); r.code() != "idempotency_key_mismatch" {
		t.Fatalf("same key, other request: %d %s", r.status, r.body)
	}
	w.check()
}

func TestCrashInsideStarsPaymentAndResolution(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	o, id := w.starsOrder(u, "rich")
	clear := w.fault("rank_grants")
	if r := w.starsPay("charge_crash", id, 1000, 61); r.status != http.StatusInternalServerError {
		t.Fatalf("payment during the fault %+v", r)
	}
	clear()
	if n := w.count(`SELECT count(*) FROM stars_payments`); n != 0 {
		t.Fatalf("a failed payment left %d rows", n)
	}
	w.check()
	w.restart()
	if r := w.starsPay("charge_crash", id, 1000, 61); r.State != "credited" || r.Duplicate {
		t.Fatalf("retried payment %+v", r)
	}
	w.expectOrder(u, o.Ref, "fulfilled")
	stray := w.payTo("tron", testenv.TronAddr(), "USDT", "12000000")
	w.settle("tron")
	item := w.reviewFor(stray)
	clear = w.fault("ledger_entries")
	if r := w.resolve(item, map[string]any{"action": "to_credit", "user_id": u.id}); r.status != http.StatusInternalServerError {
		t.Fatalf("resolution during the fault %d %s", r.status, r.body)
	}
	clear()
	w.expectAccount(u, "rich", 0)
	w.mustResolve(item, map[string]any{"action": "to_credit", "user_id": u.id})
	w.expectAccount(u, "rich", 1200)
	w.check()
}
