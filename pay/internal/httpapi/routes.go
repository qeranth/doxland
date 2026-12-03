package httpapi

import (
	"context"
	"net/http"
	"strconv"
	"strings"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
)

var locales = []string{"ar", "bn", "cs", "de", "en", "es", "fa", "fil", "fr", "hi", "id", "it", "ja", "ko", "ms", "nl", "pl",
	"pt-BR", "ro", "ru", "sw", "th", "tr", "uk", "ur", "vi", "zh-CN"}

func webAny(p Principal) bool  { return p.Caller == "web" && (p.Kind == "anon" || p.Kind == "user") }
func webUser(p Principal) bool { return p.Caller == "web" && p.Kind == "user" }
func webAdmin(p Principal) bool {
	return p.Caller == "web" && p.Admin()
}
func tgbot(p Principal) bool          { return p.Caller == "tgbot" && p.Kind == "service" }
func webUserOrTgbot(p Principal) bool { return webUser(p) || tgbot(p) }
func actorOf(p Principal) audit.Actor {
	switch {
	case p.Caller == "tgbot":
		return audit.Tgbot
	case p.Admin():
		return audit.Actor{Type: "admin", ID: p.UserID, Name: p.Name}
	}
	return audit.Actor{Type: "user", ID: p.UserID, Name: p.Name}
}

func (s *Server) table() []route {
	r := func(method, path string, allow func(Principal) bool, h handler) route {
		return route{method: method, parts: strings.Split(path, "/"), name: "/" + path, allow: allow, handler: h}
	}
	return []route{
		r("GET", "catalog", webAny, s.catalog),
		r("POST", "orders", webUserOrTgbot, s.createOrder),
		r("GET", "orders/{ref}", webUser, s.getOrder),
		r("POST", "orders/{ref}/cancel", webUser, s.cancelOrder),
		r("POST", "orders/{ref}/remainder", webUser, s.remainder),
		r("POST", "orders/{ref}/claim", webUser, s.claim),
		r("POST", "orders/{ref}/stars-link", webUser, s.starsLink),
		r("GET", "account", webUser, s.account),
		r("GET", "account/orders", webUser, s.accountOrders),
		r("GET", "account/credit", webUser, s.accountCredit),
		r("GET", "accounts/{uuid}/summary", tgbot, s.summary),
		r("GET", "accounts/{uuid}/erase-check", webUser, s.eraseCheck),
		r("POST", "accounts/{uuid}/erase", webUser, s.erase),
		r("POST", "accounts/{uuid}/freeze", webAdmin, s.freeze),
		r("POST", "accounts/{uuid}/unfreeze", webAdmin, s.unfreeze),
		r("POST", "stars/precheck", tgbot, s.precheck),
		r("POST", "stars/payments", tgbot, s.starsPayment),
		r("POST", "stars/refunds/{uuid}/result", tgbot, s.refundResult),
		r("POST", "stars/refunded", tgbot, s.starsRefunded),
		r("GET", "admin/overview", webAdmin, s.overview),
		r("GET", "admin/health", webAdmin, s.health),
		r("GET", "admin/orders", webAdmin, s.adminOrders),
		r("GET", "admin/orders/{ref}", webAdmin, s.adminOrder),
		r("POST", "admin/orders/{ref}/refund", webAdmin, s.adminRefund),
		r("GET", "admin/transfers", webAdmin, s.adminTransfers),
		r("GET", "admin/transfers/{uuid}", webAdmin, s.adminTransfer),
		r("GET", "admin/review", webAdmin, s.adminReview),
		r("GET", "admin/review/{uuid}", webAdmin, s.adminReviewItem),
		r("POST", "admin/review/{uuid}/resolve", webAdmin, s.adminResolve),
		r("GET", "admin/stars", webAdmin, s.adminStars),
		r("GET", "admin/stars/{uuid}", webAdmin, s.adminStarsPayment),
		r("POST", "admin/stars/{uuid}/refund", webAdmin, s.adminStarsRefund),
		r("GET", "admin/ledger", webAdmin, s.adminLedger),
		r("GET", "admin/ledger/{id}", webAdmin, s.adminLedgerTxn),
		r("POST", "admin/invariants/verify", webAdmin, s.adminInvariants),
		r("GET", "admin/prices", webAdmin, s.adminPrices),
		r("POST", "admin/prices/preview", webAdmin, s.adminPricePreview),
		r("POST", "admin/prices", webAdmin, s.adminPriceApply),
		r("GET", "admin/networks", webAdmin, s.adminNetworks),
		r("POST", "admin/watchers/{network}/rescan", webAdmin, s.adminRescan),
		r("GET", "admin/accounts/{uuid}", webAdmin, s.adminAccount),
		r("POST", "admin/accounts/{uuid}/rank", webAdmin, s.adminRank),
		r("GET", "admin/ranks", webAdmin, s.adminRanks),
		r("GET", "admin/audit", webAdmin, s.adminAudit),
		r("POST", "admin/audit/verify", webAdmin, s.adminAuditVerify),
	}
}

func noQuery(q *request) error { return q.only() }

func noBody(q *request) error {
	_, err := parseObject(q.body)
	return err
}

func (s *Server) catalog(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	var user *string
	if q.p.Kind == "user" {
		user = &q.p.UserID
	}
	c, err := s.Svc.Catalog(ctx, user)
	return http.StatusOK, c, err
}

func (s *Server) createOrder(ctx context.Context, q *request) (int, any, error) {
	keys := []string{"product", "method", "network", "asset", "use_credit", "idempotency_key", "origin", "locale"}
	if q.p.Caller == "tgbot" {
		keys = append(keys, "user_id")
	}
	o, err := parseObject(q.body, keys...)
	if err != nil {
		return 0, nil, err
	}
	req := payments.OrderRequest{Product: o.oneOf("product", "rich", "elite", "upgrade"),
		Method: o.oneOf("method", "crypto", "stars", "credit"), Network: o.optStr("network"), Asset: o.optStr("asset"),
		UseCredit: o.boolean("use_credit"), IdemKey: o.str("idempotency_key"), Origin: o.oneOf("origin", "site", "bot"),
		Locale: o.oneOf("locale", locales...), UserID: q.p.UserID, Username: q.p.Name}
	if q.p.Caller == "tgbot" {
		req.UserID = o.uuid("user_id")
		req.Username = ""
	}
	if !ids.IsIdempotencyKey(req.IdemKey) {
		o.fail("idempotency_key", "invalid")
	}
	if q.p.Caller == "tgbot" && req.Origin != "bot" || q.p.Caller == "web" && req.Origin != "site" {
		o.fail("origin", "invalid")
	}
	if req.Origin == "bot" && req.Method != "stars" {
		o.fail("method", "invalid")
	}
	if req.Method == "crypto" {
		if req.Network == nil {
			o.fail("network", "required")
		}
		if req.Asset == nil {
			o.fail("asset", "required")
		}
		if req.Network != nil && req.Asset != nil {
			if _, ok := s.Cfg.Registry.Pair(*req.Network, *req.Asset); !ok {
				o.fail("asset", "invalid")
			}
		}
	} else {
		if req.Network != nil {
			o.fail("network", "invalid")
		}
		if req.Asset != nil {
			o.fail("asset", "invalid")
		}
		if req.UseCredit && req.Method == "stars" {
			o.fail("use_credit", "invalid")
		}
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	res, err := s.Svc.CreateOrder(ctx, req, actorOf(q.p))
	if err != nil {
		return 0, nil, err
	}
	view, err := s.Svc.OrderByID(ctx, res.OrderID, false)
	if err != nil {
		return 0, nil, err
	}
	if q.p.Caller == "tgbot" {
		view.ID = &res.OrderID
	}
	status := http.StatusCreated
	if res.Replay {
		status = http.StatusOK
	}
	return status, map[string]any{"order": view}, nil
}

func (s *Server) getOrder(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	if ok, retry := s.limiter.allow(q.p.UserID, s.Clock.Now()); !ok {
		return 0, nil, &apiError{status: http.StatusTooManyRequests, code: "rate_limited", retryAfter: retry}
	}
	v, err := s.Svc.OrderByRef(ctx, q.params["ref"], &q.p.UserID, false)
	return http.StatusOK, map[string]any{"order": v}, err
}

func (s *Server) ownerOrder(ctx context.Context, q *request, orderID string, err error) (int, any, error) {
	if err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.OrderByID(ctx, orderID, false)
	return http.StatusOK, map[string]any{"order": v}, err
}

func (s *Server) cancelOrder(ctx context.Context, q *request) (int, any, error) {
	if err := noBody(q); err != nil {
		return 0, nil, err
	}
	id, err := s.Svc.CancelOrder(ctx, q.p.UserID, q.params["ref"], actorOf(q.p))
	return s.ownerOrder(ctx, q, id, err)
}

func (s *Server) networkAsset(o *object) (string, string) {
	network, asset := o.str("network"), o.str("asset")
	if _, ok := s.Cfg.Registry.Pair(network, asset); !ok {
		o.fail("asset", "invalid")
	}
	return network, asset
}

func (s *Server) remainder(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "network", "asset")
	if err != nil {
		return 0, nil, err
	}
	network, asset := s.networkAsset(o)
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	id, err := s.Svc.Remainder(ctx, q.p.UserID, q.params["ref"], network, asset, actorOf(q.p))
	return s.ownerOrder(ctx, q, id, err)
}

func (s *Server) claim(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "network", "txid")
	if err != nil {
		return 0, nil, err
	}
	network := o.str("network")
	if !registry.IsNetwork(network) {
		o.fail("network", "invalid")
	}
	txid, perr := address.ParseTxID(network, o.str("txid"))
	if perr != nil {
		o.fail("txid", "invalid")
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	id, outcome, err := s.Svc.Claim(ctx, q.p.UserID, q.params["ref"], network, txid, actorOf(q.p))
	if err != nil {
		return 0, nil, err
	}
	return http.StatusAccepted, map[string]any{"claim": map[string]any{"id": id, "outcome": outcome}}, nil
}

func (s *Server) starsLink(ctx context.Context, q *request) (int, any, error) {
	if err := noBody(q); err != nil {
		return 0, nil, err
	}
	id, err := s.Svc.RetryStarsLink(ctx, q.p.UserID, q.params["ref"], q.p.Name)
	return s.ownerOrder(ctx, q, id, err)
}

func (s *Server) account(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Account(ctx, q.p.UserID)
	return http.StatusOK, v, err
}

func (s *Server) accountOrders(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("after", "limit"); err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.OrderPage(ctx, &q.p.UserID, nil, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) accountCredit(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("after", "limit"); err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.CreditPage(ctx, q.p.UserID, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) summary(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Summary(ctx, q.params["uuid"])
	return http.StatusOK, v, err
}

func (s *Server) self(q *request) error {
	if q.p.UserID != q.params["uuid"] {
		return errResp(http.StatusNotFound, "not_found")
	}
	return nil
}

func (s *Server) eraseCheck(ctx context.Context, q *request) (int, any, error) {
	if err := s.self(q); err != nil {
		return 0, nil, err
	}
	c, err := s.Svc.EraseCheck(ctx, q.p.UserID)
	return http.StatusOK, map[string]any{"blocking": c.Blocking, "credit_cents": c.CreditCents, "open_orders": c.OpenOrders}, err
}

func (s *Server) erase(ctx context.Context, q *request) (int, any, error) {
	if !q.p.Admin() {
		if err := s.self(q); err != nil {
			return 0, nil, err
		}
	}
	if err := noBody(q); err != nil {
		return 0, nil, err
	}
	if err := s.Svc.Erase(ctx, q.params["uuid"], actorOf(q.p)); err != nil {
		return 0, nil, err
	}
	return http.StatusNoContent, nil, nil
}

func (s *Server) freeze(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "reason")
	if err != nil {
		return 0, nil, err
	}
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	frozen, err := s.Svc.Freeze(ctx, q.params["uuid"], reason, actorOf(q.p))
	return http.StatusOK, map[string]any{"frozen": frozen}, err
}

func (s *Server) unfreeze(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "reason")
	if err != nil {
		return 0, nil, err
	}
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	frozen, err := s.Svc.Unfreeze(ctx, q.params["uuid"], reason, actorOf(q.p))
	return http.StatusOK, map[string]any{"frozen": frozen}, err
}

func (s *Server) precheck(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "order_id", "stars", "payer_tg_id", "origin")
	if err != nil {
		return 0, nil, err
	}
	req := payments.PrecheckRequest{OrderID: o.uuid("order_id"), Stars: o.integer("stars", 1, 100000),
		Payer: o.integer("payer_tg_id", 1, 1<<53), Origin: o.oneOf("origin", "site", "bot")}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	ok, code, err := s.Svc.Precheck(ctx, req)
	if err != nil {
		return 0, nil, err
	}
	var c any
	if !ok {
		c = code
	}
	return http.StatusOK, map[string]any{"ok": ok, "code": c}, nil
}

func validCharge(s string) bool {
	if len(s) < 1 || len(s) > 128 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '_' || c == '.' || c == ':' || c == '-') {
			return false
		}
	}
	return true
}

func (s *Server) starsPayment(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "charge_id", "provider_charge_id", "order_id", "payer_tg_id", "stars", "source")
	if err != nil {
		return 0, nil, err
	}
	req := payments.StarsPaymentRequest{ChargeID: o.str("charge_id"), ProviderChargeID: o.optStr("provider_charge_id"),
		OrderID: o.uuid("order_id"), Payer: o.integer("payer_tg_id", 1, 1<<53), Stars: o.integer("stars", 1, 100000),
		Source: o.oneOf("source", "update", "reconcile")}
	if !validCharge(req.ChargeID) {
		o.fail("charge_id", "invalid")
	}
	if req.ProviderChargeID != nil && (len(*req.ProviderChargeID) > 128 || !validPrintable(*req.ProviderChargeID)) {
		o.fail("provider_charge_id", "invalid")
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	res, err := s.Svc.StarsPayment(ctx, req)
	if err != nil {
		return 0, nil, err
	}
	return http.StatusOK, map[string]any{"state": res.State, "duplicate": res.Duplicate}, nil
}

func validPrintable(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] < 0x21 || s[i] > 0x7e {
			return false
		}
	}
	return true
}

func (s *Server) refundResult(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "outcome", "code")
	if err != nil {
		return 0, nil, err
	}
	outcome := o.oneOf("outcome", "refunded", "failed")
	code := o.optStr("code")
	if code != nil && (len(*code) > 64 || !validPrintable(*code)) {
		o.fail("code", "invalid")
	}
	if outcome == "failed" && code == nil {
		o.fail("code", "required")
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	if err := s.Svc.StarsRefundResult(ctx, q.params["uuid"], outcome, code); err != nil {
		return 0, nil, err
	}
	return http.StatusOK, map[string]any{}, nil
}

func (s *Server) starsRefunded(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "charge_id")
	if err != nil {
		return 0, nil, err
	}
	charge := o.str("charge_id")
	if !validCharge(charge) {
		o.fail("charge_id", "invalid")
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	known, err := s.Svc.StarsRefunded(ctx, charge)
	return http.StatusOK, map[string]any{"known": known}, err
}

func (s *Server) overview(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Overview(ctx)
	return http.StatusOK, v, err
}

func (s *Server) health(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Health(ctx)
	return http.StatusOK, v, err
}

var orderStates = []string{"open", "underpaid", "review", "fulfilled", "expired", "cancelled", "credited", "refunded", "reversed"}

func (s *Server) adminOrders(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("state", "after", "limit"); err != nil {
		return 0, nil, err
	}
	state, err := q.filter("state", orderStates...)
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.OrderPage(ctx, nil, state, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminOrder(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.AdminOrder(ctx, q.params["ref"])
	return http.StatusOK, v, err
}

func (s *Server) refundInput(o *object) payments.CryptoRefund {
	r := payments.CryptoRefund{Network: o.str("network"), Asset: o.str("asset"), Amount: o.str("amount"), TxID: o.str("txid")}
	if _, ok := s.Cfg.Registry.Pair(r.Network, r.Asset); !ok {
		o.fail("asset", "invalid")
		return r
	}
	txid, err := address.ParseTxID(r.Network, r.TxID)
	if err != nil {
		o.fail("txid", "invalid")
	}
	r.TxID = txid
	return r
}

func (s *Server) adminRefund(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "network", "asset", "amount", "txid", "reason")
	if err != nil {
		return 0, nil, err
	}
	r := s.refundInput(o)
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	id, err := s.Svc.AdminOrderRefund(ctx, q.params["ref"], r, reason, actorOf(q.p))
	if err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.OrderByID(ctx, id, true)
	return http.StatusOK, map[string]any{"order": v}, err
}

var transferStates = []string{"seen", "final", "orphaned", "reversed", "dust"}

func (s *Server) adminTransfers(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("state", "after", "limit"); err != nil {
		return 0, nil, err
	}
	state, err := q.filter("state", transferStates...)
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.TransferPage(ctx, state, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminTransfer(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	t, reviews, ledger, err := s.Svc.Transfer(ctx, q.params["uuid"])
	return http.StatusOK, map[string]any{"transfer": t, "review": reviews, "ledger": ledger}, err
}

func reviewKinds() []string {
	out := make([]string, 0, len(payments.Allowed))
	for k := range payments.Allowed {
		out = append(out, k)
	}
	return out
}

func (s *Server) adminReview(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("state", "kind", "after", "limit"); err != nil {
		return 0, nil, err
	}
	state, err := q.filter("state", "open", "waiting_customer", "resolved", "auto")
	if err != nil {
		return 0, nil, err
	}
	kind, err := q.filter("kind", reviewKinds()...)
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.ReviewPage(ctx, state, kind, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminReviewItem(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.ReviewItem(ctx, q.params["uuid"])
	return http.StatusOK, map[string]any{"item": v}, err
}

func (s *Server) adminResolve(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "action", "order_ref", "user_id", "value_cents", "refund", "reason")
	if err != nil {
		return 0, nil, err
	}
	req := payments.ResolveRequest{ItemID: q.params["uuid"], Action: o.oneOf("action", "credit_order", "to_credit",
		"accept_shortfall", "refunded", "ignored", "dismissed"), OrderRef: o.optStr("order_ref"), UserID: o.optStr("user_id"),
		ValueCents: o.optInteger("value_cents", 1, 10000000), Reason: o.reason("reason")}
	if req.OrderRef != nil && !ids.IsRef(*req.OrderRef) {
		o.fail("order_ref", "invalid")
	}
	if req.UserID != nil && !ids.IsUUID(*req.UserID) {
		o.fail("user_id", "invalid")
	}
	if !o.nullable("refund") {
		inner, err := parseObject(o.m["refund"], "network", "asset", "amount", "txid")
		if err != nil {
			o.fail("refund", "invalid")
		} else {
			r := s.refundInput(inner)
			if inner.err() != nil {
				o.fail("refund", "invalid")
			}
			req.Refund = &r
		}
	}
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	if err := s.Svc.Resolve(ctx, req, actorOf(q.p)); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.ReviewItem(ctx, req.ItemID)
	return http.StatusOK, map[string]any{"item": v}, err
}

func (s *Server) adminStars(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("state", "after", "limit"); err != nil {
		return 0, nil, err
	}
	state, err := q.filter("state", "credited", "refund_requested", "refunded", "auto_refund", "auto_refunded")
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.StarsPage(ctx, state, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminStarsPayment(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.StarsPaymentByID(ctx, q.params["uuid"])
	return http.StatusOK, map[string]any{"payment": v}, err
}

func (s *Server) adminStarsRefund(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "reason")
	if err != nil {
		return 0, nil, err
	}
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	if err := s.Svc.AdminStarsRefund(ctx, q.params["uuid"], reason, actorOf(q.p)); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.StarsPaymentByID(ctx, q.params["uuid"])
	return http.StatusAccepted, map[string]any{"payment": v}, err
}

var ledgerKinds = []string{"credit.reserve", "credit.release", "payment.crypto", "payment.credit", "payment.stars", "order.fulfil",
	"order.to_credit", "review.shortfall", "refund.crypto", "refund.unfulfilled", "refund.stars", "refund.stars_unfulfilled",
	"credit.refund", "credit.forfeit", "payment.reverse", "order.unfulfil", "reversal.writeoff"}

func (s *Server) adminLedger(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("kind", "after", "limit"); err != nil {
		return 0, nil, err
	}
	kind, err := q.filter("kind", ledgerKinds...)
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.LedgerPage(ctx, kind, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminLedgerTxn(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	id, _ := strconv.ParseInt(q.params["id"], 10, 64)
	v, err := s.Svc.LedgerTxn(ctx, id)
	return http.StatusOK, map[string]any{"txn": v}, err
}

func (s *Server) adminInvariants(ctx context.Context, q *request) (int, any, error) {
	if err := noBody(q); err != nil {
		return 0, nil, err
	}
	res, err := s.Invariants.Run(ctx, actorOf(q.p))
	return http.StatusOK, map[string]any{"ok": res.OK, "run_id": res.RunID, "violations": res.Violations}, err
}

func (s *Server) adminPrices(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Prices(ctx)
	return http.StatusOK, v, err
}

func priceInput(o *object) payments.PriceInput {
	return payments.PriceInput{RichCents: o.integer("rich_usd_cents", 0, 1000000), EliteCents: o.integer("elite_usd_cents", 0, 1000000),
		StarsPerUSD: o.integer("stars_per_usd", 0, 100000), ExpectedVersion: o.integer("expected_version", 1, 1<<53)}
}

func (s *Server) adminPricePreview(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "rich_usd_cents", "elite_usd_cents", "stars_per_usd", "expected_version")
	if err != nil {
		return 0, nil, err
	}
	in := priceInput(o)
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	p, err := s.Svc.PreviewPrices(ctx, in)
	if err != nil {
		return 0, nil, err
	}
	return http.StatusOK, s.Svc.PreviewView(p), nil
}

func (s *Server) adminPriceApply(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "rich_usd_cents", "elite_usd_cents", "stars_per_usd", "expected_version", "reason")
	if err != nil {
		return 0, nil, err
	}
	in := priceInput(o)
	in.Reason = o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	version, err := s.Svc.ApplyPrices(ctx, in, actorOf(q.p))
	if err != nil {
		return 0, nil, err
	}
	ps, err := s.Svc.PriceSet(ctx, version)
	return http.StatusCreated, map[string]any{"price_set": ps}, err
}

func (s *Server) adminNetworks(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.Networks(ctx)
	return http.StatusOK, map[string]any{"networks": v}, err
}

func (s *Server) adminRescan(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "from", "reason")
	if err != nil {
		return 0, nil, err
	}
	from := o.integer("from", 1, 1<<53)
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	w, ok := s.Watchers[q.params["network"]]
	if !ok {
		return 0, nil, errResp(http.StatusNotFound, "not_found")
	}
	if err := w.Rescan(ctx, from, reason, actorOf(q.p)); err != nil {
		return 0, nil, err
	}
	return http.StatusOK, map[string]any{"network": q.params["network"], "from": from}, nil
}

func (s *Server) adminAccount(ctx context.Context, q *request) (int, any, error) {
	if err := noQuery(q); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.AdminAccount(ctx, q.params["uuid"])
	return http.StatusOK, map[string]any{"account": v}, err
}

func (s *Server) adminRank(ctx context.Context, q *request) (int, any, error) {
	o, err := parseObject(q.body, "rank", "reason")
	if err != nil {
		return 0, nil, err
	}
	rank := o.oneOf("rank", "none", "rich", "elite")
	reason := o.reason("reason")
	if err := o.err(); err != nil {
		return 0, nil, err
	}
	if err := s.Svc.SetRank(ctx, q.params["uuid"], rank, reason, actorOf(q.p)); err != nil {
		return 0, nil, err
	}
	v, err := s.Svc.AdminAccount(ctx, q.params["uuid"])
	return http.StatusOK, map[string]any{"account": v}, err
}

func (s *Server) adminRanks(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("rank", "after", "limit"); err != nil {
		return 0, nil, err
	}
	rank, err := q.filter("rank", "none", "rich", "elite")
	if err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	after, err := q.after()
	if err != nil {
		return 0, nil, err
	}
	page, err := s.Svc.RankPage(ctx, rank, after, limit)
	return http.StatusOK, page, err
}

func (s *Server) adminAudit(ctx context.Context, q *request) (int, any, error) {
	if err := q.only("before", "limit"); err != nil {
		return 0, nil, err
	}
	limit, err := q.limit()
	if err != nil {
		return 0, nil, err
	}
	var before *int64
	if v, ok := q.query["before"]; ok && v != "" {
		n, err := strconv.ParseInt(v, 10, 64)
		if err != nil || n < 1 || strconv.FormatInt(n, 10) != v {
			return 0, nil, errResp(http.StatusBadRequest, "bad_request")
		}
		before = &n
	}
	items, next, err := s.Svc.AuditPage(ctx, before, limit)
	return http.StatusOK, map[string]any{"items": items, "next_before": next}, err
}

func (s *Server) adminAuditVerify(ctx context.Context, q *request) (int, any, error) {
	if err := noBody(q); err != nil {
		return 0, nil, err
	}
	res, err := s.Svc.VerifyAudit(ctx, actorOf(q.p))
	return http.StatusOK, map[string]any{"ok": res.OK, "checked": res.Checked, "first_bad_seq": res.FirstBad}, err
}
