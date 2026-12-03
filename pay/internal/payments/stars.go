package payments

import (
	"context"
	"errors"
	"net/http"
	"regexp"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/ranks"
)

type PrecheckRequest struct {
	OrderID string
	Stars   int64
	Payer   int64
	Origin  string
}

func (s *Service) Precheck(ctx context.Context, req PrecheckRequest) (bool, string, error) {
	tx, err := s.Pool.Begin(ctx)
	if err != nil {
		return false, "", err
	}
	defer func() {
		rctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), db.RollbackTimeout)
		defer cancel()
		_ = tx.Rollback(rctx)
	}()
	w := &work{ctx: ctx, tx: tx, now: s.Clock.Now()}
	o, err := w.order(`id = $1`, req.OrderID, false)
	if errors.Is(err, ErrNotFound) {
		return false, "not_available", nil
	}
	if err != nil {
		return false, "", err
	}
	if o.Method != "stars" || o.Origin != req.Origin || o.Price != req.Stars {
		return false, "not_available", nil
	}
	var credited bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM stars_payments WHERE order_id = $1
        AND state IN ('credited', 'refund_requested', 'refunded'))`, o.ID).Scan(&credited); err != nil {
		return false, "", err
	}
	if credited || o.State == "fulfilled" {
		return false, "paid", nil
	}
	if o.State != "open" || !w.now.Before(o.ExpiresAt) {
		return false, "expired", nil
	}
	st, err := w.account(o.UserID)
	if err != nil {
		return false, "", err
	}
	if st.frozen || st.erased {
		return false, "frozen", nil
	}
	if !s.Cfg.StarsEnabled {
		return false, "not_available", nil
	}
	if p, err := w.paused(); err != nil || p {
		return false, "not_available", err
	}
	rank, _, err := ranks.Current(ctx, tx, o.UserID)
	if err != nil {
		return false, "", err
	}
	if ok, err := eligible(ctx, tx, o.UserID, o.Product, rank); err != nil || !ok {
		return false, "not_available", err
	}
	var today int64
	if err := tx.QueryRow(ctx, `SELECT count(*) FROM stars_payments p JOIN orders o ON o.id = p.order_id
        WHERE o.user_id = $1 AND p.received_at > $2 AND p.state IN ('credited', 'refund_requested', 'refunded')`,
		o.UserID, w.now.Add(-24*time.Hour)).Scan(&today); err != nil {
		return false, "", err
	}
	if today >= 10 {
		return false, "not_available", nil
	}
	return true, "", nil
}

type StarsPaymentRequest struct {
	ChargeID         string
	ProviderChargeID *string
	OrderID          string
	Payer            int64
	Stars            int64
	Source           string
}

type StarsPaymentResult struct {
	State     string
	Duplicate bool
}

func paymentOutcome(state string) string {
	if state == "auto_refund" || state == "auto_refunded" {
		return "auto_refund"
	}
	return "credited"
}

func (s *Service) StarsPayment(ctx context.Context, req StarsPaymentRequest) (StarsPaymentResult, error) {
	var res StarsPaymentResult
	err := s.run(ctx, audit.Tgbot, func(w *work) error {
		res = StarsPaymentResult{}
		var existing string
		err := w.tx.QueryRow(ctx, `SELECT state FROM stars_payments WHERE charge_id = $1`, req.ChargeID).Scan(&existing)
		if err == nil {
			res = StarsPaymentResult{State: paymentOutcome(existing), Duplicate: true}
			return nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		o, err := w.lockOrderByID(req.OrderID)
		if errors.Is(err, ErrNotFound) {
			return fail(http.StatusNotFound, "unknown_order")
		}
		if err != nil {
			return err
		}
		if o.Method != "stars" {
			return fail(http.StatusNotFound, "unknown_order")
		}
		err = w.tx.QueryRow(ctx, `SELECT state FROM stars_payments WHERE charge_id = $1`, req.ChargeID).Scan(&existing)
		if err == nil {
			res = StarsPaymentResult{State: paymentOutcome(existing), Duplicate: true}
			return nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		var already bool
		if err := w.tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM stars_payments WHERE order_id = $1
            AND state IN ('credited', 'refund_requested', 'refunded'))`, o.ID).Scan(&already); err != nil {
			return err
		}
		rank, _, err := ranks.Current(ctx, w.tx, o.UserID)
		if err != nil {
			return err
		}
		st, err := w.account(o.UserID)
		if err != nil {
			return err
		}
		allowed, err := eligible(ctx, w.tx, o.UserID, o.Product, rank)
		if err != nil {
			return err
		}
		fulfil := o.State == "open" && !already && req.Stars == o.Price && allowed && !st.frozen && !st.erased
		state := "credited"
		if !fulfil {
			state = "auto_refund"
		}
		paymentID := ids.UUIDv7(w.now)
		if _, err := w.tx.Exec(ctx, `INSERT INTO stars_payments (id, charge_id, provider_charge_id, order_id, payer_tg_id, stars,
            source, state, received_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)`, paymentID, req.ChargeID,
			req.ProviderChargeID, o.ID, req.Payer, req.Stars, req.Source, state, w.now); err != nil {
			return err
		}
		if _, _, err := w.post(ledger.Posting{Kind: "payment.stars", IdemKey: "payment.stars:" + req.ChargeID, Currency: "XTR",
			OrderID: &o.ID, StarsPaymentID: &paymentID,
			Lines: []ledger.Line{ledger.L(ledger.ReceiptsStars, req.Stars), ledger.L(ledger.OrderCode(o.ID), -req.Stars)}}); err != nil {
			return err
		}
		w.audit("stars.payment", "stars_payment", paymentID, "")
		w.set("order_id", o.ID)
		w.set("stars", req.Stars)
		w.set("source", req.Source)
		if fulfil {
			if err := s.fulfil(w, &o); err != nil {
				return err
			}
			w.after = append(w.after, func() { s.Metrics.credited("stars", 0, req.Stars) })
		} else {
			refundID := ids.UUIDv7(w.now)
			if _, err := w.tx.Exec(ctx, `INSERT INTO stars_refunds (id, stars_payment_id, kind, state, attempts, created_at)
                VALUES ($1, $2, 'auto', 'requested', 1, $3)`, refundID, paymentID, w.now); err != nil {
				return err
			}
			if err := enqueueStarsRefund(w, refundID, 1, req.ChargeID, req.Payer); err != nil {
				return err
			}
			w.event("stars.auto_refund")
		}
		res = StarsPaymentResult{State: paymentOutcome(state)}
		return nil
	})
	return res, err
}

type starsPaymentRow struct {
	ID       string
	ChargeID string
	OrderID  string
	Payer    int64
	Stars    int64
	State    string
}

func (w *work) starsPayment(where string, arg any, lock bool) (starsPaymentRow, error) {
	q := `SELECT id, charge_id, order_id, payer_tg_id, stars, state FROM stars_payments WHERE ` + where
	if lock {
		q += ` FOR UPDATE`
	}
	var p starsPaymentRow
	err := w.tx.QueryRow(w.ctx, q, arg).Scan(&p.ID, &p.ChargeID, &p.OrderID, &p.Payer, &p.Stars, &p.State)
	if errors.Is(err, pgx.ErrNoRows) {
		return p, ErrNotFound
	}
	return p, db.Op("payments: read a stars payment", err)
}

func (s *Service) lockStarsPayment(w *work, where string, arg any) (starsPaymentRow, orderRow, error) {
	p, err := w.starsPayment(where, arg, false)
	if err != nil {
		return p, orderRow{}, err
	}
	o, err := w.lockOrderByID(p.OrderID)
	if err != nil {
		return p, o, err
	}
	p, err = w.starsPayment(`id = $1`, p.ID, true)
	return p, o, err
}

var refundCode = regexp.MustCompile(`^[a-z][a-z0-9_]{0,63}$`)

func (s *Service) StarsRefundResult(ctx context.Context, refundID, outcome string, code *string) error {
	return s.run(ctx, audit.Tgbot, func(w *work) error {
		var paymentID string
		err := w.tx.QueryRow(ctx, `SELECT stars_payment_id FROM stars_refunds WHERE id = $1`, refundID).Scan(&paymentID)
		if errors.Is(err, pgx.ErrNoRows) {
			return ErrNotFound
		}
		if err != nil {
			return err
		}
		p, o, err := s.lockStarsPayment(w, `id = $1`, paymentID)
		if err != nil {
			return err
		}
		var kind, state string
		if err := w.tx.QueryRow(ctx, `SELECT kind, state FROM stars_refunds WHERE id = $1 FOR UPDATE`, refundID).Scan(&kind, &state); err != nil {
			return err
		}
		if state != "requested" {
			return nil
		}
		if outcome == "refunded" {
			return s.completeStarsRefund(w, p, &o, refundID, kind)
		}
		c := "tg_failed"
		if code != nil && refundCode.MatchString(*code) {
			c = *code
		}
		if _, err := w.tx.Exec(ctx, `UPDATE stars_refunds SET state = 'failed', last_error = $2 WHERE id = $1`, refundID, c); err != nil {
			return err
		}
		if p.State == "refund_requested" {
			if _, err := w.tx.Exec(ctx, `UPDATE stars_payments SET state = 'credited' WHERE id = $1`, p.ID); err != nil {
				return err
			}
		}
		w.audit("stars.refund_failed", "stars_refund", refundID, "")
		w.set("code", c)
		w.after = append(w.after, func() { s.Metrics.refund("stars", "failed") })
		return nil
	})
}

func (s *Service) completeStarsRefund(w *work, p starsPaymentRow, o *orderRow, refundID, kind string) error {
	if p.State == "auto_refund" {
		if _, _, err := w.post(ledger.Posting{Kind: "refund.stars_unfulfilled", IdemKey: "refund.stars_unfulfilled:" + p.ID,
			Currency: "XTR", OrderID: &o.ID, StarsPaymentID: &p.ID,
			Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), p.Stars), ledger.L(ledger.RefundsStars, -p.Stars)}}); err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE stars_payments SET state = 'auto_refunded' WHERE id = $1`, p.ID); err != nil {
			return err
		}
	} else {
		if _, _, err := w.post(ledger.Posting{Kind: "refund.stars", IdemKey: "refund.stars:" + p.ID, Currency: "XTR",
			OrderID: &o.ID, StarsPaymentID: &p.ID,
			Lines: []ledger.Line{ledger.L(ledger.Revenue("XTR", o.Product), p.Stars), ledger.L(ledger.RefundsStars, -p.Stars)}}); err != nil {
			return err
		}
		if err := revokeOrderGrant(w, o.ID, "refund", nil, nil); err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'refunded' WHERE id = $1 AND state = 'fulfilled'`, o.ID); err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE stars_payments SET state = 'refunded' WHERE id = $1`, p.ID); err != nil {
			return err
		}
		if _, err := ranks.Recompute(w.ctx, w.tx, w.now, o.UserID); err != nil {
			return err
		}
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE stars_refunds SET state = 'done', done_at = $2, last_error = NULL WHERE id = $1`,
		refundID, w.now); err != nil {
		return err
	}
	w.audit("stars.refund_done", "stars_refund", refundID, "")
	w.set("kind", kind)
	w.set("stars", p.Stars)
	w.after = append(w.after, func() { s.Metrics.refund("stars", "done") })
	return nil
}

func (s *Service) StarsRefunded(ctx context.Context, chargeID string) (bool, error) {
	known := false
	err := s.run(ctx, audit.Tgbot, func(w *work) error {
		p, o, err := s.lockStarsPayment(w, `charge_id = $1`, chargeID)
		if errors.Is(err, ErrNotFound) {
			known = false
			target := chargeID
			if len(target) > 64 {
				target = target[:64]
			}
			w.audit("stars.external_refund", "stars_payment", target, "")
			w.set("orphan", true)
			w.set("charge_id", chargeID)
			return nil
		}
		if err != nil {
			return err
		}
		known = true
		var refundID, kind, state string
		err = w.tx.QueryRow(ctx, `SELECT id, kind, state FROM stars_refunds WHERE stars_payment_id = $1 FOR UPDATE`, p.ID).Scan(&refundID, &kind, &state)
		hasRefund := err == nil
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		switch p.State {
		case "refunded", "auto_refunded":
			return nil
		case "refund_requested", "auto_refund":
			if hasRefund && state == "requested" {
				return s.completeStarsRefund(w, p, &o, refundID, kind)
			}
		}
		if !hasRefund {
			refundID = ids.UUIDv7(w.now)
			if _, err := w.tx.Exec(ctx, `INSERT INTO stars_refunds (id, stars_payment_id, kind, state, created_at)
                VALUES ($1, $2, 'external', 'requested', $3)`, refundID, p.ID, w.now); err != nil {
				return err
			}
		} else if _, err := w.tx.Exec(ctx, `UPDATE stars_refunds SET state = 'requested' WHERE id = $1`, refundID); err != nil {
			return err
		}
		w.audit("stars.external_refund", "stars_payment", p.ID, "")
		if err := s.completeStarsRefund(w, p, &o, refundID, "external"); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `INSERT INTO review_items (id, kind, state, order_id, stars_payment_id, details, created_at,
            resolution, resolved_at) VALUES ($1, 'stars_external_refund', 'auto', $2, $3, $4, $5, 'refunded', $5)`,
			ids.UUIDv7(w.now), o.ID, p.ID, map[string]any{"charge_id": chargeID}, w.now); err != nil {
			return err
		}
		w.event("review.open")
		return nil
	})
	return known, err
}

func (w *work) checkLIFO(o orderRow) error {
	if o.Product != "rich" {
		return nil
	}
	var baseOfUpgrade bool
	err := w.tx.QueryRow(w.ctx, `SELECT EXISTS (SELECT 1 FROM rank_grants WHERE user_id = $1 AND kind = 'upgrade' AND revoked_at IS NULL)`,
		o.UserID).Scan(&baseOfUpgrade)
	if err != nil {
		return db.Op("payments: check the refund order", err)
	}
	if baseOfUpgrade {
		return fail(http.StatusConflict, "refund_order_not_latest")
	}
	return nil
}

func (s *Service) AdminStarsRefund(ctx context.Context, paymentID, reason string, admin audit.Actor) error {
	return s.run(ctx, admin, func(w *work) error {
		if err := w.requireRunning(); err != nil {
			return err
		}
		p, o, err := s.lockStarsPayment(w, `id = $1`, paymentID)
		if err != nil {
			return err
		}
		var refundID, kind, state string
		var attempts int
		err = w.tx.QueryRow(ctx, `SELECT id, kind, state, attempts FROM stars_refunds WHERE stars_payment_id = $1 FOR UPDATE`,
			p.ID).Scan(&refundID, &kind, &state, &attempts)
		hasRefund := err == nil
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		switch p.State {
		case "credited":
			if hasRefund && state != "failed" {
				return fail(http.StatusConflict, "refund_not_allowed")
			}
			if o.State != "fulfilled" {
				return fail(http.StatusConflict, "refund_not_allowed")
			}
			if err := w.checkLIFO(o); err != nil {
				return err
			}
		case "auto_refund":
			if !hasRefund || state != "failed" {
				return fail(http.StatusConflict, "refund_not_allowed")
			}
		default:
			return fail(http.StatusConflict, "refund_not_allowed")
		}
		if !hasRefund {
			refundID = ids.UUIDv7(w.now)
		}
		sealed, err := w.sealReason("stars_refunds", "reason", refundID, reason)
		if err != nil {
			return err
		}
		if hasRefund {
			attempts++
			if attempts > 100 {
				return fail(http.StatusConflict, "refund_not_allowed")
			}
			if _, err := w.tx.Exec(ctx, `UPDATE stars_refunds SET state = 'requested', attempts = $2, last_error = NULL,
                requested_by = COALESCE(requested_by, $3),
                reason_sealed = CASE WHEN reason IS NULL AND reason_sealed IS NULL THEN $4 ELSE reason_sealed END WHERE id = $1`,
				refundID, attempts, admin.ID, sealed); err != nil {
				return err
			}
		} else {
			attempts = 1
			if _, err := w.tx.Exec(ctx, `INSERT INTO stars_refunds (id, stars_payment_id, kind, requested_by, reason_sealed, state, attempts,
                created_at) VALUES ($1, $2, 'admin', $3, $4, 'requested', 1, $5)`, refundID, p.ID, admin.ID, sealed, w.now); err != nil {
				return err
			}
		}
		if p.State == "credited" {
			if _, err := w.tx.Exec(ctx, `UPDATE stars_payments SET state = 'refund_requested' WHERE id = $1`, p.ID); err != nil {
				return err
			}
		}
		if err := enqueueStarsRefund(w, refundID, attempts, p.ChargeID, p.Payer); err != nil {
			return err
		}
		w.audit("stars.refund_request", "stars_payment", p.ID, reason)
		w.set("refund_id", refundID)
		w.set("attempt", attempts)
		return nil
	})
}

type CryptoRefund struct {
	Network string
	Asset   string
	Amount  string
	TxID    string
}

func (s *Service) AdminOrderRefund(ctx context.Context, ref string, r CryptoRefund, reason string, admin audit.Actor) (string, error) {
	var orderID string
	err := s.run(ctx, admin, func(w *work) error {
		if err := w.requireRunning(); err != nil {
			return err
		}
		o, err := w.lockOrderByRef(ref)
		if err != nil {
			return err
		}
		orderID = o.ID
		if o.State != "fulfilled" || o.Currency != "USD" {
			return fail(http.StatusConflict, "refund_not_allowed")
		}
		if err := w.checkLIFO(o); err != nil {
			return err
		}
		amount, err := s.parseRefund(r)
		if err != nil {
			return err
		}
		refundID := ids.UUIDv7(w.now)
		sealed, err := w.sealReason("crypto_refunds", "reason", refundID, reason)
		if err != nil {
			return err
		}
		_, err = w.tx.Exec(ctx, `INSERT INTO crypto_refunds (id, order_id, user_id, network, asset, amount_atomic, value_cents, txid,
            recorded_by, reason_sealed, created_at) VALUES ($1, $2, $3, $4, $5, $6::numeric, $7, $8, $9, $10, $11)
            ON CONFLICT (network, txid) DO NOTHING`, refundID, o.ID, o.UserID, r.Network, r.Asset, amount, o.Price, r.TxID,
			admin.ID, sealed, w.now)
		if err != nil {
			return err
		}
		if done, err := cryptoRefundInserted(w, refundID); err != nil || !done {
			if err == nil {
				err = ErrDuplicate
			}
			return err
		}
		if _, _, err := w.post(ledger.Posting{Kind: "refund.crypto", IdemKey: "refund.crypto:" + o.ID, Currency: "USD", OrderID: &o.ID,
			Lines: []ledger.Line{ledger.L(ledger.Revenue("USD", o.Product), o.Price), ledger.L(ledger.Refunds(r.Network, r.Asset), -o.Price)}}); err != nil {
			return err
		}
		if err := revokeOrderGrant(w, o.ID, "refund", nil, nil); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `UPDATE orders SET state = 'refunded' WHERE id = $1`, o.ID); err != nil {
			return err
		}
		if _, err := ranks.Recompute(ctx, w.tx, w.now, o.UserID); err != nil {
			return err
		}
		w.audit("order.refund", "order", o.ID, reason)
		w.set("crypto_refund_id", refundID)
		w.set("network", r.Network)
		w.set("asset", r.Asset)
		w.set("amount", amount)
		w.after = append(w.after, func() { s.Metrics.refund("crypto", "done") })
		return nil
	})
	return orderID, err
}

func cryptoRefundInserted(w *work, id string) (bool, error) {
	var ok bool
	err := w.tx.QueryRow(w.ctx, `SELECT EXISTS (SELECT 1 FROM crypto_refunds WHERE id = $1)`, id).Scan(&ok)
	return ok, db.Op("payments: look up a crypto refund", err)
}
