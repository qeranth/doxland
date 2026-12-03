package payments

import (
	"context"
	"encoding/json"
	"errors"
	"math/big"
	"net/http"
	"slices"
	"strings"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/money"
	"doxland/pay/internal/oracle"
)

var Allowed = map[string][]string{
	"underpaid":             {"accept_shortfall", "to_credit", "refunded"},
	"overpaid":              {"refunded", "dismissed"},
	"late":                  {"credit_order", "to_credit", "refunded", "ignored"},
	"large":                 {"credit_order", "to_credit", "refunded", "ignored"},
	"wrong_asset":           {"credit_order", "to_credit", "refunded", "ignored"},
	"wrong_amount":          {"credit_order", "to_credit", "refunded", "ignored"},
	"unmatched":             {"credit_order", "to_credit", "refunded", "ignored"},
	"ambiguous":             {"credit_order", "to_credit", "refunded", "ignored"},
	"account_closed":        {"refunded", "ignored"},
	"unattributed":          {"to_credit", "refunded", "ignored"},
	"disputed":              {"dismissed"},
	"post_final_reorg":      {"dismissed"},
	"superseded":            {"dismissed"},
	"claim":                 {"dismissed"},
	"stars_external_refund": {"dismissed"},
}

type ResolveRequest struct {
	ItemID     string
	Action     string
	OrderRef   *string
	UserID     *string
	ValueCents *int64
	Refund     *CryptoRefund
	Reason     string
}

type reviewRow struct {
	ID          string
	Kind        string
	State       string
	TransferID  *string
	OrderID     *string
	StarsID     *string
	SuggestedID *string
	Details     map[string]any
}

func (w *work) reviewItem(id string, lock bool) (reviewRow, error) {
	q := `SELECT id, kind, state, transfer_id, order_id, stars_payment_id, suggested_order_id, details::text FROM review_items WHERE id = $1`
	if lock {
		q += ` FOR UPDATE`
	}
	var r reviewRow
	var details string
	err := w.tx.QueryRow(w.ctx, q, id).Scan(&r.ID, &r.Kind, &r.State, &r.TransferID, &r.OrderID, &r.StarsID, &r.SuggestedID, &details)
	if errors.Is(err, pgx.ErrNoRows) {
		return r, ErrNotFound
	}
	if err != nil {
		return r, err
	}
	dec := json.NewDecoder(strings.NewReader(details))
	dec.UseNumber()
	err = dec.Decode(&r.Details)
	return r, err
}

func (s *Service) parseRefund(r CryptoRefund) (string, error) {
	if _, ok := s.Reg.Pair(r.Network, r.Asset); !ok {
		return "", fieldErr("refund", "invalid")
	}
	amount, err := money.ParseAtomic(r.Amount)
	if err != nil || amount.Sign() <= 0 {
		return "", fieldErr("amount", "invalid")
	}
	if _, err := address.ParseTxID(r.Network, r.TxID); err != nil {
		return "", fieldErr("txid", "invalid")
	}
	return amount.String(), nil
}

func (s *Service) resolutionValue(w *work, t transferRow, quoteInvoice *invoiceRow) (int64, error) {
	asset, _ := s.Reg.Pair(t.Network, t.Asset)
	if asset.Stable {
		return money.ValueAt(t.Amount, asset.Decimals, big.NewInt(oracle.PegRate)), nil
	}
	rate, spread, err := oracle.Current(w.ctx, w.tx, asset.Code, w.now)
	if err != nil {
		if errors.Is(err, oracle.ErrUnavailable) || errors.Is(err, oracle.ErrDepeg) {
			return 0, fail(http.StatusServiceUnavailable, "price_unavailable")
		}
		return 0, err
	}
	rq := money.QuoteRate(rate, spread)
	if quoteInvoice != nil && quoteInvoice.Asset == t.Asset && quoteInvoice.quoteRate().Cmp(rq) < 0 {
		rq = quoteInvoice.quoteRate()
	}
	return money.ValueAt(t.Amount, asset.Decimals, rq), nil
}

func (s *Service) Resolve(ctx context.Context, req ResolveRequest, admin audit.Actor) error {
	return s.run(ctx, admin, func(w *work) error {
		if err := w.requireRunning(); err != nil {
			return err
		}
		item, err := w.reviewItem(req.ItemID, false)
		if err != nil {
			return err
		}
		if !slices.Contains(Allowed[item.Kind], req.Action) {
			return ErrNotAllowed
		}
		users := map[string]bool{}
		var subject *orderRow
		if item.OrderID != nil {
			o, err := w.order(`id = $1`, *item.OrderID, false)
			if err != nil {
				return err
			}
			users[o.UserID] = true
		}
		var target *orderRow
		if req.Action == "credit_order" {
			if req.OrderRef == nil {
				return fieldErr("order_ref", "required")
			}
			o, err := w.order(`ref = $1`, *req.OrderRef, false)
			if err != nil {
				return fieldErr("order_ref", "invalid")
			}
			users[o.UserID] = true
			target = &o
		}
		if req.Action == "to_credit" && item.TransferID != nil {
			if req.UserID == nil {
				return fieldErr("user_id", "required")
			}
			users[*req.UserID] = true
		}
		keys := make([]string, 0, len(users))
		for u := range users {
			keys = append(keys, u)
		}
		slices.Sort(keys)
		for _, u := range keys {
			if err := w.lockUser(u); err != nil {
				return err
			}
		}
		if item.OrderID != nil {
			o, err := w.order(`id = $1`, *item.OrderID, true)
			if err != nil {
				return err
			}
			subject = &o
		}
		if target != nil {
			o, err := w.order(`id = $1`, target.ID, true)
			if err != nil {
				return err
			}
			target = &o
		}
		var t *transferRow
		if item.TransferID != nil {
			tr, err := w.transfer(*item.TransferID, true)
			if err != nil {
				return err
			}
			t = &tr
		}
		item, err = w.reviewItem(req.ItemID, true)
		if err != nil {
			return err
		}
		if item.State != "open" && item.State != "waiting_customer" {
			return ErrStale
		}
		w.audit("review.resolve", "review", item.ID, req.Reason)
		w.set("kind", item.Kind)
		w.set("resolution", req.Action)
		if err := s.applyResolution(w, req, item, subject, target, t, admin); err != nil {
			return err
		}
		sealed, err := w.sealReason("review_items", "resolution_reason", item.ID, req.Reason)
		if err != nil {
			return err
		}
		_, err = w.tx.Exec(ctx, `UPDATE review_items SET state = 'resolved', resolution = $2, resolved_at = $3, resolved_by = $4,
            resolution_reason_sealed = $5 WHERE id = $1`, item.ID, req.Action, w.now, admin.ID, sealed)
		return err
	})
}

func (s *Service) applyResolution(w *work, req ResolveRequest, item reviewRow, subject, target *orderRow, t *transferRow, admin audit.Actor) error {
	switch req.Action {
	case "dismissed":
		return nil
	case "ignored":
		if t == nil {
			return ErrNotAllowed
		}
		_, err := w.tx.Exec(w.ctx, `UPDATE transfers SET match = 'ignored', invoice_id = NULL WHERE id = $1 AND match <> 'matched'`, t.ID)
		return err
	case "accept_shortfall":
		if subject == nil || (subject.State != "underpaid" && subject.State != "review") {
			return ErrStale
		}
		funds, err := ledger.OrderFunds(w.ctx, w.tx, subject.ID)
		if err != nil {
			return err
		}
		if short := subject.Price - funds; short > 0 {
			if _, _, err := w.post(ledger.Posting{Kind: "review.shortfall", IdemKey: "review.shortfall:" + item.ID, Currency: "USD",
				OrderID: &subject.ID, Lines: []ledger.Line{ledger.L(ledger.Shortfall, short), ledger.L(ledger.OrderCode(subject.ID), -short)}}); err != nil {
				return err
			}
		}
		if err := s.closeLiveInvoices(w, subject.ID); err != nil {
			return err
		}
		return s.settleFunded(w, subject)
	case "to_credit":
		if t == nil {
			if subject == nil || (subject.State != "underpaid" && subject.State != "review") {
				return ErrStale
			}
			if req.UserID != nil && *req.UserID != subject.UserID {
				return fieldErr("user_id", "invalid")
			}
			funds, err := ledger.OrderFunds(w.ctx, w.tx, subject.ID)
			if err != nil {
				return err
			}
			if err := s.closeLiveInvoices(w, subject.ID); err != nil {
				return err
			}
			if funds > 0 {
				if _, _, err := w.post(ledger.Posting{Kind: "order.to_credit", IdemKey: "order.to_credit:" + subject.ID, Currency: "USD",
					OrderID: &subject.ID, Lines: []ledger.Line{ledger.L(ledger.OrderCode(subject.ID), funds), ledger.L(ledger.CreditCode(subject.UserID), -funds)}}); err != nil {
					return err
				}
			}
			_, err = w.tx.Exec(w.ctx, `UPDATE orders SET state = 'credited', settled_at = $2 WHERE id = $1`, subject.ID, w.now)
			return err
		}
		if t.State != "final" {
			return ErrStale
		}
		if !ids.IsUUID(*req.UserID) {
			return fieldErr("user_id", "invalid")
		}
		value, err := s.transferResolutionValue(w, item, *t, req)
		if err != nil {
			return err
		}
		if _, _, err := w.post(ledger.Posting{Kind: "payment.crypto", IdemKey: "payment.crypto:" + t.ID, Currency: "USD",
			TransferID: &t.ID, Lines: []ledger.Line{ledger.L(ledger.Receipts(t.Network, t.Asset), value), ledger.L(ledger.CreditCode(*req.UserID), -value)}}); err != nil {
			return err
		}
		w.set("value_cents", value)
		w.set("user_id", *req.UserID)
		_, err = w.tx.Exec(w.ctx, `UPDATE transfers SET value_cents = $2 WHERE id = $1`, t.ID, value)
		return err
	case "credit_order":
		if t == nil || target == nil {
			return ErrNotAllowed
		}
		if t.State != "final" || target.Method != "crypto" || !(target.live() || target.State == "review") {
			return ErrStale
		}
		var invID string
		if err := w.tx.QueryRow(w.ctx, `SELECT id FROM invoices WHERE order_id = $1 ORDER BY seq DESC LIMIT 1`, target.ID).Scan(&invID); err != nil {
			return err
		}
		inv, err := w.invoice(invID, true)
		if err != nil {
			return err
		}
		value, err := s.resolutionValue(w, *t, &inv)
		if err != nil {
			return err
		}
		if value <= 0 {
			return fieldErr("value_cents", "invalid")
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE transfers SET match = 'matched', invoice_id = $2 WHERE id = $1`, t.ID, inv.ID); err != nil {
			return err
		}
		if err := s.postReceipt(w, t, target, value); err != nil {
			return err
		}
		w.set("order_id", target.ID)
		w.set("value_cents", value)
		funds, err := ledger.OrderFunds(w.ctx, w.tx, target.ID)
		if err != nil {
			return err
		}
		if funds >= target.Price {
			if err := s.closeLiveInvoices(w, target.ID); err != nil {
				return err
			}
			return s.settleFunded(w, target)
		}
		return s.endOrderIfDone(w, target)
	case "refunded":
		if req.Refund == nil {
			return fieldErr("refund", "required")
		}
		amount, err := s.parseRefund(*req.Refund)
		if err != nil {
			return err
		}
		txid, _ := address.ParseTxID(req.Refund.Network, req.Refund.TxID)
		refundID := ids.UUIDv7(w.now)
		var value int64
		var userID, orderID *string
		switch {
		case item.Kind == "underpaid":
			if subject == nil || (subject.State != "underpaid" && subject.State != "review") {
				return ErrStale
			}
			funds, err := ledger.OrderFunds(w.ctx, w.tx, subject.ID)
			if err != nil {
				return err
			}
			if err := s.closeLiveInvoices(w, subject.ID); err != nil {
				return err
			}
			value, userID, orderID = funds, &subject.UserID, &subject.ID
		case item.Kind == "overpaid":
			if subject == nil {
				return ErrStale
			}
			excess, _ := item.Details["excess_cents"].(json.Number).Int64()
			credit, err := ledger.Credit(w.ctx, w.tx, subject.UserID)
			if err != nil {
				return err
			}
			value, userID, orderID = min(excess, credit), &subject.UserID, &subject.ID
		default:
			if t == nil || t.State != "final" {
				return ErrStale
			}
			if v, err := s.resolutionValue(w, *t, nil); err == nil {
				value = v
			} else if t.ValueCents != nil {
				value = *t.ValueCents
			}
			value = max(value, 1)
		}
		if value <= 0 {
			return ErrStale
		}
		sealed, err := w.sealReason("crypto_refunds", "reason", refundID, req.Reason)
		if err != nil {
			return err
		}
		tag, err := w.tx.Exec(w.ctx, `INSERT INTO crypto_refunds (id, order_id, review_item_id, user_id, network, asset, amount_atomic,
            value_cents, txid, recorded_by, reason_sealed, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8, $9, $10, $11, $12)
            ON CONFLICT (network, txid) DO NOTHING`, refundID, orderID, item.ID, userID, req.Refund.Network, req.Refund.Asset,
			amount, value, txid, admin.ID, sealed, w.now)
		if err != nil {
			return err
		}
		if tag.RowsAffected() == 0 {
			return ErrDuplicate
		}
		w.set("crypto_refund_id", refundID)
		w.after = append(w.after, func() { s.Metrics.refund("crypto", "done") })
		switch item.Kind {
		case "underpaid":
			if _, _, err := w.post(ledger.Posting{Kind: "refund.unfulfilled", IdemKey: "refund.unfulfilled:" + item.ID, Currency: "USD",
				OrderID: orderID, Lines: []ledger.Line{ledger.L(ledger.OrderCode(*orderID), value), ledger.L(ledger.Refunds(req.Refund.Network, req.Refund.Asset), -value)}}); err != nil {
				return err
			}
			_, err = w.tx.Exec(w.ctx, `UPDATE orders SET state = 'refunded', settled_at = $2 WHERE id = $1`, *orderID, w.now)
			return err
		case "overpaid":
			_, _, err := w.post(ledger.Posting{Kind: "credit.refund", IdemKey: "credit.refund:" + refundID, Currency: "USD", OrderID: orderID,
				Lines: []ledger.Line{ledger.L(ledger.CreditCode(*userID), value), ledger.L(ledger.Refunds(req.Refund.Network, req.Refund.Asset), -value)}})
			return err
		}
		return nil
	}
	return ErrNotAllowed
}

func (s *Service) transferResolutionValue(w *work, item reviewRow, t transferRow, req ResolveRequest) (int64, error) {
	if item.Kind == "unattributed" {
		if req.ValueCents == nil || *req.ValueCents <= 0 {
			return 0, fieldErr("value_cents", "required")
		}
		asset, _ := s.Reg.Pair(t.Network, t.Asset)
		if rate, _, err := oracle.Current(w.ctx, w.tx, asset.Code, w.now); err == nil {
			limit := money.ValueAt(t.Amount, asset.Decimals, big.NewInt(rate))
			limit = limit + limit/10 + 100
			if *req.ValueCents > limit {
				return 0, fieldErr("value_cents", "invalid")
			}
		} else {
			return 0, fail(http.StatusServiceUnavailable, "price_unavailable")
		}
		return *req.ValueCents, nil
	}
	var quoteInvoice *invoiceRow
	if item.SuggestedID != nil {
		var invID string
		err := w.tx.QueryRow(w.ctx, `SELECT id FROM invoices WHERE order_id = $1 AND network = $2 AND asset = $3 ORDER BY seq DESC LIMIT 1`,
			*item.SuggestedID, t.Network, t.Asset).Scan(&invID)
		if err == nil {
			inv, err := w.invoice(invID, false)
			if err != nil {
				return 0, err
			}
			quoteInvoice = &inv
		} else if !errors.Is(err, pgx.ErrNoRows) {
			return 0, err
		}
	}
	v, err := s.resolutionValue(w, t, quoteInvoice)
	if err != nil {
		return 0, err
	}
	if v <= 0 {
		return 0, fieldErr("value_cents", "invalid")
	}
	return v, nil
}

func (s *Service) closeLiveInvoices(w *work, orderID string) error {
	rows, err := w.tx.Query(w.ctx, `SELECT id FROM invoices WHERE order_id = $1 AND state IN ('open', 'confirming') ORDER BY id FOR UPDATE`, orderID)
	if err != nil {
		return err
	}
	live, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	for _, id := range live {
		var seen int64
		if err := w.tx.QueryRow(w.ctx, `SELECT count(*) FROM transfers WHERE invoice_id = $1 AND state = 'seen'`, id).Scan(&seen); err != nil {
			return err
		}
		if seen > 0 {
			return ErrStale
		}
		next, err := s.invoiceEndState(w, id)
		if err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = $2, settled_at = $3 WHERE id = $1`, id, next, w.now); err != nil {
			return err
		}
	}
	return nil
}
