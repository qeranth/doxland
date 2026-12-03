package payments

import (
	"context"
	"crypto/sha256"
	"errors"
	"math"
	"net/http"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/money"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/outbox"
	"doxland/pay/internal/ranks"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/reservations"
)

type orderRow struct {
	ID            string
	Ref           string
	UserID        string
	Product       string
	RankFrom      string
	RankTo        string
	Method        string
	Origin        string
	Currency      string
	PriceVersion  int64
	Price         int64
	CreditApplied int64
	State         string
	CreatedAt     time.Time
	ExpiresAt     time.Time
	SettledAt     *time.Time
}

const orderCols = `id, ref, user_id, product, rank_from, rank_to, method, origin, currency, price_version, price,
    credit_applied_cents, state, created_at, expires_at, settled_at`

func scanOrder(r pgx.Row) (orderRow, error) {
	var o orderRow
	err := r.Scan(&o.ID, &o.Ref, &o.UserID, &o.Product, &o.RankFrom, &o.RankTo, &o.Method, &o.Origin, &o.Currency,
		&o.PriceVersion, &o.Price, &o.CreditApplied, &o.State, &o.CreatedAt, &o.ExpiresAt, &o.SettledAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return o, ErrNotFound
	}
	return o, err
}

func (w *work) order(where string, arg any, lock bool) (orderRow, error) {
	q := `SELECT ` + orderCols + ` FROM orders WHERE ` + where
	if lock {
		q += ` FOR UPDATE`
	}
	o, err := scanOrder(w.tx.QueryRow(w.ctx, q, arg))
	return o, db.Op("payments: read an order", err)
}

func (w *work) lockOrderByRef(ref string) (orderRow, error) {
	o, err := w.order(`ref = $1`, ref, false)
	if err != nil {
		return o, err
	}
	if err := w.lockUser(o.UserID); err != nil {
		return o, err
	}
	return w.order(`id = $1`, o.ID, true)
}

func (w *work) lockOrderByID(id string) (orderRow, error) {
	o, err := w.order(`id = $1`, id, false)
	if err != nil {
		return o, err
	}
	if err := w.lockUser(o.UserID); err != nil {
		return o, err
	}
	return w.order(`id = $1`, o.ID, true)
}

func (o orderRow) live() bool { return o.State == "open" || o.State == "underpaid" }

type OrderRequest struct {
	UserID    string
	Username  string
	Product   string
	Method    string
	Network   *string
	Asset     *string
	UseCredit bool
	IdemKey   string
	Origin    string
	Locale    string
}

func (r OrderRequest) hash() []byte {
	h := sha256.New()
	for _, p := range []string{r.UserID, r.Product, r.Method, deref(r.Network), deref(r.Asset), strconv.FormatBool(r.UseCredit),
		r.Origin, r.Locale} {
		h.Write([]byte(strconv.Itoa(len(p))))
		h.Write([]byte{':'})
		h.Write([]byte(p))
	}
	return h.Sum(nil)
}

func deref(p *string) string {
	if p == nil {
		return ""
	}
	return *p
}

type priceSet struct {
	Version      int64
	RichCents    int64
	EliteCents   int64
	StarsPerUSD  int64
	CreatedAt    time.Time
	CreatedBy    *string
	Reason       *string
	ReasonSealed []byte
}

const priceSetCols = `version, rich_usd_cents, elite_usd_cents, stars_per_usd, created_at, created_by::text, reason, reason_sealed`

func scanPriceSet(r pgx.Row) (priceSet, error) {
	var p priceSet
	err := r.Scan(&p.Version, &p.RichCents, &p.EliteCents, &p.StarsPerUSD, &p.CreatedAt, &p.CreatedBy, &p.Reason, &p.ReasonSealed)
	return p, err
}

func (w *work) currentPrices() (priceSet, error) {
	return currentPrices(w.ctx, w.tx)
}

func currentPrices(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}) (priceSet, error) {
	p, err := scanPriceSet(q.QueryRow(ctx, `SELECT `+priceSetCols+` FROM price_sets ORDER BY version DESC LIMIT 1`))
	return p, db.Op("payments: read the current prices", err)
}

func (p priceSet) usd(product string) int64 {
	switch product {
	case "rich":
		return p.RichCents
	case "elite":
		return p.EliteCents
	}
	return p.EliteCents - p.RichCents
}

func (p priceSet) stars(product string) int64 { return money.StarsPrice(p.usd(product), p.StarsPerUSD) }

type CreateResult struct {
	OrderID string
	Ref     string
	Replay  bool
}

func (s *Service) CreateOrder(ctx context.Context, req OrderRequest, actor audit.Actor) (CreateResult, error) {
	var res CreateResult
	var linkNeeded bool
	err := s.run(ctx, actor, func(w *work) error {
		res, linkNeeded = CreateResult{}, false
		if err := w.lockUser(req.UserID); err != nil {
			return err
		}
		var existingID, existingRef string
		var existingHash []byte
		err := w.tx.QueryRow(ctx, `SELECT id, ref, request_hash FROM orders WHERE user_id = $1 AND idempotency_key = $2`,
			req.UserID, req.IdemKey).Scan(&existingID, &existingRef, &existingHash)
		if err == nil {
			if string(existingHash) != string(req.hash()) {
				return fail(http.StatusUnprocessableEntity, "idempotency_key_mismatch")
			}
			res = CreateResult{OrderID: existingID, Ref: existingRef, Replay: true}
			return nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		if err := w.requireRunning(); err != nil {
			return err
		}
		st, err := w.account(req.UserID)
		if err != nil {
			return err
		}
		if st.frozen || st.erased {
			return ErrFrozen
		}
		rank, _, err := ranks.Current(ctx, w.tx, req.UserID)
		if err != nil {
			return err
		}
		if ok, err := eligible(ctx, w.tx, req.UserID, req.Product, rank); err != nil || !ok {
			if err == nil {
				err = ErrRankNotEligible
			}
			return err
		}
		if err := s.checkLimits(w, req); err != nil {
			return err
		}
		prices, err := w.currentPrices()
		if err != nil {
			return err
		}
		o := orderRow{
			ID: ids.UUIDv7(w.now), Ref: ids.OrderRef(), UserID: req.UserID, Product: req.Product, RankFrom: rank,
			RankTo: ranks.RankTo(req.Product), Method: req.Method, Origin: req.Origin, Currency: "USD",
			PriceVersion: prices.Version, Price: prices.usd(req.Product), State: "open", CreatedAt: w.now,
		}
		var asset registry.Asset
		var reserve int64
		switch req.Method {
		case "crypto":
			asset, err = s.cryptoPreflight(w, deref(req.Network), deref(req.Asset))
			if err != nil {
				return err
			}
			nw, _ := registry.NetworkByCode(asset.Network)
			if o.Price < nw.MinCents {
				return fail(http.StatusConflict, "amount_below_minimum")
			}
			if o.Price > maxDueCents {
				return fail(http.StatusConflict, "method_unavailable")
			}
			if req.UseCredit {
				credit, err := ledger.Credit(ctx, w.tx, req.UserID)
				if err != nil {
					return err
				}
				reserve = min(credit, o.Price-nw.MinCents)
				if reserve < 0 {
					reserve = 0
				}
			}
			o.ExpiresAt = w.now.Add(s.Cfg.InvoiceWindow)
		case "stars":
			if !s.Cfg.StarsEnabled {
				return fail(http.StatusConflict, "stars_disabled")
			}
			o.Currency = "XTR"
			o.Price = prices.stars(req.Product)
			if o.Price > s.Cfg.StarsMax {
				return fail(http.StatusConflict, "method_unavailable")
			}
			o.ExpiresAt = w.now.Add(time.Hour)
		case "credit":
			credit, err := ledger.Credit(ctx, w.tx, req.UserID)
			if err != nil {
				return err
			}
			if credit < o.Price {
				return fail(http.StatusConflict, "credit_insufficient")
			}
			reserve = o.Price
			o.ExpiresAt = w.now.Add(time.Minute)
		}
		o.CreditApplied = reserve
		_, err = w.tx.Exec(ctx, `INSERT INTO orders (id, ref, user_id, product, rank_from, rank_to, method, origin, currency,
            price_version, price, credit_applied_cents, state, idempotency_key, request_hash, created_at, expires_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'open', $13, $14, $15, $16)`,
			o.ID, o.Ref, o.UserID, o.Product, o.RankFrom, o.RankTo, o.Method, o.Origin, o.Currency, o.PriceVersion, o.Price,
			o.CreditApplied, req.IdemKey, req.hash(), o.CreatedAt, o.ExpiresAt)
		if err != nil {
			if db.IsUnique(err) && db.Constraint(err) == "orders_ref_key" {
				return &pgRetry{}
			}
			return err
		}
		w.audit("order.create", "order", o.ID, "")
		w.set("ref", o.Ref)
		w.set("product", o.Product)
		w.set("method", o.Method)
		w.set("price", o.Price)
		w.set("currency", o.Currency)
		w.set("price_version", o.PriceVersion)
		if reserve > 0 {
			kind, key := "credit.reserve", "credit.reserve:"+o.ID
			if req.Method == "credit" {
				kind, key = "payment.credit", "payment.credit:"+o.ID
			}
			if _, _, err := w.post(ledger.Posting{Kind: kind, IdemKey: key, Currency: "USD", OrderID: &o.ID,
				Lines: []ledger.Line{ledger.L(ledger.CreditCode(o.UserID), reserve), ledger.L(ledger.OrderCode(o.ID), -reserve)}}); err != nil {
				return err
			}
			w.set("credit_applied_cents", reserve)
		}
		switch req.Method {
		case "crypto":
			if _, err := s.createInvoice(w, o, asset, o.Price-reserve, 1); err != nil {
				return err
			}
		case "credit":
			if err := s.fulfil(w, &o); err != nil {
				return err
			}
			w.after = append(w.after, func() { s.Metrics.credited("credit", o.Price, 0) })
		case "stars":
			if o.Origin == "site" {
				if _, err := w.tx.Exec(ctx, `INSERT INTO stars_links (order_id, locale, state, updated_at) VALUES ($1, $2, 'pending', $3)`,
					o.ID, req.Locale, w.now); err != nil {
					return err
				}
				linkNeeded = true
			}
		}
		res = CreateResult{OrderID: o.ID, Ref: o.Ref}
		return nil
	})
	var retry *pgRetry
	if errors.As(err, &retry) {
		return s.CreateOrder(ctx, req, actor)
	}
	if err != nil {
		var pe *Error
		if errors.As(err, &pe) {
			s.Metrics.order(req.Product, req.Method, pe.Code)
		}
		return res, err
	}
	if !res.Replay {
		s.Metrics.order(req.Product, req.Method, "created")
	}
	if linkNeeded {
		s.requestStarsLink(ctx, res.OrderID, req.Username)
	}
	return res, nil
}

type pgRetry struct{}

func (*pgRetry) Error() string { return "payments: retry" }

func (s *Service) checkLimits(w *work, req OrderRequest) error {
	var open, lastHour, lastDay, unpaid, starsDay int64
	var oldestHour, oldestDay *time.Time
	err := w.tx.QueryRow(w.ctx, `SELECT
        count(*) FILTER (WHERE state IN ('open', 'underpaid')),
        count(*) FILTER (WHERE created_at > $2::timestamptz - interval '1 hour'),
        count(*) FILTER (WHERE created_at > $2::timestamptz - interval '1 day'),
        count(*) FILTER (WHERE state = 'expired' AND method = 'crypto' AND settled_at > $2::timestamptz - interval '1 day'),
        count(*) FILTER (WHERE method = 'stars' AND created_at > $2::timestamptz - interval '1 day'),
        min(created_at) FILTER (WHERE created_at > $2::timestamptz - interval '1 hour'),
        min(created_at) FILTER (WHERE created_at > $2::timestamptz - interval '1 day')
        FROM orders WHERE user_id = $1 AND created_at > $2::timestamptz - interval '1 day' OR (user_id = $1 AND state IN ('open', 'underpaid'))`,
		req.UserID, w.now).Scan(&open, &lastHour, &lastDay, &unpaid, &starsDay, &oldestHour, &oldestDay)
	if err != nil {
		return err
	}
	if open >= 2 {
		return fail(http.StatusConflict, "too_many_open_orders")
	}
	retry := func(oldest *time.Time, window time.Duration) *Error {
		e := fail(http.StatusTooManyRequests, "too_many_orders")
		e.RetryAfter = 60
		if oldest != nil {
			e.RetryAfter = max(1, int(math.Ceil(oldest.Add(window).Sub(w.now).Seconds())))
		}
		return e
	}
	if lastHour >= 6 {
		return retry(oldestHour, time.Hour)
	}
	if lastDay >= 20 {
		return retry(oldestDay, 24*time.Hour)
	}
	if req.Method == "stars" && starsDay >= 10 {
		return retry(oldestDay, 24*time.Hour)
	}
	if req.Method == "crypto" {
		if unpaid >= 8 {
			return fail(http.StatusConflict, "too_many_unpaid")
		}
		var total, perAsset int64
		if err := w.tx.QueryRow(w.ctx, `SELECT count(*), count(*) FILTER (WHERE network = $1 AND asset = $2)
            FROM invoices WHERE state IN ('open', 'confirming')`, deref(req.Network), deref(req.Asset)).Scan(&total, &perAsset); err != nil {
			return err
		}
		if total >= 1000 || perAsset >= 400 {
			return fail(http.StatusConflict, "capacity")
		}
	}
	return nil
}

func (s *Service) cryptoPreflight(w *work, network, assetCode string) (registry.Asset, error) {
	if !s.Cfg.CryptoEnabled {
		return registry.Asset{}, fail(http.StatusConflict, "method_unavailable")
	}
	asset, ok := s.Reg.Pair(network, assetCode)
	if !ok {
		return asset, fieldErr("asset", "invalid")
	}
	var enabled bool
	var off []string
	err := w.tx.QueryRow(w.ctx, `SELECT enabled, assets_off FROM network_switches WHERE network = $1`, network).Scan(&enabled, &off)
	if err != nil {
		return asset, err
	}
	if !enabled {
		return asset, fail(http.StatusConflict, "network_unavailable")
	}
	for _, a := range off {
		if a == assetCode {
			return asset, fail(http.StatusConflict, "asset_unavailable")
		}
	}
	if !s.Reg.Usable(asset) {
		return asset, fail(http.StatusConflict, "asset_unavailable")
	}
	if _, ok := s.Cfg.RPC[network]; !ok {
		return asset, fail(http.StatusConflict, "network_unavailable")
	}
	var state string
	err = w.tx.QueryRow(w.ctx, `SELECT state FROM watcher_state WHERE network = $1`, network).Scan(&state)
	if errors.Is(err, pgx.ErrNoRows) || (err == nil && (state == "down" || state == "disabled")) {
		return asset, fail(http.StatusConflict, "network_unavailable")
	}
	if err != nil {
		return asset, err
	}
	if _, _, err := oracle.Current(w.ctx, w.tx, asset.Code, w.now); err != nil {
		if errors.Is(err, oracle.ErrDepeg) || asset.Stable {
			return asset, fail(http.StatusConflict, "asset_unavailable")
		}
		if errors.Is(err, oracle.ErrUnavailable) {
			return asset, fail(http.StatusConflict, "price_unavailable")
		}
		return asset, err
	}
	return asset, nil
}

func (s *Service) fulfil(w *work, o *orderRow) error {
	funds, err := ledger.OrderFunds(w.ctx, w.tx, o.ID)
	if err != nil {
		return err
	}
	if funds < o.Price {
		return errors.New("payments: fulfil without funds")
	}
	excess := funds - o.Price
	if excess > 0 && o.Currency != "USD" {
		return errors.New("payments: excess stars")
	}
	lines := []ledger.Line{ledger.L(ledger.OrderCode(o.ID), funds), ledger.L(ledger.Revenue(o.Currency, o.Product), -o.Price)}
	if excess > 0 {
		lines = append(lines, ledger.Line{Account: ledger.CreditCode(o.UserID), Amount: -excess})
	}
	if _, _, err := w.post(ledger.Posting{Kind: "order.fulfil", IdemKey: "order.fulfil:" + o.ID, Currency: o.Currency,
		OrderID: &o.ID, Lines: lines}); err != nil {
		return err
	}
	kind := "purchase"
	if o.Product == "upgrade" {
		kind = "upgrade"
	}
	if _, err := w.tx.Exec(w.ctx, `INSERT INTO rank_grants (id, user_id, rank, kind, order_id, granted_at) VALUES ($1, $2, $3, $4, $5, $6)`,
		ids.UUIDv7(w.now), o.UserID, o.RankTo, kind, o.ID, w.now); err != nil {
		return err
	}
	w.event("rank.grant")
	change, err := ranks.Recompute(w.ctx, w.tx, w.now, o.UserID)
	if err != nil {
		return err
	}
	w.set("rank", change.Rank)
	w.set("rank_version", change.Version)
	if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'fulfilled', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
		return err
	}
	o.State = "fulfilled"
	if _, err := w.tx.Exec(w.ctx, `UPDATE review_items SET state = 'resolved', resolution = 'remainder_paid', resolved_at = $2
        WHERE order_id = $1 AND kind = 'underpaid' AND state IN ('open', 'waiting_customer')`, o.ID, w.now); err != nil {
		return err
	}
	if excess > 0 {
		state, resolution, resolvedAt := "open", (*string)(nil), (*time.Time)(nil)
		if excess <= 5000 {
			state, resolution, resolvedAt = "auto", ptr("auto_credit"), &w.now
		}
		if _, err := w.tx.Exec(w.ctx, `INSERT INTO review_items (id, kind, state, order_id, details, created_at, resolution, resolved_at)
            VALUES ($1, 'overpaid', $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), state, o.ID,
			map[string]any{"excess_cents": excess}, w.now, resolution, resolvedAt); err != nil {
			return err
		}
		w.event("review.open")
		w.set("excess_cents", excess)
	}
	w.audit("order.fulfil", "order", o.ID, "")
	w.event("order.fulfil")
	return nil
}

func (s *Service) supersede(w *work, o *orderRow) error {
	funds, err := ledger.OrderFunds(w.ctx, w.tx, o.ID)
	if err != nil {
		return err
	}
	if funds > 0 {
		if _, _, err := w.post(ledger.Posting{Kind: "order.to_credit", IdemKey: "order.to_credit:" + o.ID, Currency: "USD",
			OrderID: &o.ID, Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), funds), ledger.L(ledger.CreditCode(o.UserID), -funds)}}); err != nil {
			return err
		}
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'credited', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
		return err
	}
	o.State = "credited"
	if _, err := w.tx.Exec(w.ctx, `UPDATE review_items SET state = 'auto', resolution = 'dismissed', resolved_at = $2
        WHERE order_id = $1 AND kind = 'underpaid' AND state IN ('open', 'waiting_customer')`, o.ID, w.now); err != nil {
		return err
	}
	if _, err := w.tx.Exec(w.ctx, `INSERT INTO review_items (id, kind, state, order_id, details, created_at, resolution, resolved_at)
        VALUES ($1, 'superseded', 'auto', $2, $3, $4, 'auto_credit', $4)`, ids.UUIDv7(w.now), o.ID,
		map[string]any{"credited_cents": funds}, w.now); err != nil {
		return err
	}
	w.audit("order.to_credit", "order", o.ID, "")
	w.event("review.open")
	return nil
}

func (s *Service) settleFunded(w *work, o *orderRow) error {
	rank, _, err := ranks.Current(w.ctx, w.tx, o.UserID)
	if err != nil {
		return err
	}
	st, err := w.account(o.UserID)
	if err != nil {
		return err
	}
	ok, err := eligible(w.ctx, w.tx, o.UserID, o.Product, rank)
	if err != nil {
		return err
	}
	if ok && !st.erased {
		return s.fulfil(w, o)
	}
	return s.supersede(w, o)
}

func eligible(ctx context.Context, q Querier, userID, product, rank string) (bool, error) {
	if !ranks.ProductAllowed(product, rank) {
		return false, nil
	}
	if product != "upgrade" {
		return true, nil
	}
	var refunding bool
	err := q.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM rank_grants g JOIN stars_payments p ON p.order_id = g.order_id
        JOIN stars_refunds r ON r.stars_payment_id = p.id WHERE g.user_id = $1 AND g.revoked_at IS NULL AND r.state = 'requested')`,
		userID).Scan(&refunding)
	if err != nil {
		return false, db.Op("payments: check upgrade eligibility", err)
	}
	return !refunding, nil
}

func (s *Service) transferFunds(w *work, orderID string) (int64, error) {
	var v int64
	err := w.tx.QueryRow(w.ctx, `SELECT COALESCE(sum(e.amount), 0) FROM ledger_txns t JOIN ledger_entries e ON e.txn_id = t.id
        JOIN ledger_accounts a ON a.id = e.account_id
        WHERE t.order_id = $1 AND t.kind = 'payment.crypto' AND a.code = $2`, orderID, ledger.OrderCode(orderID)).Scan(&v)
	return -v, db.Op("payments: read transferred funds", err)
}

func (s *Service) endOrderIfDone(w *work, o *orderRow) error {
	if o.State != "open" && o.State != "underpaid" {
		return nil
	}
	var live int64
	if err := w.tx.QueryRow(w.ctx, `SELECT count(*) FROM invoices WHERE order_id = $1 AND state IN ('open', 'confirming')`,
		o.ID).Scan(&live); err != nil {
		return err
	}
	if live > 0 {
		return nil
	}
	funds, err := ledger.OrderFunds(w.ctx, w.tx, o.ID)
	if err != nil {
		return err
	}
	if funds >= o.Price {
		return s.settleFunded(w, o)
	}
	paid, err := s.transferFunds(w, o.ID)
	if err != nil {
		return err
	}
	if paid > 0 {
		if o.State == "underpaid" {
			return nil
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'underpaid' WHERE id = $1`, o.ID); err != nil {
			return err
		}
		o.State = "underpaid"
		if _, err := w.tx.Exec(w.ctx, `INSERT INTO review_items (id, kind, state, order_id, details, created_at)
            VALUES ($1, 'underpaid', 'waiting_customer', $2, $3, $4) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), o.ID,
			map[string]any{"funded_cents": funds, "price_cents": o.Price}, w.now); err != nil {
			return err
		}
		w.audit("order.underpaid", "order", o.ID, "")
		w.event("review.open")
		return nil
	}
	if o.State == "underpaid" {
		return nil
	}
	if err := s.releaseCredit(w, o, funds); err != nil {
		return err
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'expired', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
		return err
	}
	o.State = "expired"
	w.audit("order.expire", "order", o.ID, "")
	return nil
}

func (s *Service) releaseCredit(w *work, o *orderRow, funds int64) error {
	if funds <= 0 {
		return nil
	}
	_, _, err := w.post(ledger.Posting{Kind: "credit.release", IdemKey: "credit.release:" + o.ID, Currency: "USD", OrderID: &o.ID,
		Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), funds), ledger.L(ledger.CreditCode(o.UserID), -funds)}})
	return err
}

func (s *Service) CancelOrder(ctx context.Context, userID, ref string, actor audit.Actor) (string, error) {
	var orderID string
	err := s.run(ctx, actor, func(w *work) error {
		o, err := w.lockOrderByRef(ref)
		if err != nil {
			return err
		}
		if o.UserID != userID {
			return ErrNotFound
		}
		orderID = o.ID
		if o.State != "open" || o.Method == "credit" {
			return ErrInvalidTransition
		}
		var blocked bool
		if err := w.tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM transfers t JOIN invoices i ON i.id = t.invoice_id
                WHERE i.order_id = $1) OR EXISTS (SELECT 1 FROM stars_payments WHERE order_id = $1)`, o.ID).Scan(&blocked); err != nil {
			return err
		}
		if blocked {
			return ErrInvalidTransition
		}
		return s.cancel(w, &o, "")
	})
	return orderID, err
}

func (s *Service) cancel(w *work, o *orderRow, reason string) error {
	rows, err := w.tx.Query(w.ctx, `SELECT id FROM invoices WHERE order_id = $1 AND state IN ('open', 'confirming') ORDER BY id FOR UPDATE`, o.ID)
	if err != nil {
		return err
	}
	invs, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	for _, id := range invs {
		if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'cancelled', settled_at = $2 WHERE id = $1`, id, w.now); err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE derived_addresses SET state = 'unused' WHERE invoice_id = $1 AND state = 'assigned'`, id); err != nil {
			return err
		}
	}
	funds, err := ledger.OrderFunds(w.ctx, w.tx, o.ID)
	if err != nil {
		return err
	}
	if err := s.releaseCredit(w, o, funds); err != nil {
		return err
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE stars_links SET state = 'failed', link = NULL, updated_at = $2 WHERE order_id = $1`, o.ID, w.now); err != nil {
		return err
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'cancelled', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
		return err
	}
	o.State = "cancelled"
	w.audit("order.cancel", "order", o.ID, reason)
	return nil
}

func (s *Service) Remainder(ctx context.Context, userID, ref, network, assetCode string, actor audit.Actor) (string, error) {
	var orderID string
	err := s.run(ctx, actor, func(w *work) error {
		o, err := w.lockOrderByRef(ref)
		if err != nil {
			return err
		}
		if o.UserID != userID {
			return ErrNotFound
		}
		orderID = o.ID
		if err := w.requireRunning(); err != nil {
			return err
		}
		if o.State != "underpaid" || o.Method != "crypto" {
			return ErrInvalidTransition
		}
		var count int
		var lastExpiry time.Time
		var live int
		if err := w.tx.QueryRow(ctx, `SELECT count(*), max(expires_at), count(*) FILTER (WHERE state IN ('open', 'confirming'))
            FROM invoices WHERE order_id = $1`, o.ID).Scan(&count, &lastExpiry, &live); err != nil {
			return err
		}
		if count >= 3 || live > 0 {
			return ErrInvalidTransition
		}
		if w.now.After(lastExpiry.Add(s.Cfg.LateWindow)) {
			return fail(http.StatusConflict, "order_expired")
		}
		st, err := w.account(o.UserID)
		if err != nil {
			return err
		}
		if st.frozen || st.erased {
			return ErrFrozen
		}
		asset, err := s.cryptoPreflight(w, network, assetCode)
		if err != nil {
			return err
		}
		funds, err := ledger.OrderFunds(ctx, w.tx, o.ID)
		if err != nil {
			return err
		}
		due := o.Price - funds
		if due <= 0 {
			return ErrInvalidTransition
		}
		nw, _ := registry.NetworkByCode(asset.Network)
		due = max(due, nw.MinCents)
		inv, err := s.createInvoice(w, o, asset, due, count+1)
		if err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `UPDATE orders SET expires_at = $2 WHERE id = $1`, o.ID, inv.ExpiresAt); err != nil {
			return err
		}
		w.audit("invoice.remainder", "order", o.ID, "")
		w.set("due_cents", due)
		return nil
	})
	return orderID, err
}

func (s *Service) Claim(ctx context.Context, userID, ref, network, txid string, actor audit.Actor) (string, *string, error) {
	var claimID string
	var outcome *string
	err := s.run(ctx, actor, func(w *work) error {
		o, err := w.lockOrderByRef(ref)
		if err != nil {
			return err
		}
		if o.UserID != userID {
			return ErrNotFound
		}
		if o.Method != "crypto" || !(o.live() || o.State == "review") {
			return ErrInvalidTransition
		}
		var onNetwork bool
		if err := w.tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM invoices WHERE order_id = $1 AND network = $2)`, o.ID,
			network).Scan(&onNetwork); err != nil {
			return err
		}
		if !onNetwork {
			return fieldErr("network", "invalid")
		}
		err = w.tx.QueryRow(ctx, `SELECT id, outcome FROM claims WHERE order_id = $1 AND network = $2 AND txid = $3`,
			o.ID, network, txid).Scan(&claimID, &outcome)
		if err == nil {
			return nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		var n int
		if err := w.tx.QueryRow(ctx, `SELECT count(*) FROM claims WHERE order_id = $1`, o.ID).Scan(&n); err != nil {
			return err
		}
		if n >= 3 {
			return fail(http.StatusConflict, "too_many")
		}
		claimID = ids.UUIDv7(w.now)
		if _, err := w.tx.Exec(ctx, `INSERT INTO claims (id, order_id, network, txid, created_at) VALUES ($1, $2, $3, $4, $5)`,
			claimID, o.ID, network, txid, w.now); err != nil {
			return err
		}
		w.audit("claim.add", "order", o.ID, "")
		w.set("claim_id", claimID)
		w.set("network", network)
		return nil
	})
	return claimID, outcome, err
}

func (s *Service) RetryStarsLink(ctx context.Context, userID, ref, username string) (string, error) {
	var orderID string
	err := s.run(ctx, audit.System, func(w *work) error {
		o, err := w.order(`ref = $1`, ref, false)
		if err != nil {
			return err
		}
		if o.UserID != userID {
			return ErrNotFound
		}
		orderID = o.ID
		var state string
		err = w.tx.QueryRow(ctx, `SELECT state FROM stars_links WHERE order_id = $1 FOR UPDATE`, o.ID).Scan(&state)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrInvalidTransition
		}
		if err != nil {
			return err
		}
		if o.State != "open" || o.Method != "stars" || state == "ready" || !w.now.Before(o.ExpiresAt) {
			return ErrInvalidTransition
		}
		_, err = w.tx.Exec(ctx, `UPDATE stars_links SET state = 'pending', updated_at = $2 WHERE order_id = $1`, o.ID, w.now)
		return err
	})
	if err != nil {
		return orderID, err
	}
	s.requestStarsLink(ctx, orderID, username)
	return orderID, nil
}

func (s *Service) requestStarsLink(ctx context.Context, orderID, username string) {
	o, err := scanOrder(s.Pool.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE id = $1`, orderID))
	if err != nil {
		return
	}
	var locale string
	if err := s.Pool.QueryRow(ctx, `SELECT locale FROM stars_links WHERE order_id = $1`, orderID).Scan(&locale); err != nil {
		return
	}
	callCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
	defer cancel()
	link, err := s.Stars.InvoiceLink(callCtx, StarsLinkRequest{OrderID: o.ID, UserID: o.UserID, Username: username,
		Product: o.Product, RankTo: o.RankTo, Stars: o.Price, ExpiresAt: o.ExpiresAt.UTC().Format(time.RFC3339), Locale: locale})
	state := "ready"
	if err != nil {
		state, link = "failed", ""
		s.Log.Warn("stars_link_failed")
	}
	var linkArg *string
	if link != "" {
		linkArg = &link
	}
	writeCtx, cancelWrite := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
	defer cancelWrite()
	if _, err := s.Pool.Exec(writeCtx, `UPDATE stars_links SET state = $2, link = $3, updated_at = $4,
        attempts = LEAST(attempts + 1, 100) WHERE order_id = $1 AND state = 'pending'`, o.ID, state, linkArg, s.Clock.Now()); err != nil {
		s.Log.Warn("stars_link_update_failed", "kind", db.Code(err))
	}
}

func (s *Service) Sweep(ctx context.Context) error {
	now := s.Clock.Now()
	rows, err := s.Pool.Query(ctx, `SELECT i.id FROM invoices i WHERE i.state = 'open' AND i.expires_at < $1
        AND (i.expires_at < $2 OR EXISTS (SELECT 1 FROM watcher_state ws WHERE ws.network = i.network
                                          AND ws.last_ok_at > i.expires_at + $3::interval))
        ORDER BY i.expires_at LIMIT 100`, now.Add(-matchGrace), now.Add(-s.Cfg.LateWindow), matchGrace)
	if err != nil {
		return err
	}
	invoiceIDs, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	for _, id := range invoiceIDs {
		if err := s.expireInvoice(ctx, id); err != nil {
			return err
		}
	}
	rows, err = s.Pool.Query(ctx, `SELECT id FROM orders WHERE state = 'open' AND method IN ('stars', 'credit') AND expires_at < $1
        ORDER BY expires_at LIMIT 100`, now)
	if err != nil {
		return err
	}
	starsOrders, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	for _, id := range starsOrders {
		if err := s.run(ctx, audit.System, func(w *work) error {
			o, err := w.lockOrderByID(id)
			if err != nil || o.State != "open" || !w.now.After(o.ExpiresAt) {
				return err
			}
			var paid bool
			if err := w.tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM stars_payments WHERE order_id = $1 AND state IN ('credited', 'refund_requested', 'refunded'))`,
				o.ID).Scan(&paid); err != nil || paid {
				return err
			}
			funds, err := ledger.OrderFunds(ctx, w.tx, o.ID)
			if err != nil {
				return err
			}
			if o.Currency == "USD" {
				if err := s.releaseCredit(w, &o, funds); err != nil {
					return err
				}
			}
			if _, err := w.tx.Exec(ctx, `UPDATE orders SET state = 'expired', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
				return err
			}
			w.audit("order.expire", "order", o.ID, "")
			return nil
		}); err != nil {
			return err
		}
	}
	rows, err = s.Pool.Query(ctx, `SELECT o.id FROM orders o WHERE o.state = 'underpaid' AND o.expires_at < $1
        AND NOT EXISTS (SELECT 1 FROM invoices i WHERE i.order_id = o.id AND i.state IN ('open', 'confirming'))
        ORDER BY o.expires_at LIMIT 100`, now.Add(-s.Cfg.LateWindow))
	if err != nil {
		return err
	}
	stale, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	for _, id := range stale {
		if err := s.run(ctx, audit.System, func(w *work) error {
			o, err := w.lockOrderByID(id)
			if err != nil || o.State != "underpaid" {
				return err
			}
			if _, err := w.tx.Exec(ctx, `UPDATE orders SET state = 'review' WHERE id = $1`, o.ID); err != nil {
				return err
			}
			if _, err := w.tx.Exec(ctx, `UPDATE review_items SET state = 'open' WHERE order_id = $1 AND kind = 'underpaid'
                AND state = 'waiting_customer'`, o.ID); err != nil {
				return err
			}
			w.audit("review.open", "order", o.ID, "")
			return nil
		}); err != nil {
			return err
		}
	}
	return reservations.Sweep(ctx, s.Pool, now)
}

const (
	matchGrace  = 120 * time.Second
	maxDueCents = 100000
)

func (s *Service) expireInvoice(ctx context.Context, invoiceID string) error {
	return s.run(ctx, audit.System, func(w *work) error {
		var orderID string
		if err := w.tx.QueryRow(ctx, `SELECT order_id FROM invoices WHERE id = $1`, invoiceID).Scan(&orderID); err != nil {
			return err
		}
		o, err := w.lockOrderByID(orderID)
		if err != nil {
			return err
		}
		var state string
		var expires time.Time
		var watched bool
		if err := w.tx.QueryRow(ctx, `SELECT i.state, i.expires_at, EXISTS (SELECT 1 FROM watcher_state ws WHERE ws.network = i.network
                AND ws.last_ok_at > i.expires_at + $2::interval) FROM invoices i WHERE i.id = $1 FOR UPDATE OF i`,
			invoiceID, matchGrace).Scan(&state, &expires, &watched); err != nil {
			return err
		}
		if state != "open" || !w.now.After(expires.Add(matchGrace)) || (!watched && !w.now.After(expires.Add(s.Cfg.LateWindow))) {
			return nil
		}
		next, err := s.invoiceEndState(w, invoiceID)
		if err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `UPDATE invoices SET state = $2, settled_at = $3 WHERE id = $1`, invoiceID, next, w.now); err != nil {
			return err
		}
		if next == "expired" {
			if _, err := w.tx.Exec(ctx, `UPDATE derived_addresses SET state = 'unused' WHERE invoice_id = $1 AND state = 'assigned'`,
				invoiceID); err != nil {
				return err
			}
		}
		w.audit("order.expire", "invoice", invoiceID, "")
		w.event("invoice." + next)
		return s.endOrderIfDone(w, &o)
	})
}

func (s *Service) invoiceEndState(w *work, invoiceID string) (string, error) {
	var credited, value, due int64
	err := w.tx.QueryRow(w.ctx, `SELECT count(t.id), COALESCE(sum(t.value_cents), 0), i.due_cents FROM invoices i
        LEFT JOIN transfers t ON t.invoice_id = i.id AND t.state = 'final' WHERE i.id = $1 GROUP BY i.due_cents`,
		invoiceID).Scan(&credited, &value, &due)
	switch {
	case err != nil:
		return "", db.Op("payments: read the end state of an invoice", err)
	case credited == 0:
		return "expired", nil
	case value >= due:
		return "paid", nil
	}
	return "partial", nil
}

func enqueueStarsRefund(w *work, refundID string, attempt int, chargeID string, payer int64) error {
	return outbox.Enqueue(w.ctx, w.tx, w.now, outbox.Tgbot, outbox.StarsRefund, "stars.refund:"+refundID+":"+strconv.Itoa(attempt), map[string]any{
		"refund_id": refundID, "charge_id": chargeID, "payer_tg_id": payer,
	})
}
