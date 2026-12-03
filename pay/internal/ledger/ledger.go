package ledger

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

type Line struct {
	Account string
	Amount  int64
}

type Posting struct {
	Kind           string
	IdemKey        string
	Currency       string
	OrderID        *string
	TransferID     *string
	StarsPaymentID *string
	Lines          []Line
}

var (
	ErrUnbalanced = errors.New("ledger: posting is not balanced")
	ErrAccount    = errors.New("ledger: unknown account")
	ErrCurrency   = errors.New("ledger: currency mismatch")
	ErrAmount     = errors.New("ledger: amount out of range")
)

const maxAmount = 100000000000

var Kinds = []string{"credit.reserve", "credit.release", "payment.crypto", "payment.credit", "payment.stars", "order.fulfil",
	"order.to_credit", "review.shortfall", "refund.crypto", "refund.unfulfilled", "refund.stars",
	"refund.stars_unfulfilled", "credit.refund", "credit.forfeit", "payment.reverse", "order.unfulfil", "reversal.writeoff"}

func OrderCode(orderID string) string { return "order:" + orderID }
func CreditCode(userID string) string { return "credit:" + userID }
func Receipts(network, asset string) string {
	return "receipts:" + network + ":" + asset
}
func Refunds(network, asset string) string { return "refunds:" + network + ":" + asset }
func Revenue(currency, product string) string {
	return "revenue:" + strings.ToLower(currency) + ":" + product
}

const (
	ReceiptsStars = "receipts:stars"
	RefundsStars  = "refunds:stars"
	Shortfall     = "writeoff:shortfall"
	Reversal      = "writeoff:reversal"
	Forfeit       = "forfeit:credit"
)

type account struct {
	id       int64
	currency string
}

func resolve(ctx context.Context, tx pgx.Tx, code, currency string, at time.Time) (account, error) {
	switch {
	case strings.HasPrefix(code, "order:"):
		id := strings.TrimPrefix(code, "order:")
		if _, err := tx.Exec(ctx, `INSERT INTO ledger_accounts (code, currency, kind, order_id, created_at)
            VALUES ($1, $2, 'order', $3, $4) ON CONFLICT DO NOTHING`, code, currency, id, at); err != nil {
			return account{}, err
		}
	case strings.HasPrefix(code, "credit:"):
		id := strings.TrimPrefix(code, "credit:")
		if _, err := tx.Exec(ctx, `INSERT INTO ledger_accounts (code, currency, kind, user_id, upper_bound, created_at)
            VALUES ($1, 'USD', 'credit', $2, 0, $3) ON CONFLICT DO NOTHING`, code, id, at); err != nil {
			return account{}, err
		}
	}
	var a account
	err := tx.QueryRow(ctx, `SELECT id, currency FROM ledger_accounts WHERE code = $1`, code).Scan(&a.id, &a.currency)
	if errors.Is(err, pgx.ErrNoRows) {
		return account{}, ErrAccount
	}
	return a, err
}

func Post(ctx context.Context, tx pgx.Tx, at time.Time, p Posting) (int64, bool, error) {
	if !slices.Contains(Kinds, p.Kind) {
		return 0, false, fmt.Errorf("ledger: unknown kind %s", p.Kind)
	}
	merged := map[string]int64{}
	var order []string
	sum := int64(0)
	for _, l := range p.Lines {
		if l.Amount < -maxAmount || l.Amount > maxAmount {
			return 0, false, ErrAmount
		}
		if _, ok := merged[l.Account]; !ok {
			order = append(order, l.Account)
		}
		merged[l.Account] += l.Amount
		sum += l.Amount
	}
	if sum != 0 {
		return 0, false, ErrUnbalanced
	}
	type resolved struct {
		account
		amount int64
	}
	var lines []resolved
	for _, code := range order {
		if merged[code] == 0 {
			continue
		}
		a, err := resolve(ctx, tx, code, p.Currency, at)
		if err != nil {
			return 0, false, err
		}
		if a.currency != p.Currency {
			return 0, false, ErrCurrency
		}
		lines = append(lines, resolved{a, merged[code]})
	}
	if len(lines) < 2 {
		return 0, false, ErrUnbalanced
	}
	slices.SortFunc(lines, func(a, b resolved) int {
		switch {
		case a.id < b.id:
			return -1
		case a.id > b.id:
			return 1
		}
		return 0
	})
	var id int64
	err := tx.QueryRow(ctx, `INSERT INTO ledger_txns (kind, idem_key, order_id, transfer_id, stars_payment_id, created_at)
        VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (idem_key) DO NOTHING RETURNING id`,
		p.Kind, p.IdemKey, p.OrderID, p.TransferID, p.StarsPaymentID, at).Scan(&id)
	if errors.Is(err, pgx.ErrNoRows) {
		err = tx.QueryRow(ctx, `SELECT id FROM ledger_txns WHERE idem_key = $1`, p.IdemKey).Scan(&id)
		return id, false, err
	}
	if err != nil {
		return 0, false, err
	}
	batch := &pgx.Batch{}
	for i, l := range lines {
		batch.Queue(`INSERT INTO ledger_entries (txn_id, line, account_id, currency, amount) VALUES ($1, $2, $3, $4, $5)`,
			id, i+1, l.id, p.Currency, l.amount)
	}
	if err := tx.SendBatch(ctx, batch).Close(); err != nil {
		return 0, false, err
	}
	return id, true, nil
}

func Exists(ctx context.Context, tx pgx.Tx, idemKey string) (bool, error) {
	var ok bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM ledger_txns WHERE idem_key = $1)`, idemKey).Scan(&ok); err != nil {
		return false, fmt.Errorf("ledger: look up a posting: %w", err)
	}
	return ok, nil
}

func Balance(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, code string) (int64, error) {
	var b int64
	err := q.QueryRow(ctx, `SELECT b.balance FROM ledger_balances b JOIN ledger_accounts a ON a.id = b.account_id
        WHERE a.code = $1`, code).Scan(&b)
	if errors.Is(err, pgx.ErrNoRows) {
		return 0, nil
	}
	if err != nil {
		return 0, fmt.Errorf("ledger: read a balance: %w", err)
	}
	return b, nil
}

func OrderFunds(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, orderID string) (int64, error) {
	b, err := Balance(ctx, q, OrderCode(orderID))
	return -b, err
}

func Credit(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, userID string) (int64, error) {
	b, err := Balance(ctx, q, CreditCode(userID))
	return -b, err
}

func L(account string, amount int64) Line { return Line{Account: account, Amount: amount} }
