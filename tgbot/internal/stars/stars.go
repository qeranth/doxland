package stars

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log/slog"
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/payclient"
	"doxland/tgbot/internal/rpc"
	"doxland/tgbot/internal/seal"
)

const (
	Currency        = "XTR"
	titleMax        = 32
	descriptionMax  = 255
	labelMax        = 32
	precheckBudget  = 8 * time.Second
	precheckTimeout = 5 * time.Second
	linkMaxAhead    = 7 * 24 * time.Hour
	keepLinksAfter  = 7 * 24 * time.Hour
	reconcileAge    = time.Hour
	reconcilePage   = 100
)

var (
	ErrDisabled    = errors.New("stars: disabled")
	ErrConflict    = errors.New("stars: conflicting invoice link")
	ErrUnavailable = errors.New("stars: telegram unavailable")
	ErrInvalid     = errors.New("stars: invalid request")

	usernamePattern = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	chargePattern   = regexp.MustCompile(`^[A-Za-z0-9_.:-]{1,128}$`)
	linkPattern     = regexp.MustCompile(`^https://t\.me/(\$|invoice/)[A-Za-z0-9_-]{1,128}$`)
)

type Service struct {
	Pool    *db.Pool
	Key     []byte
	BotID   func() int64
	Bot     *botapi.Client
	Pay     *payclient.Client
	Catalog *i18n.Catalog
	Links   *links.Service
	Enabled bool
	Now     func() time.Time
	Metrics *metrics.Registry
	Log     *slog.Logger
	Wake    func()
	Keys    *keystore.Store
}

type InvoiceLink struct {
	OrderID  string
	UserID   string
	Username string
	RankTo   string
	Stars    int64
	Payload  string
	Origin   string
	TgTag    []byte
	Link     *string
	Expires  time.Time
}

func cut(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	r := []rune(s)
	return string(r[:n-1]) + "…"
}

func (s *Service) texts(locale, rank, username string) (string, string, string) {
	p := map[string]string{"rank": rank, "username": username}
	return cut(s.Catalog.T(locale, "bot.invoice.title", p), titleMax),
		cut(s.Catalog.T(locale, "bot.invoice.description", p), descriptionMax),
		cut(s.Catalog.T(locale, "bot.invoice.label", p), labelMax)
}

type LinkRequest struct {
	OrderID   string
	UserID    string
	Username  string
	Product   string
	RankTo    string
	Stars     int64
	ExpiresAt time.Time
	Locale    string
}

func ValidProduct(product, rankTo string) bool {
	switch product {
	case "rich":
		return rankTo == "rich"
	case "elite", "upgrade":
		return rankTo == "elite"
	}
	return false
}

func (s *Service) lookup(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, orderID string) (*InvoiceLink, error) {
	var l InvoiceLink
	err := q.QueryRow(ctx, `SELECT order_id::text, user_id::text, doxland_username, rank_to, stars, payload, origin, tg_tag, link, expires_at
FROM invoice_links WHERE order_id = $1`, orderID).Scan(&l.OrderID, &l.UserID, &l.Username, &l.RankTo, &l.Stars, &l.Payload, &l.Origin,
		&l.TgTag, &l.Link, &l.Expires)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, db.Op("stars: read an invoice link", err)
	}
	return &l, nil
}

func (s *Service) CreateLink(ctx context.Context, r LinkRequest) (string, error) {
	now := s.Now().UTC()
	if !uuidPattern.MatchString(r.OrderID) || !uuidPattern.MatchString(r.UserID) || !usernamePattern.MatchString(r.Username) ||
		!ValidProduct(r.Product, r.RankTo) || r.Stars < 1 || r.Stars > 100000 || !config.IsLocale(r.Locale) ||
		!r.ExpiresAt.After(now) || r.ExpiresAt.After(now.Add(linkMaxAhead)) {
		return "", ErrInvalid
	}
	if !s.Enabled {
		return "", ErrDisabled
	}
	existing, err := s.lookup(ctx, s.Pool, r.OrderID)
	if err != nil {
		return "", err
	}
	if existing != nil {
		if existing.UserID != r.UserID || existing.Stars != r.Stars || existing.Link == nil {
			return "", ErrConflict
		}
		return *existing.Link, nil
	}
	payload, err := Payload(s.Key, s.BotID(), r.OrderID, r.UserID, r.Stars, r.ExpiresAt)
	if err != nil {
		return "", ErrInvalid
	}
	title, description, label := s.texts(r.Locale, r.RankTo, r.Username)
	var link string
	err = s.Bot.Call(ctx, "createInvoiceLink", botapi.Invoice{Title: title, Description: description, Payload: payload,
		ProviderToken: "", Currency: Currency, Prices: []botapi.LabeledPrice{{Label: label, Amount: r.Stars}}}, &link)
	if err != nil || !linkPattern.MatchString(link) {
		s.Metrics.Inc("doxland_tg_stars_total", "invoice_link", "failed")
		return "", ErrUnavailable
	}
	expires := time.Unix(r.ExpiresAt.Unix(), 0).UTC()
	_, err = s.Pool.Exec(ctx, `INSERT INTO invoice_links (order_id, user_id, doxland_username, rank_to, stars, payload, origin, link, expires_at, created_at)
VALUES ($1, $2, $3, $4, $5, $6, 'site', $7, $8, $9) ON CONFLICT (order_id) DO NOTHING`,
		r.OrderID, r.UserID, r.Username, r.RankTo, r.Stars, payload, link, expires, now)
	if err != nil {
		return "", err
	}
	stored, err := s.lookup(ctx, s.Pool, r.OrderID)
	if err != nil || stored == nil || stored.Link == nil || stored.UserID != r.UserID || stored.Stars != r.Stars {
		return "", ErrConflict
	}
	s.Metrics.Inc("doxland_tg_stars_total", "invoice_link", "ok")
	return *stored.Link, nil
}

func IdempotencyKey(callbackID string) string {
	sum := sha256.Sum256([]byte("doxland-tg-order-v1|" + callbackID))
	return "tgcb-" + base64.RawURLEncoding.EncodeToString(sum[:])[:32]
}

type Purchase struct {
	Order payclient.Order
	Link  InvoiceLink
}

func (s *Service) StartPurchase(ctx context.Context, link *links.Link, product, callbackID, locale string, chatID int64) (Purchase, error) {
	if !s.Enabled {
		return Purchase{}, ErrDisabled
	}
	order, err := s.Pay.CreateBotOrder(ctx, payclient.OrderRequest{UserID: link.UserID, Product: product, Method: "stars",
		UseCredit: false, IdempotencyKey: IdempotencyKey(callbackID), Origin: "bot", Locale: locale})
	if err != nil {
		return Purchase{}, err
	}
	if !uuidPattern.MatchString(order.ID) || order.Stars == nil || order.Stars.Stars != order.Price {
		return Purchase{}, payclient.ErrMalformed
	}
	expires, err := time.Parse(time.RFC3339, order.ExpiresAt)
	if err != nil || !expires.After(s.Now()) {
		return Purchase{}, payclient.ErrMalformed
	}
	payload, err := Payload(s.Key, s.BotID(), order.ID, link.UserID, order.Price, expires)
	if err != nil {
		return Purchase{}, payclient.ErrMalformed
	}
	title, description, label := s.texts(locale, order.RankTo, link.Username)
	now := s.Now().UTC()
	tg := link.TgTag
	il := InvoiceLink{OrderID: order.ID, UserID: link.UserID, Username: link.Username, RankTo: order.RankTo, Stars: order.Price,
		Payload: payload, Origin: "bot", TgTag: tg, Expires: expires.UTC()}
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		if _, err := tx.Exec(ctx, `INSERT INTO invoice_links (order_id, user_id, doxland_username, rank_to, stars, payload, origin, tg_tag, expires_at, created_at)
VALUES ($1, $2, $3, $4, $5, $6, 'bot', $7, $8, $9)
ON CONFLICT (order_id) DO UPDATE SET origin = 'bot', tg_tag = EXCLUDED.tg_tag
WHERE invoice_links.user_id = EXCLUDED.user_id AND invoice_links.payload = EXCLUDED.payload`,
			il.OrderID, il.UserID, il.Username, il.RankTo, il.Stars, il.Payload, tg, il.Expires, now); err != nil {
			return err
		}
		stored, err := s.lookup(ctx, tx, order.ID)
		if err != nil {
			return err
		}
		if stored == nil || stored.Origin != "bot" || !hmac.Equal(stored.TgTag, tg) || stored.Payload != payload {
			return ErrConflict
		}
		_, err = ops.QueueDM(ctx, tx, s.Keys, chatID, "dm:invoice:"+order.ID, ops.Invoice(botapi.Invoice{ChatID: chatID, Title: title,
			Description: description, Payload: payload, ProviderToken: "", Currency: Currency,
			Prices: []botapi.LabeledPrice{{Label: label, Amount: order.Price}}}), now)
		return err
	})
	if err != nil {
		return Purchase{}, err
	}
	s.Metrics.Inc("doxland_tg_stars_total", "invoice", "ok")
	s.Wake()
	return Purchase{Order: order, Link: il}, nil
}

type PreCheckout struct {
	ID       string `json:"id"`
	From     int64  `json:"from"`
	Currency string `json:"currency"`
	Total    int64  `json:"total_amount"`
	Payload  string `json:"invoice_payload"`
}

func (s *Service) check(ctx context.Context, payload string, currency string, total int64) (*InvoiceLink, Parsed, bool, error) {
	p, err := Parse(payload)
	if err != nil {
		return nil, Parsed{}, false, nil
	}
	l, err := s.lookup(ctx, s.Pool, p.OrderID)
	if err != nil {
		return nil, p, false, err
	}
	if l == nil || !hmac.Equal([]byte(l.Payload), []byte(payload)) || !p.Verify(s.Key, s.BotID(), l.UserID, l.Stars) ||
		!p.Expires.Equal(l.Expires) || currency != Currency || total != l.Stars {
		return l, p, false, nil
	}
	return l, p, true, nil
}

func (s *Service) Precheck(ctx context.Context, q PreCheckout, receivedAt time.Time, locale string) (bool, string) {
	defer func() {
		s.Metrics.Observe("doxland_tg_precheck_seconds", s.Now().Sub(receivedAt).Seconds())
	}()
	ok, key := s.precheck(ctx, q, receivedAt)
	answer := botapi.AnswerPreCheckout{PreCheckoutQueryID: q.ID, OK: ok}
	if !ok {
		answer.ErrorMessage = s.Catalog.T(locale, key, nil)
	}
	result := "ok"
	if !ok {
		result = "rejected"
	}
	if err := s.Bot.Call(ctx, "answerPreCheckoutQuery", answer, nil); err != nil {
		result = "failed"
	}
	s.Metrics.Inc("doxland_tg_stars_total", "precheck", result)
	return ok, key
}

func (s *Service) precheck(ctx context.Context, q PreCheckout, receivedAt time.Time) (bool, string) {
	now := s.Now()
	if now.Sub(receivedAt) > precheckBudget {
		return false, "bot.precheck.try_again"
	}
	if !s.Enabled {
		return false, "bot.precheck.not_available"
	}
	l, p, valid, err := s.check(ctx, q.Payload, q.Currency, q.Total)
	if err != nil {
		return false, "bot.precheck.try_again"
	}
	if !valid {
		if l != nil && p.OrderID != "" && !now.Before(l.Expires) {
			return false, "bot.precheck.expired"
		}
		return false, "bot.precheck.not_available"
	}
	if !now.Before(l.Expires) {
		return false, "bot.precheck.expired"
	}
	if l.Origin == "bot" {
		payer, err := s.Links.UserTag(ctx, q.From)
		if err != nil {
			return false, "bot.precheck.try_again"
		}
		if !hmac.Equal(l.TgTag, payer) {
			return false, "bot.precheck.wrong_payer"
		}
	}
	budget := min(precheckTimeout, receivedAt.Add(precheckBudget).Sub(now))
	if budget <= 0 {
		return false, "bot.precheck.try_again"
	}
	pctx, cancel := context.WithTimeout(ctx, budget)
	defer cancel()
	res, err := s.Pay.Precheck(pctx, payclient.PrecheckRequest{OrderID: l.OrderID, Stars: l.Stars, PayerTgID: q.From, Origin: l.Origin})
	if err != nil {
		return false, "bot.precheck.try_again"
	}
	if res.OK {
		return true, ""
	}
	if res.Code == "expired" {
		return false, "bot.precheck.expired"
	}
	return false, "bot.precheck.not_available"
}

type Payment struct {
	From             int64   `json:"from"`
	Currency         string  `json:"currency"`
	Total            int64   `json:"total_amount"`
	Payload          string  `json:"invoice_payload"`
	ChargeID         string  `json:"telegram_payment_charge_id"`
	ProviderChargeID *string `json:"provider_payment_charge_id"`
}

var ErrRetry = errors.New("stars: retry later")

func (s *Service) userLocale(ctx context.Context, tgUserID int64) string {
	tag, err := s.Links.UserTag(ctx, tgUserID)
	if err != nil {
		return i18n.Source
	}
	var override, code *string
	if err := s.Pool.QueryRow(ctx, "SELECT locale_override, language_code FROM users WHERE tag = $1", tag).Scan(&override, &code); err != nil {
		return i18n.Source
	}
	o, c := "", ""
	if override != nil {
		o = *override
	}
	if code != nil {
		c = *code
	}
	return i18n.Locale(o, c)
}

func (s *Service) HandlePayment(ctx context.Context, p Payment, source string) error {
	l, parsed, valid, err := s.check(ctx, p.Payload, p.Currency, p.Total)
	if err != nil {
		return ErrRetry
	}
	if !valid || !chargePattern.MatchString(p.ChargeID) {
		return s.orphan(ctx, p.ChargeID, p.From)
	}
	res, err := s.Pay.Payment(ctx, payclient.PaymentRequest{ChargeID: p.ChargeID, ProviderChargeID: p.ProviderChargeID, OrderID: parsed.OrderID,
		PayerTgID: p.From, Stars: p.Total, Source: source})
	if err != nil {
		if rpc.StatusOf(err) == 404 && rpc.CodeOf(err) == "unknown_order" {
			return s.orphan(ctx, p.ChargeID, p.From)
		}
		return ErrRetry
	}
	result := res.State
	if res.Duplicate {
		result = "duplicate"
	}
	s.Metrics.Inc("doxland_tg_stars_total", "payment", result)
	return s.afterPayment(ctx, l, p, res.State)
}

func (s *Service) afterPayment(ctx context.Context, l *InvoiceLink, p Payment, state string) error {
	locale := s.userLocale(ctx, p.From)
	now := s.Now().UTC()
	starsText := strconv.FormatInt(p.Total, 10)
	payer, err := s.Links.UserTag(ctx, p.From)
	if err != nil {
		return ErrRetry
	}
	err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		if state == "auto_refund" {
			text := s.Catalog.T(locale, "bot.paid.refunded_auto", map[string]string{"stars": starsText})
			_, err := ops.Insert(ctx, tx, s.Keys, ops.Op{Kind: ops.KindDM, Scope: ops.ScopePrivate, ChatID: p.From,
				IdemKey: "dm:refunded_auto:" + p.ChargeID, Payload: ops.Message(p.From, text, nil), NotBefore: ops.Parked}, now)
			return err
		}
		var linkedTg []byte
		err := tx.QueryRow(ctx, "SELECT tg_tag FROM links WHERE user_id = $1", l.UserID).Scan(&linkedTg)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		params := map[string]string{"stars": starsText, "username": l.Username, "rank": l.RankTo}
		key := "bot.paid.gift"
		if linkedTg != nil && hmac.Equal(linkedTg, payer) {
			key = "bot.paid.done"
		}
		if _, err := ops.QueueDM(ctx, tx, s.Keys, p.From, "dm:paid:"+p.ChargeID, ops.Message(p.From, s.Catalog.T(locale, key, params), nil), now); err != nil {
			return err
		}
		refund := s.Catalog.T(locale, "bot.refund.done", params)
		_, err = ops.Insert(ctx, tx, s.Keys, ops.Op{Kind: ops.KindDM, Scope: ops.ScopePrivate, ChatID: p.From,
			IdemKey: "dm:refund_done:" + p.ChargeID, Payload: ops.Message(p.From, refund, nil), NotBefore: ops.Parked}, now)
		return err
	})
	if err != nil {
		return ErrRetry
	}
	s.Wake()
	return nil
}

func (s *Service) orphan(ctx context.Context, chargeID string, payer int64) error {
	s.Metrics.Inc("doxland_tg_stars_total", "orphan", "detected")
	s.Log.Warn("stars_orphan_payment", "code", "stars_orphan_payment")
	if !chargePattern.MatchString(chargeID) || payer <= 0 {
		return nil
	}
	now := s.Now().UTC()
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		_, err := ops.Insert(ctx, tx, s.Keys, ops.Op{Kind: ops.KindRefund, Scope: ops.ScopePrivate, ChatID: payer, IdemKey: "refund:orphan:" + chargeID,
			Payload: ops.Refund{ChargeID: chargeID, PayerTgID: payer}}, now)
		return err
	})
	if err != nil {
		return ErrRetry
	}
	s.Wake()
	return nil
}

type RefundRequest struct {
	RefundID  string
	ChargeID  string
	PayerTgID int64
}

func (s *Service) QueueRefund(ctx context.Context, r RefundRequest) error {
	if !uuidPattern.MatchString(r.RefundID) || !chargePattern.MatchString(r.ChargeID) || r.PayerTgID <= 0 {
		return ErrInvalid
	}
	now := s.Now().UTC()
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		idem := "refund:" + r.RefundID
		inserted, err := ops.Insert(ctx, tx, s.Keys, ops.Op{Kind: ops.KindRefund, Scope: ops.ScopePrivate, ChatID: r.PayerTgID,
			IdemKey: idem, Payload: ops.Refund{RefundID: r.RefundID, ChargeID: r.ChargeID, PayerTgID: r.PayerTgID}}, now)
		if err != nil {
			return err
		}
		if !inserted {
			retried, err := s.repeatRefund(ctx, tx, r, idem, now)
			if err != nil || !retried {
				return err
			}
		}
		return audit.Append(ctx, tx, audit.Entry{Actor: audit.PayService, Action: "stars.refund_request", TargetType: "stars_refund",
			TargetID: r.RefundID})
	})
	if err == nil {
		s.Wake()
	}
	return err
}

func (s *Service) repeatRefund(ctx context.Context, tx pgx.Tx, r RefundRequest, idem string, now time.Time) (bool, error) {
	id, state, payload, err := ops.Payload(ctx, tx, s.Keys, idem, true)
	if err != nil {
		return false, err
	}
	var prior ops.Refund
	if payload == nil || json.Unmarshal(payload, &prior) != nil || prior.ChargeID != r.ChargeID || prior.PayerTgID != r.PayerTgID {
		return false, ErrInvalid
	}
	if state == "queued" || state == "inflight" {
		return false, nil
	}
	var outcome *string
	err = tx.QueryRow(ctx, "SELECT outcome FROM pay_reports WHERE idem_key = $1 FOR UPDATE", "refund_result:"+r.RefundID).Scan(&outcome)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return false, err
	}
	if outcome != nil && *outcome == "refunded" {
		_, err := tx.Exec(ctx, `UPDATE pay_reports SET state = 'queued', next_at = $2, attempts = 0, done_at = NULL, last_error = NULL
WHERE idem_key = $1 AND state <> 'queued'`, "refund_result:"+r.RefundID, now)
		return false, err
	}
	if _, err := tx.Exec(ctx, "DELETE FROM pay_reports WHERE idem_key = $1", "refund_result:"+r.RefundID); err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, `UPDATE ops SET state = 'queued', attempts = 0, not_before = $2, done_at = NULL, last_error = NULL, lease_until = NULL
WHERE id = $1`, id, now)
	return err == nil, err
}

type RefundOutcome struct {
	Done    bool
	Outcome string
	Code    string
}

func RefundResult(err error) RefundOutcome {
	if err == nil {
		return RefundOutcome{Done: true, Outcome: "refunded"}
	}
	e := botapi.AsError(err)
	switch e.Kind {
	case botapi.KindBadRequest, botapi.KindForbidden, botapi.KindBlocked, botapi.KindNotFound, botapi.KindNotModified, botapi.KindCannotDelete:
		if strings.Contains(strings.ToUpper(e.Description), "CHARGE_ALREADY_REFUNDED") {
			return RefundOutcome{Done: true, Outcome: "refunded"}
		}
		return RefundOutcome{Done: true, Outcome: "failed", Code: botapi.Code(e.Description)}
	}
	return RefundOutcome{}
}

func (s *Service) CompleteRefund(ctx context.Context, tx pgx.Tx, r ops.Refund, out RefundOutcome, now time.Time) error {
	if r.RefundID == "" {
		s.Metrics.Inc("doxland_tg_stars_total", "orphan", out.Outcome)
		if out.Outcome != "refunded" {
			s.Log.Error("stars_orphan_refund_failed", "code", "stars_orphan_refund_failed")
			return nil
		}
		return s.report(ctx, tx, "refunded", "refunded:"+r.ChargeID, map[string]any{"charge_id": r.ChargeID, "orphan": true}, now)
	}
	s.Metrics.Inc("doxland_tg_stars_total", "refund", out.Outcome)
	var code any
	if out.Code != "" {
		code = out.Code
	}
	if err := s.report(ctx, tx, "refund_result", "refund_result:"+r.RefundID,
		map[string]any{"refund_id": r.RefundID, "outcome": out.Outcome, "code": code}, now); err != nil {
		return err
	}
	action := "stars.refund_failed"
	if out.Outcome == "refunded" {
		action = "stars.refund_done"
		auto, err := ops.Activate(ctx, tx, "dm:refunded_auto:"+r.ChargeID, now)
		if err != nil {
			return err
		}
		if !auto {
			if _, err := ops.Activate(ctx, tx, "dm:refund_done:"+r.ChargeID, now); err != nil {
				return err
			}
		}
	}
	details := map[string]any{}
	if out.Code != "" {
		details["code"] = out.Code
	}
	return audit.Append(ctx, tx, audit.Entry{Actor: audit.System, Action: action, TargetType: "stars_refund", TargetID: r.RefundID, Details: details})
}

func (s *Service) report(ctx context.Context, tx pgx.Tx, kind, idem string, payload map[string]any, now time.Time) error {
	b, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	defer clear(b)
	var exists bool
	if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM pay_reports WHERE idem_key = $1)", idem).Scan(&exists); err != nil || exists {
		return err
	}
	var id int64
	if err := tx.QueryRow(ctx, "SELECT nextval(pg_get_serial_sequence('pay_reports', 'id'))").Scan(&id); err != nil {
		return err
	}
	day := keystore.Day(now)
	sealed, err := s.Keys.SealDay(ctx, tx, day, seal.PayReportPayload, keystore.PayloadBinding("pay_reports", id), b)
	if err != nil {
		return err
	}
	var outcome *string
	if o, ok := payload["outcome"].(string); ok && kind == "refund_result" {
		outcome = &o
	}
	_, err = tx.Exec(ctx, `INSERT INTO pay_reports (id, kind, idem_key, payload_sealed, key_day, outcome, next_at, created_at)
OVERRIDING SYSTEM VALUE VALUES ($1, $2, $3, $4, $5, $6, $7, $7) ON CONFLICT (idem_key) DO NOTHING`, id, kind, idem, sealed, day, outcome, now)
	return err
}

func (s *Service) ExternalRefund(ctx context.Context, chargeID string) error {
	if !chargePattern.MatchString(chargeID) {
		return nil
	}
	now := s.Now().UTC()
	s.Metrics.Inc("doxland_tg_stars_total", "external_refund", "ok")
	return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		if err := ops.Cancel(ctx, tx, "dm:refund_done:"+chargeID, now); err != nil {
			return err
		}
		if err := ops.Cancel(ctx, tx, "dm:refunded_auto:"+chargeID, now); err != nil {
			return err
		}
		return s.report(ctx, tx, "refunded", "refunded:"+chargeID, map[string]any{"charge_id": chargeID}, now)
	})
}

func (s *Service) Reconcile(ctx context.Context) error {
	var offset int
	if err := s.Pool.QueryRow(ctx, "SELECT stars_offset FROM bot_state WHERE id = 1").Scan(&offset); err != nil {
		return err
	}
	for {
		var page botapi.StarTransactions
		if err := s.Bot.Call(ctx, "getStarTransactions", botapi.GetStarTransactions{Offset: offset, Limit: reconcilePage}, &page); err != nil {
			return err
		}
		now := s.Now().UTC()
		advance := 0
		stop := false
		for _, t := range page.Transactions {
			if err := s.reconcileOne(ctx, t, now); err != nil {
				return err
			}
			if !stop && time.Unix(t.Date, 0).Before(now.Add(-reconcileAge)) {
				advance++
			} else {
				stop = true
			}
		}
		if advance > 0 {
			offset += advance
			if _, err := s.Pool.Exec(ctx, "UPDATE bot_state SET stars_offset = $1, updated_at = $2 WHERE id = 1", offset, now); err != nil {
				return err
			}
		}
		if len(page.Transactions) < reconcilePage || stop {
			return nil
		}
	}
}

func (s *Service) reconcileOne(ctx context.Context, t botapi.StarTransaction, now time.Time) error {
	if !chargePattern.MatchString(t.ID) {
		return nil
	}
	switch {
	case t.Source != nil && t.Source.Type == "user" && t.Source.User != nil && len(t.Source.InvoicePayload) > 3 && t.Source.InvoicePayload[:3] == "s1.":
		p, err := Parse(t.Source.InvoicePayload)
		if err != nil {
			return nil
		}
		l, err := s.lookup(ctx, s.Pool, p.OrderID)
		if err != nil {
			return err
		}
		if l == nil || !p.Verify(s.Key, s.BotID(), l.UserID, l.Stars) || t.Amount != l.Stars {
			return nil
		}
		s.Metrics.Inc("doxland_tg_stars_total", "reconcile", "payment")
		return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
			return s.report(ctx, tx, "reconciled_payment", "reconciled:"+t.ID, map[string]any{"charge_id": t.ID, "order_id": p.OrderID,
				"payer_tg_id": t.Source.User.ID, "stars": t.Amount, "date": t.Date, "payload": t.Source.InvoicePayload}, now)
		})
	case t.Receiver != nil && t.Receiver.Type == "user":
		s.Metrics.Inc("doxland_tg_stars_total", "reconcile", "refund")
		return db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
			return s.report(ctx, tx, "refunded", "refunded:"+t.ID, map[string]any{"charge_id": t.ID}, now)
		})
	}
	return nil
}

func (s *Service) Cleanup(ctx context.Context) error {
	_, err := s.Pool.Exec(ctx, "DELETE FROM invoice_links WHERE expires_at < $1", s.Now().UTC().Add(-keepLinksAfter))
	return db.Op("stars: prune expired invoice links", err)
}
