package integration_test

import (
	"bytes"
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/testkit"
)

const (
	orderA = "0199a2b4-1c3d-7e5f-8a9b-0000000000a1"
	orderB = "0199a2b4-1c3d-7e5f-8a9b-0000000000b1"
)

type payResult struct {
	OK       bool   `json:"ok"`
	ChargeID string `json:"charge_id"`
}

func (h *harness) payAsync(body map[string]any) chan payResult {
	out := make(chan payResult, 1)
	go func() {
		b, _ := json.Marshal(body)
		req := httptest.NewRequest("POST", "/pay", bytes.NewReader(b))
		req.Header.Set("Authorization", "Bearer "+controlToken)
		rec := httptest.NewRecorder()
		h.control.ServeHTTP(rec, req)
		var r payResult
		_ = json.Unmarshal(rec.Body.Bytes(), &r)
		out <- r
	}()
	return out
}

func (h *harness) payStars(body map[string]any) payResult {
	h.t.Helper()
	done := h.payAsync(body)
	deadline := time.After(15 * time.Second)
	for {
		select {
		case r := <-done:
			h.pump()
			return r
		case <-deadline:
			h.t.Fatal("payment dance did not finish")
		case <-time.After(20 * time.Millisecond):
			if err := h.intake.PollOnce(h.ctx); err != nil {
				h.t.Fatal(err)
			}
			if err := h.workers.DrainAll(h.ctx); err != nil {
				h.t.Fatal(err)
			}
		}
	}
}

func (h *harness) payThen(body map[string]any, between func()) payResult {
	h.t.Helper()
	done := h.payAsync(body)
	before := h.count("SELECT count(*) FROM updates WHERE kind = 'pre_checkout'")
	deadline := time.Now().Add(10 * time.Second)
	for h.count("SELECT count(*) FROM updates WHERE kind = 'pre_checkout'") == before {
		if time.Now().After(deadline) {
			h.t.Fatal("no pre-checkout query")
		}
		if err := h.intake.PollOnce(h.ctx); err != nil {
			h.t.Fatal(err)
		}
		time.Sleep(10 * time.Millisecond)
	}
	if err := h.workers.DrainAll(h.ctx); err != nil {
		h.t.Fatal(err)
	}
	r := <-done
	between()
	h.pump()
	return r
}

func (h *harness) siteLink(order string, user string, product, rank string, amount int64) string {
	h.t.Helper()
	expires := h.clock.Now().Add(30 * time.Minute)
	h.pay.AddOrder(&testkit.Order{ID: order, UserID: user, Product: product, RankTo: rank, Stars: amount, Expires: expires})
	link, err := h.stars.CreateLink(h.ctx, stars.LinkRequest{OrderID: order, UserID: user, Username: "ayla_dev", Product: product, RankTo: rank,
		Stars: amount, ExpiresAt: expires, Locale: "en"})
	if err != nil {
		h.t.Fatal(err)
	}
	return link
}

func (h *harness) texts(chat int64) []string {
	var out []string
	for _, m := range h.botMessages(chat) {
		out = append(out, m.Text)
	}
	return out
}

func contains(list []string, s string) bool {
	for _, v := range list {
		if v == s {
			return true
		}
	}
	return false
}

func TestSiteLinkPaymentAsGift(t *testing.T) {
	h := newHarness(t)
	link := h.siteLink(orderA, userA, "rich", "rich", 1000)
	if !strings.HasPrefix(link, "https://t.me/$") {
		t.Fatalf("link %q", link)
	}
	again, err := h.stars.CreateLink(h.ctx, stars.LinkRequest{OrderID: orderA, UserID: userA, Username: "ayla_dev", Product: "rich", RankTo: "rich",
		Stars: 1000, ExpiresAt: h.clock.Now().Add(30 * time.Minute), Locale: "en"})
	if err != nil || again != link || len(h.calls("createInvoiceLink")) != 1 {
		t.Fatalf("second call: %q %v", again, err)
	}
	if _, err := h.stars.CreateLink(h.ctx, stars.LinkRequest{OrderID: orderA, UserID: userB, Username: "ayla_dev", Product: "rich", RankTo: "rich",
		Stars: 1000, ExpiresAt: h.clock.Now().Add(30 * time.Minute), Locale: "en"}); err != stars.ErrConflict {
		t.Fatalf("other user's link for the same order: %v", err)
	}
	h.user(55, "giver_tg", "en")
	r := h.payStars(map[string]any{"link": link, "from": 55})
	if !r.OK || r.ChargeID == "" {
		t.Fatalf("payment refused: %+v %v", r, h.calls("answerPreCheckoutQuery"))
	}
	if !contains(h.texts(55), "payment received: 1000 stars for the doxland account ayla_dev.") {
		t.Fatalf("gift dm missing: %v", h.texts(55))
	}
	if len(h.pay.PaymentBodies) != 1 || h.pay.PaymentBodies[0]["source"] != "update" || h.pay.PaymentBodies[0]["provider_charge_id"] != nil {
		t.Fatalf("payment body %+v", h.pay.PaymentBodies)
	}
	if err := h.stars.HandlePayment(h.ctx, stars.Payment{From: 55, Currency: "XTR", Total: 1000, Payload: h.invoicePayload(orderA),
		ChargeID: r.ChargeID}, "update"); err != nil {
		t.Fatal(err)
	}
	h.pump()
	paid := 0
	for _, s := range h.texts(55) {
		if strings.HasPrefix(s, "payment received") {
			paid++
		}
	}
	if paid != 1 {
		t.Fatalf("duplicate payment sent %d messages", paid)
	}
	if h.reg.Value("doxland_tg_stars_total", "payment", "duplicate") != 1 {
		t.Fatal("duplicate not counted")
	}
}

func (h *harness) invoicePayload(order string) string {
	h.t.Helper()
	var payload string
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT payload FROM invoice_links WHERE order_id = $1", order).Scan(&payload); err != nil {
		h.t.Fatal(err)
	}
	return payload
}

func TestBotPurchase(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.clock.Advance(time.Minute)
	h.send(42, "/buy")
	h.pump()
	menu := h.last(42)
	if menu.Text != "ranks for ayla_dev (one-time, lifetime). perks are cosmetic plus higher limits; they never buy reach or moderation immunity." {
		t.Fatalf("menu %q", menu.Text)
	}
	rows := menu.ReplyMarkup.InlineKeyboard
	if len(rows) != 2 || rows[0][0].Text != "rich · 1000 stars" || rows[0][0].CallbackData != "by:rich" || rows[1][0].Text != "elite · 2500 stars" {
		t.Fatalf("buttons %+v", rows)
	}
	h.press(42, menu.MessageID, "by:rich")
	h.pump()
	if len(h.pay.OrderBodies) != 1 {
		t.Fatalf("orders %+v", h.pay.OrderBodies)
	}
	body := h.pay.OrderBodies[0]
	if body["user_id"] != userA || body["method"] != "stars" || body["origin"] != "bot" || body["network"] != nil || body["asset"] != nil ||
		body["use_credit"] != false || !strings.HasPrefix(body["idempotency_key"].(string), "tgcb-") || body["locale"] != "en" {
		t.Fatalf("order body %+v", body)
	}
	var invoice *string
	for _, m := range h.messages(42) {
		if m.Invoice != nil {
			invoice = m.Invoice
		}
	}
	if invoice == nil {
		t.Fatal("no invoice sent")
	}
	h.user(77, "other_tg", "tr")
	r := h.payStars(map[string]any{"payload": *invoice, "from": 77})
	if r.OK {
		t.Fatal("another account paid a bot invoice")
	}
	answers := h.calls("answerPreCheckoutQuery")
	if len(answers) != 1 || !strings.Contains(string(answers[0].Params), "bu faturayı yalnızca bağlı telegram hesabı ödeyebilir.") {
		t.Fatalf("wrong payer answer %s", answers[0].Params)
	}
	r = h.payStars(map[string]any{"payload": *invoice, "from": 42})
	if !r.OK {
		t.Fatal("linked account refused")
	}
	if !contains(h.texts(42), "payment received: 1000 stars. ayla_dev is now rich.") {
		t.Fatalf("paid dm: %v", h.texts(42))
	}
	if n := h.count("SELECT count(*) FROM ops WHERE idem_key LIKE 'dm:refund_done:%' AND not_before > now() + interval '100 years'"); n != 1 {
		t.Fatal("refund message not parked")
	}
}

func TestBuyMenuStates(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.pay.Rank[userA] = strPtr("elite")
	h.clock.Advance(time.Minute)
	h.send(42, "/buy")
	h.pump()
	if got := h.last(42).Text; got != "you already have the highest rank." {
		t.Fatalf("%q", got)
	}
	h.pay.Rank[userA] = strPtr("rich")
	h.clock.Advance(time.Minute)
	h.send(42, "/buy")
	h.pump()
	if got := h.last(42).ReplyMarkup.InlineKeyboard[0][0].Text; got != "upgrade to elite · 1500 stars" {
		t.Fatalf("%q", got)
	}
	h.pay.Frozen[userA] = true
	h.clock.Advance(time.Minute)
	h.send(42, "/buy")
	h.pump()
	if got := h.last(42).Text; got != "stars payments are not available right now. try again later." {
		t.Fatalf("%q", got)
	}
	h.pay.Down = true
	h.clock.Advance(time.Minute)
	h.send(42, "/status")
	h.pump()
	if got := h.last(42).Text; got != "something went wrong. try again later." {
		t.Fatalf("%q", got)
	}
}

func TestPrecheckMatrix(t *testing.T) {
	h := newHarness(t)
	h.siteLink(orderA, userA, "rich", "rich", 1000)
	payload := h.invoicePayload(orderA)
	now := h.clock.Now()
	q := func(mut func(*stars.PreCheckout)) stars.PreCheckout {
		p := stars.PreCheckout{ID: "q", From: 55, Currency: "XTR", Total: 1000, Payload: payload}
		if mut != nil {
			mut(&p)
		}
		return p
	}
	cases := []struct {
		name     string
		query    stars.PreCheckout
		received time.Time
		setup    func()
		ok       bool
		key      string
	}{
		{"valid", q(nil), now, nil, true, ""},
		{"wrong amount", q(func(p *stars.PreCheckout) { p.Total = 999 }), now, nil, false, "bot.precheck.not_available"},
		{"wrong currency", q(func(p *stars.PreCheckout) { p.Currency = "USD" }), now, nil, false, "bot.precheck.not_available"},
		{"forged payload", q(func(p *stars.PreCheckout) { p.Payload = payload[:len(payload)-2] + "AA" }), now, nil, false, "bot.precheck.not_available"},
		{"garbage payload", q(func(p *stars.PreCheckout) { p.Payload = "s1.x" }), now, nil, false, "bot.precheck.not_available"},
		{"too old", q(nil), now.Add(-9 * time.Second), nil, false, "bot.precheck.try_again"},
		{"pay down", q(nil), now, func() { h.pay.Down = true }, false, "bot.precheck.try_again"},
		{"pay slow", q(nil), now.Add(-7500 * time.Millisecond), func() { h.pay.PrecheckDelay = 2 * time.Second }, false, "bot.precheck.try_again"},
		{"paid", q(nil), now, func() { h.pay.PrecheckCode = "paid" }, false, "bot.precheck.not_available"},
		{"frozen", q(nil), now, func() { h.pay.PrecheckCode = "frozen" }, false, "bot.precheck.not_available"},
		{"pay expired", q(nil), now, func() { h.pay.PrecheckCode = "expired" }, false, "bot.precheck.expired"},
	}
	for _, c := range cases {
		h.pay.Down, h.pay.PrecheckDelay, h.pay.PrecheckCode = false, 0, ""
		if c.setup != nil {
			c.setup()
		}
		ok, key := h.stars.Precheck(h.ctx, c.query, c.received, "en")
		if ok != c.ok || key != c.key {
			t.Errorf("%s: %v %q", c.name, ok, key)
		}
	}
	h.pay.Down, h.pay.PrecheckDelay = false, 0
	before := h.pay.Prechecks
	h.clock.Advance(31 * time.Minute)
	if ok, key := h.stars.Precheck(h.ctx, q(nil), h.clock.Now(), "en"); ok || key != "bot.precheck.expired" {
		t.Fatalf("expired link: %v %q", ok, key)
	}
	if h.pay.Prechecks != before {
		t.Fatal("pay asked about an expired link")
	}
}

func TestAutoRefundAndAdminRefund(t *testing.T) {
	h := newHarness(t)
	link := h.siteLink(orderA, userA, "rich", "rich", 1000)
	h.user(55, "payer_tg", "en")
	r1 := h.payStars(map[string]any{"link": link, "from": 55})
	if !r1.OK || h.pay.Payments[r1.ChargeID] != "credited" {
		t.Fatal("first payment refused")
	}
	unlock := h.pay.Lock()
	h.pay.Orders[orderA].State = "open"
	unlock()
	r2 := h.payThen(map[string]any{"link": link, "from": 55}, func() {
		unlock := h.pay.Lock()
		h.pay.Orders[orderA].State = "expired"
		unlock()
	})
	if !r2.OK || h.pay.Payments[r2.ChargeID] != "auto_refund" {
		t.Fatalf("second payment of the order: %+v %v", r2, h.pay.Payments)
	}
	if contains(h.texts(55), "this order could not be completed. your 1000 stars were refunded.") {
		t.Fatal("refund message sent before the refund")
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "0199a2b4-1c3d-7e5f-8a9b-0000000000f1", ChargeID: r2.ChargeID,
		PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "0199a2b4-1c3d-7e5f-8a9b-0000000000f1", ChargeID: r2.ChargeID,
		PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if !contains(h.texts(55), "this order could not be completed. your 1000 stars were refunded.") {
		t.Fatalf("auto refund dm: %v", h.texts(55))
	}
	if n := len(h.calls("refundStarPayment")); n != 1 {
		t.Fatalf("%d refund calls", n)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "0199a2b4-1c3d-7e5f-8a9b-0000000000f2", ChargeID: r1.ChargeID,
		PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if !contains(h.texts(55), "your 1000 stars were refunded and the rich rank was removed from ayla_dev.") {
		t.Fatalf("admin refund dm: %v", h.texts(55))
	}
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Results) != 2 || h.pay.Results[0]["outcome"] != "refunded" || h.pay.Results[0]["code"] != nil {
		t.Fatalf("results %+v", h.pay.Results)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "0199a2b4-1c3d-7e5f-8a9b-0000000000f3", ChargeID: r1.ChargeID,
		PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "0199a2b4-1c3d-7e5f-8a9b-0000000000f4", ChargeID: "stxn_unknown",
		PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	byID := map[string]map[string]any{}
	for _, r := range h.pay.Results {
		byID[r["refund_id"].(string)] = r
	}
	if byID["0199a2b4-1c3d-7e5f-8a9b-0000000000f3"]["outcome"] != "refunded" {
		t.Fatalf("already refunded charge: %+v", byID)
	}
	if f := byID["0199a2b4-1c3d-7e5f-8a9b-0000000000f4"]; f["outcome"] != "failed" || f["code"] != "tg_charge_not_found" {
		t.Fatalf("unknown charge: %+v", f)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: "bad", ChargeID: r1.ChargeID, PayerTgID: 55}); err != stars.ErrInvalid {
		t.Fatal("malformed refund accepted")
	}
}

func TestExternalRefundAndOrphan(t *testing.T) {
	h := newHarness(t)
	link := h.siteLink(orderA, userA, "rich", "rich", 1000)
	h.user(55, "payer_tg", "en")
	r := h.payStars(map[string]any{"link": link, "from": 55})
	h.ctl("POST", "/refund-external", map[string]any{"charge_id": r.ChargeID})
	h.pump()
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Refunded) != 1 || h.pay.Refunded[0] != r.ChargeID {
		t.Fatalf("external refund not reported: %v", h.pay.Refunded)
	}
	if n := h.count("SELECT count(*) FROM ops WHERE idem_key = $1 AND state = 'cancelled'", "dm:refund_done:"+r.ChargeID); n != 1 {
		t.Fatal("parked refund message not cancelled")
	}
	link = h.siteLink(orderB, userA, "elite", "elite", 2500)
	r2 := h.payThen(map[string]any{"link": link, "from": 55}, func() {
		unlock := h.pay.Lock()
		delete(h.pay.Orders, orderB)
		unlock()
	})
	if !r2.OK || len(h.calls("refundStarPayment")) != 1 {
		t.Fatalf("orphan not refunded: %+v", r2)
	}
	if h.reg.Value("doxland_tg_stars_total", "orphan", "detected") != 1 {
		t.Fatal("orphan metric")
	}
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Refunded) != 2 || h.pay.Refunded[1] != r2.ChargeID {
		t.Fatalf("orphan refund not reported: %v", h.pay.Refunded)
	}
	if payload := h.sealedPayload("pay_reports", "refunded:"+r2.ChargeID); !strings.Contains(payload, `"orphan":true`) {
		t.Fatalf("orphan report %q", payload)
	}
}

func TestReconciliation(t *testing.T) {
	h := newHarness(t)
	link := h.siteLink(orderA, userA, "rich", "rich", 1000)
	h.user(55, "payer_tg", "en")
	var lost []json.RawMessage
	r := h.payThen(map[string]any{"link": link, "from": 55}, func() {
		if err := h.bot.Call(h.ctx, "getUpdates", botapi.GetUpdates{Offset: 1 << 40, Limit: 1}, &lost); err != nil {
			t.Fatal(err)
		}
	})
	if err := h.stars.Reconcile(h.ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.PaymentBodies) != 1 || h.pay.PaymentBodies[0]["source"] != "reconcile" || h.pay.PaymentBodies[0]["charge_id"] != r.ChargeID {
		t.Fatalf("reconciled payment %+v", h.pay.PaymentBodies)
	}
	h.sender.PrivateStep(h.ctx)
	if !contains(h.texts(55), "payment received: 1000 stars for the doxland account ayla_dev.") {
		t.Fatalf("reconciled payment message: %v", h.texts(55))
	}
	var offset int
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT stars_offset FROM bot_state").Scan(&offset); err != nil || offset != 0 {
		t.Fatalf("offset advanced over a fresh transaction: %d", offset)
	}
	h.clock.Advance(2 * time.Hour)
	if err := h.stars.Reconcile(h.ctx); err != nil {
		t.Fatal(err)
	}
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT stars_offset FROM bot_state").Scan(&offset); err != nil || offset != 1 {
		t.Fatalf("offset %d", offset)
	}
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.PaymentBodies) != 1 {
		t.Fatal("reconciliation reported twice")
	}
}

func TestRepeatedRefundRequests(t *testing.T) {
	h := newHarness(t)
	link := h.siteLink(orderA, userA, "rich", "rich", 1000)
	h.user(55, "payer_tg", "en")
	r := h.payStars(map[string]any{"link": link, "from": 55})
	const refund = "0199a2b4-1c3d-7e5f-8a9b-0000000000e1"
	h.fault("refundStarPayment", "400", 0, 1)
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: refund, ChargeID: r.ChargeID, PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Results) != 1 || h.pay.Results[0]["outcome"] != "failed" {
		t.Fatalf("first attempt %+v", h.pay.Results)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: refund, ChargeID: r.ChargeID, PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	h.clock.Advance(2 * time.Second)
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Results) != 2 || h.pay.Results[1]["outcome"] != "refunded" {
		t.Fatalf("retried refund %+v", h.pay.Results)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: refund, ChargeID: r.ChargeID, PayerTgID: 55}); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if _, err := h.stars.RelayOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.pay.Results) != 3 || h.pay.Results[2]["outcome"] != "refunded" || len(h.calls("refundStarPayment")) != 2 {
		t.Fatalf("finished refund not re-reported once: %+v", h.pay.Results)
	}
	if err := h.stars.QueueRefund(h.ctx, stars.RefundRequest{RefundID: refund, ChargeID: "stxn_other", PayerTgID: 55}); err != stars.ErrInvalid {
		t.Fatalf("refund id reused for another charge: %v", err)
	}
	refunded := 0
	for _, s := range h.texts(55) {
		if strings.HasPrefix(s, "your 1000 stars were refunded") {
			refunded++
		}
	}
	if refunded != 1 {
		t.Fatalf("%d refund messages", refunded)
	}
}
