package payments

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"math/big"
	"net/http"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/address"
	"doxland/pay/internal/base58"
	"doxland/pay/internal/bip32"
	"doxland/pay/internal/config"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/money"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/reservations"
)

type invoiceRow struct {
	ID           string
	OrderID      string
	Seq          int
	Network      string
	Asset        string
	Address      string
	AddressID    *string
	XpubID       *string
	XpubIdx      *int32
	QuoteID      string
	DueCents     int64
	Amount       *big.Int
	Suffix       int
	TonComment   *string
	SolReference *string
	State        string
	CreatedAt    time.Time
	ExpiresAt    time.Time
	WatchUntil   time.Time
	SettledAt    *time.Time
	RateE8       int64
	SpreadBps    int
}

const invoiceCols = `i.id, i.order_id, i.seq, i.network, i.asset, i.address, i.address_id, i.xpub_id, i.xpub_idx, i.quote_id,
    i.due_cents, i.amount_atomic::text, i.suffix, i.ton_comment, i.sol_reference, i.state, i.created_at, i.expires_at,
    i.watch_until, i.settled_at, q.rate_e8, q.spread_bps`

func scanInvoice(r pgx.Row) (invoiceRow, error) {
	var v invoiceRow
	var amount string
	err := r.Scan(&v.ID, &v.OrderID, &v.Seq, &v.Network, &v.Asset, &v.Address, &v.AddressID, &v.XpubID, &v.XpubIdx, &v.QuoteID,
		&v.DueCents, &amount, &v.Suffix, &v.TonComment, &v.SolReference, &v.State, &v.CreatedAt, &v.ExpiresAt, &v.WatchUntil,
		&v.SettledAt, &v.RateE8, &v.SpreadBps)
	if err != nil {
		return v, err
	}
	a, ok := new(big.Int).SetString(amount, 10)
	if !ok {
		return v, errors.New("payments: invoice amount")
	}
	v.Amount = a
	return v, nil
}

func loadInvoices(ctx context.Context, q interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}, orderID string) ([]invoiceRow, error) {
	rows, err := q.Query(ctx, `SELECT `+invoiceCols+` FROM invoices i JOIN quotes q ON q.id = i.quote_id
        WHERE i.order_id = $1 ORDER BY i.seq`, orderID)
	if err != nil {
		return nil, db.Op("payments: load invoices", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (invoiceRow, error) { return scanInvoice(r) })
	return list, db.Op("payments: load invoices", err)
}

func (w *work) invoice(id string, lock bool) (invoiceRow, error) {
	if lock {
		if _, err := w.tx.Exec(w.ctx, `SELECT 1 FROM invoices WHERE id = $1 FOR UPDATE`, id); err != nil {
			return invoiceRow{}, db.Op("payments: lock an invoice", err)
		}
	}
	inv, err := scanInvoice(w.tx.QueryRow(w.ctx, `SELECT `+invoiceCols+` FROM invoices i JOIN quotes q ON q.id = i.quote_id
        WHERE i.id = $1`, id))
	return inv, db.Op("payments: read an invoice", err)
}

func (v invoiceRow) quoteRate() *big.Int { return money.QuoteRate(v.RateE8, v.SpreadBps) }

type Integrity string

const (
	IntegrityOK          Integrity = "ok"
	IntegrityMAC         Integrity = "mac_mismatch"
	IntegrityPinMismatch Integrity = "pin_mismatch"
	IntegrityPinMissing  Integrity = "pin_missing"
)

type AddressRow struct {
	ID          string
	Network     string
	Address     string
	Fingerprint string
	State       string
	ActivatedAt *time.Time
	RetiredAt   *time.Time
	WatchUntil  *time.Time
	MAC         []byte
}

func CheckAddress(cfg *config.Config, r AddressRow) Integrity {
	canon, err := address.Canonical(r.Network, r.Address)
	if err != nil || canon != r.Address || address.Fingerprint("address", r.Network, canon) != r.Fingerprint {
		return IntegrityMAC
	}
	if !macEqual(address.RowMAC(cfg.AddressKey, "receiving_addresses", r.ID, r.Network, r.Address, r.State, r.ActivatedAt), r.MAC) {
		return IntegrityMAC
	}
	if r.State != "active" {
		return IntegrityOK
	}
	pin, ok := cfg.Pins["address:"+r.Network]
	switch {
	case !ok:
		return IntegrityPinMissing
	case pin != r.Fingerprint:
		return IntegrityPinMismatch
	}
	return IntegrityOK
}

type XpubRow struct {
	ID          string
	Network     string
	Xpub        string
	Fingerprint string
	State       string
	GapLimit    int
	NextIndex   int
	ActivatedAt *time.Time
	MAC         []byte
}

func CheckXpub(cfg *config.Config, r XpubRow) Integrity {
	if _, err := bip32.Parse(r.Network, r.Xpub); err != nil || address.Fingerprint("xpub", r.Network, r.Xpub) != r.Fingerprint {
		return IntegrityMAC
	}
	if !macEqual(address.RowMAC(cfg.AddressKey, "xpubs", r.ID, r.Network, r.Xpub, r.State, r.ActivatedAt), r.MAC) {
		return IntegrityMAC
	}
	if r.State != "active" {
		return IntegrityOK
	}
	pin, ok := cfg.Pins["xpub:"+r.Network]
	switch {
	case !ok:
		return IntegrityPinMissing
	case pin != r.Fingerprint:
		return IntegrityPinMismatch
	}
	return IntegrityOK
}

func macEqual(a, b []byte) bool {
	if len(a) != len(b) {
		return false
	}
	var v byte
	for i := range a {
		v |= a[i] ^ b[i]
	}
	return v == 0
}

const addressCols = `id, network, address, fingerprint, state, activated_at, retired_at, watch_until, mac`

func ScanAddress(r pgx.Row) (AddressRow, error) {
	var a AddressRow
	err := r.Scan(&a.ID, &a.Network, &a.Address, &a.Fingerprint, &a.State, &a.ActivatedAt, &a.RetiredAt, &a.WatchUntil, &a.MAC)
	return a, err
}

const xpubCols = `id, network, xpub, fingerprint, state, gap_limit, next_index, activated_at, mac`

func ScanXpub(r pgx.Row) (XpubRow, error) {
	var x XpubRow
	err := r.Scan(&x.ID, &x.Network, &x.Xpub, &x.Fingerprint, &x.State, &x.GapLimit, &x.NextIndex, &x.ActivatedAt, &x.MAC)
	return x, err
}

func ActiveAddress(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, network string) (AddressRow, bool, error) {
	a, err := ScanAddress(q.QueryRow(ctx, `SELECT `+addressCols+` FROM receiving_addresses WHERE network = $1 AND state = 'active'`, network))
	if errors.Is(err, pgx.ErrNoRows) {
		return a, false, nil
	}
	return a, err == nil, db.Op("payments: read the active address", err)
}

func ActiveXpub(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, network string, lock bool) (XpubRow, bool, error) {
	sql := `SELECT ` + xpubCols + ` FROM xpubs WHERE network = $1 AND state = 'active'`
	if lock {
		sql += ` FOR UPDATE`
	}
	x, err := ScanXpub(q.QueryRow(ctx, sql, network))
	if errors.Is(err, pgx.ErrNoRows) {
		return x, false, nil
	}
	return x, err == nil, db.Op("payments: read the active xpub", err)
}

func (s *Service) createInvoice(w *work, o orderRow, asset registry.Asset, due int64, seq int) (invoiceRow, error) {
	if due > maxDueCents || due < 1 {
		return invoiceRow{}, fail(http.StatusConflict, "method_unavailable")
	}
	nw, _ := registry.NetworkByCode(asset.Network)
	inv := invoiceRow{ID: ids.UUIDv7(w.now), OrderID: o.ID, Seq: seq, Network: asset.Network, Asset: asset.Code,
		DueCents: due, State: "open", CreatedAt: w.now, ExpiresAt: w.now.Add(s.Cfg.InvoiceWindow)}
	inv.WatchUntil = inv.ExpiresAt.Add(s.Cfg.LateWindow)
	var xpub XpubRow
	if nw.Family == registry.UTXO {
		x, ok, err := ActiveXpub(w.ctx, w.tx, asset.Network, true)
		if err != nil {
			return inv, err
		}
		if !ok || CheckXpub(s.Cfg, x) != IntegrityOK {
			return inv, fail(http.StatusConflict, "network_unavailable")
		}
		xpub = x
	} else {
		a, ok, err := ActiveAddress(w.ctx, w.tx, asset.Network)
		if err != nil {
			return inv, err
		}
		if !ok || CheckAddress(s.Cfg, a) != IntegrityOK {
			return inv, fail(http.StatusConflict, "network_unavailable")
		}
		inv.Address, inv.AddressID = a.Address, &a.ID
	}
	q, err := oracle.NewQuote(w.ctx, w.tx, asset, w.now)
	if err != nil {
		if errors.Is(err, oracle.ErrDepeg) || asset.Stable {
			return inv, fail(http.StatusConflict, "asset_unavailable")
		}
		if errors.Is(err, oracle.ErrUnavailable) {
			return inv, fail(http.StatusConflict, "price_unavailable")
		}
		return inv, err
	}
	inv.QuoteID, inv.RateE8, inv.SpreadBps = q.ID, q.RateE8, q.SpreadBps
	rq := inv.quoteRate()
	unit := registry.SuffixUnit(asset)
	if nw.Family == registry.UTXO {
		inv.Amount = money.BaseAmount(due, asset.Decimals, rq, big.NewInt(1))
		idx, addr, err := s.deriveNext(w, xpub, inv)
		if err != nil {
			return inv, err
		}
		inv.Address, inv.XpubID, inv.XpubIdx = addr, &xpub.ID, &idx
	} else {
		slots := money.Slots(asset.Decimals, unit, rq)
		if asset.Stable {
			slots = 9999
		}
		if slots < 64 {
			s.Log.Warn("suffix_capacity", "network", asset.Network, "asset", asset.Code)
			return inv, fail(http.StatusConflict, "asset_unavailable")
		}
		base := money.BaseAmount(due, asset.Decimals, rq, unit)
		amount, k, err := reservations.Pick(w.ctx, w.tx, asset.Network, asset.Code, base, unit, slots)
		if errors.Is(err, reservations.ErrCapacity) {
			return inv, fail(http.StatusConflict, "capacity")
		}
		if err != nil {
			return inv, err
		}
		inv.Amount, inv.Suffix = amount, int(k)
	}
	if !money.InRange(inv.Amount) || inv.Amount.Sign() <= 0 {
		return inv, fail(http.StatusConflict, "asset_unavailable")
	}
	switch asset.Network {
	case "ton":
		c := ids.TONComment()
		inv.TonComment = &c
	case "solana":
		pub, _, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			return inv, err
		}
		r := base58.Encode(pub)
		inv.SolReference = &r
	}
	var xpubID *string
	var xpubIdx *int32
	if inv.XpubID != nil {
		xpubID, xpubIdx = inv.XpubID, inv.XpubIdx
	}
	_, err = w.tx.Exec(w.ctx, `INSERT INTO invoices (id, order_id, seq, network, asset, address, address_id, xpub_id, xpub_idx,
        quote_id, due_cents, amount_atomic, suffix, ton_comment, sol_reference, state, created_at, expires_at, watch_until)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::numeric, $13, $14, $15, 'open', $16, $17, $18)`,
		inv.ID, inv.OrderID, inv.Seq, inv.Network, inv.Asset, inv.Address, inv.AddressID, xpubID, xpubIdx, inv.QuoteID,
		inv.DueCents, inv.Amount.String(), inv.Suffix, inv.TonComment, inv.SolReference, inv.CreatedAt, inv.ExpiresAt, inv.WatchUntil)
	if err != nil {
		return inv, err
	}
	if nw.Family != registry.UTXO {
		err := reservations.Reserve(w.ctx, w.tx, asset.Network, asset.Code, inv.Amount, inv.ID, w.now, inv.WatchUntil.Add(s.Cfg.Quarantine))
		if errors.Is(err, reservations.ErrCapacity) {
			return inv, fail(http.StatusConflict, "capacity")
		}
		if err != nil {
			return inv, err
		}
	}
	w.event("invoice.create")
	w.set("invoice_id", inv.ID)
	w.set("network", inv.Network)
	w.set("asset", inv.Asset)
	w.set("amount", inv.Amount.String())
	w.set("due_cents", inv.DueCents)
	w.set("quote_id", inv.QuoteID)
	return inv, nil
}

func (s *Service) deriveNext(w *work, x XpubRow, inv invoiceRow) (int32, string, error) {
	var used *int32
	if err := w.tx.QueryRow(w.ctx, `SELECT max(idx) FROM derived_addresses WHERE xpub_id = $1 AND state = 'used'`, x.ID).Scan(&used); err != nil {
		return 0, "", err
	}
	u := int64(-1)
	if used != nil {
		u = int64(*used)
	}
	if int64(x.NextIndex)-u > int64(x.GapLimit) {
		s.Log.Warn("gap_limit", "network", x.Network)
		return 0, "", fail(http.StatusConflict, "capacity")
	}
	key, err := bip32.Parse(x.Network, x.Xpub)
	if err != nil {
		return 0, "", fail(http.StatusConflict, "network_unavailable")
	}
	d, err := key.ReceiveAddress(x.Network, uint32(x.NextIndex))
	if err != nil || int64(d.Index)-u > int64(x.GapLimit) || d.Index > 2147483646 {
		return 0, "", fail(http.StatusConflict, "capacity")
	}
	idx := int32(d.Index)
	if _, err := w.tx.Exec(w.ctx, `INSERT INTO derived_addresses (xpub_id, idx, network, address, state, invoice_id, assigned_at, watch_until)
        VALUES ($1, $2, $3, $4, 'assigned', $5, $6, $7)`, x.ID, idx, x.Network, d.Address, inv.ID, w.now,
		inv.WatchUntil.Add(7*24*time.Hour)); err != nil {
		return 0, "", err
	}
	if _, err := w.tx.Exec(w.ctx, `UPDATE xpubs SET next_index = $2 WHERE id = $1`, x.ID, idx+1); err != nil {
		return 0, "", err
	}
	return idx, d.Address, nil
}

func PaymentURI(reg *registry.Registry, network, assetCode, addr string, amount *big.Int, comment, reference *string) *string {
	asset, ok := reg.Pair(network, assetCode)
	if !ok {
		return nil
	}
	nw, _ := registry.NetworkByCode(network)
	var u string
	switch {
	case network == "bitcoin" || network == "litecoin":
		u = network + ":" + addr + "?amount=" + money.FormatDecimal(amount, asset.Decimals)
	case nw.Family == registry.EVM && asset.Native:
		u = "ethereum:" + addr + "@" + strconv.FormatInt(nw.ChainID, 10) + "?value=" + amount.String()
	case nw.Family == registry.EVM:
		u = "ethereum:" + asset.Canon + "@" + strconv.FormatInt(nw.ChainID, 10) + "/transfer?address=" + addr + "&uint256=" + amount.String()
	case network == "solana":
		u = "solana:" + addr + "?amount=" + money.FormatDecimal(amount, asset.Decimals)
		if !asset.Native {
			u += "&spl-token=" + asset.Canon
		}
		if reference != nil {
			u += "&reference=" + *reference
		}
		u += "&label=doxland"
	case network == "ton":
		display := address.Display("ton", addr)
		if asset.Native {
			u = "ton://transfer/" + display + "?amount=" + amount.String()
		} else {
			master, _ := address.TONFriendly(asset.Canon, true)
			u = "ton://transfer/" + display + "?jetton=" + master + "&amount=" + amount.String()
		}
		if comment != nil {
			u += "&text=" + *comment
		}
	default:
		return nil
	}
	return &u
}
