package scenarios_test

import (
	"encoding/json"
	"net/http"
	"sync"
	"testing"
	"time"
)

type starsResult struct {
	State     string `json:"state"`
	Duplicate bool   `json:"duplicate"`
	status    int
	code      string
}

func (w *world) starsPay(charge, orderID string, stars, payer int64) starsResult {
	w.t.Helper()
	r := w.call(w.bot, http.MethodPost, "/stars/payments", map[string]any{"charge_id": charge, "provider_charge_id": "prov_" + charge,
		"order_id": orderID, "payer_tg_id": payer, "stars": stars, "source": "update"})
	var out starsResult
	if r.status == http.StatusOK {
		if err := json.Unmarshal(r.body, &out); err != nil {
			w.t.Fatal(err)
		}
	}
	out.status, out.code = r.status, r.code()
	return out
}

func (w *world) precheck(orderID string, stars, payer int64, origin string) string {
	w.t.Helper()
	var out struct {
		OK   bool    `json:"ok"`
		Code *string `json:"code"`
	}
	w.ok(w.bot, http.MethodPost, "/stars/precheck", map[string]any{"order_id": orderID, "stars": stars, "payer_tg_id": payer,
		"origin": origin}, &out)
	if out.OK {
		return ""
	}
	return *out.Code
}

func (w *world) starsPaymentID(charge string) string {
	w.t.Helper()
	var id string
	if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT id FROM stars_payments WHERE charge_id = $1`, charge).Scan(&id); err != nil {
		w.t.Fatal(err)
	}
	return id
}

type refundJob struct {
	outbox int64
	id     string
	charge string
}

func (w *world) pendingRefunds() []refundJob {
	w.t.Helper()
	rows, err := w.e.DB.Runtime.Query(ctx, `SELECT id, payload->>'refund_id', payload->>'charge_id' FROM outbox
        WHERE kind = 'stars.refund' AND state = 'queued' ORDER BY id`)
	if err != nil {
		w.t.Fatal(err)
	}
	defer rows.Close()
	var out []refundJob
	for rows.Next() {
		var j refundJob
		if err := rows.Scan(&j.outbox, &j.id, &j.charge); err != nil {
			w.t.Fatal(err)
		}
		out = append(out, j)
	}
	return out
}

func (w *world) refundResult(j refundJob, ok bool) reply {
	w.t.Helper()
	body := map[string]any{"outcome": "refunded", "code": nil}
	if !ok {
		body = map[string]any{"outcome": "failed", "code": "charge_not_found"}
	}
	return w.call(w.bot, http.MethodPost, "/stars/refunds/"+j.id+"/result", body)
}

func (w *world) completeRefund(ok bool) {
	w.t.Helper()
	jobs := w.pendingRefunds()
	if len(jobs) == 0 {
		w.t.Fatal("no refund was queued for tgbot")
	}
	for _, j := range jobs {
		if r := w.refundResult(j, ok); r.status != http.StatusOK {
			w.t.Fatalf("refund result: %d %s", r.status, r.body)
		}
		if _, err := w.e.DB.Runtime.Exec(ctx, `UPDATE outbox SET state = 'done', done_at = $2 WHERE id = $1`, j.outbox, w.e.Clock.Now()); err != nil {
			w.t.Fatal(err)
		}
	}
}

func (w *world) starsOrder(u actor, product string) (orderJSON, string) {
	w.t.Helper()
	o, r := w.create(u, orderBody(product, "stars", nil, nil, false))
	if r.status != http.StatusCreated {
		w.t.Fatalf("stars order: %d %s", r.status, r.body)
	}
	return o, w.orderID(o.Ref)
}

func TestDuplicateSuccessfulPaymentCreditsOnce(t *testing.T) {
	w := newWorld(t)
	u := w.user()
	o, id := w.starsOrder(u, "rich")
	if o.Price != 1000 || o.Currency != "XTR" || o.Stars == nil || o.Stars.LinkState != "ready" {
		t.Fatalf("stars order %+v", o)
	}
	if code := w.precheck(id, 1000, 501, "site"); code != "" {
		t.Fatalf("precheck %s", code)
	}
	var wg sync.WaitGroup
	results := make([]starsResult, 8)
	for i := range results {
		wg.Add(1)
		go func() {
			defer wg.Done()
			results[i] = w.starsPay("charge_dup_1", id, 1000, 501)
		}()
	}
	wg.Wait()
	fresh := 0
	for _, r := range results {
		if r.status != http.StatusOK || r.State != "credited" {
			t.Fatalf("duplicate delivery %+v", r)
		}
		if !r.Duplicate {
			fresh++
		}
	}
	if fresh != 1 {
		t.Fatalf("%d deliveries were treated as new", fresh)
	}
	w.restart()
	if r := w.starsPay("charge_dup_1", id, 1000, 501); !r.Duplicate || r.State != "credited" {
		t.Fatalf("replay after a restart %+v", r)
	}
	if code := w.precheck(id, 1000, 501, "site"); code != "paid" {
		t.Fatalf("precheck after payment %s", code)
	}
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectAccount(u, "rich", 0)
	if w.balance("receipts:stars") != 1000 || w.balance("revenue:xtr:rich") != -1000 {
		t.Fatal("stars ledger")
	}
	w.check()
}

func TestSecondChargeForSameOrderIsRefunded(t *testing.T) {
	w := newWorld(t)
	u := w.user()
	o, id := w.starsOrder(u, "elite")
	if r := w.starsPay("charge_first", id, 2500, 7); r.State != "credited" {
		t.Fatalf("first %+v", r)
	}
	if r := w.starsPay("charge_second", id, 2500, 7); r.State != "auto_refund" || r.Duplicate {
		t.Fatalf("second charge %+v", r)
	}
	w.check()
	w.completeRefund(true)
	w.completeRefundsAreFinal()
	w.expectOrder(u, o.Ref, "fulfilled")
	w.expectAccount(u, "elite", 0)
	if w.balance("receipts:stars") != 5000 || w.balance("refunds:stars") != -2500 || w.balance("revenue:xtr:elite") != -2500 {
		t.Fatal("stars ledger after the automatic refund")
	}
	w.check()
}

func (w *world) completeRefundsAreFinal() {
	w.t.Helper()
	if n := w.count(`SELECT count(*) FROM stars_refunds WHERE state <> 'done'`); n != 0 {
		w.t.Fatalf("%d refunds not done", n)
	}
}

func TestWrongAmountExpiredAndFrozenStarsPaymentsAreRefunded(t *testing.T) {
	w := newWorld(t)
	u, late, frozen := w.user(), w.user(), w.user()
	_, id := w.starsOrder(u, "rich")
	if code := w.precheck(id, 999, 3, "site"); code != "not_available" {
		t.Fatalf("precheck with the wrong amount %s", code)
	}
	if code := w.precheck(id, 1000, 3, "bot"); code != "not_available" {
		t.Fatalf("precheck with the wrong origin %s", code)
	}
	if r := w.starsPay("charge_wrong", id, 999, 3); r.State != "auto_refund" {
		t.Fatalf("wrong amount %+v", r)
	}
	ol, lid := w.starsOrder(late, "rich")
	w.advance(61 * time.Minute)
	w.sweep()
	w.expectOrder(late, ol.Ref, "expired")
	if code := w.precheck(lid, 1000, 4, "site"); code != "expired" {
		t.Fatalf("precheck after expiry %s", code)
	}
	if r := w.starsPay("charge_late", lid, 1000, 4); r.State != "auto_refund" {
		t.Fatalf("late %+v", r)
	}
	_, fid := w.starsOrder(frozen, "rich")
	if r := w.call(w.admin, http.MethodPost, "/accounts/"+frozen.id+"/freeze", map[string]any{"reason": "ban"}); r.status != http.StatusOK {
		t.Fatal(r.status)
	}
	if r := w.starsPay("charge_frozen", fid, 1000, 5); r.State != "auto_refund" {
		t.Fatalf("frozen %+v", r)
	}
	w.check()
	w.completeRefund(true)
	w.completeRefundsAreFinal()
	w.expectAccount(u, "none", 0)
	w.expectAccount(late, "none", 0)
	if w.balance("receipts:stars") != 2999 || w.balance("refunds:stars") != -2999 {
		t.Fatal("automatic refunds must return every star")
	}
	w.check()
}

func TestAdminStarsRefundFailRetryAndReplay(t *testing.T) {
	w := newWorld(t)
	u := w.user()
	o, id := w.starsOrder(u, "rich")
	w.starsPay("charge_refund_1", id, 1000, 11)
	payment := w.starsPaymentID("charge_refund_1")
	refund := func() reply {
		return w.call(w.admin, http.MethodPost, "/admin/stars/"+payment+"/refund", map[string]any{"reason": "customer asked"})
	}
	if r := refund(); r.status != http.StatusAccepted {
		t.Fatalf("refund request %d %s", r.status, r.body)
	}
	if r := refund(); r.status != http.StatusConflict {
		t.Fatalf("second request while pending %d", r.status)
	}
	w.completeRefund(false)
	w.expectAccount(u, "rich", 0)
	w.check()
	if r := refund(); r.status != http.StatusAccepted {
		t.Fatalf("retry %d %s", r.status, r.body)
	}
	jobs := w.pendingRefunds()
	if len(jobs) != 1 {
		t.Fatalf("queued refunds %d", len(jobs))
	}
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if r := w.refundResult(jobs[0], true); r.status != http.StatusOK {
				t.Errorf("result %d %s", r.status, r.body)
			}
		}()
	}
	wg.Wait()
	w.expectOrder(u, o.Ref, "refunded")
	w.expectAccount(u, "none", 0)
	if n := w.count(`SELECT count(*) FROM ledger_txns WHERE kind = 'refund.stars'`); n != 1 {
		t.Fatalf("refund postings %d", n)
	}
	var known struct {
		Known bool `json:"known"`
	}
	w.ok(w.bot, http.MethodPost, "/stars/refunded", map[string]any{"charge_id": "charge_refund_1"}, &known)
	if !known.Known || w.count(`SELECT count(*) FROM ledger_txns WHERE kind = 'refund.stars'`) != 1 {
		t.Fatal("external refund notice after our own refund")
	}
	w.ok(w.bot, http.MethodPost, "/stars/refunded", map[string]any{"charge_id": "charge_never_seen"}, &known)
	if known.Known {
		t.Fatal("unknown charge")
	}
	if w.balance("revenue:xtr:rich") != 0 || w.balance("refunds:stars") != -1000 {
		t.Fatal("stars ledger after the refund")
	}
	w.check()
}

func TestExternalRefundRevokesAndKeepsLIFO(t *testing.T) {
	w := newWorld(t, "tron")
	u := w.user()
	_, base := w.starsOrder(u, "rich")
	w.starsPay("charge_base", base, 1000, 21)
	up, upID := w.starsOrder(u, "upgrade")
	if up.Price != 1500 {
		t.Fatalf("upgrade %d", up.Price)
	}
	w.starsPay("charge_up", upID, 1500, 21)
	w.expectAccount(u, "elite", 0)
	basePayment := w.starsPaymentID("charge_base")
	if r := w.call(w.admin, http.MethodPost, "/admin/stars/"+basePayment+"/refund", map[string]any{"reason": "x"}); r.code() != "refund_order_not_latest" {
		t.Fatalf("refund of the base before the upgrade: %d %s", r.status, r.body)
	}
	var known struct {
		Known bool `json:"known"`
	}
	w.ok(w.bot, http.MethodPost, "/stars/refunded", map[string]any{"charge_id": "charge_up"}, &known)
	w.expectAccount(u, "rich", 0)
	if r := w.call(w.admin, http.MethodPost, "/admin/stars/"+basePayment+"/refund", map[string]any{"reason": "x"}); r.status != http.StatusAccepted {
		t.Fatalf("refund of the base after the upgrade refund: %d %s", r.status, r.body)
	}
	w.completeRefund(true)
	w.expectAccount(u, "none", 0)
	if n := w.count(`SELECT count(*) FROM review_items WHERE kind = 'stars_external_refund'`); n != 1 {
		t.Fatalf("external refund reviews %d", n)
	}
	w.check()
}

func TestPriceChangeKeepsOpenInvoicesAndStarsOrders(t *testing.T) {
	w := newWorld(t, "tron")
	cu, su, nu := w.user(), w.user(), w.user()
	co := w.buy(cu, "rich", "tron", "TRX")
	so, sid := w.starsOrder(su, "elite")
	var preview struct {
		OpenOrders int64 `json:"open_orders"`
	}
	body := map[string]any{"rich_usd_cents": 2000, "elite_usd_cents": 4000, "stars_per_usd": 100, "expected_version": 1}
	w.ok(w.admin, http.MethodPost, "/admin/prices/preview", body, &preview)
	if preview.OpenOrders != 2 {
		t.Fatalf("preview open orders %d", preview.OpenOrders)
	}
	body["reason"] = "scenario"
	w.ok(w.admin, http.MethodPost, "/admin/prices", body, nil)
	if r := w.call(w.admin, http.MethodPost, "/admin/prices", body); r.code() != "stale_price_version" {
		t.Fatalf("second apply %d %s", r.status, r.body)
	}
	if code := w.precheck(sid, 2500, 31, "site"); code != "" {
		t.Fatalf("old stars order after the price change: %s", code)
	}
	if code := w.precheck(sid, 4000, 31, "site"); code != "not_available" {
		t.Fatalf("new price on an old order: %s", code)
	}
	w.starsPay("charge_old_price", sid, 2500, 31)
	w.expectOrder(su, so.Ref, "fulfilled")
	w.pay(co.last(), co.last().Amount, payOpt{})
	w.settle("tron")
	got := w.expectOrder(cu, co.Ref, "fulfilled")
	if got.Price != 1000 {
		t.Fatalf("old crypto order price %d", got.Price)
	}
	w.expectAccount(cu, "rich", 0)
	no, _ := w.starsOrder(nu, "rich")
	if no.Price != 2000 {
		t.Fatalf("new stars price %d", no.Price)
	}
	up := w.buy(cu, "upgrade", "tron", "USDT")
	if up.Price != 2000 {
		t.Fatalf("upgrade after the change costs %d, want the new difference", up.Price)
	}
	if w.balance("revenue:usd:rich") != -1000 || w.balance("revenue:xtr:elite") != -2500 {
		t.Fatal("revenue must follow the order snapshot")
	}
	w.check()
}

func TestBotOrderCarriesItsIDForTheBot(t *testing.T) {
	w := newWorld(t)
	u := w.user()
	var out struct {
		Order orderJSON `json:"order"`
	}
	body := map[string]any{"user_id": u.id, "product": "rich", "method": "stars", "network": nil, "asset": nil, "use_credit": false,
		"idempotency_key": idemKey(), "origin": "bot", "locale": "tr"}
	r := w.ok(w.bot, http.MethodPost, "/orders", body, &out)
	if r.status != http.StatusCreated || out.Order.ID != w.orderID(out.Order.Ref) {
		t.Fatalf("bot order id %q for %s", out.Order.ID, out.Order.Ref)
	}
	var replay struct {
		Order orderJSON `json:"order"`
	}
	if rr := w.ok(w.bot, http.MethodPost, "/orders", body, &replay); rr.status != http.StatusOK || replay.Order.ID != out.Order.ID {
		t.Fatalf("replay %d %q", rr.status, replay.Order.ID)
	}
	if web := w.order(u, out.Order.Ref); web.ID != "" {
		t.Fatal("the order id leaked to web")
	}
	if code := w.precheck(out.Order.ID, 1000, 41, "bot"); code != "" {
		t.Fatalf("precheck %s", code)
	}
	if p := w.starsPay("charge_bot", out.Order.ID, 1000, 41); p.State != "credited" {
		t.Fatalf("payment %+v", p)
	}
	w.expectAccount(u, "rich", 0)
	w.check()
}
