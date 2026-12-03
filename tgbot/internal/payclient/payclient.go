package payclient

import (
	"context"
	"errors"
	"regexp"
	"slices"

	"doxland/tgbot/internal/rpc"
)

var (
	ErrMalformed = errors.New("payclient: malformed response")

	refPattern = regexp.MustCompile(`^[0-9a-hjkmnp-tv-z]{16}$`)
	products   = []string{"rich", "elite", "upgrade"}
)

type Client struct {
	rpc *rpc.Client
}

func New(r *rpc.Client) *Client {
	return &Client{rpc: r}
}

type Offer struct {
	Product string `json:"product"`
	Stars   int64  `json:"stars"`
}

type Summary struct {
	Rank         *string `json:"rank"`
	Offered      []Offer `json:"offered"`
	StarsEnabled *bool   `json:"stars_enabled"`
	Frozen       *bool   `json:"frozen"`
}

func validRank(r *string) bool {
	return r == nil || *r == "rich" || *r == "elite"
}

func (c *Client) Summary(ctx context.Context, userID string) (Summary, error) {
	var s Summary
	if err := c.rpc.Get(ctx, "/internal/v1/accounts/"+userID+"/summary", nil, &s); err != nil {
		return Summary{}, err
	}
	if s.Offered == nil || s.StarsEnabled == nil || s.Frozen == nil || !validRank(s.Rank) || len(s.Offered) > 3 {
		return Summary{}, ErrMalformed
	}
	seen := map[string]bool{}
	for _, o := range s.Offered {
		if !slices.Contains(products, o.Product) || seen[o.Product] || o.Stars < 1 || o.Stars > 100000 {
			return Summary{}, ErrMalformed
		}
		seen[o.Product] = true
	}
	return s, nil
}

type OrderRequest struct {
	UserID         string  `json:"user_id"`
	Product        string  `json:"product"`
	Method         string  `json:"method"`
	Network        *string `json:"network"`
	Asset          *string `json:"asset"`
	UseCredit      bool    `json:"use_credit"`
	IdempotencyKey string  `json:"idempotency_key"`
	Origin         string  `json:"origin"`
	Locale         string  `json:"locale"`
}

type StarsInfo struct {
	Stars     int64   `json:"stars"`
	Link      *string `json:"link"`
	LinkState string  `json:"link_state"`
}

type Order struct {
	ID        string     `json:"id"`
	Ref       string     `json:"ref"`
	Product   string     `json:"product"`
	RankTo    string     `json:"rank_to"`
	Method    string     `json:"method"`
	Origin    string     `json:"origin"`
	Currency  string     `json:"currency"`
	Price     int64      `json:"price"`
	State     string     `json:"state"`
	ExpiresAt string     `json:"expires_at"`
	Stars     *StarsInfo `json:"stars"`
}

func (c *Client) CreateBotOrder(ctx context.Context, req OrderRequest) (Order, error) {
	var resp struct {
		Order *Order `json:"order"`
	}
	if err := c.rpc.Post(ctx, "/internal/v1/orders", req, &resp); err != nil {
		return Order{}, err
	}
	o := resp.Order
	if o == nil || !refPattern.MatchString(o.Ref) || o.Product != req.Product || o.Method != "stars" || o.Origin != "bot" ||
		o.Currency != "XTR" || o.Price < 1 || o.Price > 100000 || (o.RankTo != "rich" && o.RankTo != "elite") {
		return Order{}, ErrMalformed
	}
	return *o, nil
}

type PrecheckRequest struct {
	OrderID   string `json:"order_id"`
	Stars     int64  `json:"stars"`
	PayerTgID int64  `json:"payer_tg_id"`
	Origin    string `json:"origin"`
}

type PrecheckResult struct {
	OK   bool
	Code string
}

var precheckCodes = []string{"expired", "not_available", "frozen", "paid"}

func (c *Client) Precheck(ctx context.Context, req PrecheckRequest) (PrecheckResult, error) {
	var resp struct {
		OK   *bool   `json:"ok"`
		Code *string `json:"code"`
	}
	if err := c.rpc.Post(ctx, "/internal/v1/stars/precheck", req, &resp); err != nil {
		return PrecheckResult{}, err
	}
	if resp.OK == nil {
		return PrecheckResult{}, ErrMalformed
	}
	if *resp.OK {
		return PrecheckResult{OK: true}, nil
	}
	if resp.Code == nil || !slices.Contains(precheckCodes, *resp.Code) {
		return PrecheckResult{}, ErrMalformed
	}
	return PrecheckResult{Code: *resp.Code}, nil
}

type PaymentRequest struct {
	ChargeID         string  `json:"charge_id"`
	ProviderChargeID *string `json:"provider_charge_id"`
	OrderID          string  `json:"order_id"`
	PayerTgID        int64   `json:"payer_tg_id"`
	Stars            int64   `json:"stars"`
	Source           string  `json:"source"`
}

type PaymentResult struct {
	State     string
	Duplicate bool
}

func (c *Client) Payment(ctx context.Context, req PaymentRequest) (PaymentResult, error) {
	var resp struct {
		State     *string `json:"state"`
		Duplicate *bool   `json:"duplicate"`
	}
	if err := c.rpc.Post(ctx, "/internal/v1/stars/payments", req, &resp); err != nil {
		return PaymentResult{}, err
	}
	if resp.State == nil || resp.Duplicate == nil || (*resp.State != "credited" && *resp.State != "auto_refund") {
		return PaymentResult{}, ErrMalformed
	}
	return PaymentResult{State: *resp.State, Duplicate: *resp.Duplicate}, nil
}

func (c *Client) RefundResult(ctx context.Context, refundID, outcome, code string) error {
	var c2 *string
	if code != "" {
		c2 = &code
	}
	return c.rpc.Post(ctx, "/internal/v1/stars/refunds/"+refundID+"/result", map[string]any{"outcome": outcome, "code": c2}, nil)
}

func (c *Client) Refunded(ctx context.Context, chargeID string) (bool, error) {
	var resp struct {
		Known *bool `json:"known"`
	}
	if err := c.rpc.Post(ctx, "/internal/v1/stars/refunded", map[string]any{"charge_id": chargeID}, &resp); err != nil {
		return false, err
	}
	if resp.Known == nil {
		return false, ErrMalformed
	}
	return *resp.Known, nil
}
