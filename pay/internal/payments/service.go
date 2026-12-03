package payments

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/config"
	"doxland/pay/internal/db"
	"doxland/pay/internal/keyd"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/registry"
)

type Error struct {
	Status     int
	Code       string
	Fields     map[string][]string
	RetryAfter int
	Reason     string
}

func (e *Error) Error() string { return "payments: " + e.Code }

func fail(status int, code string) *Error { return &Error{Status: status, Code: code} }

func fieldErr(field, code string) *Error {
	return &Error{Status: http.StatusUnprocessableEntity, Code: "validation_failed", Fields: map[string][]string{field: {code}}}
}

var (
	ErrNotFound          = fail(http.StatusNotFound, "not_found")
	ErrPaused            = fail(http.StatusServiceUnavailable, "payments_paused")
	ErrFrozen            = fail(http.StatusForbidden, "account_frozen")
	ErrRankNotEligible   = fail(http.StatusConflict, "rank_not_eligible")
	ErrInvalidTransition = fail(http.StatusConflict, "invalid_transition")
	ErrStale             = fail(http.StatusConflict, "stale")
	ErrNotAllowed        = fail(http.StatusConflict, "not_allowed")
	ErrNoChange          = fail(http.StatusConflict, "no_change")
	ErrDuplicate         = fail(http.StatusConflict, "duplicate")
	ErrKeysUnavailable   = &Error{Status: http.StatusServiceUnavailable, Code: "keys_unavailable", RetryAfter: 30}
	ErrReason            = fieldErr("reason", "invalid")
)

func keysError(err error) error {
	switch {
	case errors.Is(err, keystore.ErrReason):
		return ErrReason
	case errors.Is(err, keyd.ErrNotReady), errors.Is(err, keyd.ErrUnreachable), errors.Is(err, keyd.ErrProtocol):
		return ErrKeysUnavailable
	}
	if _, ok := keyd.StatusOf(err); ok {
		return ErrKeysUnavailable
	}
	return err
}

func (s *Service) reason(ctx context.Context, at *time.Time, table, column, row string, plain *string, sealed []byte) (*string, error) {
	text, err := s.Keys.Reason(ctx, s.Pool, at, table, column, row, plain, sealed)
	if err != nil {
		return nil, keysError(err)
	}
	return text, nil
}

type StarsLinker interface {
	InvoiceLink(ctx context.Context, req StarsLinkRequest) (string, error)
}

type StarsLinkRequest struct {
	OrderID   string `json:"order_id"`
	UserID    string `json:"user_id"`
	Username  string `json:"username"`
	Product   string `json:"product"`
	RankTo    string `json:"rank_to"`
	Stars     int64  `json:"stars"`
	ExpiresAt string `json:"expires_at"`
	Locale    string `json:"locale"`
}

type Service struct {
	Pool    *pgxpool.Pool
	Clock   clock.Clock
	Cfg     *config.Config
	Reg     *registry.Registry
	Log     *slog.Logger
	Stars   StarsLinker
	Keys    *keystore.Store
	Metrics Hooks
}

type Hooks struct {
	Order    func(product, method, result string)
	Credited func(method string, cents int64, stars int64)
	Refund   func(method, result string)
	Transfer func(network, asset, state string)
	Reorg    func(network string, postFinal bool)
}

func (h Hooks) order(product, method, result string) {
	if h.Order != nil {
		h.Order(product, method, result)
	}
}

func (h Hooks) credited(method string, cents, stars int64) {
	if h.Credited != nil {
		h.Credited(method, cents, stars)
	}
}

func (h Hooks) refund(method, result string) {
	if h.Refund != nil {
		h.Refund(method, result)
	}
}

func (h Hooks) transfer(network, asset, state string) {
	if h.Transfer != nil {
		h.Transfer(network, asset, state)
	}
}

func (h Hooks) reorg(network string, postFinal bool) {
	if h.Reorg != nil {
		h.Reorg(network, postFinal)
	}
}

type work struct {
	ctx     context.Context
	tx      pgx.Tx
	now     time.Time
	keys    *keystore.Store
	actor   audit.Actor
	entry   *audit.Entry
	ledger  []int64
	events  []string
	details map[string]any
	after   []func()
}

func (w *work) post(p ledger.Posting) (int64, bool, error) {
	id, created, err := ledger.Post(w.ctx, w.tx, w.now, p)
	if err != nil {
		return 0, false, err
	}
	if created {
		w.ledger = append(w.ledger, id)
		w.event(p.Kind)
	}
	return id, created, nil
}

func (w *work) event(name string) {
	for _, e := range w.events {
		if e == name {
			return
		}
	}
	w.events = append(w.events, name)
}

func (w *work) set(k string, v any) {
	if w.details == nil {
		w.details = map[string]any{}
	}
	w.details[k] = v
}

func (w *work) audit(action, targetType, targetID, reason string) {
	if w.entry == nil {
		w.entry = &audit.Entry{Action: action, TargetType: targetType, TargetID: targetID, Reason: reason}
	}
	w.event(action)
}

func (w *work) finish() error {
	if w.entry == nil {
		if len(w.ledger) > 0 {
			return errors.New("payments: ledger posting without an audit row")
		}
		return nil
	}
	details := map[string]any{}
	for k, v := range w.details {
		details[k] = v
	}
	refs := make([]any, len(w.ledger))
	for i, id := range w.ledger {
		refs[i] = id
	}
	details["ledger"] = refs
	ev := make([]any, len(w.events))
	for i, e := range w.events {
		ev[i] = e
	}
	details["events"] = ev
	w.entry.Details = details
	return audit.Append(w.ctx, w.tx, w.now, w.actor, *w.entry, w.keys.AuditSealer())
}

func (w *work) sealReason(table, column, row, text string) ([]byte, error) {
	sealed, err := w.keys.SealReason(w.ctx, w.tx, w.now, table, column, row, text)
	if err != nil {
		return nil, keysError(err)
	}
	return sealed, nil
}

func (s *Service) run(ctx context.Context, actor audit.Actor, fn func(w *work) error) error {
	var after []func()
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		w := &work{ctx: ctx, tx: tx, now: s.Clock.Now(), keys: s.Keys, actor: actor}
		if err := fn(w); err != nil {
			return err
		}
		if err := w.finish(); err != nil {
			return err
		}
		after = w.after
		return nil
	})
	if err == nil {
		for _, f := range after {
			f()
		}
	}
	return err
}

func (w *work) lockUser(userID string) error {
	_, err := w.tx.Exec(w.ctx, `SELECT pg_advisory_xact_lock(8201, hashtext($1))`, userID)
	return db.Op("payments: lock a user", err)
}

func (w *work) paused() (bool, error) {
	var p bool
	err := w.tx.QueryRow(w.ctx, `SELECT EXISTS (SELECT 1 FROM invariant_runs WHERE NOT ok AND acknowledged_at IS NULL)`).Scan(&p)
	return p, db.Op("payments: read the pause state", err)
}

func (w *work) requireRunning() error {
	p, err := w.paused()
	if err != nil {
		return err
	}
	if p {
		return ErrPaused
	}
	return nil
}

type accountState struct {
	frozen bool
	erased bool
}

func (w *work) account(userID string) (accountState, error) {
	var st accountState
	err := w.tx.QueryRow(w.ctx, `SELECT frozen_at IS NOT NULL, erased_at IS NOT NULL FROM account_state WHERE user_id = $1`,
		userID).Scan(&st.frozen, &st.erased)
	if errors.Is(err, pgx.ErrNoRows) {
		return accountState{}, nil
	}
	return st, db.Op("payments: read an account state", err)
}

func Paused(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}) (bool, error) {
	var p bool
	err := q.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM invariant_runs WHERE NOT ok AND acknowledged_at IS NULL)`).Scan(&p)
	return p, db.Op("payments: read the pause state", err)
}

func ptr[T any](v T) *T { return &v }
