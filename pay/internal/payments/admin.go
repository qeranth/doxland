package payments

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"slices"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/ranks"
	"doxland/pay/internal/registry"
)

type Overview struct {
	Orders struct {
		Open      map[string]int64 `json:"open"`
		Underpaid int64            `json:"underpaid"`
		Review    int64            `json:"review"`
		Fulfilled int64            `json:"fulfilled"`
	} `json:"orders"`
	Review struct {
		Open          int64            `json:"open"`
		OldestSeconds *int64           `json:"oldest_seconds"`
		ByKind        map[string]int64 `json:"by_kind"`
	} `json:"review"`
	Revenue map[string]map[string]int64 `json:"revenue"`
	Refunds struct {
		USDCents int64 `json:"usd_cents"`
		Stars    int64 `json:"stars"`
	} `json:"refunds"`
	CreditOutstandingCents int64 `json:"credit_outstanding_cents"`
	Switches               struct {
		Crypto bool `json:"crypto"`
		Stars  bool `json:"stars"`
	} `json:"switches"`
	Paused       bool          `json:"paused"`
	PriceVersion int64         `json:"price_version"`
	Invariants   *InvariantRef `json:"invariants"`
	Outbox       OutboxCounts  `json:"outbox"`
}

type InvariantRef struct {
	ID             int64 `json:"id"`
	FinishedAt     TS    `json:"finished_at"`
	OK             bool  `json:"ok"`
	Unacknowledged bool  `json:"unacknowledged"`
	Violations     int64 `json:"violations"`
}

var revenuePeriods = []string{"today", "7d", "30d"}

func (s *Service) revenue(ctx context.Context, now time.Time) (map[string]map[string]int64, error) {
	out := map[string]map[string]int64{}
	starts := map[string]time.Time{"today": now.UTC().Truncate(24 * time.Hour), "7d": now.Add(-7 * 24 * time.Hour), "30d": now.Add(-30 * 24 * time.Hour)}
	for _, p := range revenuePeriods {
		out[p] = map[string]int64{"crypto": 0, "stars": 0, "credit": 0}
	}
	rows, err := s.Pool.Query(ctx, `SELECT o.method, o.credit_applied_cents, t.created_at, -sum(e.amount)
        FROM ledger_txns t JOIN orders o ON o.id = t.order_id JOIN ledger_entries e ON e.txn_id = t.id
        JOIN ledger_accounts a ON a.id = e.account_id
        WHERE t.kind = 'order.fulfil' AND a.kind = 'revenue' AND t.created_at >= $1
        GROUP BY t.id, o.method, o.credit_applied_cents, t.created_at`, starts["30d"])
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var method string
		var credit, amount int64
		var at time.Time
		if err := rows.Scan(&method, &credit, &at, &amount); err != nil {
			return nil, err
		}
		split := map[string]int64{method: amount}
		if method == "crypto" {
			paid := min(credit, amount)
			split = map[string]int64{"credit": paid, "crypto": amount - paid}
		}
		for _, p := range revenuePeriods {
			if at.Before(starts[p]) {
				continue
			}
			for m, v := range split {
				out[p][m] += v
			}
		}
	}
	return out, rows.Err()
}

func (s *Service) Overview(ctx context.Context) (Overview, error) {
	var v Overview
	v.Orders.Open = map[string]int64{"crypto": 0, "stars": 0, "credit": 0}
	v.Review.ByKind = map[string]int64{}
	rows, err := s.Pool.Query(ctx, `SELECT method, state, count(*) FROM orders WHERE state IN ('open', 'underpaid', 'review', 'fulfilled')
        GROUP BY method, state`)
	if err != nil {
		return v, err
	}
	for rows.Next() {
		var method, state string
		var n int64
		if err := rows.Scan(&method, &state, &n); err != nil {
			rows.Close()
			return v, err
		}
		switch state {
		case "open":
			v.Orders.Open[method] += n
		case "underpaid":
			v.Orders.Underpaid += n
		case "review":
			v.Orders.Review += n
		case "fulfilled":
			v.Orders.Fulfilled += n
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return v, err
	}
	rows, err = s.Pool.Query(ctx, `SELECT kind, count(*), min(created_at) FROM review_items WHERE state = 'open' GROUP BY kind`)
	if err != nil {
		return v, err
	}
	var oldest *time.Time
	for rows.Next() {
		var kind string
		var n int64
		var at time.Time
		if err := rows.Scan(&kind, &n, &at); err != nil {
			rows.Close()
			return v, err
		}
		v.Review.ByKind[kind] = n
		v.Review.Open += n
		if oldest == nil || at.Before(*oldest) {
			t := at
			oldest = &t
		}
	}
	rows.Close()
	if oldest != nil {
		sec := int64(s.Clock.Now().Sub(*oldest).Seconds())
		v.Review.OldestSeconds = &sec
	}
	if err := s.Pool.QueryRow(ctx, `SELECT
        COALESCE(-sum(b.balance) FILTER (WHERE a.kind = 'refunds' AND a.currency = 'USD'), 0),
        COALESCE(-sum(b.balance) FILTER (WHERE a.kind = 'refunds' AND a.currency = 'XTR'), 0),
        COALESCE(-sum(b.balance) FILTER (WHERE a.kind = 'credit'), 0)
        FROM ledger_balances b JOIN ledger_accounts a ON a.id = b.account_id`).Scan(&v.Refunds.USDCents, &v.Refunds.Stars,
		&v.CreditOutstandingCents); err != nil {
		return v, err
	}
	if v.Revenue, err = s.revenue(ctx, s.Clock.Now()); err != nil {
		return v, err
	}
	if err := s.Pool.QueryRow(ctx, `SELECT count(*) FILTER (WHERE state = 'queued'), count(*) FILTER (WHERE state = 'dead') FROM outbox`).
		Scan(&v.Outbox.Pending, &v.Outbox.Dead); err != nil {
		return v, err
	}
	v.Switches.Crypto, v.Switches.Stars = s.Cfg.CryptoEnabled, s.Cfg.StarsEnabled
	if v.Paused, err = Paused(ctx, s.Pool); err != nil {
		return v, err
	}
	prices, err := currentPrices(ctx, s.Pool)
	if err != nil {
		return v, err
	}
	v.PriceVersion = prices.Version
	var ref InvariantRef
	var finished time.Time
	err = s.Pool.QueryRow(ctx, `SELECT id, finished_at, ok, NOT ok AND acknowledged_at IS NULL, jsonb_array_length(violations)
        FROM invariant_runs ORDER BY id DESC LIMIT 1`).Scan(&ref.ID, &finished, &ref.OK, &ref.Unacknowledged, &ref.Violations)
	if err == nil {
		ref.FinishedAt = TS(finished)
		v.Invariants = &ref
	} else if !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	return v, nil
}

type EndpointView struct {
	Name      string  `json:"name"`
	State     string  `json:"state"`
	LastError *string `json:"last_error"`
}

type WatcherView struct {
	Network   string         `json:"network"`
	State     string         `json:"state"`
	Head      *int64         `json:"head"`
	Finalized *int64         `json:"finalized"`
	Lag       *int64         `json:"lag"`
	LastOKAt  *TS            `json:"last_ok_at"`
	LastError *string        `json:"last_error"`
	Endpoints []EndpointView `json:"endpoints"`
}

func (s *Service) Watchers(ctx context.Context) ([]WatcherView, error) {
	rows, err := s.Pool.Query(ctx, `SELECT network, state, head, finalized, last_ok_at, last_error, endpoints::text FROM watcher_state ORDER BY network`)
	if err != nil {
		return nil, err
	}
	out := []WatcherView{}
	for rows.Next() {
		var v WatcherView
		var lastOK *time.Time
		var eps string
		if err := rows.Scan(&v.Network, &v.State, &v.Head, &v.Finalized, &lastOK, &v.LastError, &eps); err != nil {
			rows.Close()
			return nil, err
		}
		v.LastOKAt = tsp(lastOK)
		if v.Head != nil && v.Finalized != nil {
			lag := max(*v.Head-*v.Finalized, 0)
			v.Lag = &lag
		}
		v.Endpoints = []EndpointView{}
		if err := json.Unmarshal([]byte(eps), &v.Endpoints); err != nil {
			rows.Close()
			return nil, fmt.Errorf("payments: endpoints of the %s watcher: %w", v.Network, err)
		}
		out = append(out, v)
	}
	rows.Close()
	return out, rows.Err()
}

type OracleSource struct {
	Source     string `json:"source"`
	RateE8     int64  `json:"rate_e8"`
	AgeSeconds int64  `json:"age_seconds"`
	Accepted   bool   `json:"accepted"`
}

type OracleAsset struct {
	Asset         string         `json:"asset"`
	State         string         `json:"state"`
	MedianE8      *int64         `json:"median_e8"`
	DispersionBps *int64         `json:"dispersion_bps"`
	ComputedAt    *TS            `json:"computed_at"`
	Sources       []OracleSource `json:"sources"`
}

func (s *Service) OracleAssets(ctx context.Context) ([]OracleAsset, error) {
	now := s.Clock.Now()
	out := []OracleAsset{}
	for _, code := range registry.AssetCodes {
		a := OracleAsset{Asset: code, State: "stale", Sources: []OracleSource{}}
		var median, disp int64
		var computed time.Time
		var accepted []string
		err := s.Pool.QueryRow(ctx, `SELECT median_e8, dispersion_bps, state, computed_at, sources FROM rate_snapshots WHERE asset = $1`, code).
			Scan(&median, &disp, &a.State, &computed, &accepted)
		if err == nil {
			a.MedianE8, a.DispersionBps, a.ComputedAt = &median, &disp, tsp(&computed)
		} else if !errors.Is(err, pgx.ErrNoRows) {
			return nil, err
		}
		rows, err := s.Pool.Query(ctx, `SELECT DISTINCT ON (source) source, rate_e8, observed_at FROM rate_samples
            WHERE asset = $1 AND observed_at > $2 ORDER BY source, observed_at DESC`, code, now.Add(-time.Hour))
		if err != nil {
			return nil, err
		}
		for rows.Next() {
			var src OracleSource
			var at time.Time
			if err := rows.Scan(&src.Source, &src.RateE8, &at); err != nil {
				rows.Close()
				return nil, err
			}
			src.AgeSeconds = int64(now.Sub(at).Seconds())
			src.Accepted = slices.Contains(accepted, src.Source) && src.AgeSeconds <= 120
			a.Sources = append(a.Sources, src)
		}
		rows.Close()
		out = append(out, a)
	}
	return out, nil
}

type NetworkAssetView struct {
	Code     string  `json:"code"`
	Enabled  bool    `json:"enabled"`
	Contract *string `json:"contract"`
}

type NetworkAddressView struct {
	Address     string    `json:"address"`
	Fingerprint string    `json:"fingerprint"`
	State       string    `json:"state"`
	ActivatedAt *TS       `json:"activated_at"`
	Integrity   Integrity `json:"integrity"`
}

type NetworkXpubView struct {
	Fingerprint string    `json:"fingerprint"`
	State       string    `json:"state"`
	NextIndex   int       `json:"next_index"`
	GapLimit    int       `json:"gap_limit"`
	GapUsed     int       `json:"gap_used"`
	Integrity   Integrity `json:"integrity"`
}

type RetiredView struct {
	Address     *string   `json:"address"`
	Fingerprint string    `json:"fingerprint"`
	RetiredAt   *TS       `json:"retired_at"`
	WatchUntil  *TS       `json:"watch_until"`
	Integrity   Integrity `json:"integrity"`
}

type NetworkView struct {
	Code    string              `json:"code"`
	Enabled bool                `json:"enabled"`
	Assets  []NetworkAssetView  `json:"assets"`
	Address *NetworkAddressView `json:"address"`
	Xpub    *NetworkXpubView    `json:"xpub"`
	Retired []RetiredView       `json:"retired"`
}

func (s *Service) Networks(ctx context.Context) ([]NetworkView, error) {
	out := []NetworkView{}
	for _, nw := range registry.Networks {
		v := NetworkView{Code: nw.Code, Assets: []NetworkAssetView{}, Retired: []RetiredView{}}
		var off []string
		if err := s.Pool.QueryRow(ctx, `SELECT enabled, assets_off FROM network_switches WHERE network = $1`, nw.Code).Scan(&v.Enabled, &off); err != nil {
			return nil, err
		}
		for _, a := range s.Reg.NetworkAssets(nw.Code) {
			av := NetworkAssetView{Code: a.Code, Enabled: s.Reg.Usable(a) && !slices.Contains(off, a.Code)}
			if a.Canon != "" {
				c := a.Canon
				if nw.Family == registry.TON {
					c, _ = address.TONFriendly(a.Canon, true)
				}
				av.Contract = &c
			}
			v.Assets = append(v.Assets, av)
		}
		if nw.Family == registry.UTXO {
			rows, err := s.Pool.Query(ctx, `SELECT `+xpubCols+`, retired_at FROM xpubs WHERE network = $1 ORDER BY created_at DESC LIMIT 20`, nw.Code)
			if err != nil {
				return nil, err
			}
			for rows.Next() {
				var x XpubRow
				var retired *time.Time
				if err := rows.Scan(&x.ID, &x.Network, &x.Xpub, &x.Fingerprint, &x.State, &x.GapLimit, &x.NextIndex, &x.ActivatedAt, &x.MAC, &retired); err != nil {
					rows.Close()
					return nil, err
				}
				integrity := CheckXpub(s.Cfg, x)
				switch x.State {
				case "active":
					var used *int32
					if err := s.Pool.QueryRow(ctx, `SELECT max(idx) FROM derived_addresses WHERE xpub_id = $1 AND state = 'used'`, x.ID).Scan(&used); err != nil {
						rows.Close()
						return nil, err
					}
					u := -1
					if used != nil {
						u = int(*used)
					}
					v.Xpub = &NetworkXpubView{Fingerprint: x.Fingerprint, State: x.State, NextIndex: x.NextIndex, GapLimit: x.GapLimit,
						GapUsed: max(x.NextIndex-1-u, 0), Integrity: integrity}
				case "retired":
					v.Retired = append(v.Retired, RetiredView{Fingerprint: x.Fingerprint, RetiredAt: tsp(retired), Integrity: integrity})
				}
			}
			rows.Close()
		} else {
			rows, err := s.Pool.Query(ctx, `SELECT `+addressCols+` FROM receiving_addresses WHERE network = $1 ORDER BY created_at DESC LIMIT 20`, nw.Code)
			if err != nil {
				return nil, err
			}
			for rows.Next() {
				a, err := ScanAddress(rows)
				if err != nil {
					rows.Close()
					return nil, err
				}
				integrity := CheckAddress(s.Cfg, a)
				display := address.Display(nw.Code, a.Address)
				switch a.State {
				case "active":
					v.Address = &NetworkAddressView{Address: display, Fingerprint: a.Fingerprint, State: a.State,
						ActivatedAt: tsp(a.ActivatedAt), Integrity: integrity}
				case "retired":
					v.Retired = append(v.Retired, RetiredView{Address: &display, Fingerprint: a.Fingerprint, RetiredAt: tsp(a.RetiredAt),
						WatchUntil: tsp(a.WatchUntil), Integrity: integrity})
				}
			}
			rows.Close()
		}
		out = append(out, v)
	}
	return out, nil
}

type OutboxCounts struct {
	Pending int64 `json:"pending"`
	Dead    int64 `json:"dead"`
}

type Health struct {
	Watchers []WatcherView           `json:"watchers"`
	Oracle   []OracleAsset           `json:"oracle"`
	Networks []NetworkView           `json:"networks"`
	Outbox   map[string]OutboxCounts `json:"outbox"`
}

func (s *Service) Health(ctx context.Context) (Health, error) {
	var h Health
	var err error
	if h.Watchers, err = s.Watchers(ctx); err != nil {
		return h, err
	}
	if h.Oracle, err = s.OracleAssets(ctx); err != nil {
		return h, err
	}
	if h.Networks, err = s.Networks(ctx); err != nil {
		return h, err
	}
	h.Outbox = map[string]OutboxCounts{"core": {}, "tgbot": {}}
	rows, err := s.Pool.Query(ctx, `SELECT target, count(*) FILTER (WHERE state = 'queued'), count(*) FILTER (WHERE state = 'dead')
        FROM outbox GROUP BY target`)
	if err != nil {
		return h, err
	}
	defer rows.Close()
	for rows.Next() {
		var target string
		var c OutboxCounts
		if err := rows.Scan(&target, &c.Pending, &c.Dead); err != nil {
			return h, err
		}
		h.Outbox[target] = c
	}
	return h, rows.Err()
}

type Suggestion struct {
	OrderRef   string `json:"order_ref"`
	UserID     string `json:"user_id"`
	State      string `json:"state"`
	DueCents   int64  `json:"due_cents"`
	ValueCents *int64 `json:"value_cents"`
	Match      string `json:"match"`
}

type ReviewItemView struct {
	ID               string             `json:"id"`
	Kind             string             `json:"kind"`
	State            string             `json:"state"`
	CreatedAt        TS                 `json:"created_at"`
	Transfer         *AdminTransferView `json:"transfer"`
	Order            *OrderView         `json:"order"`
	StarsPayment     *StarsPaymentView  `json:"stars_payment"`
	Details          map[string]any     `json:"details"`
	Suggestions      []Suggestion       `json:"suggestions"`
	Allowed          []string           `json:"allowed"`
	Resolution       *string            `json:"resolution"`
	ResolvedAt       *TS                `json:"resolved_at"`
	ResolvedBy       *string            `json:"resolved_by"`
	ResolutionReason *string            `json:"resolution_reason"`
}

func (s *Service) adminTransfer(ctx context.Context, q Querier, id string) (*AdminTransferView, error) {
	var t transferRow
	var amount string
	var conf int
	var ref *string
	err := q.QueryRow(ctx, `SELECT t.id, t.network, t.asset, t.txid, t.position, t.to_address, t.amount_atomic::text, t.memo,
        t.reference, t.block_height, t.block_hash, t.block_time, t.first_seen_at, t.state, t.finalized_at, t.invoice_id, t.match,
        t.value_cents, t.confirmations, o.ref FROM transfers t LEFT JOIN invoices i ON i.id = t.invoice_id
        LEFT JOIN orders o ON o.id = i.order_id WHERE t.id = $1`, id).Scan(&t.ID, &t.Network, &t.Asset, &t.TxID, &t.Position, &t.To,
		&amount, &t.Memo, &t.Reference, &t.Height, &t.BlockHash, &t.BlockTime, &t.FirstSeen, &t.State, &t.FinalizedAt, &t.InvoiceID,
		&t.Match, &t.ValueCents, &conf, &ref)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	t.Amount, _ = new(big.Int).SetString(amount, 10)
	v := s.adminTransferView(t, conf, ref)
	return &v, nil
}

func (s *Service) reviewView(ctx context.Context, q Querier, id string) (ReviewItemView, error) {
	var v ReviewItemView
	var created time.Time
	var resolved *time.Time
	var transferID, orderID, starsID, suggested *string
	var details string
	var sealed []byte
	err := q.QueryRow(ctx, `SELECT id, kind, state, created_at, transfer_id, order_id, stars_payment_id, suggested_order_id, details::text,
        resolution, resolved_at, resolved_by::text, resolution_reason, resolution_reason_sealed FROM review_items WHERE id = $1`, id).Scan(
		&v.ID, &v.Kind, &v.State, &created, &transferID, &orderID, &starsID, &suggested, &details, &v.Resolution, &resolved, &v.ResolvedBy,
		&v.ResolutionReason, &sealed)
	if errors.Is(err, pgx.ErrNoRows) {
		return v, ErrNotFound
	}
	if err != nil {
		return v, err
	}
	if v.ResolutionReason, err = s.reason(ctx, resolved, "review_items", "resolution_reason", v.ID, v.ResolutionReason, sealed); err != nil {
		return v, err
	}
	v.CreatedAt, v.ResolvedAt = TS(created), tsp(resolved)
	dec := json.NewDecoder(strings.NewReader(details))
	dec.UseNumber()
	if err := dec.Decode(&v.Details); err != nil {
		return v, err
	}
	if transferID != nil {
		if v.Transfer, err = s.adminTransfer(ctx, q, *transferID); err != nil {
			return v, err
		}
	}
	if orderID != nil {
		o, err := scanOrder(q.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE id = $1`, *orderID))
		if err != nil {
			return v, err
		}
		ov, err := s.orderView(ctx, q, o, true)
		if err != nil {
			return v, err
		}
		v.Order = &ov
	}
	if starsID != nil {
		p, err := s.starsPaymentView(ctx, q, *starsID)
		if err != nil {
			return v, err
		}
		v.StarsPayment = &p
	}
	v.Allowed = []string{}
	if v.State == "open" || v.State == "waiting_customer" {
		v.Allowed = slices.Clone(Allowed[v.Kind])
	}
	v.Suggestions = []Suggestion{}
	var value *int64
	if v.Transfer != nil && v.Transfer.ValueCents != nil {
		value = v.Transfer.ValueCents
	} else if n, ok := v.Details["value_cents"].(json.Number); ok {
		if x, err := n.Int64(); err == nil {
			value = &x
		}
	}
	type cand struct{ order, match string }
	var cands []cand
	list, listed := v.Details["suggestions"].([]any)
	delete(v.Details, "suggestions")
	if listed {
		for _, item := range list {
			m, _ := item.(map[string]any)
			oid, _ := m["order_id"].(string)
			match, _ := m["match"].(string)
			if oid != "" {
				cands = append(cands, cand{oid, match})
			}
		}
	} else if suggested != nil {
		match, _ := v.Details["match"].(string)
		if match == "" {
			match = "amount"
		}
		cands = append(cands, cand{*suggested, match})
	}
	for _, c := range cands {
		o, err := scanOrder(q.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE id = $1`, c.order))
		if err != nil {
			return v, err
		}
		funds, err := ledger.OrderFunds(ctx, q, o.ID)
		if err != nil {
			return v, err
		}
		due := max(o.Price-funds, 0)
		if !o.live() && o.State != "review" {
			due = 0
		}
		v.Suggestions = append(v.Suggestions, Suggestion{OrderRef: o.Ref, UserID: o.UserID, State: o.State, DueCents: due,
			ValueCents: value, Match: c.match})
	}
	return v, nil
}

func (s *Service) ReviewItem(ctx context.Context, id string) (ReviewItemView, error) {
	return s.reviewView(ctx, s.Pool, id)
}

func (s *Service) ReviewPage(ctx context.Context, state, kind *string, after *string, limit int) (Page[ReviewItemView], error) {
	page := Page[ReviewItemView]{Items: []ReviewItemView{}}
	purpose := "review:" + deref(state) + ":" + deref(kind)
	cursorAt, cursorID := time.Unix(0, 0).UTC(), "00000000-0000-0000-0000-000000000000"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, `SELECT id, created_at FROM review_items WHERE ($1::text IS NULL OR state = $1)
        AND ($2::text IS NULL OR kind = $2) AND (created_at, id) > ($3, $4::uuid) ORDER BY created_at, id LIMIT $5`,
		state, kind, cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	type key struct {
		id string
		at time.Time
	}
	keys, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (key, error) {
		var k key
		err := r.Scan(&k.id, &k.at)
		return k, err
	})
	if err != nil {
		return page, err
	}
	for i, k := range keys {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, keys[i-1].at, keys[i-1].id)
			page.Next = &c
			break
		}
		item, err := s.reviewView(ctx, s.Pool, k.id)
		if err != nil {
			return page, err
		}
		page.Items = append(page.Items, item)
	}
	return page, nil
}

type StarsRefundView struct {
	Kind        string  `json:"kind"`
	State       string  `json:"state"`
	Reason      *string `json:"reason"`
	RequestedBy *string `json:"requested_by"`
	LastError   *string `json:"last_error"`
	DoneAt      *TS     `json:"done_at"`
}

type StarsPaymentView struct {
	ID         string           `json:"id"`
	ChargeID   string           `json:"charge_id"`
	OrderRef   string           `json:"order_ref"`
	UserID     string           `json:"user_id"`
	PayerTgID  int64            `json:"payer_tg_id"`
	Stars      int64            `json:"stars"`
	State      string           `json:"state"`
	ReceivedAt TS               `json:"received_at"`
	Refund     *StarsRefundView `json:"refund"`
}

const starsViewSQL = `SELECT p.id, p.charge_id, o.ref, o.user_id, p.payer_tg_id, p.stars, p.state, p.received_at,
    r.id::text, r.kind, r.state, r.reason, r.reason_sealed, r.created_at, r.requested_by::text, r.last_error, r.done_at
    FROM stars_payments p JOIN orders o ON o.id = p.order_id LEFT JOIN stars_refunds r ON r.stars_payment_id = p.id`

func (s *Service) scanStars(ctx context.Context, r pgx.Row) (StarsPaymentView, time.Time, error) {
	var v StarsPaymentView
	var received time.Time
	var refundID, kind, state *string
	var rv StarsRefundView
	var sealed []byte
	var created, done *time.Time
	err := r.Scan(&v.ID, &v.ChargeID, &v.OrderRef, &v.UserID, &v.PayerTgID, &v.Stars, &v.State, &received, &refundID, &kind, &state,
		&rv.Reason, &sealed, &created, &rv.RequestedBy, &rv.LastError, &done)
	if errors.Is(err, pgx.ErrNoRows) {
		return v, received, ErrNotFound
	}
	if err != nil {
		return v, received, err
	}
	v.ReceivedAt = TS(received)
	if kind != nil {
		if rv.Reason, err = s.reason(ctx, created, "stars_refunds", "reason", *refundID, rv.Reason, sealed); err != nil {
			return v, received, err
		}
		rv.Kind, rv.State, rv.DoneAt = *kind, *state, tsp(done)
		v.Refund = &rv
	}
	return v, received, nil
}

func (s *Service) starsPaymentView(ctx context.Context, q Querier, id string) (StarsPaymentView, error) {
	v, _, err := s.scanStars(ctx, q.QueryRow(ctx, starsViewSQL+` WHERE p.id = $1`, id))
	return v, db.Op("payments: read a stars payment", err)
}

func (s *Service) StarsPaymentByID(ctx context.Context, id string) (StarsPaymentView, error) {
	return s.starsPaymentView(ctx, s.Pool, id)
}

func (s *Service) StarsPage(ctx context.Context, state *string, after *string, limit int) (Page[StarsPaymentView], error) {
	page := Page[StarsPaymentView]{Items: []StarsPaymentView{}}
	purpose := "stars:" + deref(state)
	cursorAt, cursorID := time.Now().Add(100*365*24*time.Hour), "ffffffff-ffff-ffff-ffff-ffffffffffff"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, starsViewSQL+` WHERE ($1::text IS NULL OR p.state = $1) AND (p.received_at, p.id) < ($2, $3::uuid)
        ORDER BY p.received_at DESC, p.id DESC LIMIT $4`, state, cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	defer rows.Close()
	var last time.Time
	var lastID string
	for rows.Next() {
		if len(page.Items) == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, last, lastID)
			page.Next = &c
			break
		}
		v, at, err := s.scanStars(ctx, rows)
		if err != nil {
			return page, err
		}
		last, lastID = at, v.ID
		page.Items = append(page.Items, v)
	}
	return page, rows.Err()
}

func (s *Service) TransferPage(ctx context.Context, state *string, after *string, limit int) (Page[AdminTransferView], error) {
	page := Page[AdminTransferView]{Items: []AdminTransferView{}}
	purpose := "transfers:" + deref(state)
	cursorAt, cursorID := time.Now().Add(100*365*24*time.Hour), "ffffffff-ffff-ffff-ffff-ffffffffffff"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, `SELECT id, first_seen_at FROM transfers WHERE ($1::text IS NULL OR state = $1)
        AND (first_seen_at, id) < ($2, $3::uuid) ORDER BY first_seen_at DESC, id DESC LIMIT $4`, state, cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	type key struct {
		id string
		at time.Time
	}
	keys, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (key, error) {
		var k key
		err := r.Scan(&k.id, &k.at)
		return k, err
	})
	if err != nil {
		return page, err
	}
	for i, k := range keys {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, keys[i-1].at, keys[i-1].id)
			page.Next = &c
			break
		}
		t, err := s.adminTransfer(ctx, s.Pool, k.id)
		if err != nil {
			return page, err
		}
		page.Items = append(page.Items, *t)
	}
	return page, nil
}

func (s *Service) Transfer(ctx context.Context, id string) (AdminTransferView, []ReviewItemView, []LedgerTxnView, error) {
	t, err := s.adminTransfer(ctx, s.Pool, id)
	if err != nil {
		return AdminTransferView{}, nil, nil, err
	}
	reviews, err := s.reviewsWhere(ctx, `transfer_id = $1`, id)
	if err != nil {
		return *t, nil, nil, err
	}
	txns, err := s.ledgerWhere(ctx, `transfer_id = $1`, id)
	return *t, reviews, txns, err
}

func (s *Service) reviewsWhere(ctx context.Context, where string, arg any) ([]ReviewItemView, error) {
	rows, err := s.Pool.Query(ctx, `SELECT id FROM review_items WHERE `+where+` ORDER BY created_at, id LIMIT 50`, arg)
	if err != nil {
		return nil, err
	}
	idsList, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return nil, err
	}
	out := []ReviewItemView{}
	for _, id := range idsList {
		v, err := s.reviewView(ctx, s.Pool, id)
		if err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, nil
}

type LedgerEntryView struct {
	Account  string `json:"account"`
	Currency string `json:"currency"`
	Amount   int64  `json:"amount"`
}

type LedgerTxnView struct {
	ID        int64             `json:"id"`
	Kind      string            `json:"kind"`
	IdemKey   string            `json:"idem_key"`
	CreatedAt TS                `json:"created_at"`
	OrderRef  *string           `json:"order_ref"`
	Entries   []LedgerEntryView `json:"entries"`
}

func (s *Service) ledgerWhere(ctx context.Context, where string, args ...any) ([]LedgerTxnView, error) {
	rows, err := s.Pool.Query(ctx, `SELECT t.id, t.kind, t.idem_key, t.created_at, o.ref FROM ledger_txns t
        LEFT JOIN orders o ON o.id = t.order_id WHERE `+where+` ORDER BY t.id DESC LIMIT 101`, args...)
	if err != nil {
		return nil, err
	}
	txns, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (LedgerTxnView, error) {
		var v LedgerTxnView
		var at time.Time
		err := r.Scan(&v.ID, &v.Kind, &v.IdemKey, &at, &v.OrderRef)
		v.CreatedAt = TS(at)
		v.Entries = []LedgerEntryView{}
		return v, err
	})
	if err != nil {
		return nil, err
	}
	for i := range txns {
		rows, err := s.Pool.Query(ctx, `SELECT a.code, e.currency, e.amount FROM ledger_entries e JOIN ledger_accounts a ON a.id = e.account_id
            WHERE e.txn_id = $1 ORDER BY e.line`, txns[i].ID)
		if err != nil {
			return nil, err
		}
		entries, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (LedgerEntryView, error) {
			var e LedgerEntryView
			err := r.Scan(&e.Account, &e.Currency, &e.Amount)
			return e, err
		})
		if err != nil {
			return nil, err
		}
		txns[i].Entries = entries
	}
	return txns, nil
}

func (s *Service) LedgerPage(ctx context.Context, kind *string, after *string, limit int) (Page[LedgerTxnView], error) {
	page := Page[LedgerTxnView]{Items: []LedgerTxnView{}}
	purpose := "ledger:" + deref(kind)
	cursorID := "9223372036854775807"
	if after != nil {
		var err error
		if _, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	txns, err := s.ledgerWhere(ctx, `($1::text IS NULL OR t.kind = $1) AND t.id < $2::bigint`, kind, cursorID)
	if err != nil {
		return page, err
	}
	for i, t := range txns {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, time.Time(txns[i-1].CreatedAt), itoa(txns[i-1].ID))
			page.Next = &c
			break
		}
		page.Items = append(page.Items, t)
	}
	return page, nil
}

func (s *Service) LedgerTxn(ctx context.Context, id int64) (LedgerTxnView, error) {
	txns, err := s.ledgerWhere(ctx, `t.id = $1`, id)
	if err != nil {
		return LedgerTxnView{}, err
	}
	if len(txns) == 0 {
		return LedgerTxnView{}, ErrNotFound
	}
	return txns[0], nil
}

type ClaimView struct {
	ID        string  `json:"id"`
	Network   string  `json:"network"`
	TxID      string  `json:"txid"`
	CreatedAt TS      `json:"created_at"`
	CheckedAt *TS     `json:"checked_at"`
	Outcome   *string `json:"outcome"`
}

type CryptoRefundView struct {
	ID         string `json:"id"`
	Network    string `json:"network"`
	Asset      string `json:"asset"`
	Amount     string `json:"amount"`
	AmountText string `json:"amount_text"`
	ValueCents int64  `json:"value_cents"`
	TxID       string `json:"txid"`
	RecordedBy string `json:"recorded_by"`
	Reason     string `json:"reason"`
	CreatedAt  TS     `json:"created_at"`
}

type AdminOrderDetail struct {
	Order   OrderView          `json:"order"`
	Ledger  []LedgerTxnView    `json:"ledger"`
	Review  []ReviewItemView   `json:"review"`
	Stars   []StarsPaymentView `json:"stars"`
	Claims  []ClaimView        `json:"claims"`
	Refunds []CryptoRefundView `json:"refunds"`
}

func (s *Service) AdminOrder(ctx context.Context, ref string) (AdminOrderDetail, error) {
	var d AdminOrderDetail
	o, err := scanOrder(s.Pool.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE ref = $1`, ref))
	if err != nil {
		return d, err
	}
	if d.Order, err = s.orderView(ctx, s.Pool, o, true); err != nil {
		return d, err
	}
	if d.Ledger, err = s.ledgerWhere(ctx, `t.order_id = $1`, o.ID); err != nil {
		return d, err
	}
	if d.Review, err = s.reviewsWhere(ctx, `order_id = $1 OR suggested_order_id = $1`, o.ID); err != nil {
		return d, err
	}
	d.Stars = []StarsPaymentView{}
	rows, err := s.Pool.Query(ctx, starsViewSQL+` WHERE p.order_id = $1 ORDER BY p.received_at`, o.ID)
	if err != nil {
		return d, err
	}
	for rows.Next() {
		v, _, err := s.scanStars(ctx, rows)
		if err != nil {
			rows.Close()
			return d, err
		}
		d.Stars = append(d.Stars, v)
	}
	rows.Close()
	rows, err = s.Pool.Query(ctx, `SELECT id, network, txid, created_at, checked_at, outcome FROM claims WHERE order_id = $1 ORDER BY created_at`, o.ID)
	if err != nil {
		return d, err
	}
	d.Claims, err = pgx.CollectRows(rows, func(r pgx.CollectableRow) (ClaimView, error) {
		var c ClaimView
		var created time.Time
		var checked *time.Time
		err := r.Scan(&c.ID, &c.Network, &c.TxID, &created, &checked, &c.Outcome)
		c.CreatedAt, c.CheckedAt = TS(created), tsp(checked)
		return c, err
	})
	if err != nil {
		return d, err
	}
	if d.Claims == nil {
		d.Claims = []ClaimView{}
	}
	rows, err = s.Pool.Query(ctx, `SELECT id, network, asset, amount_atomic::text, value_cents, txid, recorded_by::text, reason,
        reason_sealed, created_at FROM crypto_refunds WHERE order_id = $1 ORDER BY created_at`, o.ID)
	if err != nil {
		return d, err
	}
	type sealedRefund struct {
		view    CryptoRefundView
		plain   *string
		sealed  []byte
		created time.Time
	}
	refunds, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sealedRefund, error) {
		var x sealedRefund
		err := r.Scan(&x.view.ID, &x.view.Network, &x.view.Asset, &x.view.Amount, &x.view.ValueCents, &x.view.TxID, &x.view.RecordedBy,
			&x.plain, &x.sealed, &x.created)
		return x, err
	})
	if err != nil {
		return d, err
	}
	for _, x := range refunds {
		c := x.view
		reason, err := s.reason(ctx, &x.created, "crypto_refunds", "reason", c.ID, x.plain, x.sealed)
		if err != nil {
			return d, err
		}
		if reason != nil {
			c.Reason = *reason
		}
		c.CreatedAt = TS(x.created)
		if a, ok := s.Reg.Pair(c.Network, c.Asset); ok {
			v, _ := new(big.Int).SetString(c.Amount, 10)
			if v != nil {
				c.AmountText = formatAmount(v, a)
			}
		}
		d.Refunds = append(d.Refunds, c)
	}
	if d.Refunds == nil {
		d.Refunds = []CryptoRefundView{}
	}
	return d, err
}

type AdminAccountView struct {
	UserID        string           `json:"user_id"`
	Rank          *string          `json:"rank"`
	Version       int64            `json:"version"`
	PushedVersion int64            `json:"pushed_version"`
	Grants        []AdminGrantView `json:"grants"`
	CreditCents   int64            `json:"credit_cents"`
	OpenOrders    int64            `json:"open_orders"`
	Frozen        bool             `json:"frozen"`
	FrozenReason  *string          `json:"frozen_reason"`
	Erased        bool             `json:"erased"`
	Orders        []OrderSummary   `json:"orders"`
	Credit        []CreditEntry    `json:"credit"`
}

func (s *Service) AdminAccount(ctx context.Context, userID string) (AdminAccountView, error) {
	v := AdminAccountView{UserID: userID}
	rank, version, err := ranks.Current(ctx, s.Pool, userID)
	if err != nil {
		return v, err
	}
	v.Rank, v.Version = DisplayRank(rank), version
	if err := s.Pool.QueryRow(ctx, `SELECT COALESCE((SELECT pushed_version FROM entitlements WHERE user_id = $1), 0)`, userID).Scan(&v.PushedVersion); err != nil {
		return v, err
	}
	if v.Grants, err = s.grants(ctx, userID, true); err != nil {
		return v, err
	}
	if v.Grants == nil {
		v.Grants = []AdminGrantView{}
	}
	if v.CreditCents, err = ledger.Credit(ctx, s.Pool, userID); err != nil {
		return v, err
	}
	if err := s.Pool.QueryRow(ctx, `SELECT count(*) FROM orders WHERE user_id = $1 AND state IN ('open', 'underpaid')`, userID).Scan(&v.OpenOrders); err != nil {
		return v, err
	}
	var frozenAt *time.Time
	var frozenSealed []byte
	err = s.Pool.QueryRow(ctx, `SELECT frozen_at, frozen_reason, frozen_reason_sealed, erased_at IS NOT NULL FROM account_state
        WHERE user_id = $1`, userID).Scan(&frozenAt, &v.FrozenReason, &frozenSealed, &v.Erased)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	v.Frozen = frozenAt != nil
	if v.FrozenReason, err = s.reason(ctx, frozenAt, "account_state", "frozen_reason", userID, v.FrozenReason, frozenSealed); err != nil {
		return v, err
	}
	orders, err := s.OrderPage(ctx, &userID, nil, nil, 20)
	if err != nil {
		return v, err
	}
	v.Orders = orders.Items
	credit, err := s.CreditPage(ctx, userID, nil, 20)
	if err != nil {
		return v, err
	}
	v.Credit = credit.Items
	return v, nil
}

type RankRow struct {
	UserID    string `json:"user_id"`
	Rank      string `json:"rank"`
	Version   int64  `json:"version"`
	ChangedAt TS     `json:"changed_at"`
}

func (s *Service) RankPage(ctx context.Context, rank *string, after *string, limit int) (Page[RankRow], error) {
	page := Page[RankRow]{Items: []RankRow{}}
	purpose := "ranks:" + deref(rank)
	cursorAt, cursorID := time.Now().Add(100*365*24*time.Hour), "ffffffff-ffff-ffff-ffff-ffffffffffff"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, `SELECT user_id::text, rank, version, changed_at FROM entitlements WHERE ($1::text IS NULL AND rank <> 'none' OR rank = $1)
        AND (changed_at, user_id) < ($2, $3::uuid) ORDER BY changed_at DESC, user_id DESC LIMIT $4`, rank, cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	type row struct {
		RankRow
		at time.Time
	}
	items, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (row, error) {
		var x row
		err := r.Scan(&x.UserID, &x.Rank, &x.Version, &x.at)
		x.ChangedAt = TS(x.at)
		return x, err
	})
	if err != nil {
		return page, err
	}
	for i, it := range items {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, items[i-1].at, items[i-1].UserID)
			page.Next = &c
			break
		}
		page.Items = append(page.Items, it.RankRow)
	}
	return page, nil
}

type AuditItem struct {
	Seq        int64          `json:"seq"`
	At         string         `json:"at"`
	ActorType  string         `json:"actor_type"`
	ActorID    string         `json:"actor_id"`
	ActorName  string         `json:"actor_name"`
	Action     string         `json:"action"`
	TargetType string         `json:"target_type"`
	TargetID   string         `json:"target_id"`
	Reason     string         `json:"reason"`
	Details    map[string]any `json:"details"`
	PrevHash   string         `json:"prev_hash"`
	Hash       string         `json:"hash"`
}

func flatDetails(details map[string]any) map[string]any {
	out := make(map[string]any, len(details))
	for k, v := range details {
		switch x := v.(type) {
		case []any, map[string]any:
			parts := []string{}
			if list, ok := x.([]any); ok {
				for _, item := range list {
					switch y := item.(type) {
					case string:
						parts = append(parts, y)
					case json.Number:
						parts = append(parts, y.String())
					default:
						b, _ := json.Marshal(y)
						parts = append(parts, string(b))
					}
				}
			} else {
				b, _ := json.Marshal(x)
				parts = append(parts, string(b))
			}
			out[k] = strings.Join(parts, ", ")
		default:
			out[k] = v
		}
	}
	return out
}

func (s *Service) AuditPage(ctx context.Context, before *int64, limit int) ([]AuditItem, *int64, error) {
	b := int64(1<<62 - 1)
	if before != nil {
		b = *before
	}
	rows, err := audit.List(ctx, s.Pool, b, limit+1)
	if err != nil {
		return nil, nil, err
	}
	out := []AuditItem{}
	var next *int64
	for i, r := range rows {
		if i == limit {
			n := rows[i-1].Seq
			next = &n
			break
		}
		reason := r.Reason
		if len(r.Sealed) > 0 {
			opened, err := s.Keys.OpenAudit(ctx, s.Pool, r.At, r.PrevHash, r.Sealed)
			if err != nil {
				return nil, nil, keysError(err)
			}
			reason = opened
		}
		out = append(out, AuditItem{Seq: r.Seq, At: r.At.UTC().Format(audit.TimeLayout), ActorType: r.Actor.Type, ActorID: r.Actor.ID,
			ActorName: r.Actor.Name, Action: r.Action, TargetType: r.TargetType, TargetID: r.TargetID, Reason: reason,
			Details: flatDetails(r.Details), PrevHash: hex.EncodeToString(r.PrevHash), Hash: hex.EncodeToString(r.Hash)})
	}
	return out, next, nil
}

func (s *Service) VerifyAudit(ctx context.Context, actor audit.Actor) (audit.VerifyResult, error) {
	var res audit.VerifyResult
	err := db.ReadOnly(ctx, s.Pool, func(tx pgx.Tx) error {
		var err error
		res, err = audit.Verify(ctx, tx)
		return err
	})
	if err != nil {
		return res, err
	}
	err = s.run(ctx, actor, func(w *work) error {
		w.audit("audit.verify", "invariants", "audit", "")
		w.set("ok", res.OK)
		w.set("checked", res.Checked)
		return nil
	})
	return res, err
}
