package scenarios_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/httpapi"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/metrics"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/sign"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

func key(n byte) []byte {
	b := make([]byte, 32)
	for i := range b {
		b[i] = n + byte(i)
	}
	return b
}

type actor struct {
	keyID string
	actor string
	name  string
	key   []byte
	id    string
}

type world struct {
	t        *testing.T
	e        *testenv.Env
	networks []string
	srv      *httptest.Server
	mu       sync.Mutex
	h        http.Handler
	admin    actor
	bot      actor
	users    int
}

func newWorld(t *testing.T, networks ...string) *world {
	t.Helper()
	w := &world{t: t, e: testenv.New(t), bot: actor{keyID: "tgbot-1", actor: "service:tgbot", name: "-", key: key(0x30)}}
	w.admin = w.webActor("qa_admin", "admin")
	w.srv = httptest.NewServer(http.HandlerFunc(func(rw http.ResponseWriter, r *http.Request) {
		w.mu.Lock()
		h := w.h
		w.mu.Unlock()
		h.ServeHTTP(rw, r)
	}))
	t.Cleanup(w.srv.Close)
	w.mount()
	w.networks = networks
	if len(networks) > 0 {
		w.e.SetupNetworks(networks...)
		for _, n := range networks {
			if err := w.e.Chain.SetFinality(n, 2); err != nil {
				t.Fatal(err)
			}
			for _, blocks := range []int{10, 2} {
				if err := w.e.Chain.Mine(n, blocks); err != nil {
					t.Fatal(err)
				}
				w.e.Poll(n)
			}
		}
	}
	return w
}

func (w *world) mount() {
	s := &httpapi.Server{Cfg: w.e.Cfg, Svc: w.e.Svc, Pool: w.e.DB.Runtime, Clock: w.e.Clock, Log: w.e.Log, Metrics: metrics.New(),
		Invariants: &invariants.Runner{Pool: w.e.DB.Runtime, Clock: w.e.Clock, Keys: w.e.Keys}, Watchers: w.e.Watchers}
	w.mu.Lock()
	w.h = s.Handler()
	w.mu.Unlock()
}

func (w *world) restart() {
	w.e.Boot()
	w.mount()
	w.e.RefreshPrices()
}

func (w *world) webActor(name, role string) actor {
	id := ids.UUIDv7(time.Now())
	return actor{keyID: "web-1", actor: "user:" + id + ":" + role, name: name, key: key(0x10), id: id}
}

func (w *world) adminAudit() audit.Actor {
	return audit.Actor{Type: "admin", ID: w.admin.id, Name: w.admin.name}
}

func (w *world) user() actor {
	w.users++
	return w.webActor("buyer_"+strconv.Itoa(w.users), "user")
}

type reply struct {
	status int
	body   []byte
}

func (r reply) code() string {
	var env struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	_ = json.Unmarshal(r.body, &env)
	return env.Error.Code
}

func (w *world) call(a actor, method, path string, body any) reply {
	w.t.Helper()
	raw := []byte{}
	if body != nil {
		var err error
		if raw, err = json.Marshal(body); err != nil {
			w.t.Fatal(err)
		}
	} else if method == http.MethodPost {
		raw = []byte("{}")
	}
	path = "/internal/v1" + path
	ts := strconv.FormatInt(time.Now().Unix(), 10)
	nonce := ids.Nonce()
	canonical, err := sign.Canonical(sign.Request{Prefix: sign.PrefixPay, Method: method, Path: path, Timestamp: ts, Nonce: nonce,
		KeyID: a.keyID, Actor: a.actor, ActorName: a.name, ClientIP: "-", Body: raw})
	if err != nil {
		w.t.Fatal(err)
	}
	req, _ := http.NewRequest(method, w.srv.URL+path, bytes.NewReader(raw))
	for k, v := range map[string]string{"X-Doxland-Key-Id": a.keyID, "X-Doxland-Timestamp": ts, "X-Doxland-Nonce": nonce,
		"X-Doxland-Actor": a.actor, "X-Doxland-Actor-Name": a.name, "X-Doxland-Client-Ip": "-",
		"X-Doxland-Signature": sign.Sign(a.key, canonical), "Content-Type": "application/json"} {
		req.Header.Set(k, v)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		w.t.Fatal(err)
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	return reply{status: resp.StatusCode, body: data}
}

func (w *world) ok(a actor, method, path string, body any, out any) reply {
	w.t.Helper()
	r := w.call(a, method, path, body)
	if r.status < 200 || r.status > 299 {
		w.t.Fatalf("%s %s: %d %s", method, path, r.status, r.body)
	}
	if out != nil {
		if err := json.Unmarshal(r.body, out); err != nil {
			w.t.Fatalf("%s %s: %v", method, path, err)
		}
	}
	return r
}

type invoiceJSON struct {
	Seq          int     `json:"seq"`
	Network      string  `json:"network"`
	Asset        string  `json:"asset"`
	Address      string  `json:"address"`
	Amount       string  `json:"amount"`
	DueCents     int64   `json:"due_cents"`
	TonComment   *string `json:"ton_comment"`
	SolReference *string `json:"sol_reference"`
	State        string  `json:"state"`
}

type orderJSON struct {
	ID            string        `json:"id"`
	Ref           string        `json:"ref"`
	Currency      string        `json:"currency"`
	Price         int64         `json:"price"`
	CreditApplied int64         `json:"credit_applied_cents"`
	Funded        int64         `json:"funded"`
	Due           int64         `json:"due"`
	State         string        `json:"state"`
	Invoices      []invoiceJSON `json:"invoices"`
	Stars         *struct {
		LinkState string `json:"link_state"`
	} `json:"stars"`
	Review *struct {
		Kind  string `json:"kind"`
		State string `json:"state"`
	} `json:"review"`
	Actions struct {
		Remainder bool `json:"remainder"`
	} `json:"actions"`
}

func (o orderJSON) last() invoiceJSON { return o.Invoices[len(o.Invoices)-1] }

func idemKey() string { return "scn-" + ids.OrderRef() + ids.OrderRef() }

func orderBody(product, method string, network, asset any, useCredit bool) map[string]any {
	return map[string]any{"product": product, "method": method, "network": network, "asset": asset, "use_credit": useCredit,
		"idempotency_key": idemKey(), "origin": "site", "locale": "en"}
}

func (w *world) create(u actor, body map[string]any) (orderJSON, reply) {
	w.t.Helper()
	r := w.call(u, http.MethodPost, "/orders", body)
	var out struct {
		Order orderJSON `json:"order"`
	}
	if r.status == http.StatusCreated || r.status == http.StatusOK {
		if err := json.Unmarshal(r.body, &out); err != nil {
			w.t.Fatal(err)
		}
	}
	return out.Order, r
}

func (w *world) buy(u actor, product, network, asset string) orderJSON {
	w.t.Helper()
	o, r := w.create(u, orderBody(product, "crypto", network, asset, false))
	if r.status != http.StatusCreated {
		w.t.Fatalf("order %s %s.%s: %d %s", product, network, asset, r.status, r.body)
	}
	return o
}

func (w *world) order(u actor, ref string) orderJSON {
	w.t.Helper()
	var out struct {
		Order orderJSON `json:"order"`
	}
	w.ok(u, http.MethodGet, "/orders/"+ref, nil, &out)
	return out.Order
}

func (w *world) orderID(ref string) string {
	w.t.Helper()
	var id string
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT id FROM orders WHERE ref = $1`, ref).Scan(&id); err != nil {
		w.t.Fatal(err)
	}
	return id
}

func (w *world) account(u actor) (string, int64) {
	w.t.Helper()
	var out struct {
		Rank        *string `json:"rank"`
		CreditCents int64   `json:"credit_cents"`
	}
	w.ok(u, http.MethodGet, "/account", nil, &out)
	if out.Rank == nil {
		return "none", out.CreditCents
	}
	return *out.Rank, out.CreditCents
}

func (w *world) expectAccount(u actor, rank string, credit int64) {
	w.t.Helper()
	r, c := w.account(u)
	if r != rank || c != credit {
		w.t.Fatalf("%s: rank %s credit %d, want %s and %d", u.name, r, c, rank, credit)
	}
}

func (w *world) expectOrder(u actor, ref, state string) orderJSON {
	w.t.Helper()
	o := w.order(u, ref)
	if o.State != state {
		w.t.Fatalf("order %s is %s, want %s (invoices %+v)", ref, o.State, state, o.Invoices)
	}
	return o
}

func rawTo(network string, inv invoiceJSON) string {
	if network == "ton" {
		return testenv.TONAddr()
	}
	return inv.Address
}

type payOpt struct {
	asset     string
	memo      *string
	reference *string
	mempool   bool
	noKey     bool
}

func (w *world) pay(inv invoiceJSON, amount string, opt payOpt) string {
	w.t.Helper()
	req := chain.TransferRequest{To: rawTo(inv.Network, inv), Asset: inv.Asset, Amount: amount, Memo: inv.TonComment,
		Reference: inv.SolReference, Mempool: opt.mempool}
	if opt.asset != "" {
		req.Asset = opt.asset
	}
	if opt.memo != nil {
		req.Memo = opt.memo
	}
	if opt.reference != nil {
		req.Reference = opt.reference
	}
	if opt.noKey {
		req.Memo, req.Reference = nil, nil
	}
	tr, err := w.e.Chain.AddTransfer(inv.Network, req)
	if err != nil {
		w.t.Fatalf("transfer on %s: %v", inv.Network, err)
	}
	return tr.TxID
}

func (w *world) payTo(network, to, asset, amount string) string {
	w.t.Helper()
	tr, err := w.e.Chain.AddTransfer(network, chain.TransferRequest{To: to, Asset: asset, Amount: amount})
	if err != nil {
		w.t.Fatalf("transfer on %s: %v", network, err)
	}
	return tr.TxID
}

func settleDepth(network string) int {
	nw, _ := registry.NetworkByCode(network)
	return int(max(nw.Confirmations, nw.MinDepth)) + 4
}

func (w *world) settle(networks ...string) {
	w.t.Helper()
	for _, n := range networks {
		if err := w.e.Chain.Mine(n, settleDepth(n)); err != nil {
			w.t.Fatal(err)
		}
	}
	w.e.Poll(networks...)
}

func (w *world) advance(d time.Duration) {
	w.t.Helper()
	w.e.Clock.Advance(d)
	w.e.RefreshPrices()
}

func (w *world) sweep() {
	w.t.Helper()
	w.e.Poll(w.networks...)
	if err := w.e.Svc.Sweep(ctx); err != nil {
		w.t.Fatal(err)
	}
}

func (w *world) transfer(txid string) (state, match string, value *int64) {
	w.t.Helper()
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT state, match, value_cents FROM transfers WHERE txid = $1 ORDER BY first_seen_at LIMIT 1`,
		txid).Scan(&state, &match, &value); err != nil {
		w.t.Fatalf("transfer %s: %v", txid, err)
	}
	return state, match, value
}

func (w *world) recorded(txid string) int {
	w.t.Helper()
	var n int
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM transfers WHERE txid = $1`, txid).Scan(&n); err != nil {
		w.t.Fatal(err)
	}
	return n
}

type reviewJSON struct {
	ID          string `json:"id"`
	Kind        string `json:"kind"`
	State       string `json:"state"`
	Suggestions []struct {
		OrderRef string `json:"order_ref"`
	} `json:"suggestions"`
}

func (w *world) reviewFor(txid string) reviewJSON {
	w.t.Helper()
	var id string
	err := w.e.DB.Runtime.QueryRow(ctx, `SELECT r.id FROM review_items r JOIN transfers t ON t.id = r.transfer_id
        WHERE t.txid = $1 ORDER BY r.created_at DESC, r.id DESC LIMIT 1`, txid).Scan(&id)
	if err != nil {
		w.t.Fatalf("no review item for %s: %v", txid, err)
	}
	return w.review(id)
}

func (w *world) reviewOfOrder(ref, kind string) reviewJSON {
	w.t.Helper()
	var id string
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT r.id FROM review_items r JOIN orders o ON o.id = r.order_id
        WHERE o.ref = $1 AND r.kind = $2 ORDER BY r.created_at DESC LIMIT 1`, ref, kind).Scan(&id); err != nil {
		w.t.Fatalf("no %s review for %s: %v", kind, ref, err)
	}
	return w.review(id)
}

func (w *world) review(id string) reviewJSON {
	w.t.Helper()
	var out struct {
		Item reviewJSON `json:"item"`
	}
	w.ok(w.admin, http.MethodGet, "/admin/review/"+id, nil, &out)
	return out.Item
}

func (w *world) resolve(item reviewJSON, body map[string]any) reply {
	w.t.Helper()
	full := map[string]any{"action": nil, "order_ref": nil, "user_id": nil, "value_cents": nil, "refund": nil, "reason": "scenario"}
	for k, v := range body {
		full[k] = v
	}
	return w.call(w.admin, http.MethodPost, "/admin/review/"+item.ID+"/resolve", full)
}

func (w *world) mustResolve(item reviewJSON, body map[string]any) {
	w.t.Helper()
	if r := w.resolve(item, body); r.status != http.StatusOK {
		w.t.Fatalf("resolve %s %v: %d %s", item.Kind, body["action"], r.status, r.body)
	}
}

type quote struct {
	rate     *big.Int
	spread   int64
	decimals int
	amount   *big.Int
	due      int64
}

func (w *world) quote(ref string, seq int) quote {
	w.t.Helper()
	var q quote
	var rate int64
	var amount string
	var asset, network string
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT q.rate_e8, q.spread_bps, i.amount_atomic::text, i.due_cents, i.network, i.asset
        FROM invoices i JOIN quotes q ON q.id = i.quote_id JOIN orders o ON o.id = i.order_id WHERE o.ref = $1 AND i.seq = $2`,
		ref, seq).Scan(&rate, &q.spread, &amount, &q.due, &network, &asset); err != nil {
		w.t.Fatal(err)
	}
	a, _ := w.e.Cfg.Registry.Pair(network, asset)
	q.rate, q.decimals = big.NewInt(rate), a.Decimals
	q.amount, _ = new(big.Int).SetString(amount, 10)
	return q
}

func (q quote) effective() *big.Int {
	r := new(big.Int).Mul(q.rate, big.NewInt(10000-q.spread))
	return r.Quo(r, big.NewInt(10000))
}

func valueAt(a *big.Int, decimals int, rate *big.Int) int64 {
	v := new(big.Int).Mul(a, rate)
	return v.Quo(v, new(big.Int).Exp(big.NewInt(10), big.NewInt(int64(decimals+6)), nil)).Int64()
}

func (q quote) value(a *big.Int) int64 {
	switch a.Cmp(q.amount) {
	case 0:
		return q.due
	case 1:
		return q.due + valueAt(new(big.Int).Sub(a, q.amount), q.decimals, q.effective())
	}
	return valueAt(a, q.decimals, q.effective())
}

func scale(amount string, num, den int64) string {
	v, _ := new(big.Int).SetString(amount, 10)
	v.Mul(v, big.NewInt(num))
	return v.Quo(v, big.NewInt(den)).String()
}

func plus(amount string, delta int64) string {
	v, _ := new(big.Int).SetString(amount, 10)
	return v.Add(v, big.NewInt(delta)).String()
}

func units(s string) *big.Int {
	v, _ := new(big.Int).SetString(s, 10)
	return v
}

func (w *world) balance(code string) int64 {
	w.t.Helper()
	var b int64
	err := w.e.DB.Runtime.QueryRow(ctx, `SELECT COALESCE((SELECT b.balance FROM ledger_balances b JOIN ledger_accounts a ON a.id = b.account_id
        WHERE a.code = $1), 0)`, code).Scan(&b)
	if err != nil {
		w.t.Fatal(err)
	}
	return b
}

func (w *world) count(sql string, args ...any) int {
	w.t.Helper()
	var n int
	if err := w.e.DB.Runtime.QueryRow(ctx, sql, args...).Scan(&n); err != nil {
		w.t.Fatalf("%s: %v", sql, err)
	}
	return n
}

func (w *world) check() {
	w.t.Helper()
	r := &invariants.Runner{Pool: w.e.DB.Runtime, Clock: w.e.Clock, Keys: w.e.Keys}
	res, err := r.Run(ctx, audit.System)
	if err != nil {
		w.t.Fatalf("invariant checker: %v", err)
	}
	if !res.OK {
		w.t.Fatalf("invariant violations: %+v", res.Violations)
	}
	rows, err := w.e.DB.Runtime.Query(ctx, `SELECT 'entries ' || currency, sum(amount)::text FROM ledger_entries GROUP BY currency
        UNION ALL SELECT 'balances ' || currency, sum(balance)::text FROM ledger_balances GROUP BY currency`)
	if err != nil {
		w.t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var what, sum string
		if err := rows.Scan(&what, &sum); err != nil {
			w.t.Fatal(err)
		}
		if sum != "0" {
			w.t.Fatalf("ledger %s sums to %s", what, sum)
		}
	}
	for _, q := range []struct{ name, sql string }{
		{"payment per transfer", `SELECT count(*) FROM (SELECT transfer_id FROM ledger_txns WHERE kind = 'payment.crypto'
            GROUP BY transfer_id HAVING count(*) > 1) x`},
		{"payment per charge", `SELECT count(*) FROM (SELECT stars_payment_id FROM ledger_txns WHERE kind = 'payment.stars'
            GROUP BY stars_payment_id HAVING count(*) > 1) x`},
		{"grant per order", `SELECT count(*) FROM (SELECT order_id FROM rank_grants WHERE order_id IS NOT NULL GROUP BY order_id
            HAVING count(*) > 1) x`},
		{"credit below zero", `SELECT count(*) FROM ledger_balances b JOIN ledger_accounts a ON a.id = b.account_id
            WHERE a.kind = 'credit' AND b.balance > 0`},
		{"open order with money owed", `SELECT count(*) FROM ledger_balances b JOIN ledger_accounts a ON a.id = b.account_id
            JOIN orders o ON o.id = a.order_id WHERE b.balance > 0`},
	} {
		if n := w.count(q.sql); n != 0 {
			w.t.Fatalf("%s: %d violations", q.name, n)
		}
	}
}

func (w *world) fault(table string) func() {
	w.t.Helper()
	name := "scn_fault_" + table
	stmts := []string{
		`CREATE OR REPLACE FUNCTION scn_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected fault'; END $$`,
		fmt.Sprintf(`CREATE TRIGGER %s BEFORE INSERT OR UPDATE ON %s FOR EACH ROW EXECUTE FUNCTION scn_fault()`, name, table),
	}
	for _, s := range stmts {
		if _, err := w.e.DB.Owner.Exec(ctx, s); err != nil {
			w.t.Fatalf("fault %s: %v", table, err)
		}
	}
	return func() {
		if _, err := w.e.DB.Owner.Exec(ctx, fmt.Sprintf(`DROP TRIGGER %s ON %s`, name, table)); err != nil {
			w.t.Fatalf("clear fault %s: %v", table, err)
		}
	}
}

func (w *world) ledgerKinds(orderRef string) []string {
	w.t.Helper()
	rows, err := w.e.DB.Runtime.Query(ctx, `SELECT t.kind FROM ledger_txns t JOIN orders o ON o.id = t.order_id WHERE o.ref = $1 ORDER BY t.id`, orderRef)
	if err != nil {
		w.t.Fatal(err)
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var k string
		_ = rows.Scan(&k)
		out = append(out, k)
	}
	return out
}

func kinds(list ...string) string { return strings.Join(list, ",") }
