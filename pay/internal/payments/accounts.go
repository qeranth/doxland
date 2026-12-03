package payments

import (
	"context"
	"errors"
	"net/http"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/ranks"
)

func (s *Service) Freeze(ctx context.Context, userID, reason string, admin audit.Actor) (bool, error) {
	err := s.run(ctx, admin, func(w *work) error {
		if err := w.lockUser(userID); err != nil {
			return err
		}
		sealed, err := w.sealReason("account_state", "frozen_reason", userID, reason)
		if err != nil {
			return err
		}
		tag, err := w.tx.Exec(ctx, `INSERT INTO account_state (user_id, frozen_at, frozen_reason_sealed, updated_at) VALUES ($1, $2, $3, $2)
            ON CONFLICT (user_id) DO UPDATE SET frozen_at = EXCLUDED.frozen_at, frozen_reason = NULL,
            frozen_reason_sealed = EXCLUDED.frozen_reason_sealed, updated_at = EXCLUDED.updated_at
            WHERE account_state.frozen_at IS NULL`, userID, w.now, sealed)
		if err != nil {
			return err
		}
		if tag.RowsAffected() == 0 {
			return nil
		}
		w.audit("account.freeze", "account", userID, reason)
		return s.cancelOpenOrders(w, userID, reason)
	})
	return true, err
}

func (s *Service) cancelOpenOrders(w *work, userID, reason string) error {
	rows, err := w.tx.Query(w.ctx, `SELECT `+orderCols+` FROM orders o WHERE user_id = $1 AND state = 'open'
        AND NOT EXISTS (SELECT 1 FROM invoices i JOIN transfers t ON t.invoice_id = i.id WHERE i.order_id = o.id)
        AND NOT EXISTS (SELECT 1 FROM stars_payments p WHERE p.order_id = o.id) ORDER BY id FOR UPDATE`, userID)
	if err != nil {
		return err
	}
	orders, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (orderRow, error) { return scanOrder(r) })
	if err != nil {
		return err
	}
	for i := range orders {
		if err := s.cancel(w, &orders[i], reason); err != nil {
			return err
		}
		w.event("order.cancel")
	}
	return nil
}

func (s *Service) Unfreeze(ctx context.Context, userID, reason string, admin audit.Actor) (bool, error) {
	err := s.run(ctx, admin, func(w *work) error {
		if err := w.lockUser(userID); err != nil {
			return err
		}
		tag, err := w.tx.Exec(ctx, `UPDATE account_state SET frozen_at = NULL, frozen_reason = NULL, frozen_reason_sealed = NULL, updated_at = $2
            WHERE user_id = $1 AND frozen_at IS NOT NULL`, userID, w.now)
		if err != nil {
			return db.Op("payments: unfreeze an account", err)
		}
		if tag.RowsAffected() == 0 {
			return nil
		}
		w.audit("account.unfreeze", "account", userID, reason)
		return nil
	})
	return false, err
}

type EraseCheck struct {
	Blocking    bool
	CreditCents int64
	OpenOrders  int64
}

func (s *Service) EraseCheck(ctx context.Context, userID string) (EraseCheck, error) {
	return eraseCheck(ctx, s.Pool, userID)
}

func eraseCheck(ctx context.Context, q Querier, userID string) (EraseCheck, error) {
	var c EraseCheck
	err := q.QueryRow(ctx, `SELECT
        EXISTS (SELECT 1 FROM transfers t JOIN invoices i ON i.id = t.invoice_id JOIN orders o ON o.id = i.order_id
                WHERE o.user_id = $1 AND t.state = 'seen' AND t.match = 'matched')
        OR EXISTS (SELECT 1 FROM stars_refunds r JOIN stars_payments p ON p.id = r.stars_payment_id JOIN orders o ON o.id = p.order_id
                WHERE o.user_id = $1 AND r.state = 'requested'),
        (SELECT count(*) FROM orders WHERE user_id = $1 AND state IN ('open', 'underpaid', 'review'))`, userID).Scan(&c.Blocking, &c.OpenOrders)
	if err != nil {
		return c, db.Op("payments: erase check", err)
	}
	c.CreditCents, err = ledger.Credit(ctx, q, userID)
	return c, db.Op("payments: erase check credit", err)
}

func (s *Service) Erase(ctx context.Context, userID string, actor audit.Actor) error {
	return s.run(ctx, actor, func(w *work) error {
		if err := w.lockUser(userID); err != nil {
			return err
		}
		var erased bool
		err := w.tx.QueryRow(ctx, `SELECT erased_at IS NOT NULL FROM account_state WHERE user_id = $1`, userID).Scan(&erased)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		if erased {
			return nil
		}
		check, err := eraseCheck(ctx, w.tx, userID)
		if err != nil {
			return err
		}
		if check.Blocking {
			return fail(http.StatusConflict, "payment_pending")
		}
		if _, err := w.tx.Exec(ctx, `INSERT INTO account_state (user_id, erased_at, updated_at) VALUES ($1, $2, $2)
            ON CONFLICT (user_id) DO UPDATE SET erased_at = EXCLUDED.erased_at, updated_at = EXCLUDED.updated_at`, userID, w.now); err != nil {
			return err
		}
		w.audit("account.erase", "account", userID, "")
		if err := s.cancelOpenOrders(w, userID, "erase"); err != nil {
			return err
		}
		tag, err := w.tx.Exec(ctx, `UPDATE rank_grants SET revoked_at = $2, revoke_kind = 'erase' WHERE user_id = $1 AND revoked_at IS NULL`,
			userID, w.now)
		if err != nil {
			return err
		}
		if tag.RowsAffected() > 0 {
			w.event("rank.revoke")
		}
		if _, err := ranks.Recompute(ctx, w.tx, w.now, userID); err != nil {
			return err
		}
		credit, err := ledger.Credit(ctx, w.tx, userID)
		if err != nil {
			return err
		}
		if credit > 0 {
			if _, _, err := w.post(ledger.Posting{Kind: "credit.forfeit", IdemKey: "credit.forfeit:" + userID, Currency: "USD",
				Lines: []ledger.Line{ledger.L(ledger.CreditCode(userID), credit), ledger.L(ledger.Forfeit, -credit)}}); err != nil {
				return err
			}
			w.set("forfeited_cents", credit)
		}
		return nil
	})
}

func (s *Service) SetRank(ctx context.Context, userID, target, reason string, admin audit.Actor) error {
	return s.run(ctx, admin, func(w *work) error {
		if err := w.lockUser(userID); err != nil {
			return err
		}
		rows, err := w.tx.Query(ctx, `SELECT id, rank, kind FROM rank_grants WHERE user_id = $1 AND revoked_at IS NULL ORDER BY id FOR UPDATE`, userID)
		if err != nil {
			return err
		}
		type g struct{ id, rank, kind string }
		active, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (g, error) {
			var x g
			err := r.Scan(&x.id, &x.rank, &x.kind)
			return x, err
		})
		if err != nil {
			return err
		}
		var grants []ranks.Grant
		for _, a := range active {
			grants = append(grants, ranks.Grant{Rank: a.rank, Kind: a.kind, Active: true})
		}
		current := ranks.Effective(grants)
		if current == target {
			return ErrNoChange
		}
		w.audit("rank.set", "account", userID, reason)
		w.set("from", current)
		w.set("to", target)
		grantAdmin := func(rank string) error {
			id := ids.UUIDv7(w.now)
			sealed, err := w.sealReason("rank_grants", "grant_reason", id, reason)
			if err != nil {
				return err
			}
			_, err = w.tx.Exec(ctx, `INSERT INTO rank_grants (id, user_id, rank, kind, granted_at, granted_by, grant_reason_sealed)
                VALUES ($1, $2, $3, 'admin', $4, $5, $6)`, id, userID, rank, w.now, admin.ID, sealed)
			w.event("rank.grant")
			return err
		}
		if ranks.Level(target) > ranks.Level(current) {
			if err := grantAdmin(target); err != nil {
				return err
			}
		} else {
			stillRich := false
			for _, a := range active {
				above := a.kind == "upgrade" || ranks.Level(a.rank) > ranks.Level(target)
				if above {
					sealed, err := w.sealReason("rank_grants", "revoke_reason", a.id, reason)
					if err != nil {
						return err
					}
					if _, err := w.tx.Exec(ctx, `UPDATE rank_grants SET revoked_at = $2, revoke_kind = 'admin', revoked_by = $3,
                        revoke_reason_sealed = $4 WHERE id = $1`, a.id, w.now, admin.ID, sealed); err != nil {
						return err
					}
					w.event("rank.revoke")
				} else if a.rank == ranks.Rich {
					stillRich = true
				}
			}
			if target == ranks.Rich && !stillRich {
				if err := grantAdmin(ranks.Rich); err != nil {
					return err
				}
			}
		}
		change, err := ranks.Recompute(ctx, w.tx, w.now, userID)
		if err != nil {
			return err
		}
		if change.Rank != target {
			return errors.New("payments: rank set did not reach the target")
		}
		w.set("version", change.Version)
		return nil
	})
}

type PriceInput struct {
	RichCents       int64
	EliteCents      int64
	StarsPerUSD     int64
	ExpectedVersion int64
	Reason          string
}

type PricePreview struct {
	Current        priceSet
	Proposed       PriceInput
	OpenOrders     int64
	MarginBps      int64
	ProductsBefore map[string][2]int64
	ProductsAfter  map[string][2]int64
}

func (s *Service) marginBps(usdCents, stars int64) int64 {
	rev := stars * s.Cfg.StarsUSDMicros
	price := usdCents * 10000
	if rev <= 0 {
		return -10000
	}
	return (rev - price) * 10000 / rev
}

func (s *Service) validatePrices(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, in PriceInput) (PricePreview, error) {
	cur, err := currentPrices(ctx, q)
	if err != nil {
		return PricePreview{}, err
	}
	fields := map[string][]string{}
	if in.RichCents < 100 || in.RichCents > 100000 {
		fields["rich_usd_cents"] = []string{"invalid"}
	}
	if in.EliteCents < 200 || in.EliteCents > 200000 {
		fields["elite_usd_cents"] = []string{"invalid"}
	} else if in.EliteCents < in.RichCents+100 {
		fields["elite_usd_cents"] = []string{"elite_not_above_rich"}
	}
	if in.StarsPerUSD < 50 || in.StarsPerUSD > 500 {
		fields["stars_per_usd"] = []string{"invalid"}
	}
	if len(fields) > 0 {
		return PricePreview{}, &Error{Status: http.StatusUnprocessableEntity, Code: "validation_failed", Fields: fields}
	}
	next := priceSet{RichCents: in.RichCents, EliteCents: in.EliteCents, StarsPerUSD: in.StarsPerUSD}
	p := PricePreview{Current: cur, Proposed: in, ProductsBefore: map[string][2]int64{}, ProductsAfter: map[string][2]int64{},
		MarginBps: 10000}
	for _, prod := range []string{"rich", "elite", "upgrade"} {
		p.ProductsBefore[prod] = [2]int64{cur.usd(prod), cur.stars(prod)}
		p.ProductsAfter[prod] = [2]int64{next.usd(prod), next.stars(prod)}
		if next.stars(prod) > s.Cfg.StarsMax {
			fields["stars_per_usd"] = []string{"stars_too_high"}
		}
		p.MarginBps = min(p.MarginBps, s.marginBps(next.usd(prod), next.stars(prod)))
	}
	if p.MarginBps < 1000 && len(fields) == 0 {
		fields["stars_per_usd"] = []string{"stars_margin_low"}
	}
	if len(fields) > 0 {
		return p, &Error{Status: http.StatusUnprocessableEntity, Code: "validation_failed", Fields: fields}
	}
	if in.ExpectedVersion != cur.Version {
		return p, fail(http.StatusConflict, "stale_price_version")
	}
	if err := q.QueryRow(ctx, `SELECT count(*) FROM orders WHERE state IN ('open', 'underpaid', 'review')`).Scan(&p.OpenOrders); err != nil {
		return p, err
	}
	return p, nil
}

func (s *Service) PreviewPrices(ctx context.Context, in PriceInput) (PricePreview, error) {
	return s.validatePrices(ctx, s.Pool, in)
}

func (s *Service) ApplyPrices(ctx context.Context, in PriceInput, admin audit.Actor) (int64, error) {
	var version int64
	err := s.run(ctx, admin, func(w *work) error {
		if err := w.requireRunning(); err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `SELECT pg_advisory_xact_lock(8204, 0)`); err != nil {
			return err
		}
		if _, err := s.validatePrices(ctx, w.tx, in); err != nil {
			return err
		}
		version = in.ExpectedVersion + 1
		sealed, err := w.sealReason("price_sets", "reason", itoa(version), in.Reason)
		if err != nil {
			return err
		}
		if _, err := w.tx.Exec(ctx, `INSERT INTO price_sets (version, rich_usd_cents, elite_usd_cents, stars_per_usd, created_at,
            created_by, reason_sealed) VALUES ($1, $2, $3, $4, $5, $6, $7)`, version, in.RichCents, in.EliteCents, in.StarsPerUSD, w.now,
			admin.ID, sealed); err != nil {
			if db.IsUnique(err) {
				return fail(http.StatusConflict, "stale_price_version")
			}
			return err
		}
		w.audit("price.set", "price_set", itoa(version), in.Reason)
		w.set("rich_usd_cents", in.RichCents)
		w.set("elite_usd_cents", in.EliteCents)
		w.set("stars_per_usd", in.StarsPerUSD)
		return nil
	})
	return version, err
}

func itoa(v int64) string { return strconv.FormatInt(v, 10) }

func secondsLeft(now, until time.Time) int64 {
	if !until.After(now) {
		return 0
	}
	return int64(until.Sub(now).Seconds())
}

type PriceSetView struct {
	Version       int64   `json:"version"`
	RichUSDCents  int64   `json:"rich_usd_cents"`
	EliteUSDCents int64   `json:"elite_usd_cents"`
	StarsPerUSD   int64   `json:"stars_per_usd"`
	CreatedAt     TS      `json:"created_at"`
	CreatedBy     *string `json:"created_by"`
	Reason        string  `json:"reason"`
}

type ProductPrice struct {
	Code     string `json:"code"`
	USDCents int64  `json:"usd_cents"`
	Stars    int64  `json:"stars"`
}

type PricesView struct {
	Current        PriceSetView   `json:"current"`
	Products       []ProductPrice `json:"products"`
	History        []PriceSetView `json:"history"`
	StarsUSDMicros int64          `json:"stars_usd_micros"`
	StarsMax       int64          `json:"stars_max"`
	MarginBps      int64          `json:"stars_margin_bps"`
}

func (s *Service) priceView(ctx context.Context, p priceSet) (PriceSetView, error) {
	reason, err := s.reason(ctx, &p.CreatedAt, "price_sets", "reason", itoa(p.Version), p.Reason, p.ReasonSealed)
	if err != nil {
		return PriceSetView{}, err
	}
	v := PriceSetView{Version: p.Version, RichUSDCents: p.RichCents, EliteUSDCents: p.EliteCents, StarsPerUSD: p.StarsPerUSD,
		CreatedAt: TS(p.CreatedAt), CreatedBy: p.CreatedBy}
	if reason != nil {
		v.Reason = *reason
	}
	return v, nil
}

func (s *Service) PriceSet(ctx context.Context, version int64) (PriceSetView, error) {
	p, err := scanPriceSet(s.Pool.QueryRow(ctx, `SELECT `+priceSetCols+` FROM price_sets WHERE version = $1`, version))
	if errors.Is(err, pgx.ErrNoRows) {
		return PriceSetView{}, ErrNotFound
	}
	if err != nil {
		return PriceSetView{}, db.Op("payments: read a price set", err)
	}
	return s.priceView(ctx, p)
}

func (s *Service) Prices(ctx context.Context) (PricesView, error) {
	var v PricesView
	rows, err := s.Pool.Query(ctx, `SELECT `+priceSetCols+` FROM price_sets ORDER BY version DESC LIMIT 50`)
	if err != nil {
		return v, err
	}
	sets, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (priceSet, error) { return scanPriceSet(r) })
	if err != nil || len(sets) == 0 {
		return v, err
	}
	if v.Current, err = s.priceView(ctx, sets[0]); err != nil {
		return v, err
	}
	v.MarginBps = 10000
	for _, prod := range []string{"rich", "elite", "upgrade"} {
		v.Products = append(v.Products, ProductPrice{Code: prod, USDCents: sets[0].usd(prod), Stars: sets[0].stars(prod)})
		v.MarginBps = min(v.MarginBps, s.marginBps(sets[0].usd(prod), sets[0].stars(prod)))
	}
	for _, p := range sets {
		pv, err := s.priceView(ctx, p)
		if err != nil {
			return v, err
		}
		v.History = append(v.History, pv)
	}
	v.StarsUSDMicros, v.StarsMax = s.Cfg.StarsUSDMicros, s.Cfg.StarsMax
	return v, nil
}

type PreviewProduct struct {
	Code        string `json:"code"`
	USDCentsOld int64  `json:"usd_cents_old"`
	USDCentsNew int64  `json:"usd_cents_new"`
	StarsOld    int64  `json:"stars_old"`
	StarsNew    int64  `json:"stars_new"`
}

type PreviewView struct {
	CurrentVersion int64            `json:"current_version"`
	Products       []PreviewProduct `json:"products"`
	OpenOrders     int64            `json:"open_orders"`
	MarginBps      int64            `json:"stars_margin_bps"`
}

func (s *Service) PreviewView(p PricePreview) PreviewView {
	v := PreviewView{CurrentVersion: p.Current.Version, OpenOrders: p.OpenOrders, MarginBps: p.MarginBps}
	for _, prod := range []string{"rich", "elite", "upgrade"} {
		b, a := p.ProductsBefore[prod], p.ProductsAfter[prod]
		v.Products = append(v.Products, PreviewProduct{Code: prod, USDCentsOld: b[0], USDCentsNew: a[0], StarsOld: b[1], StarsNew: a[1]})
	}
	return v
}
