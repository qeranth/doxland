package testkit

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"regexp"
	"sync"
	"testing"
	"time"

	"doxland/tgbot/internal/sign"
)

type Order struct {
	ID      string
	UserID  string
	Product string
	RankTo  string
	Stars   int64
	Expires time.Time
	State   string
}

type Pay struct {
	Server *httptest.Server
	Key    []byte
	KeyID  string

	mu            sync.Mutex
	Rank          map[string]*string
	Frozen        map[string]bool
	StarsEnabled  bool
	Orders        map[string]*Order
	Payments      map[string]string
	PrecheckCode  string
	PrecheckDelay time.Duration
	Down          bool
	Refunded      []string
	Results       []map[string]any
	OrderBodies   []map[string]any
	PaymentBodies []map[string]any
	Prechecks     int
	nextOrder     int
	now           func() time.Time
}

func NewPay(t testing.TB, now func() time.Time) *Pay {
	p := &Pay{Key: []byte("pay-test-key-0123456789abcdef012"), KeyID: "tgbot-1", Rank: map[string]*string{}, Frozen: map[string]bool{},
		StarsEnabled: true, Orders: map[string]*Order{}, Payments: map[string]string{}, now: now}
	p.Server = httptest.NewServer(http.HandlerFunc(p.serve))
	t.Cleanup(p.Server.Close)
	return p
}

func (p *Pay) URL() *url.URL {
	u, _ := url.Parse(p.Server.URL)
	return u
}

func (p *Pay) AddOrder(o *Order) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if o.State == "" {
		o.State = "open"
	}
	p.Orders[o.ID] = o
}

func (p *Pay) Lock() func() {
	p.mu.Lock()
	return p.mu.Unlock
}

var (
	summaryPath = regexp.MustCompile(`^/internal/v1/accounts/([0-9a-f-]{36})/summary$`)
	resultPath  = regexp.MustCompile(`^/internal/v1/stars/refunds/([0-9a-f-]{36})/result$`)
)

func (p *Pay) serve(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	if !VerifySigned(r, body, sign.PrefixPay, p.KeyID, p.Key, "service:tgbot") {
		jsonReply(w, 401, map[string]any{"error": map[string]any{"code": "unauthorized", "message": "Request signature is invalid."}})
		return
	}
	p.mu.Lock()
	delay := p.PrecheckDelay
	down := p.Down
	p.mu.Unlock()
	if down {
		jsonReply(w, 503, map[string]any{"error": map[string]any{"code": "service_unavailable", "message": "down", "retry_after": 5}})
		return
	}
	if r.URL.Path == "/internal/v1/stars/precheck" && delay > 0 {
		select {
		case <-r.Context().Done():
			return
		case <-time.After(delay):
		}
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	var req map[string]any
	if len(body) > 0 {
		_ = json.Unmarshal(body, &req)
	}
	if m := summaryPath.FindStringSubmatch(r.URL.Path); m != nil && r.Method == http.MethodGet {
		rank := p.Rank[m[1]]
		offered := []any{}
		switch {
		case rank == nil:
			offered = append(offered, map[string]any{"product": "rich", "stars": 1000}, map[string]any{"product": "elite", "stars": 2500})
		case *rank == "rich":
			offered = append(offered, map[string]any{"product": "upgrade", "stars": 1500})
		}
		jsonReply(w, 200, map[string]any{"rank": rank, "offered": offered, "stars_enabled": p.StarsEnabled, "frozen": p.Frozen[m[1]]})
		return
	}
	if m := resultPath.FindStringSubmatch(r.URL.Path); m != nil && r.Method == http.MethodPost {
		req["refund_id"] = m[1]
		p.Results = append(p.Results, req)
		jsonReply(w, 200, map[string]any{})
		return
	}
	switch r.URL.Path {
	case "/internal/v1/orders":
		p.OrderBodies = append(p.OrderBodies, req)
		p.nextOrder++
		id := "0199a2b4-1c3d-7e5f-8a9b-" + pad12(p.nextOrder)
		product, _ := req["product"].(string)
		rankTo := "rich"
		stars := int64(1000)
		switch product {
		case "elite":
			rankTo, stars = "elite", 2500
		case "upgrade":
			rankTo, stars = "elite", 1500
		}
		user, _ := req["user_id"].(string)
		o := &Order{ID: id, UserID: user, Product: product, RankTo: rankTo, Stars: stars, Expires: p.now().Add(30 * time.Minute), State: "open"}
		p.Orders[id] = o
		jsonReply(w, 201, map[string]any{"order": map[string]any{"id": id, "ref": "abcdefghjkmnpqrs", "product": product, "rank_to": rankTo,
			"method": "stars", "origin": "bot", "currency": "XTR", "price": stars, "state": "open", "expires_at": ts(o.Expires),
			"stars": map[string]any{"stars": stars, "link": nil, "link_state": "pending"}}})
	case "/internal/v1/stars/precheck":
		p.Prechecks++
		if p.PrecheckCode != "" {
			jsonReply(w, 200, map[string]any{"ok": false, "code": p.PrecheckCode})
			return
		}
		id, _ := req["order_id"].(string)
		o, ok := p.Orders[id]
		if !ok || o.State != "open" {
			jsonReply(w, 200, map[string]any{"ok": false, "code": "not_available"})
			return
		}
		jsonReply(w, 200, map[string]any{"ok": true, "code": nil})
	case "/internal/v1/stars/payments":
		p.PaymentBodies = append(p.PaymentBodies, req)
		charge, _ := req["charge_id"].(string)
		if state, ok := p.Payments[charge]; ok {
			jsonReply(w, 200, map[string]any{"state": state, "duplicate": true})
			return
		}
		id, _ := req["order_id"].(string)
		o, ok := p.Orders[id]
		if !ok {
			jsonReply(w, 404, map[string]any{"error": map[string]any{"code": "unknown_order", "message": "unknown"}})
			return
		}
		state := "credited"
		if o.State != "open" {
			state = "auto_refund"
		} else {
			o.State = "fulfilled"
		}
		p.Payments[charge] = state
		jsonReply(w, 200, map[string]any{"state": state, "duplicate": false})
	case "/internal/v1/stars/refunded":
		charge, _ := req["charge_id"].(string)
		p.Refunded = append(p.Refunded, charge)
		_, known := p.Payments[charge]
		jsonReply(w, 200, map[string]any{"known": known})
	default:
		jsonReply(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "none"}})
	}
}

func pad12(n int) string {
	s := "000000000000"
	d := []byte(s)
	for i := len(d) - 1; n > 0 && i >= 0; i-- {
		d[i] = byte('0' + n%10)
		n /= 10
	}
	return string(d)
}
