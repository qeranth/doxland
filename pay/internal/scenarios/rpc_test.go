package scenarios_test

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"math/big"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"doxland/pay/internal/fakes/chain"
)

func TestEndpointOutagesDelayButNeverLoseOrDoubleCredit(t *testing.T) {
	for _, f := range []family{{"ethereum", "USDT", "", "amount"}, {"tron", "TRX", "", "amount"}, {"solana", "SOL", "", "reference"},
		{"ton", "USDT", "", "comment"}, {"litecoin", "LTC", "", "address"}} {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			u := w.user()
			o := w.buy(u, "rich", f.network, f.asset)
			_ = w.e.Chain.SetEndpoint(f.network, "a", chain.EndpointRequest{Mode: "down"})
			w.pay(o.last(), o.last().Amount, payOpt{})
			w.e.Poll(f.network)
			w.e.Poll(f.network)
			if st := w.e.Watchers[f.network].State(); st != "degraded" {
				t.Fatalf("two failed polls: %s", st)
			}
			w.advance(6 * time.Minute)
			w.e.Poll(f.network)
			if st := w.e.Watchers[f.network].State(); st != "down" {
				t.Fatalf("no successful poll for six minutes: %s", st)
			}
			if _, r := w.create(w.user(), orderBody("rich", "crypto", f.network, f.asset, false)); r.code() != "network_unavailable" {
				t.Fatalf("order on a network that is down: %d %s", r.status, r.body)
			}
			_ = w.e.Chain.SetEndpoint(f.network, "a", chain.EndpointRequest{Mode: "ok"})
			_ = w.e.Chain.SetEndpoint(f.network, "b", chain.EndpointRequest{Mode: "error"})
			w.advance(6 * time.Minute)
			w.settle(f.network)
			if st := w.e.Watchers[f.network].State(); st != "degraded" {
				t.Fatalf("list b failing: %s", st)
			}
			if got := w.order(u, o.Ref); got.State != "open" || got.last().State != "confirming" {
				t.Fatalf("credited without the second list: %s %s", got.State, got.last().State)
			}
			_ = w.e.Chain.SetEndpoint(f.network, "b", chain.EndpointRequest{Mode: "rate_limit", RetryAfter: 30})
			w.advance(6 * time.Minute)
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "open")
			_ = w.e.Chain.SetEndpoint(f.network, "b", chain.EndpointRequest{Mode: "ok"})
			w.advance(6 * time.Minute)
			w.settle(f.network)
			w.expectOrder(u, o.Ref, "fulfilled")
			w.expectAccount(u, "rich", 0)
			if st := w.e.Watchers[f.network].State(); st != "ok" {
				t.Fatalf("after recovery: %s", st)
			}
			w.check()
		})
	}
}

func TestSlowEndpointTimesOutWithoutSideEffects(t *testing.T) {
	w := newWorld(t, "polygon")
	u := w.user()
	o := w.buy(u, "rich", "polygon", "USDC")
	txid := w.pay(o.last(), o.last().Amount, payOpt{})
	w.e.FilterChain(func(rw http.ResponseWriter, r *http.Request, next http.Handler) {
		_, _ = io.Copy(io.Discard, r.Body)
		<-r.Context().Done()
	})
	short, cancel := context.WithTimeout(ctx, 300*time.Millisecond)
	w.e.Watchers["polygon"].Poll(short)
	cancel()
	w.e.FilterChain(nil)
	if w.recorded(txid) != 0 {
		t.Fatal("recorded during a timed out poll")
	}
	w.advance(6 * time.Minute)
	w.settle("polygon")
	w.expectOrder(u, o.Ref, "fulfilled")
	w.check()
}

func TestPartialAnswersHoldCredit(t *testing.T) {
	w := newWorld(t, "bsc")
	u := w.user()
	o := w.buy(u, "rich", "bsc", "USDT")
	txid := w.pay(o.last(), o.last().Amount, payOpt{})
	_ = w.e.Chain.SetEndpoint("bsc", "b", chain.EndpointRequest{Mode: "ok", Hide: []string{txid}})
	for range 4 {
		w.advance(10 * time.Minute)
		w.settle("bsc")
	}
	if got := w.order(u, o.Ref); got.State != "open" {
		t.Fatalf("credited while list b does not show the payment: %s", got.State)
	}
	height, _ := w.block(txid)
	lag := w.e.Chain.Head("bsc") - height + int64(settleDepth("bsc")) + 5
	_ = w.e.Chain.SetEndpoint("bsc", "b", chain.EndpointRequest{Mode: "lag", Lag: lag})
	w.advance(time.Hour)
	w.settle("bsc")
	w.expectOrder(u, o.Ref, "open")
	_ = w.e.Chain.SetEndpoint("bsc", "b", chain.EndpointRequest{Mode: "ok"})
	w.advance(time.Hour)
	w.settle("bsc")
	w.expectOrder(u, o.Ref, "fulfilled")
	w.check()
}

type mutation struct {
	name  string
	apply func(body []byte, amount *big.Int, hits *atomic.Int64) []byte
}

func walk(v any, fn func(key string, leaf any) (any, bool)) any {
	switch x := v.(type) {
	case map[string]any:
		for k, e := range x {
			if nv, ok := fn(k, e); ok {
				x[k] = nv
				continue
			}
			x[k] = walk(e, fn)
		}
	case []any:
		for i, e := range x {
			if nv, ok := fn("", e); ok {
				x[i] = nv
				continue
			}
			x[i] = walk(e, fn)
		}
	}
	return v
}

func decodeBody(body []byte) (any, bool) {
	trimmed := bytes.TrimSpace(body)
	if len(trimmed) == 0 || (trimmed[0] != '{' && trimmed[0] != '[') {
		return nil, false
	}
	dec := json.NewDecoder(bytes.NewReader(trimmed))
	dec.UseNumber()
	var v any
	if dec.Decode(&v) != nil || dec.InputOffset() != int64(len(trimmed)) {
		return nil, false
	}
	return v, true
}

func isObject(v any) bool {
	_, ok := v.(map[string]any)
	return ok
}

func leafAmount(leaf any) (*big.Int, string, bool) {
	switch x := leaf.(type) {
	case json.Number:
		v, ok := new(big.Int).SetString(x.String(), 10)
		return v, "number", ok
	case string:
		if strings.HasPrefix(x, "0x") {
			v, ok := new(big.Int).SetString(x[2:], 16)
			if len(x) == 66 {
				return v, "word", ok
			}
			return v, "hex", ok
		}
		v, ok := new(big.Int).SetString(x, 10)
		return v, "decimal", ok
	}
	return nil, "", false
}

func amountMutation(name string, change func(kind, text string) any) mutation {
	return mutation{name: name, apply: func(body []byte, amount *big.Int, hits *atomic.Int64) []byte {
		v, ok := decodeBody(body)
		if !ok {
			return body
		}
		out := walk(v, func(key string, leaf any) (any, bool) {
			if arr, isArr := leaf.([]any); isArr && (key == "postBalances" || key == "preBalances") {
				for i, e := range arr {
					if n, isNum := e.(json.Number); isNum {
						arr[i] = change("number", n.String())
						hits.Add(1)
					}
				}
				return arr, true
			}
			a, kind, ok := leafAmount(leaf)
			if !ok || a.Cmp(amount) != 0 {
				return nil, false
			}
			hits.Add(1)
			switch l := leaf.(type) {
			case json.Number:
				return change(kind, l.String()), true
			case string:
				return change(kind, l), true
			}
			return nil, false
		})
		data, err := json.Marshal(out)
		if err != nil {
			return body
		}
		return data
	}}
}

var mutations = []mutation{
	amountMutation("fraction", func(kind, s string) any {
		switch kind {
		case "number":
			return json.Number(s + ".5")
		case "word":
			return s[:65]
		case "hex":
			return s + ".8"
		}
		return s + ".5"
	}),
	amountMutation("exponent", func(kind, s string) any {
		switch kind {
		case "number":
			return json.Number(s[:1] + "." + s[1:] + "0e" + strconv.Itoa(len(s)-1))
		case "word":
			return "0x" + strings.Repeat("0", 63) + "Z"
		case "hex":
			return "0x0" + s[2:]
		}
		return s[:1] + "." + s[1:] + "e" + strconv.Itoa(len(s)-1)
	}),
	amountMutation("negative", func(kind, s string) any {
		switch kind {
		case "number":
			return json.Number("-" + s)
		case "word", "hex":
			return "-" + s
		}
		return "-" + s
	}),
	amountMutation("unsafe", func(kind, s string) any {
		switch kind {
		case "number":
			return json.Number("9007199254740993")
		case "word":
			return "0x" + strings.Repeat("f", 66)
		case "hex":
			return s[2:]
		}
		return " " + s
	}),
	{name: "truncated", apply: func(body []byte, _ *big.Int, hits *atomic.Int64) []byte {
		if _, ok := decodeBody(body); !ok {
			return body
		}
		hits.Add(1)
		return body[:len(body)/2]
	}},
	{name: "html", apply: func(_ []byte, _ *big.Int, hits *atomic.Int64) []byte {
		hits.Add(1)
		return []byte("<html><body>gateway</body></html>")
	}},
	{name: "duplicate key", apply: func(body []byte, _ *big.Int, hits *atomic.Int64) []byte {
		if v, ok := decodeBody(body); !ok || !isObject(v) {
			return body
		}
		dec := json.NewDecoder(bytes.NewReader(body))
		if tok, err := dec.Token(); err != nil || tok != json.Delim('{') {
			return body
		}
		k, err := dec.Token()
		name, isKey := k.(string)
		if err != nil || !isKey {
			return body
		}
		var raw json.RawMessage
		if err := dec.Decode(&raw); err != nil {
			return body
		}
		hits.Add(1)
		key, _ := json.Marshal(name)
		return append([]byte("{"+string(key)+":"+string(raw)+","), bytes.TrimSpace(body)[1:]...)
	}},
	{name: "oversized", apply: func(body []byte, _ *big.Int, hits *atomic.Int64) []byte {
		if v, ok := decodeBody(body); !ok || !isObject(v) {
			return body
		}
		hits.Add(1)
		pad, _ := json.Marshal(strings.Repeat("x", 5<<20))
		return append([]byte(`{"pad":`+string(pad)+`,`), bytes.TrimSpace(body)[1:]...)
	}},
}

func corrupt(network string, m mutation, amount *big.Int, hits *atomic.Int64) func(http.ResponseWriter, *http.Request, http.Handler) {
	return func(rw http.ResponseWriter, r *http.Request, next http.Handler) {
		rec := httptest.NewRecorder()
		next.ServeHTTP(rec, r)
		body := rec.Body.Bytes()
		if strings.HasPrefix(r.URL.Path, "/"+network+"/") && rec.Code == http.StatusOK {
			body = m.apply(body, amount, hits)
		}
		for k, vals := range rec.Header() {
			rw.Header()[k] = vals
		}
		rw.Header().Del("Content-Length")
		rw.WriteHeader(rec.Code)
		_, _ = rw.Write(body)
	}
}

var malformedFamilies = []family{
	{"ethereum", "USDT", "", "amount"},
	{"base", "ETH", "", "amount"},
	{"tron", "USDT", "", "amount"},
	{"tron", "TRX", "", "amount"},
	{"solana", "USDC", "", "reference"},
	{"solana", "SOL", "", "reference"},
	{"ton", "TON", "", "comment"},
	{"ton", "USDT", "", "comment"},
	{"bitcoin", "BTC", "", "address"},
}

func TestMalformedAnswersNeverRecordWrongAmounts(t *testing.T) {
	for _, f := range malformedFamilies {
		t.Run(f.network+"."+f.asset, func(t *testing.T) {
			w := newWorld(t, f.network)
			for _, m := range mutations {
				u := w.user()
				o := w.buy(u, "rich", f.network, f.asset)
				amount := units(o.last().Amount)
				txid := w.pay(o.last(), o.last().Amount, payOpt{})
				var hits atomic.Int64
				w.e.FilterChain(corrupt(f.network, m, amount, &hits))
				for range 2 {
					w.advance(6 * time.Minute)
					w.settle(f.network)
				}
				w.e.FilterChain(nil)
				if hits.Load() == 0 {
					t.Fatalf("%s: the mutation never applied", m.name)
				}
				var wrong int
				if err := w.e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM transfers WHERE network = $1 AND amount_atomic <> $2::numeric
                    AND txid = $3`, f.network, amount.String(), txid).Scan(&wrong); err != nil {
					t.Fatal(err)
				}
				if wrong != 0 {
					t.Fatalf("%s: recorded a wrong amount", m.name)
				}
				w.advance(6 * time.Minute)
				w.settle(f.network)
				w.settle(f.network)
				if w.recorded(txid) != 1 {
					t.Fatalf("%s: payment not recorded once after the answers were repaired", m.name)
				}
				w.expectOrder(u, o.Ref, "fulfilled")
				w.expectAccount(u, "rich", 0)
				w.check()
			}
		})
	}
}
