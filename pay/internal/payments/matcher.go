package payments

import (
	"context"
	"errors"
	"math/big"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/money"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/ranks"
	"doxland/pay/internal/registry"
)

type Observed struct {
	Network      string
	Asset        string
	TxID         string
	Position     string
	To           string
	Amount       *big.Int
	Memo         *string
	Keys         []string
	Height       *int64
	BlockHash    *string
	BlockTime    *time.Time
	Unattributed bool
}

type transferRow struct {
	ID          string
	Network     string
	Asset       string
	TxID        string
	Position    string
	To          string
	Amount      *big.Int
	Memo        *string
	Reference   *string
	Height      *int64
	BlockHash   *string
	BlockTime   *time.Time
	FirstSeen   time.Time
	State       string
	FinalizedAt *time.Time
	InvoiceID   *string
	Match       string
	ValueCents  *int64
}

const transferCols = `id, network, asset, txid, position, to_address, amount_atomic::text, memo, reference, block_height,
    block_hash, block_time, first_seen_at, state, finalized_at, invoice_id, match, value_cents`

func scanTransfer(r pgx.Row) (transferRow, error) {
	var t transferRow
	var amount string
	err := r.Scan(&t.ID, &t.Network, &t.Asset, &t.TxID, &t.Position, &t.To, &amount, &t.Memo, &t.Reference, &t.Height,
		&t.BlockHash, &t.BlockTime, &t.FirstSeen, &t.State, &t.FinalizedAt, &t.InvoiceID, &t.Match, &t.ValueCents)
	if errors.Is(err, pgx.ErrNoRows) {
		return t, ErrNotFound
	}
	if err != nil {
		return t, err
	}
	t.Amount, _ = new(big.Int).SetString(amount, 10)
	return t, nil
}

func (w *work) transfer(id string, lock bool) (transferRow, error) {
	q := `SELECT ` + transferCols + ` FROM transfers WHERE id = $1`
	if lock {
		q += ` FOR UPDATE`
	}
	t, err := scanTransfer(w.tx.QueryRow(w.ctx, q, id))
	return t, db.Op("payments: read a transfer", err)
}

func (t transferRow) timeKey() time.Time {
	if t.BlockTime != nil {
		return *t.BlockTime
	}
	return t.FirstSeen
}

func cleanMemo(m *string) *string {
	if m == nil {
		return nil
	}
	var sb strings.Builder
	n := 0
	for _, r := range *m {
		if r == utf8.RuneError || r == 0 || (unicode.IsControl(r) && r != '\n' && r != '\t') {
			continue
		}
		if n == 256 {
			break
		}
		sb.WriteRune(r)
		n++
	}
	out := sb.String()
	if out == "" {
		return nil
	}
	return &out
}

func deref64(p *int64) int64 {
	if p == nil {
		return 0
	}
	return *p
}

func NormalizeMemo(m string) string {
	m = strings.ToLower(strings.TrimSpace(m))
	return strings.NewReplacer(" ", "", "-", "").Replace(m)
}

type RecordResult struct {
	TransferID string
	Created    bool
	State      string
	Match      string
}

func (s *Service) Record(ctx context.Context, obs Observed) (RecordResult, error) {
	var res RecordResult
	err := s.run(ctx, audit.System, func(w *work) error {
		res = RecordResult{}
		var id string
		err := w.tx.QueryRow(ctx, `INSERT INTO transfers (id, network, asset, txid, position, to_address, amount_atomic, memo,
            block_height, block_hash, block_time, first_seen_at) VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8, $9, $10, $11, $12)
            ON CONFLICT (network, txid, position) DO NOTHING RETURNING id`,
			ids.UUIDv7(w.now), obs.Network, obs.Asset, obs.TxID, obs.Position, obs.To, obs.Amount.String(), cleanMemo(obs.Memo),
			obs.Height, obs.BlockHash, obs.BlockTime, w.now).Scan(&id)
		var t transferRow
		switch {
		case errors.Is(err, pgx.ErrNoRows):
			t, err = scanTransfer(w.tx.QueryRow(ctx, `SELECT `+transferCols+` FROM transfers WHERE network = $1 AND txid = $2
                AND position = $3 FOR UPDATE`, obs.Network, obs.TxID, obs.Position))
			if err != nil {
				return err
			}
			res = RecordResult{TransferID: t.ID, State: t.State, Match: t.Match}
			if t.State == "seen" && obs.Height != nil && (t.Height == nil || *t.Height != *obs.Height || deref(t.BlockHash) != deref(obs.BlockHash)) {
				_, err = w.tx.Exec(ctx, `UPDATE transfers SET block_height = $2, block_hash = $3, block_time = $4 WHERE id = $1`,
					t.ID, obs.Height, obs.BlockHash, obs.BlockTime)
				return err
			}
			if t.State != "orphaned" || obs.Amount.Cmp(t.Amount) != 0 || obs.To != t.To || obs.Asset != t.Asset {
				return nil
			}
			if _, err := w.tx.Exec(ctx, `UPDATE transfers SET state = 'seen', match = 'pending', invoice_id = NULL, value_cents = NULL,
                confirmations = 0, recheck_at = NULL, block_height = $2, block_hash = $3, block_time = $4 WHERE id = $1`,
				t.ID, obs.Height, obs.BlockHash, obs.BlockTime); err != nil {
				return err
			}
			if _, err := w.tx.Exec(ctx, `DELETE FROM transfer_watch WHERE transfer_id = $1`, t.ID); err != nil {
				return err
			}
			if t, err = w.transfer(t.ID, false); err != nil {
				return err
			}
		case err != nil:
			return err
		default:
			res = RecordResult{TransferID: id, Created: true}
			if t, err = w.transfer(id, false); err != nil {
				return err
			}
		}
		if obs.Unattributed {
			err = s.openTransferReview(w, &t, "unattributed", nil, map[string]any{"block_height": deref64(obs.Height),
				"delta": obs.Amount.String()})
		} else {
			err = s.match(w, &t, obs.Keys)
		}
		if err != nil {
			return err
		}
		res.State, res.Match = t.State, t.Match
		if nw, _ := registry.NetworkByCode(t.Network); nw.Family == registry.UTXO {
			if _, err := w.tx.Exec(ctx, `UPDATE derived_addresses SET state = 'used', used_at = COALESCE(used_at, $2),
                watch_until = GREATEST(watch_until, $2::timestamptz + interval '7 days') WHERE address = $1`, t.To, w.now); err != nil {
				return err
			}
		}
		w.after = append(w.after, func() { s.Metrics.transfer(t.Network, t.Asset, t.State) })
		return nil
	})
	return res, err
}

func (s *Service) currentValue(w *work, a registry.Asset, amount *big.Int) (int64, bool, error) {
	rate, spread, err := oracle.Current(w.ctx, w.tx, a.Code, w.now)
	if errors.Is(err, oracle.ErrUnavailable) || errors.Is(err, oracle.ErrDepeg) {
		return 0, false, nil
	}
	if err != nil {
		return 0, false, err
	}
	return money.ValueAt(amount, a.Decimals, money.QuoteRate(rate, spread)), true, nil
}

type candidate struct {
	invoiceID string
	key       string
}

func (s *Service) candidates(w *work, t *transferRow, keys []string) ([]candidate, error) {
	var out []candidate
	add := func(id, key string) {
		for _, c := range out {
			if c.invoiceID == id {
				return
			}
		}
		out = append(out, candidate{id, key})
	}
	var id string
	switch t.Network {
	case "bitcoin", "litecoin":
		err := w.tx.QueryRow(w.ctx, `SELECT invoice_id FROM derived_addresses WHERE address = $1`, t.To).Scan(&id)
		if err == nil {
			add(id, "address")
		} else if !errors.Is(err, pgx.ErrNoRows) {
			return nil, err
		}
		return out, nil
	case "ton":
		if t.Memo != nil {
			norm := NormalizeMemo(*t.Memo)
			if strings.HasPrefix(norm, "dx") && len(norm) == 18 {
				err := w.tx.QueryRow(w.ctx, `SELECT id FROM invoices WHERE ton_comment = $1`, norm).Scan(&id)
				if err == nil {
					add(id, "comment")
				} else if !errors.Is(err, pgx.ErrNoRows) {
					return nil, err
				}
			}
		}
	case "solana":
		if len(keys) > 0 {
			rows, err := w.tx.Query(w.ctx, `SELECT id, sol_reference FROM invoices WHERE sol_reference = ANY($1) ORDER BY created_at`, keys)
			if err != nil {
				return nil, err
			}
			type ref struct{ id, ref string }
			refs, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (ref, error) {
				var x ref
				err := r.Scan(&x.id, &x.ref)
				return x, err
			})
			if err != nil {
				return nil, err
			}
			for _, r := range refs {
				add(r.id, "reference")
				if t.Reference == nil {
					rr := r.ref
					t.Reference = &rr
					if _, err := w.tx.Exec(w.ctx, `UPDATE transfers SET reference = $2 WHERE id = $1`, t.ID, rr); err != nil {
						return nil, err
					}
				}
			}
		}
	}
	err := w.tx.QueryRow(w.ctx, `SELECT r.invoice_id FROM amount_reservations r JOIN invoices i ON i.id = r.invoice_id
        WHERE r.network = $1 AND r.asset = $2 AND r.amount_atomic = $3::numeric AND r.released_at IS NULL AND i.address = $4
          AND NOT EXISTS (SELECT 1 FROM transfers m WHERE m.invoice_id = i.id AND m.state <> 'orphaned')`,
		t.Network, t.Asset, t.Amount.String(), t.To).Scan(&id)
	if err == nil {
		add(id, "amount")
	} else if !errors.Is(err, pgx.ErrNoRows) {
		return nil, err
	}
	return out, nil
}

func (s *Service) match(w *work, t *transferRow, keys []string) error {
	asset, _ := s.Reg.Pair(t.Network, t.Asset)
	nw, _ := registry.NetworkByCode(t.Network)
	if v, ok, err := s.currentValue(w, asset, t.Amount); err != nil {
		return err
	} else if ok && v < nw.DustCents {
		t.State, t.Match = "dust", "ignored"
		_, err := w.tx.Exec(w.ctx, `UPDATE transfers SET state = 'dust', match = 'ignored' WHERE id = $1`, t.ID)
		return err
	}
	cands, err := s.candidates(w, t, keys)
	if err != nil || len(cands) == 0 {
		return err
	}
	if len(cands) > 1 {
		return s.openTransferReview(w, t, "ambiguous", nil, map[string]any{"candidates": len(cands)})
	}
	inv, err := w.invoice(cands[0].invoiceID, false)
	if err != nil {
		return err
	}
	o, err := w.lockOrderByID(inv.OrderID)
	if err != nil {
		return err
	}
	if inv, err = w.invoice(inv.ID, true); err != nil {
		return err
	}
	if t.timeKey().Before(inv.CreatedAt.Add(-matchGrace)) {
		return nil
	}
	if t.Asset != inv.Asset {
		return s.openTransferReview(w, t, "wrong_asset", &o.ID, map[string]any{"invoice_id": inv.ID, "match": cands[0].key})
	}
	st, err := w.account(o.UserID)
	if err != nil {
		return err
	}
	if st.frozen || st.erased {
		return s.openTransferReview(w, t, "account_closed", &o.ID, map[string]any{"invoice_id": inv.ID})
	}
	onTime := !t.FirstSeen.After(inv.ExpiresAt) || (t.BlockTime != nil && !t.BlockTime.After(inv.ExpiresAt.Add(matchGrace)))
	if !onTime || !o.live() || (inv.State != "open" && inv.State != "confirming") {
		return s.openTransferReview(w, t, "late", &o.ID, map[string]any{"invoice_id": inv.ID, "match": cands[0].key,
			"after_watch": w.now.After(inv.WatchUntil)})
	}
	value := money.InvoiceValue(t.Amount, inv.Amount, inv.DueCents, asset.Decimals, inv.quoteRate())
	if value < 0 || value > s.Cfg.LargeCents || value > 20*inv.DueCents {
		return s.openTransferReview(w, t, "large", &o.ID, map[string]any{"invoice_id": inv.ID, "value_cents": value})
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE transfers SET match = 'matched', invoice_id = $2 WHERE id = $1`, t.ID, inv.ID); err != nil {
		return err
	}
	t.Match, t.InvoiceID = "matched", &inv.ID
	if inv.State == "open" {
		if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'confirming' WHERE id = $1`, inv.ID); err != nil {
			return err
		}
	}
	w.audit("transfer.match", "transfer", t.ID, "")
	w.set("invoice_id", inv.ID)
	w.set("order_id", o.ID)
	w.set("match", cands[0].key)
	return nil
}

func (s *Service) openTransferReview(w *work, t *transferRow, kind string, suggested *string, details map[string]any) error {
	if t.Match != "review" {
		if _, err := w.tx.Exec(w.ctx, `UPDATE transfers SET match = 'review', invoice_id = NULL WHERE id = $1`, t.ID); err != nil {
			return err
		}
		t.Match, t.InvoiceID = "review", nil
	}
	tag, err := w.tx.Exec(w.ctx, `INSERT INTO review_items (id, kind, state, transfer_id, suggested_order_id, details, created_at)
        VALUES ($1, $2, 'open', $3, $4, $5, $6) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), kind, t.ID, suggested, details, w.now)
	if err != nil {
		return err
	}
	if tag.RowsAffected() > 0 {
		w.audit("review.open", "transfer", t.ID, "")
		w.set("kind", kind)
	}
	return nil
}

type FinalizeInput struct {
	TransferID    string
	Confirmations int
}

func (s *Service) lockTransfer(w *work, id string) (transferRow, *orderRow, error) {
	t, err := w.transfer(id, false)
	if err != nil {
		return t, nil, err
	}
	var o *orderRow
	var orderID string
	switch {
	case t.InvoiceID != nil:
		if err := w.tx.QueryRow(w.ctx, `SELECT order_id FROM invoices WHERE id = $1`, *t.InvoiceID).Scan(&orderID); err != nil {
			return t, nil, err
		}
	default:
		err := w.tx.QueryRow(w.ctx, `SELECT order_id FROM review_items WHERE transfer_id = $1 AND order_id IS NOT NULL
            ORDER BY created_at LIMIT 1`, id).Scan(&orderID)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return t, nil, err
		}
		var creditUser string
		err = w.tx.QueryRow(w.ctx, `SELECT a.user_id FROM ledger_txns x JOIN ledger_entries e ON e.txn_id = x.id
            JOIN ledger_accounts a ON a.id = e.account_id WHERE x.idem_key = $1 AND a.kind = 'credit'`, "payment.crypto:"+id).Scan(&creditUser)
		switch {
		case err == nil:
			if err := w.lockUser(creditUser); err != nil {
				return t, nil, err
			}
		case !errors.Is(err, pgx.ErrNoRows):
			return t, nil, err
		}
	}
	if orderID != "" {
		ord, err := w.lockOrderByID(orderID)
		if err != nil {
			return t, nil, err
		}
		o = &ord
		if t.InvoiceID != nil {
			if _, err := w.invoice(*t.InvoiceID, true); err != nil {
				return t, nil, err
			}
		}
	}
	t, err = w.transfer(id, true)
	return t, o, err
}

func (s *Service) Finalize(ctx context.Context, in FinalizeInput) error {
	return s.run(ctx, audit.System, func(w *work) error {
		t, o, err := s.lockTransfer(w, in.TransferID)
		if err != nil {
			return err
		}
		if t.State != "seen" {
			return nil
		}
		if t.InvoiceID != nil && o == nil {
			return errors.New("payments: matched transfer without order")
		}
		if _, err := w.tx.Exec(ctx, `UPDATE transfers SET state = 'final', finalized_at = $2, confirmations = $3, recheck_at = $4
            WHERE id = $1`, t.ID, w.now, max(in.Confirmations, 0), w.now.Add(15*time.Minute)); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `DELETE FROM transfer_watch WHERE transfer_id = $1`, t.ID); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `UPDATE review_items SET state = 'auto', resolution = 'dismissed', resolved_at = $2
            WHERE transfer_id = $1 AND kind = 'disputed' AND state IN ('open', 'waiting_customer')`, t.ID, w.now); err != nil {
			return err
		}
		t.State = "final"
		w.after = append(w.after, func() { s.Metrics.transfer(t.Network, t.Asset, "final") })
		switch t.Match {
		case "matched":
			return s.creditMatched(w, &t, o)
		case "pending":
			return s.classifyUnmatched(w, &t)
		}
		return nil
	})
}

func (s *Service) creditMatched(w *work, t *transferRow, o *orderRow) error {
	inv, err := w.invoice(*t.InvoiceID, false)
	if err != nil {
		return err
	}
	asset, _ := s.Reg.Pair(t.Network, t.Asset)
	value := money.InvoiceValue(t.Amount, inv.Amount, inv.DueCents, asset.Decimals, inv.quoteRate())
	if value < 0 {
		return errors.New("payments: value overflow")
	}
	if err := s.postReceipt(w, t, o, value); err != nil {
		return err
	}
	w.audit("transfer.match", "transfer", t.ID, "")
	w.set("value_cents", value)
	w.set("order_id", o.ID)
	w.after = append(w.after, func() { s.Metrics.credited("crypto", value, 0) })
	if !o.live() {
		return s.creditSettled(w, t, o, value)
	}
	funds, err := ledger.OrderFunds(w.ctx, w.tx, o.ID)
	if err != nil {
		return err
	}
	var seenLeft int64
	if err := w.tx.QueryRow(w.ctx, `SELECT count(*) FROM transfers WHERE invoice_id = $1 AND state = 'seen' AND id <> $2`,
		inv.ID, t.ID).Scan(&seenLeft); err != nil {
		return err
	}
	switch {
	case funds >= o.Price:
		if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'paid', settled_at = $2 WHERE id = $1 AND settled_at IS NULL`, inv.ID, w.now); err != nil {
			return err
		}
		return s.settleFunded(w, o)
	case seenLeft > 0:
		return nil
	case !w.now.After(inv.ExpiresAt.Add(matchGrace)):
		_, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'open' WHERE id = $1 AND state = 'confirming'`, inv.ID)
		return err
	default:
		if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'partial', settled_at = $2 WHERE id = $1 AND settled_at IS NULL`,
			inv.ID, w.now); err != nil {
			return err
		}
		return s.endOrderIfDone(w, o)
	}
}

func (s *Service) postReceipt(w *work, t *transferRow, o *orderRow, value int64) error {
	if value <= 0 {
		_, err := w.tx.Exec(w.ctx, `UPDATE transfers SET value_cents = 0 WHERE id = $1`, t.ID)
		return db.Op("payments: record a valueless receipt", err)
	}
	if _, _, err := w.post(ledger.Posting{Kind: "payment.crypto", IdemKey: "payment.crypto:" + t.ID, Currency: "USD",
		OrderID: &o.ID, TransferID: &t.ID,
		Lines: []ledger.Line{ledger.L(ledger.Receipts(t.Network, t.Asset), value), ledger.L(ledger.OrderCode(o.ID), -value)}}); err != nil {
		return db.Op("payments: post a receipt", err)
	}
	_, err := w.tx.Exec(w.ctx, `UPDATE transfers SET value_cents = $2 WHERE id = $1`, t.ID, value)
	return db.Op("payments: record the receipt value", err)
}

func (s *Service) creditSettled(w *work, t *transferRow, o *orderRow, value int64) error {
	if value <= 0 {
		return nil
	}
	if _, _, err := w.post(ledger.Posting{Kind: "order.to_credit", IdemKey: "order.to_credit:" + o.ID + ":" + t.ID, Currency: "USD",
		OrderID: &o.ID, TransferID: &t.ID,
		Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), value), ledger.L(ledger.CreditCode(o.UserID), -value)}}); err != nil {
		return err
	}
	state, resolution, resolvedAt := "open", (*string)(nil), (*time.Time)(nil)
	if value <= 5000 {
		state, resolution, resolvedAt = "auto", ptr("auto_credit"), &w.now
	}
	_, err := w.tx.Exec(w.ctx, `INSERT INTO review_items (id, kind, state, transfer_id, order_id, details, created_at, resolution, resolved_at)
        VALUES ($1, 'overpaid', $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), state, t.ID, o.ID,
		map[string]any{"excess_cents": value, "after_settlement": true}, w.now, resolution, resolvedAt)
	w.event("review.open")
	return err
}

func (s *Service) classifyUnmatched(w *work, t *transferRow) error {
	asset, _ := s.Reg.Pair(t.Network, t.Asset)
	value, haveValue, err := s.currentValue(w, asset, t.Amount)
	if err != nil {
		return err
	}
	type sugg struct {
		OrderID   string
		InvoiceID string
		Diff      *big.Int
	}
	rows, err := w.tx.Query(w.ctx, `SELECT i.order_id, i.id, abs(r.amount_atomic - $3::numeric)::text
        FROM amount_reservations r JOIN invoices i ON i.id = r.invoice_id
        WHERE r.network = $1 AND r.asset = $2 AND r.released_at IS NULL AND i.created_at <= $4
          AND abs(r.amount_atomic - $3::numeric) * 100 <= $3::numeric * 5
        ORDER BY abs(r.amount_atomic - $3::numeric), i.created_at LIMIT 5`, t.Network, t.Asset, t.Amount.String(), t.timeKey())
	if err != nil {
		return err
	}
	close, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sugg, error) {
		var x sugg
		var d string
		err := r.Scan(&x.OrderID, &x.InvoiceID, &d)
		x.Diff, _ = new(big.Int).SetString(d, 10)
		return x, err
	})
	if err != nil {
		return err
	}
	if len(close) > 0 {
		list := make([]any, 0, len(close))
		for _, c := range close {
			list = append(list, map[string]any{"order_id": c.OrderID, "invoice_id": c.InvoiceID, "match": "amount"})
		}
		return s.openTransferReview(w, t, "wrong_amount", &close[0].OrderID, map[string]any{"suggestions": list})
	}
	if haveValue && value > 0 {
		rows, err := w.tx.Query(w.ctx, `SELECT order_id, id FROM invoices WHERE network = $1 AND asset <> $2
            AND created_at <= $3 AND created_at > $3::timestamptz - interval '7 days' AND state IN ('open', 'confirming', 'expired', 'partial')
            AND abs(due_cents - $4) * 100 <= $4 * 5 ORDER BY abs(due_cents - $4), created_at LIMIT 5`,
			t.Network, t.Asset, t.timeKey(), value)
		if err != nil {
			return err
		}
		near, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sugg, error) {
			var x sugg
			err := r.Scan(&x.OrderID, &x.InvoiceID)
			return x, err
		})
		if err != nil {
			return err
		}
		if len(near) > 0 {
			list := make([]any, 0, len(near))
			for _, c := range near {
				list = append(list, map[string]any{"order_id": c.OrderID, "invoice_id": c.InvoiceID, "match": "value_close"})
			}
			return s.openTransferReview(w, t, "wrong_asset", &near[0].OrderID, map[string]any{"suggestions": list, "value_cents": value})
		}
	}
	details := map[string]any{}
	if haveValue {
		details["value_cents"] = value
	}
	return s.openTransferReview(w, t, "unmatched", nil, details)
}

func (s *Service) Orphan(ctx context.Context, transferID string) error {
	return s.run(ctx, audit.System, func(w *work) error {
		t, o, err := s.lockTransfer(w, transferID)
		if err != nil {
			return err
		}
		if t.State != "seen" {
			return nil
		}
		if _, err := w.tx.Exec(ctx, `UPDATE transfers SET state = 'orphaned', recheck_at = NULL WHERE id = $1`, t.ID); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `DELETE FROM transfer_watch WHERE transfer_id = $1`, t.ID); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `UPDATE review_items SET state = 'auto', resolution = 'dismissed', resolved_at = $2
            WHERE transfer_id = $1 AND state IN ('open', 'waiting_customer')`, t.ID, w.now); err != nil {
			return err
		}
		w.audit("transfer.orphan", "transfer", t.ID, "")
		w.after = append(w.after, func() {
			s.Metrics.transfer(t.Network, t.Asset, "orphaned")
			s.Metrics.reorg(t.Network, false)
		})
		if t.InvoiceID == nil || o == nil {
			return nil
		}
		return s.reopenInvoice(w, *t.InvoiceID, o)
	})
}

func (s *Service) reopenInvoice(w *work, invoiceID string, o *orderRow) error {
	inv, err := w.invoice(invoiceID, false)
	if err != nil {
		return err
	}
	var seen int64
	if err := w.tx.QueryRow(w.ctx, `SELECT count(*) FROM transfers WHERE invoice_id = $1 AND state = 'seen'`, inv.ID).Scan(&seen); err != nil {
		return err
	}
	if seen > 0 || (inv.State != "confirming" && inv.State != "paid" && inv.State != "partial") {
		return nil
	}
	if !w.now.After(inv.ExpiresAt.Add(matchGrace)) {
		_, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = 'open', settled_at = NULL WHERE id = $1`, inv.ID)
		return err
	}
	next, err := s.invoiceEndState(w, inv.ID)
	if err != nil {
		return err
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE invoices SET state = $2, settled_at = COALESCE(settled_at, $3) WHERE id = $1`,
		inv.ID, next, w.now); err != nil {
		return err
	}
	return s.endOrderIfDone(w, o)
}

var reverseCauses = map[string]bool{"post_final_reorg": true}

func (s *Service) Reverse(ctx context.Context, transferID string, why string) error {
	if !reverseCauses[why] {
		return errors.New("payments: unknown reversal cause")
	}
	return s.run(ctx, audit.System, func(w *work) error {
		t, o, err := s.lockTransfer(w, transferID)
		if err != nil {
			return err
		}
		if t.State != "final" {
			return nil
		}
		if _, err := w.tx.Exec(ctx, `UPDATE transfers SET state = 'reversed', recheck_at = NULL WHERE id = $1`, t.ID); err != nil {
			return err
		}
		w.audit("transfer.reverse", "transfer", t.ID, "")
		w.set("cause", why)
		w.after = append(w.after, func() {
			s.Metrics.transfer(t.Network, t.Asset, "reversed")
			s.Metrics.reorg(t.Network, true)
		})
		value := int64(0)
		if t.ValueCents != nil {
			value = *t.ValueCents
		}
		credited, err := ledger.Exists(ctx, w.tx, "payment.crypto:"+t.ID)
		if err != nil {
			return err
		}
		if credited && value > 0 {
			if o != nil && t.Match == "matched" {
				if err := s.reverseOrderPayment(w, &t, o, value); err != nil {
					return err
				}
			} else if err := s.reverseCreditPayment(w, &t, value); err != nil {
				return err
			}
		}
		if _, err := w.tx.Exec(ctx, `UPDATE review_items SET state = 'auto', resolution = 'dismissed', resolved_at = $2
            WHERE transfer_id = $1 AND state IN ('open', 'waiting_customer') AND kind <> 'post_final_reorg'`, t.ID, w.now); err != nil {
			return err
		}
		var orderID *string
		if o != nil {
			orderID = &o.ID
		}
		if _, err := w.tx.Exec(ctx, `INSERT INTO review_items (id, kind, state, transfer_id, order_id, details, created_at)
            VALUES ($1, 'post_final_reorg', 'open', $2, $3, $4, $5) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), t.ID, orderID,
			map[string]any{"value_cents": value, "cause": why}, w.now); err != nil {
			return err
		}
		w.event("review.open")
		return nil
	})
}

func (s *Service) reverseOrderPayment(w *work, t *transferRow, o *orderRow, value int64) error {
	if o.State == "fulfilled" {
		recover, err := s.recoverableOverpay(w, o)
		if err != nil {
			return err
		}
		lines := []ledger.Line{ledger.L(ledger.Revenue(o.Currency, o.Product), o.Price), ledger.L(ledger.OrderCode(o.ID), -o.Price)}
		if recover > 0 {
			lines = append(lines, ledger.Line{Account: ledger.CreditCode(o.UserID), Amount: recover},
				ledger.Line{Account: ledger.OrderCode(o.ID), Amount: -recover})
		}
		if _, _, err := w.post(ledger.Posting{Kind: "order.unfulfil", IdemKey: "order.unfulfil:" + o.ID, Currency: "USD",
			OrderID: &o.ID, Lines: lines}); err != nil {
			return err
		}
		if err := revokeOrderGrant(w, o.ID, "reversal", nil, nil); err != nil {
			return err
		}
		if _, err := w.tx.Exec(w.ctx, `UPDATE orders SET state = 'reversed', settled_at = $2 WHERE id = $1`, o.ID, w.now); err != nil {
			return err
		}
		o.State = "reversed"
		w.event("order.reverse")
		if _, err := ranks.Recompute(w.ctx, w.tx, w.now, o.UserID); err != nil {
			return err
		}
	} else if o.State == "credited" {
		credit, err := ledger.Credit(w.ctx, w.tx, o.UserID)
		if err != nil {
			return err
		}
		if take := min(credit, value); take > 0 {
			if _, _, err := w.post(ledger.Posting{Kind: "order.unfulfil", IdemKey: "order.unfulfil:" + o.ID, Currency: "USD",
				OrderID: &o.ID, Lines: []ledger.Line{ledger.L(ledger.CreditCode(o.UserID), take), ledger.L(ledger.OrderCode(o.ID), -take)}}); err != nil {
				return err
			}
		}
	}
	if _, _, err := w.post(ledger.Posting{Kind: "payment.reverse", IdemKey: "payment.reverse:" + t.ID, Currency: "USD",
		OrderID: &o.ID, TransferID: &t.ID,
		Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), value), ledger.L(ledger.Receipts(t.Network, t.Asset), -value)}}); err != nil {
		return err
	}
	balance, err := ledger.Balance(w.ctx, w.tx, ledger.OrderCode(o.ID))
	if err != nil {
		return err
	}
	settled := !o.live() && o.State != "review"
	switch {
	case balance > 0:
		if _, _, err := w.post(ledger.Posting{Kind: "reversal.writeoff", IdemKey: "reversal.writeoff:" + o.ID, Currency: "USD",
			OrderID: &o.ID, Lines: []ledger.Line{ledger.L(ledger.Reversal, balance), ledger.L(ledger.OrderCode(o.ID), -balance)}}); err != nil {
			return err
		}
	case balance < 0 && settled:
		if _, _, err := w.post(ledger.Posting{Kind: "order.to_credit", IdemKey: "order.to_credit:" + o.ID + ":" + t.ID,
			Currency: "USD", OrderID: &o.ID, Lines: []ledger.Line{ledger.L(ledger.OrderCode(o.ID), -balance), ledger.L(ledger.CreditCode(o.UserID), balance)}}); err != nil {
			return err
		}
	}
	if o.live() && t.InvoiceID != nil {
		return s.reopenInvoice(w, *t.InvoiceID, o)
	}
	return nil
}

func (s *Service) recoverableOverpay(w *work, o *orderRow) (int64, error) {
	var excess int64
	err := w.tx.QueryRow(w.ctx, `SELECT COALESCE(-sum(e.amount), 0) FROM ledger_txns t JOIN ledger_entries e ON e.txn_id = t.id
        JOIN ledger_accounts a ON a.id = e.account_id WHERE t.idem_key = $1 AND a.code = $2`,
		"order.fulfil:"+o.ID, ledger.CreditCode(o.UserID)).Scan(&excess)
	if err != nil {
		return 0, db.Op("payments: read the overpaid amount", err)
	}
	credit, err := ledger.Credit(w.ctx, w.tx, o.UserID)
	if err != nil {
		return 0, db.Op("payments: read the credit for an overpayment", err)
	}
	return max(0, min(excess, credit)), nil
}

func (s *Service) reverseCreditPayment(w *work, t *transferRow, value int64) error {
	var userID string
	err := w.tx.QueryRow(w.ctx, `SELECT a.user_id FROM ledger_txns x JOIN ledger_entries e ON e.txn_id = x.id
        JOIN ledger_accounts a ON a.id = e.account_id WHERE x.idem_key = $1 AND a.kind = 'credit'`, "payment.crypto:"+t.ID).Scan(&userID)
	if err != nil {
		return err
	}
	credit, err := ledger.Credit(w.ctx, w.tx, userID)
	if err != nil {
		return err
	}
	take := max(0, min(credit, value))
	lines := []ledger.Line{ledger.L(ledger.Receipts(t.Network, t.Asset), -value)}
	if take > 0 {
		lines = append(lines, ledger.Line{Account: ledger.CreditCode(userID), Amount: take})
	}
	if value-take > 0 {
		lines = append(lines, ledger.Line{Account: ledger.Reversal, Amount: value - take})
	}
	_, _, err = w.post(ledger.Posting{Kind: "payment.reverse", IdemKey: "payment.reverse:" + t.ID, Currency: "USD",
		TransferID: &t.ID, Lines: lines})
	return err
}

func revokeOrderGrant(w *work, orderID, kind string, by, reason *string) error {
	tag, err := w.tx.Exec(w.ctx, `UPDATE rank_grants SET revoked_at = $2, revoke_kind = $3, revoked_by = $4, revoke_reason = $5
        WHERE order_id = $1 AND revoked_at IS NULL`, orderID, w.now, kind, by, reason)
	if err != nil {
		return db.Op("payments: revoke an order grant", err)
	}
	if tag.RowsAffected() > 0 {
		w.event("rank.revoke")
	}
	return nil
}

func (s *Service) OpenDisputed(ctx context.Context, transferID string) error {
	return s.run(ctx, audit.System, func(w *work) error {
		t, _, err := s.lockTransfer(w, transferID)
		if err != nil || t.State != "seen" {
			return err
		}
		tag, err := w.tx.Exec(ctx, `INSERT INTO review_items (id, kind, state, transfer_id, details, created_at)
            VALUES ($1, 'disputed', 'open', $2, $3, $4) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), t.ID,
			map[string]any{"network": t.Network}, w.now)
		if err != nil {
			return err
		}
		if tag.RowsAffected() > 0 {
			w.audit("review.open", "transfer", t.ID, "")
			w.set("kind", "disputed")
		}
		return nil
	})
}

func (s *Service) ClaimOutcome(ctx context.Context, claimID, orderID, transferID string) (string, error) {
	outcome := "pending"
	err := s.run(ctx, audit.System, func(w *work) error {
		t, err := w.transfer(transferID, false)
		if err != nil {
			return err
		}
		related := false
		if t.InvoiceID != nil {
			var o string
			if err := w.tx.QueryRow(ctx, `SELECT order_id FROM invoices WHERE id = $1`, *t.InvoiceID).Scan(&o); err != nil {
				return err
			}
			related = o == orderID
		}
		switch {
		case t.Match == "matched" && related:
			outcome = "matched"
			return nil
		case t.Match == "pending" && t.State == "seen":
			return nil
		}
		outcome = "review"
		tag, err := w.tx.Exec(ctx, `INSERT INTO review_items (id, kind, state, transfer_id, order_id, details, created_at)
            VALUES ($1, 'claim', 'open', $2, $3, $4, $5) ON CONFLICT DO NOTHING`, ids.UUIDv7(w.now), t.ID, orderID,
			map[string]any{"claim_id": claimID, "match": t.Match}, w.now)
		if err != nil {
			return err
		}
		if tag.RowsAffected() > 0 {
			w.audit("review.open", "transfer", t.ID, "")
			w.set("kind", "claim")
		}
		return nil
	})
	return outcome, err
}
