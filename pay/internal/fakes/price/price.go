package price

import (
	"encoding/json"
	"io"
	"net/http"
	"slices"
	"strings"
	"sync"
	"time"

	"doxland/pay/internal/jsonx"
	"doxland/pay/internal/money"
)

var Defaults = map[string]string{"BTC": "67012.34", "LTC": "81.25", "ETH": "3012.5", "BNB": "602.1", "POL": "0.5123",
	"TRX": "0.1567", "SOL": "151.42", "TON": "5.31", "USDT": "1.0002", "USDC": "0.9999"}

var (
	coinbase = map[string]string{"BTC": "BTC", "LTC": "LTC", "ETH": "ETH", "POL": "POL", "SOL": "SOL", "USDT": "USDT", "USDC": "USDC"}
	kraken   = map[string][2]string{"BTC": {"XBTUSD", "XXBTZUSD"}, "LTC": {"LTCUSD", "XLTCZUSD"}, "ETH": {"ETHUSD", "XETHZUSD"},
		"POL": {"POLUSD", "POLUSD"}, "TRX": {"TRXUSD", "TRXUSD"}, "SOL": {"SOLUSD", "SOLUSD"}, "TON": {"TONUSD", "TONUSD"},
		"USDT": {"USDTUSD", "USDTZUSD"}, "USDC": {"USDCUSD", "USDCUSD"}}
	binance = map[string]string{"BTCUSDT": "BTC", "LTCUSDT": "LTC", "ETHUSDT": "ETH", "BNBUSDT": "BNB", "POLUSDT": "POL",
		"TRXUSDT": "TRX", "SOLUSDT": "SOL", "TONUSDT": "TON", "USDCUSDT": "USDC"}
	coingecko = map[string]string{"bitcoin": "BTC", "litecoin": "LTC", "ethereum": "ETH", "binancecoin": "BNB",
		"polygon-ecosystem-token": "POL", "tron": "TRX", "solana": "SOL", "the-open-network": "TON", "tether": "USDT", "usd-coin": "USDC"}
	Sources = []string{"coinbase", "kraken", "binance", "coingecko"}
)

type quote struct {
	price string
	mode  string
}

type Call struct {
	Source string `json:"source"`
	Path   string `json:"path"`
	Status int    `json:"status"`
}

type Fake struct {
	mu     sync.Mutex
	Now    func() time.Time
	prices map[string]map[string]quote
	calls  []Call
}

func New(now func() time.Time) *Fake {
	f := &Fake{Now: now}
	f.reset()
	return f
}

func (f *Fake) reset() {
	f.prices = map[string]map[string]quote{}
	for _, s := range Sources {
		f.prices[s] = map[string]quote{}
		for a, p := range Defaults {
			f.prices[s][a] = quote{price: p, mode: "ok"}
		}
	}
	f.calls = nil
}

func (f *Fake) Set(source, asset, price, mode string) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	if _, ok := f.prices[source]; !ok {
		return false
	}
	if _, ok := Defaults[asset]; !ok {
		return false
	}
	if _, err := money.ParsePriceE8(price); err != nil {
		return false
	}
	switch mode {
	case "ok", "down", "stale", "error", "rate_limit":
	default:
		return false
	}
	f.prices[source][asset] = quote{price: price, mode: mode}
	return true
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	data, _ := json.Marshal(v)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_, _ = w.Write(data)
}

func (f *Fake) DataHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		parts := strings.SplitN(strings.TrimPrefix(r.URL.Path, "/"), "/", 2)
		if len(parts) != 2 {
			http.NotFound(w, r)
			return
		}
		source, rest := parts[0], "/"+parts[1]
		f.mu.Lock()
		status, body, stale := f.respond(source, rest, r)
		f.calls = append(f.calls, Call{Source: source, Path: rest, Status: status})
		f.mu.Unlock()
		switch status {
		case 0:
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, err := hj.Hijack(); err == nil {
					_ = conn.Close()
					return
				}
			}
			w.WriteHeader(http.StatusBadGateway)
			return
		case http.StatusTooManyRequests:
			w.Header().Set("Retry-After", "7")
		}
		if stale {
			w.Header().Set("Last-Modified", f.Now().Add(-time.Hour).UTC().Format(http.TimeFormat))
		}
		writeJSON(w, status, body)
	})
}

func (f *Fake) modeOf(source string, assets []string) string {
	for _, m := range []string{"down", "rate_limit", "error"} {
		for _, a := range assets {
			if f.prices[source][a].mode == m {
				return m
			}
		}
	}
	return "ok"
}

func (f *Fake) respond(source, rest string, r *http.Request) (int, any, bool) {
	q := r.URL.Query()
	var assets []string
	switch source {
	case "coinbase":
		pair := strings.TrimSuffix(strings.TrimPrefix(rest, "/v2/prices/"), "/spot")
		base, ok := strings.CutSuffix(pair, "-USD")
		if !strings.HasPrefix(rest, "/v2/prices/") || !ok || coinbase[base] == "" {
			return http.StatusNotFound, map[string]any{"errors": []any{map[string]any{"id": "not_found"}}}, false
		}
		assets = []string{base}
	case "kraken":
		if rest != "/0/public/Ticker" {
			return http.StatusNotFound, map[string]any{"error": []string{"EGeneral:Unknown method"}}, false
		}
		for _, p := range strings.Split(q.Get("pair"), ",") {
			for a, names := range kraken {
				if names[0] == p {
					assets = append(assets, a)
				}
			}
		}
	case "binance":
		a := binance[q.Get("symbol")]
		if rest != "/api/v3/ticker/price" || a == "" {
			return http.StatusBadRequest, map[string]any{"code": -1121, "msg": "Invalid symbol."}, false
		}
		assets = []string{a}
	case "coingecko":
		if rest != "/api/v3/simple/price" || q.Get("vs_currencies") != "usd" {
			return http.StatusNotFound, map[string]any{"error": "not found"}, false
		}
		for _, id := range strings.Split(q.Get("ids"), ",") {
			if a := coingecko[id]; a != "" {
				assets = append(assets, a)
			}
		}
	default:
		return http.StatusNotFound, map[string]any{"error": "not found"}, false
	}
	switch f.modeOf(source, assets) {
	case "down":
		return 0, nil, false
	case "rate_limit":
		return http.StatusTooManyRequests, map[string]any{"error": "rate limited"}, false
	case "error":
		return http.StatusInternalServerError, map[string]any{"error": "internal"}, false
	}
	stale := false
	for _, a := range assets {
		stale = stale || f.prices[source][a].mode == "stale"
	}
	switch source {
	case "coinbase":
		return http.StatusOK, map[string]any{"data": map[string]any{"amount": f.prices[source][assets[0]].price, "base": assets[0],
			"currency": "USD"}}, stale
	case "kraken":
		result := map[string]any{}
		for _, a := range assets {
			result[kraken[a][1]] = map[string]any{"a": []string{f.prices[source][a].price, "1", "1.000"},
				"b": []string{f.prices[source][a].price, "1", "1.000"}, "c": []string{f.prices[source][a].price, "0.01"}}
		}
		return http.StatusOK, map[string]any{"error": []any{}, "result": result}, stale
	case "binance":
		symbol := q.Get("symbol")
		return http.StatusOK, map[string]any{"symbol": symbol, "price": f.prices[source][assets[0]].price}, stale
	default:
		out := map[string]any{}
		for id, a := range coingecko {
			if !slices.Contains(assets, a) {
				continue
			}
			updated := f.Now().Unix()
			if f.prices[source][a].mode == "stale" {
				updated -= 3600
			}
			out[id] = map[string]any{"usd": json.Number(f.prices[source][a].price), "last_updated_at": updated}
		}
		return http.StatusOK, out, stale
	}
}

func (f *Fake) ControlHandler(token string) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		got := r.Header.Get("Authorization")
		want := "Bearer " + token
		if token == "" || len(got) != len(want) || !constantEqual(got, want) {
			http.NotFound(w, r)
			return
		}
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/reset":
			f.mu.Lock()
			f.reset()
			f.mu.Unlock()
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		case r.Method == http.MethodGet && r.URL.Path == "/calls":
			f.mu.Lock()
			calls := slices.Clone(f.calls)
			f.mu.Unlock()
			writeJSON(w, http.StatusOK, map[string]any{"calls": calls})
		case r.Method == http.MethodPost && r.URL.Path == "/prices":
			body, _ := io.ReadAll(io.LimitReader(r.Body, 1<<16))
			var req struct {
				Source string `json:"source"`
				Asset  string `json:"asset"`
				Price  string `json:"price"`
				Mode   string `json:"mode"`
			}
			if err := jsonx.Decode(body, jsonx.Request, &req); err != nil || !f.Set(req.Source, req.Asset, req.Price, req.Mode) {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		default:
			http.NotFound(w, r)
		}
	})
}

func constantEqual(a, b string) bool {
	v := byte(0)
	for i := range a {
		v |= a[i] ^ b[i]
	}
	return v == 0
}
