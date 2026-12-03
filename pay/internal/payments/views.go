package payments

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"math/big"
	"net/http"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/address"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/money"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/ranks"
	"doxland/pay/internal/registry"
)

type TS time.Time

func (t TS) MarshalJSON() ([]byte, error) {
	return json.Marshal(time.Time(t).UTC().Truncate(time.Second).Format(time.RFC3339))
}

func tsp(t *time.Time) *TS {
	if t == nil {
		return nil
	}
	v := TS(*t)
	return &v
}

type Querier interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
	QueryRow(context.Context, string, ...any) pgx.Row
}

func DisplayRank(rank string) *string {
	if rank == ranks.None || rank == "" {
		return nil
	}
	return &rank
}

var ErrCursor = &Error{Status: http.StatusBadRequest, Code: "invalid_cursor"}

func EncodeCursor(key []byte, purpose string, at time.Time, id string) string {
	buf := []byte{0x01}
	buf = binary.BigEndian.AppendUint64(buf, uint64(at.UnixMicro()))
	buf = append(buf, byte(len(id)))
	buf = append(buf, id...)
	m := hmac.New(sha256.New, key)
	m.Write([]byte(purpose))
	m.Write([]byte{0})
	m.Write(buf)
	buf = append(buf, m.Sum(nil)[:16]...)
	return base64.RawURLEncoding.EncodeToString(buf)
}

func DecodeCursor(key []byte, purpose, s string) (time.Time, string, error) {
	raw, err := base64.RawURLEncoding.DecodeString(s)
	if err != nil || len(raw) < 1+8+1+16 || raw[0] != 0x01 {
		return time.Time{}, "", ErrCursor
	}
	body, tag := raw[:len(raw)-16], raw[len(raw)-16:]
	m := hmac.New(sha256.New, key)
	m.Write([]byte(purpose))
	m.Write([]byte{0})
	m.Write(body)
	if !hmac.Equal(tag, m.Sum(nil)[:16]) {
		return time.Time{}, "", ErrCursor
	}
	n := int(body[9])
	if len(body) != 10+n || n == 0 {
		return time.Time{}, "", ErrCursor
	}
	return time.UnixMicro(int64(binary.BigEndian.Uint64(body[1:9]))).UTC(), string(body[10:]), nil
}

type Page[T any] struct {
	Items []T     `json:"items"`
	Next  *string `json:"next"`
}

type CatalogProduct struct {
	Code     string  `json:"code"`
	RankTo   string  `json:"rank_to"`
	USDCents int64   `json:"usd_cents"`
	Stars    int64   `json:"stars"`
	Offered  bool    `json:"offered"`
	Reason   *string `json:"reason"`
}

type CatalogAsset struct {
	Code           string `json:"code"`
	Decimals       int    `json:"decimals"`
	Enabled        bool   `json:"enabled"`
	MinCents       int64  `json:"min_cents"`
	ConfirmMinutes int    `json:"confirm_minutes"`
}

type CatalogNetwork struct {
	Code   string         `json:"code"`
	State  string         `json:"state"`
	Assets []CatalogAsset `json:"assets"`
}

type CatalogAccount struct {
	Rank        *string `json:"rank"`
	CreditCents int64   `json:"credit_cents"`
	OpenOrders  int64   `json:"open_orders"`
	Frozen      bool    `json:"frozen"`
}

type Catalog struct {
	PriceVersion int64            `json:"price_version"`
	Products     []CatalogProduct `json:"products"`
	Methods      struct {
		Crypto struct {
			Enabled  bool             `json:"enabled"`
			Networks []CatalogNetwork `json:"networks"`
		} `json:"crypto"`
		Stars struct {
			Enabled bool `json:"enabled"`
		} `json:"stars"`
		Credit struct {
			Enabled bool `json:"enabled"`
		} `json:"credit"`
	} `json:"methods"`
	Account *CatalogAccount `json:"account"`
}

func (s *Service) Catalog(ctx context.Context, userID *string) (Catalog, error) {
	var c Catalog
	now := s.Clock.Now()
	prices, err := currentPrices(ctx, s.Pool)
	if err != nil {
		return c, err
	}
	paused, err := Paused(ctx, s.Pool)
	if err != nil {
		return c, err
	}
	rank := ranks.None
	if userID != nil {
		acct := &CatalogAccount{}
		if rank, _, err = ranks.Current(ctx, s.Pool, *userID); err != nil {
			return c, err
		}
		acct.Rank = DisplayRank(rank)
		if acct.CreditCents, err = ledger.Credit(ctx, s.Pool, *userID); err != nil {
			return c, err
		}
		if err := s.Pool.QueryRow(ctx, `SELECT count(*) FROM orders WHERE user_id = $1 AND state IN ('open', 'underpaid')`,
			*userID).Scan(&acct.OpenOrders); err != nil {
			return c, err
		}
		var frozen, erased bool
		err := s.Pool.QueryRow(ctx, `SELECT frozen_at IS NOT NULL, erased_at IS NOT NULL FROM account_state WHERE user_id = $1`,
			*userID).Scan(&frozen, &erased)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return c, err
		}
		acct.Frozen = frozen || erased
		c.Account = acct
		c.Methods.Credit.Enabled = acct.CreditCents > 0 && !paused
	}
	c.PriceVersion = prices.Version
	for _, p := range []string{"rich", "elite", "upgrade"} {
		cp := CatalogProduct{Code: p, RankTo: ranks.RankTo(p), USDCents: prices.usd(p), Stars: prices.stars(p)}
		switch {
		case userID == nil:
			cp.Reason = ptr("account_required")
		default:
			ok, err := eligible(ctx, s.Pool, *userID, p, rank)
			if err != nil {
				return c, err
			}
			cp.Offered = ok
			if !ok {
				cp.Reason = ptr("rank_not_eligible")
			}
		}
		c.Products = append(c.Products, cp)
	}
	c.Methods.Stars.Enabled = s.Cfg.StarsEnabled && !paused
	c.Methods.Crypto.Networks = []CatalogNetwork{}
	if s.Cfg.CryptoEnabled && !paused {
		rows, err := s.Pool.Query(ctx, `SELECT n.network, n.assets_off, COALESCE(w.state, 'down') FROM network_switches n
            LEFT JOIN watcher_state w ON w.network = n.network WHERE n.enabled`)
		if err != nil {
			return c, err
		}
		type sw struct {
			network, state string
			off            []string
		}
		switches, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sw, error) {
			var x sw
			err := r.Scan(&x.network, &x.off, &x.state)
			return x, err
		})
		if err != nil {
			return c, err
		}
		enabled := map[string]sw{}
		for _, x := range switches {
			enabled[x.network] = x
		}
		for _, nw := range registry.Networks {
			x, ok := enabled[nw.Code]
			if !ok {
				continue
			}
			if _, configured := s.Cfg.RPC[nw.Code]; !configured {
				continue
			}
			if !s.networkIntegrityOK(ctx, nw) {
				x.state = "down"
			}
			cn := CatalogNetwork{Code: nw.Code, State: x.state, Assets: []CatalogAsset{}}
			for _, a := range s.Reg.NetworkAssets(nw.Code) {
				on := s.Reg.Usable(a) && x.state != "down" && x.state != "disabled"
				for _, off := range x.off {
					if off == a.Code {
						on = false
					}
				}
				if on {
					if _, _, err := oracle.Current(ctx, s.Pool, a.Code, now); err != nil {
						on = false
					}
				}
				cn.Assets = append(cn.Assets, CatalogAsset{Code: a.Code, Decimals: a.Decimals, Enabled: on, MinCents: nw.MinCents,
					ConfirmMinutes: nw.ConfirmMinutes})
				if on {
					c.Methods.Crypto.Enabled = true
				}
			}
			c.Methods.Crypto.Networks = append(c.Methods.Crypto.Networks, cn)
		}
	}
	return c, nil
}

func (s *Service) networkIntegrityOK(ctx context.Context, nw registry.Network) bool {
	if nw.Family == registry.UTXO {
		x, ok, err := ActiveXpub(ctx, s.Pool, nw.Code, false)
		return err == nil && ok && CheckXpub(s.Cfg, x) == IntegrityOK
	}
	a, ok, err := ActiveAddress(ctx, s.Pool, nw.Code)
	return err == nil && ok && CheckAddress(s.Cfg, a) == IntegrityOK
}

type TransferView struct {
	TxID          string `json:"txid"`
	Amount        string `json:"amount"`
	AmountText    string `json:"amount_text"`
	State         string `json:"state"`
	Confirmations int    `json:"confirmations"`
	Needed        int    `json:"needed"`
	FirstSeenAt   TS     `json:"first_seen_at"`
}

type AdminTransferView struct {
	TransferView
	ID          string  `json:"id"`
	Network     string  `json:"network"`
	Asset       string  `json:"asset"`
	Position    string  `json:"position"`
	ToAddress   string  `json:"to_address"`
	Memo        *string `json:"memo"`
	Reference   *string `json:"reference"`
	BlockHeight *int64  `json:"block_height"`
	BlockHash   *string `json:"block_hash"`
	BlockTime   *TS     `json:"block_time"`
	FinalizedAt *TS     `json:"finalized_at"`
	Match       string  `json:"match"`
	OrderRef    *string `json:"order_ref"`
	ValueCents  *int64  `json:"value_cents"`
}

type InvoiceView struct {
	Seq          int     `json:"seq"`
	Network      string  `json:"network"`
	Asset        string  `json:"asset"`
	Decimals     int     `json:"decimals"`
	Address      string  `json:"address"`
	Amount       string  `json:"amount"`
	AmountText   string  `json:"amount_text"`
	DueCents     int64   `json:"due_cents"`
	TonComment   *string `json:"ton_comment"`
	SolReference *string `json:"sol_reference"`
	PaymentURI   *string `json:"payment_uri"`
	State        string  `json:"state"`
	CreatedAt    TS      `json:"created_at"`
	ExpiresAt    TS      `json:"expires_at"`
	SecondsLeft  int64   `json:"seconds_left"`
	Transfers    []any   `json:"transfers"`
}

type StarsView struct {
	Stars     int64   `json:"stars"`
	Link      *string `json:"link"`
	LinkState string  `json:"link_state"`
}

type ReviewRef struct {
	Kind  string `json:"kind"`
	State string `json:"state"`
}

type Actions struct {
	Cancel    bool `json:"cancel"`
	Remainder bool `json:"remainder"`
	Claim     bool `json:"claim"`
	StarsLink bool `json:"stars_link"`
}

type OrderView struct {
	ID                 *string       `json:"id,omitempty"`
	Ref                string        `json:"ref"`
	UserID             *string       `json:"user_id,omitempty"`
	Product            string        `json:"product"`
	RankFrom           string        `json:"rank_from"`
	RankTo             string        `json:"rank_to"`
	Method             string        `json:"method"`
	Origin             string        `json:"origin"`
	Currency           string        `json:"currency"`
	Price              int64         `json:"price"`
	CreditAppliedCents int64         `json:"credit_applied_cents"`
	Funded             int64         `json:"funded"`
	Due                int64         `json:"due"`
	State              string        `json:"state"`
	CreatedAt          TS            `json:"created_at"`
	ExpiresAt          TS            `json:"expires_at"`
	SecondsLeft        int64         `json:"seconds_left"`
	SettledAt          *TS           `json:"settled_at"`
	Invoices           []InvoiceView `json:"invoices"`
	Stars              *StarsView    `json:"stars"`
	Review             *ReviewRef    `json:"review"`
	Actions            Actions       `json:"actions"`
}

func needed(network string) int {
	nw, _ := registry.NetworkByCode(network)
	switch {
	case nw.Confirmations > 0:
		return int(nw.Confirmations)
	case nw.MinDepth > 0:
		return int(nw.MinDepth)
	}
	return 1
}

func (s *Service) OrderByRef(ctx context.Context, ref string, owner *string, admin bool) (OrderView, error) {
	o, err := scanOrder(s.Pool.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE ref = $1`, ref))
	if err != nil {
		return OrderView{}, db.Op("payments: read an order by reference", err)
	}
	if owner != nil && o.UserID != *owner {
		return OrderView{}, ErrNotFound
	}
	return s.orderView(ctx, s.Pool, o, admin)
}

func (s *Service) OrderByID(ctx context.Context, id string, admin bool) (OrderView, error) {
	o, err := scanOrder(s.Pool.QueryRow(ctx, `SELECT `+orderCols+` FROM orders WHERE id = $1`, id))
	if err != nil {
		return OrderView{}, db.Op("payments: read an order", err)
	}
	return s.orderView(ctx, s.Pool, o, admin)
}

func (s *Service) orderView(ctx context.Context, q Querier, o orderRow, admin bool) (OrderView, error) {
	now := s.Clock.Now()
	v := OrderView{Ref: o.Ref, Product: o.Product, RankFrom: o.RankFrom, RankTo: o.RankTo, Method: o.Method, Origin: o.Origin,
		Currency: o.Currency, Price: o.Price, CreditAppliedCents: o.CreditApplied, State: o.State, CreatedAt: TS(o.CreatedAt),
		ExpiresAt: TS(o.ExpiresAt), SettledAt: tsp(o.SettledAt), Invoices: []InvoiceView{}}
	if admin {
		v.UserID = &o.UserID
	}
	if o.live() {
		v.SecondsLeft = secondsLeft(now, o.ExpiresAt)
	}
	funds, err := receivedFunds(ctx, q, o.ID)
	if err != nil {
		return v, err
	}
	v.Funded = max(funds, 0)
	if o.live() || o.State == "review" {
		v.Due = max(o.Price-v.Funded, 0)
	}
	invs, err := loadInvoices(ctx, q, o.ID)
	if err != nil {
		return v, err
	}
	matched := false
	for _, inv := range invs {
		iv, has, err := s.invoiceView(ctx, q, inv, now, admin)
		if err != nil {
			return v, err
		}
		matched = matched || has
		v.Invoices = append(v.Invoices, iv)
	}
	var lastExpiry time.Time
	if len(invs) > 0 {
		lastExpiry = invs[len(invs)-1].ExpiresAt
	}
	if o.Method == "stars" {
		sv := &StarsView{Stars: o.Price, LinkState: "ready"}
		var link *string
		var state string
		err := q.QueryRow(ctx, `SELECT link, state FROM stars_links WHERE order_id = $1`, o.ID).Scan(&link, &state)
		if err == nil {
			sv.Link, sv.LinkState = link, state
		} else if !errors.Is(err, pgx.ErrNoRows) {
			return v, err
		}
		if o.State != "open" {
			sv.Link = nil
		}
		v.Stars = sv
		var paid bool
		if err := q.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM stars_payments WHERE order_id = $1)`, o.ID).Scan(&paid); err != nil {
			return v, err
		}
		matched = matched || paid
		v.Actions.StarsLink = o.State == "open" && o.Origin == "site" && sv.LinkState == "failed" && now.Before(o.ExpiresAt)
	}
	var rv ReviewRef
	err = q.QueryRow(ctx, `SELECT kind, state FROM review_items WHERE order_id = $1 OR suggested_order_id = $1
        ORDER BY created_at DESC LIMIT 1`, o.ID).Scan(&rv.Kind, &rv.State)
	if err == nil {
		v.Review = &rv
	} else if !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	var claims int
	if err := q.QueryRow(ctx, `SELECT count(*) FROM claims WHERE order_id = $1`, o.ID).Scan(&claims); err != nil {
		return v, err
	}
	v.Actions.Cancel = o.State == "open" && o.Method != "credit" && !matched
	v.Actions.Remainder = o.State == "underpaid" && len(invs) < 3 && !lastExpiry.IsZero() &&
		!now.After(lastExpiry.Add(s.Cfg.LateWindow)) && !anyLive(invs)
	v.Actions.Claim = o.Method == "crypto" && (o.live() || o.State == "review") && claims < 3
	return v, nil
}

func receivedFunds(ctx context.Context, q Querier, orderID string) (int64, error) {
	var v int64
	err := q.QueryRow(ctx, `SELECT COALESCE(-sum(e.amount), 0) FROM ledger_entries e JOIN ledger_txns t ON t.id = e.txn_id
        JOIN ledger_accounts a ON a.id = e.account_id
        WHERE a.code = $1 AND t.kind IN ('credit.reserve', 'payment.crypto', 'payment.credit', 'payment.stars', 'credit.release',
            'payment.reverse')`, ledger.OrderCode(orderID)).Scan(&v)
	return v, db.Op("payments: read received funds", err)
}

func anyLive(invs []invoiceRow) bool {
	for _, i := range invs {
		if i.State == "open" || i.State == "confirming" {
			return true
		}
	}
	return false
}

func (s *Service) invoiceView(ctx context.Context, q Querier, inv invoiceRow, now time.Time, admin bool) (InvoiceView, bool, error) {
	asset, _ := s.Reg.Pair(inv.Network, inv.Asset)
	display := address.Display(inv.Network, inv.Address)
	v := InvoiceView{Seq: inv.Seq, Network: inv.Network, Asset: inv.Asset, Decimals: asset.Decimals, Address: display,
		Amount: inv.Amount.String(), AmountText: money.FormatDecimal(inv.Amount, asset.Decimals), DueCents: inv.DueCents,
		TonComment: inv.TonComment, SolReference: inv.SolReference, State: inv.State, CreatedAt: TS(inv.CreatedAt),
		ExpiresAt: TS(inv.ExpiresAt), Transfers: []any{}}
	if inv.State == "open" || inv.State == "confirming" {
		v.SecondsLeft = secondsLeft(now, inv.ExpiresAt)
		v.PaymentURI = PaymentURI(s.Reg, inv.Network, inv.Asset, display, inv.Amount, inv.TonComment, inv.SolReference)
	}
	rows, err := q.Query(ctx, `SELECT `+transferCols+`, confirmations FROM transfers WHERE invoice_id = $1 ORDER BY first_seen_at, id`, inv.ID)
	if err != nil {
		return v, false, err
	}
	defer rows.Close()
	has := false
	for rows.Next() {
		var t transferRow
		var amount string
		var conf int
		if err := rows.Scan(&t.ID, &t.Network, &t.Asset, &t.TxID, &t.Position, &t.To, &amount, &t.Memo, &t.Reference, &t.Height,
			&t.BlockHash, &t.BlockTime, &t.FirstSeen, &t.State, &t.FinalizedAt, &t.InvoiceID, &t.Match, &t.ValueCents, &conf); err != nil {
			return v, false, err
		}
		t.Amount, _ = new(big.Int).SetString(amount, 10)
		has = true
		tv := s.transferView(t, conf)
		if admin {
			v.Transfers = append(v.Transfers, s.adminTransferView(t, conf, nil))
		} else {
			v.Transfers = append(v.Transfers, tv)
		}
	}
	return v, has, rows.Err()
}

func (s *Service) transferView(t transferRow, conf int) TransferView {
	asset, _ := s.Reg.Pair(t.Network, t.Asset)
	return TransferView{TxID: t.TxID, Amount: t.Amount.String(), AmountText: money.FormatDecimal(t.Amount, asset.Decimals),
		State: t.State, Confirmations: conf, Needed: needed(t.Network), FirstSeenAt: TS(t.FirstSeen)}
}

func (s *Service) adminTransferView(t transferRow, conf int, orderRef *string) AdminTransferView {
	return AdminTransferView{TransferView: s.transferView(t, conf), ID: t.ID, Network: t.Network, Asset: t.Asset, Position: t.Position,
		ToAddress: t.To, Memo: t.Memo, Reference: t.Reference, BlockHeight: t.Height, BlockHash: t.BlockHash,
		BlockTime: tsp(t.BlockTime), FinalizedAt: tsp(t.FinalizedAt), Match: t.Match, OrderRef: orderRef, ValueCents: t.ValueCents}
}

type GrantView struct {
	ID         string  `json:"id"`
	Rank       string  `json:"rank"`
	Kind       string  `json:"kind"`
	OrderRef   *string `json:"order_ref"`
	GrantedAt  TS      `json:"granted_at"`
	RevokedAt  *TS     `json:"revoked_at"`
	RevokeKind *string `json:"revoke_kind"`
}

type AdminGrantView struct {
	GrantView
	GrantedBy    *string `json:"granted_by"`
	GrantReason  *string `json:"grant_reason"`
	RevokedBy    *string `json:"revoked_by"`
	RevokeReason *string `json:"revoke_reason"`
}

type AccountView struct {
	Rank        *string     `json:"rank"`
	Version     int64       `json:"version"`
	Grants      []GrantView `json:"grants"`
	CreditCents int64       `json:"credit_cents"`
	OpenOrders  int64       `json:"open_orders"`
	Frozen      bool        `json:"frozen"`
}

func (s *Service) grants(ctx context.Context, userID string, reasons bool) ([]AdminGrantView, error) {
	rows, err := s.Pool.Query(ctx, `SELECT g.id, g.rank, g.kind, o.ref, g.granted_at, g.revoked_at, g.revoke_kind, g.granted_by::text,
        g.grant_reason, g.grant_reason_sealed, g.revoked_by::text, g.revoke_reason, g.revoke_reason_sealed
        FROM rank_grants g LEFT JOIN orders o ON o.id = g.order_id
        WHERE g.user_id = $1 ORDER BY g.granted_at DESC, g.id DESC LIMIT 100`, userID)
	if err != nil {
		return nil, err
	}
	type sealedGrant struct {
		view         AdminGrantView
		granted      time.Time
		revoked      *time.Time
		grantSealed  []byte
		revokeSealed []byte
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sealedGrant, error) {
		var x sealedGrant
		g := &x.view
		err := r.Scan(&g.ID, &g.Rank, &g.Kind, &g.OrderRef, &x.granted, &x.revoked, &g.RevokeKind, &g.GrantedBy, &g.GrantReason,
			&x.grantSealed, &g.RevokedBy, &g.RevokeReason, &x.revokeSealed)
		g.GrantedAt, g.RevokedAt = TS(x.granted), tsp(x.revoked)
		return x, err
	})
	if err != nil {
		return nil, err
	}
	out := make([]AdminGrantView, 0, len(list))
	for _, x := range list {
		g := x.view
		if !reasons {
			g.GrantReason, g.RevokeReason = nil, nil
		} else {
			if g.GrantReason, err = s.reason(ctx, &x.granted, "rank_grants", "grant_reason", g.ID, g.GrantReason, x.grantSealed); err != nil {
				return nil, err
			}
			if g.RevokeReason, err = s.reason(ctx, x.revoked, "rank_grants", "revoke_reason", g.ID, g.RevokeReason, x.revokeSealed); err != nil {
				return nil, err
			}
		}
		out = append(out, g)
	}
	return out, nil
}

func (s *Service) Account(ctx context.Context, userID string) (AccountView, error) {
	v := AccountView{Grants: []GrantView{}}
	rank, version, err := ranks.Current(ctx, s.Pool, userID)
	if err != nil {
		return v, err
	}
	v.Rank, v.Version = DisplayRank(rank), version
	gs, err := s.grants(ctx, userID, false)
	if err != nil {
		return v, err
	}
	for _, g := range gs {
		v.Grants = append(v.Grants, g.GrantView)
	}
	if v.CreditCents, err = ledger.Credit(ctx, s.Pool, userID); err != nil {
		return v, err
	}
	if err := s.Pool.QueryRow(ctx, `SELECT count(*) FROM orders WHERE user_id = $1 AND state IN ('open', 'underpaid')`, userID).Scan(&v.OpenOrders); err != nil {
		return v, err
	}
	err = s.Pool.QueryRow(ctx, `SELECT frozen_at IS NOT NULL OR erased_at IS NOT NULL FROM account_state WHERE user_id = $1`, userID).Scan(&v.Frozen)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	return v, nil
}

type OrderSummary struct {
	Ref       string  `json:"ref"`
	UserID    *string `json:"user_id,omitempty"`
	Product   string  `json:"product"`
	Method    string  `json:"method"`
	State     string  `json:"state"`
	Price     int64   `json:"price"`
	Currency  string  `json:"currency"`
	CreatedAt TS      `json:"created_at"`
	SettledAt *TS     `json:"settled_at"`
}

func (s *Service) OrderPage(ctx context.Context, userID *string, state *string, after *string, limit int) (Page[OrderSummary], error) {
	page := Page[OrderSummary]{Items: []OrderSummary{}}
	purpose := "orders:any"
	if userID != nil {
		purpose = "orders:" + *userID
	} else if state != nil {
		purpose = "orders:" + *state
	}
	cursorAt, cursorID := time.Now().Add(100*365*24*time.Hour), "ffffffff-ffff-ffff-ffff-ffffffffffff"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, `SELECT `+orderCols+` FROM orders
        WHERE ($1::uuid IS NULL OR user_id = $1) AND ($2::text IS NULL OR state = $2) AND (created_at, id) < ($3, $4::uuid)
        ORDER BY created_at DESC, id DESC LIMIT $5`, userID, state, cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	orders, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (orderRow, error) { return scanOrder(r) })
	if err != nil {
		return page, err
	}
	for i, o := range orders {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, orders[i-1].CreatedAt, orders[i-1].ID)
			page.Next = &c
			break
		}
		sum := OrderSummary{Ref: o.Ref, Product: o.Product, Method: o.Method, State: o.State, Price: o.Price, Currency: o.Currency,
			CreatedAt: TS(o.CreatedAt), SettledAt: tsp(o.SettledAt)}
		if userID == nil {
			u := o.UserID
			sum.UserID = &u
		}
		page.Items = append(page.Items, sum)
	}
	return page, nil
}

type CreditEntry struct {
	At          TS      `json:"at"`
	Kind        string  `json:"kind"`
	AmountCents int64   `json:"amount_cents"`
	OrderRef    *string `json:"order_ref"`
}

func (s *Service) CreditPage(ctx context.Context, userID string, after *string, limit int) (Page[CreditEntry], error) {
	page := Page[CreditEntry]{Items: []CreditEntry{}}
	purpose := "credit:" + userID
	cursorAt, cursorID := time.Now().Add(100*365*24*time.Hour), "9223372036854775807"
	if after != nil {
		var err error
		if cursorAt, cursorID, err = DecodeCursor(s.Cfg.CursorKey, purpose, *after); err != nil {
			return page, err
		}
	}
	rows, err := s.Pool.Query(ctx, `SELECT t.id, t.created_at, t.kind, -e.amount, o.ref FROM ledger_entries e
        JOIN ledger_txns t ON t.id = e.txn_id JOIN ledger_accounts a ON a.id = e.account_id
        LEFT JOIN orders o ON o.id = t.order_id
        WHERE a.code = $1 AND (t.created_at, t.id) < ($2, $3::bigint) ORDER BY t.created_at DESC, t.id DESC LIMIT $4`,
		ledger.CreditCode(userID), cursorAt, cursorID, limit+1)
	if err != nil {
		return page, err
	}
	type row struct {
		id int64
		CreditEntry
	}
	items, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (row, error) {
		var x row
		var at time.Time
		err := r.Scan(&x.id, &at, &x.Kind, &x.AmountCents, &x.OrderRef)
		x.At = TS(at)
		return x, err
	})
	if err != nil {
		return page, err
	}
	for i, it := range items {
		if i == limit {
			c := EncodeCursor(s.Cfg.CursorKey, purpose, time.Time(items[i-1].At), itoa(items[i-1].id))
			page.Next = &c
			break
		}
		page.Items = append(page.Items, it.CreditEntry)
	}
	return page, nil
}

type SummaryOffer struct {
	Product string `json:"product"`
	Stars   int64  `json:"stars"`
}

type Summary struct {
	Rank         *string        `json:"rank"`
	Offered      []SummaryOffer `json:"offered"`
	StarsEnabled bool           `json:"stars_enabled"`
	Frozen       bool           `json:"frozen"`
}

func (s *Service) Summary(ctx context.Context, userID string) (Summary, error) {
	v := Summary{Offered: []SummaryOffer{}}
	rank, _, err := ranks.Current(ctx, s.Pool, userID)
	if err != nil {
		return v, err
	}
	v.Rank = DisplayRank(rank)
	prices, err := currentPrices(ctx, s.Pool)
	if err != nil {
		return v, err
	}
	paused, err := Paused(ctx, s.Pool)
	if err != nil {
		return v, err
	}
	var frozen bool
	err = s.Pool.QueryRow(ctx, `SELECT frozen_at IS NOT NULL OR erased_at IS NOT NULL FROM account_state WHERE user_id = $1`, userID).Scan(&frozen)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	v.Frozen = frozen
	v.StarsEnabled = s.Cfg.StarsEnabled && !paused
	for _, p := range []string{"rich", "elite", "upgrade"} {
		ok, err := eligible(ctx, s.Pool, userID, p, rank)
		if err != nil {
			return v, err
		}
		if ok && prices.stars(p) <= s.Cfg.StarsMax {
			v.Offered = append(v.Offered, SummaryOffer{Product: p, Stars: prices.stars(p)})
		}
	}
	return v, nil
}

func formatAmount(v *big.Int, a registry.Asset) string { return money.FormatDecimal(v, a.Decimals) }
