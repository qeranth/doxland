package httpapi_test

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"doxland/pay/internal/httpapi"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/metrics"
	"doxland/pay/internal/sign"
	"doxland/pay/internal/testenv"
)

type caller struct {
	keyID, actor, name string
	key                []byte
}

func key(n byte) []byte {
	b := make([]byte, 32)
	for i := range b {
		b[i] = n + byte(i)
	}
	return b
}

var (
	userID  = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	otherID = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5d"
	anon    = caller{"web-1", "anon", "-", key(0x10)}
	user    = caller{"web-1", "user:" + userID + ":user", "alice_01", key(0x10)}
	mod     = caller{"web-1", "user:" + otherID + ":moderator", "mod_bob", key(0x10)}
	admin   = caller{"web-1", "user:" + otherID + ":admin", "qa_admin", key(0x10)}
	bot     = caller{"tgbot-1", "service:tgbot", "-", key(0x30)}
)

type harness struct {
	t   *testing.T
	srv *httptest.Server
	e   *testenv.Env
}

func newHarness(t *testing.T) *harness {
	e := testenv.New(t)
	s := &httpapi.Server{Cfg: e.Cfg, Svc: e.Svc, Pool: e.DB.Runtime, Clock: e.Clock, Log: e.Log, Metrics: metrics.New(),
		Invariants: &invariants.Runner{Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys}, Watchers: e.Watchers}
	srv := httptest.NewServer(s.Handler())
	t.Cleanup(srv.Close)
	return &harness{t: t, srv: srv, e: e}
}

func (h *harness) do(c caller, method, path, query, body string, mutate func(*http.Request)) (int, map[string]any) {
	h.t.Helper()
	ts := strconv.FormatInt(time.Now().Unix(), 10)
	nonce := ids.Nonce()
	canonical, err := sign.Canonical(sign.Request{Prefix: sign.PrefixPay, Method: method, Path: path, RawQuery: query, Timestamp: ts,
		Nonce: nonce, KeyID: c.keyID, Actor: c.actor, ActorName: c.name, ClientIP: "-", Body: []byte(body)})
	if err != nil && err != sign.ErrDuplicateQuery && err != sign.ErrPath {
		h.t.Fatal(err)
	}
	target := h.srv.URL + path
	if query != "" {
		target += "?" + query
	}
	req, _ := http.NewRequest(method, target, bytes.NewReader([]byte(body)))
	req.Header.Set("X-Doxland-Key-Id", c.keyID)
	req.Header.Set("X-Doxland-Timestamp", ts)
	req.Header.Set("X-Doxland-Nonce", nonce)
	req.Header.Set("X-Doxland-Actor", c.actor)
	req.Header.Set("X-Doxland-Actor-Name", c.name)
	req.Header.Set("X-Doxland-Client-Ip", "-")
	req.Header.Set("X-Doxland-Signature", sign.Sign(c.key, canonical))
	if body != "" {
		req.Header.Set("Content-Type", "application/json")
	}
	if mutate != nil {
		mutate(req)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		h.t.Fatal(err)
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	out := map[string]any{}
	_ = json.Unmarshal(data, &out)
	return resp.StatusCode, out
}

func errCode(out map[string]any) string {
	e, _ := out["error"].(map[string]any)
	c, _ := e["code"].(string)
	return c
}

func TestSignatureRefusals(t *testing.T) {
	h := newHarness(t)
	if st, _ := h.do(anon, "GET", "/internal/v1/catalog", "", "", nil); st != 200 {
		t.Fatalf("valid anon request %d", st)
	}
	cases := map[string]func(r *http.Request){
		"signature": func(r *http.Request) { r.Header.Set("X-Doxland-Signature", strings.Repeat("0", 64)) },
		"skew": func(r *http.Request) {
			r.Header.Set("X-Doxland-Timestamp", strconv.FormatInt(time.Now().Add(-2*time.Minute).Unix(), 10))
		},
		"unknown key": func(r *http.Request) { r.Header.Set("X-Doxland-Key-Id", "web-9") },
		"scanner key": func(r *http.Request) { r.Header.Set("X-Doxland-Key-Id", "scanner-1") },
		"client ip":   func(r *http.Request) { r.Header.Set("X-Doxland-Client-Ip", "203.0.113.7") },
		"double header": func(r *http.Request) {
			r.Header.Add("X-Doxland-Actor", "anon")
		},
	}
	for name, mutate := range cases {
		if st, out := h.do(anon, "GET", "/internal/v1/catalog", "", "", mutate); st != 401 || errCode(out) != "unauthorized" {
			t.Errorf("%s: %d %v", name, st, out)
		}
	}
	coreSigned := func(r *http.Request) {
		c, _ := sign.Canonical(sign.Request{Prefix: sign.PrefixCore, Method: "GET", Path: "/internal/v1/catalog", Timestamp: r.Header.Get("X-Doxland-Timestamp"),
			Nonce: r.Header.Get("X-Doxland-Nonce"), KeyID: "web-1", Actor: "anon", ActorName: "-", ClientIP: "-"})
		r.Header.Set("X-Doxland-Signature", sign.Sign(key(0x10), c))
	}
	if st, _ := h.do(anon, "GET", "/internal/v1/catalog", "", "", coreSigned); st != 401 {
		t.Fatal("a core signature verified at pay")
	}
	var nonce, ts, sig string
	keep := func(r *http.Request) {
		nonce, ts, sig = r.Header.Get("X-Doxland-Nonce"), r.Header.Get("X-Doxland-Timestamp"), r.Header.Get("X-Doxland-Signature")
	}
	h.do(anon, "GET", "/internal/v1/catalog", "", "", keep)
	replay := func(r *http.Request) {
		r.Header.Set("X-Doxland-Nonce", nonce)
		r.Header.Set("X-Doxland-Timestamp", ts)
		r.Header.Set("X-Doxland-Signature", sig)
	}
	if st, _ := h.do(anon, "GET", "/internal/v1/catalog", "", "", replay); st != 401 {
		t.Fatalf("replayed nonce %d", st)
	}
	forged := caller{"web-1", "service:tgbot", "-", key(0x10)}
	if st, _ := h.do(forged, "GET", "/internal/v1/catalog", "", "", nil); st != 401 {
		t.Fatal("web key acting as tgbot")
	}
	if st, _ := h.do(caller{"tgbot-1", "anon", "-", key(0x30)}, "GET", "/internal/v1/catalog", "", "", nil); st != 401 {
		t.Fatal("tgbot key acting as anon")
	}
}

func TestActorMatrix(t *testing.T) {
	h := newHarness(t)
	ref := "abcdefghjkmnpqrs"
	routes := []struct {
		method, path string
		allowed      []caller
	}{
		{"GET", "/internal/v1/catalog", []caller{anon, user, mod, admin}},
		{"GET", "/internal/v1/orders/" + ref, []caller{user, mod, admin}},
		{"GET", "/internal/v1/account", []caller{user, mod, admin}},
		{"GET", "/internal/v1/accounts/" + userID + "/summary", []caller{bot}},
		{"POST", "/internal/v1/stars/precheck", []caller{bot}},
		{"POST", "/internal/v1/stars/refunded", []caller{bot}},
		{"GET", "/internal/v1/admin/overview", []caller{admin}},
		{"GET", "/internal/v1/admin/networks", []caller{admin}},
		{"POST", "/internal/v1/admin/prices/preview", []caller{admin}},
		{"POST", "/internal/v1/accounts/" + userID + "/freeze", []caller{admin}},
		{"GET", "/internal/v1/admin/audit", []caller{admin}},
	}
	all := []caller{anon, user, mod, admin, bot}
	for _, rt := range routes {
		for _, c := range all {
			allowed := false
			for _, a := range rt.allowed {
				if a.actor == c.actor && a.keyID == c.keyID {
					allowed = true
				}
			}
			body := ""
			if rt.method == "POST" {
				body = `{}`
			}
			st, out := h.do(c, rt.method, rt.path, "", body, nil)
			if !allowed && (st != 403 || errCode(out) != "forbidden") {
				t.Errorf("%s %s as %s: %d", rt.method, rt.path, c.actor, st)
			}
			if allowed && st == 403 {
				t.Errorf("%s %s refused %s", rt.method, rt.path, c.actor)
			}
		}
	}
}

func TestStrictJSONAndOwnership(t *testing.T) {
	h := newHarness(t)
	h.e.SetupNetworks("tron")
	body := `{"product":"rich","method":"crypto","network":"tron","asset":"USDT","use_credit":false,"idempotency_key":"Zm9ybS10b2tlbi0wMDAwMDAwMQ","origin":"site","locale":"en"}`
	st, out := h.do(user, "POST", "/internal/v1/orders", "", body, nil)
	if st != 201 {
		t.Fatalf("create %d %v", st, out)
	}
	order := out["order"].(map[string]any)
	ref := order["ref"].(string)
	if st, _ := h.do(user, "POST", "/internal/v1/orders", "", body, nil); st != 200 {
		t.Fatalf("replay %d", st)
	}
	cases := map[string]struct {
		body   string
		status int
		code   string
	}{
		"unknown member": {strings.Replace(body, `"locale":"en"`, `"locale":"en","extra":1`, 1), 422, "validation_failed"},
		"missing member": {strings.Replace(body, `,"locale":"en"`, ``, 1), 422, "validation_failed"},
		"duplicate key":  {strings.Replace(body, `"locale":"en"`, `"locale":"en","locale":"tr"`, 1), 400, "invalid_json"},
		"bot origin":     {strings.Replace(body, `"origin":"site"`, `"origin":"bot"`, 1), 422, "validation_failed"},
		"bad pair":       {strings.Replace(body, `"asset":"USDT"`, `"asset":"BTC"`, 1), 422, "validation_failed"},
		"float":          {strings.Replace(body, `"use_credit":false`, `"use_credit":1.5`, 1), 422, "validation_failed"},
		"syntax":         {body[:len(body)-1], 400, "invalid_json"},
	}
	for name, c := range cases {
		st, out := h.do(user, "POST", "/internal/v1/orders", "", c.body, nil)
		if st != c.status || errCode(out) != c.code {
			t.Errorf("%s: %d %v", name, st, out)
		}
	}
	weird := strings.Replace(body, `"locale":"en"`, `"locale":"en","<script>":1`, 1)
	if _, out := h.do(user, "POST", "/internal/v1/orders", "", weird, nil); !strings.Contains(stringify(out), `"unknown"`) ||
		strings.Contains(stringify(out), "script") {
		t.Fatalf("attacker-chosen member names must not be reflected: %v", out)
	}
	if st, _ := h.do(user, "GET", "/internal/v1/orders/"+ref, "", "", nil); st != 200 {
		t.Fatal("owner read")
	}
	other := caller{"web-1", "user:" + otherID + ":user", "bob_02", key(0x10)}
	for _, p := range []string{"/internal/v1/orders/" + ref, "/internal/v1/accounts/" + userID + "/erase-check"} {
		if st, _ := h.do(other, "GET", p, "", "", nil); st != 404 {
			t.Errorf("foreign read %s: %d", p, st)
		}
	}
	if st, _ := h.do(other, "POST", "/internal/v1/orders/"+ref+"/cancel", "", "", nil); st != 404 {
		t.Error("foreign cancel")
	}
	if st, _ := h.do(user, "GET", "/internal/v1/account/orders", "limit=101", "", nil); st != 400 {
		t.Error("limit above 100")
	}
	if st, out := h.do(user, "GET", "/internal/v1/account/orders", "after=AAAAAAAAAAAAAAAAAAAAAAAA", "", nil); st != 400 || errCode(out) != "invalid_cursor" {
		t.Error("forged cursor")
	}
	if st, _ := h.do(user, "GET", "/internal/v1/account/orders", "limit=1&x=2", "", nil); st != 400 {
		t.Error("unknown query member")
	}
	if st, _ := h.do(user, "GET", "/internal/v1/account/orders", "limit=1&limit=2", "", nil); st != 400 {
		t.Error("duplicate query member")
	}
	big := `{"reason":"` + strings.Repeat("a", 70000) + `"}`
	if st, _ := h.do(admin, "POST", "/internal/v1/accounts/"+userID+"/freeze", "", big, nil); st != 413 {
		t.Errorf("body cap %d", st)
	}
	if st, out := h.do(admin, "POST", "/internal/v1/accounts/"+userID+"/freeze", "", `{"reason":"   "}`, nil); st != 422 ||
		!strings.Contains(stringify(out), "required") {
		t.Errorf("blank reason %d", st)
	}
	if st, _ := h.do(admin, "POST", "/internal/v1/accounts/"+userID+"/freeze", "", `{"reason":"a\u202eb"}`, nil); st != 422 {
		t.Error("bidi control in a reason")
	}
	if st, _ := h.do(admin, "POST", "/internal/v1/accounts/"+userID+"/freeze", "", `{"reason":"multi-account abuse"}`, nil); st != 200 {
		t.Error("freeze")
	}
	if st, out := h.do(user, "POST", "/internal/v1/orders", "", strings.Replace(body, "Zm9ybS10b2tlbi0wMDAwMDAwMQ", "Zm9ybS10b2tlbi0wMDAwMDAwMg", 1), nil); st != 403 ||
		errCode(out) != "account_frozen" {
		t.Errorf("frozen account %d %v", st, out)
	}
	if st, _ := h.do(anon, "GET", "/internal/v1/../internal/v1/catalog", "", "", nil); st != 401 && st != 404 {
		t.Error("dot segments")
	}
	if st, _ := h.do(anon, "DELETE", "/internal/v1/catalog", "", "", nil); st != 405 {
		t.Error("method not allowed")
	}
}

func stringify(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}
