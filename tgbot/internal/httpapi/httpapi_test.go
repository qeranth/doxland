package httpapi

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"io"
	"log/slog"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/fakeapi"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/sign"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/testkit"
	"doxland/tgbot/internal/updates"
	"doxland/tgbot/internal/widget"
)

const (
	self    = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	other   = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c"
	fakeTok = "7000000001:QA-fake-token-for-tests-only-aaaaaaaa"
)

var (
	webKey = []byte("web-key-0123456789abcdef01234567")
	payKey = []byte("pay-key-0123456789abcdef01234567")
)

type env struct {
	t      *testing.T
	db     *testkit.DB
	server *Server
	links  *links.Service
	widget *widget.Service
	reg    *metrics.Registry
	clock  *testkit.Clock
	fake   *fakeapi.Fake
	keyd   *testkit.Keyd
	keys   *keyd.Keys
	store  *keystore.Store
}

func (e *env) tag(id int64) []byte {
	e.t.Helper()
	t, err := e.links.UserTag(context.Background(), id)
	if err != nil {
		e.t.Fatal(err)
	}
	return t
}

func setup(t *testing.T) *env {
	t.Helper()
	db := testkit.Migrated(t)
	clock := testkit.NewClock(time.Now().UTC().Truncate(time.Second))
	fake := fakeapi.New(fakeTok)
	api := httptest.NewServer(fake)
	t.Cleanup(api.Close)
	u, _ := url.Parse(api.URL)
	bot := botapi.New(u, fakeTok, nil)
	db.BotState(t, fake.BotID(), fakeapi.BotUsername, fakeapi.ChannelID)
	reg := metrics.New(metrics.Table)
	log := slog.New(slog.NewJSONHandler(io.Discard, nil))
	catalog, err := i18n.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	kd := testkit.NewKeyd(t)
	keys := kd.Keys(clock.Now)
	store := &keystore.Store{Keys: keys}
	l := &links.Service{Pool: db.Pool, Store: store, Pepper: []byte("pepper-0123456789abcdef012345678"),
		BotUsername: func() string { return "doxlandnet_bot" }, Now: clock.Now}
	w := &widget.Service{Pool: db.Pool, Links: l, BotToken: fakeTok, Enabled: true, Now: clock.Now}
	st := &stars.Service{Pool: db.Pool, Key: []byte("payload-0123456789abcdef01234567"), BotID: fake.BotID, Bot: bot, Catalog: catalog, Links: l,
		Enabled: true, Now: clock.Now, Metrics: reg, Log: log, Wake: func() {}, Keys: store}
	s := New(&Server{Pool: db.Pool, Keys: map[string][]byte{"web-1": webKey, "pay-1": payKey}, Metrics: reg, Log: log, Now: clock.Now,
		Ready: keys.Ready},
		&Routes{Links: l, Widget: w, Stars: st, Catalog: catalog, CursorKey: []byte("cursor-0123456789abcdef012345678"),
			ChannelUsername: func() string { return "doxlandnet" }, Wake: func() {}, Keys: store,
			Status: func(context.Context) (map[string]any, error) { return map[string]any{"mode": "polling"}, nil }})
	return &env{t: t, db: db, server: s, links: l, widget: w, reg: reg, clock: clock, fake: fake, keyd: kd, keys: keys, store: store}
}

type call struct {
	method, path, query string
	body                []byte
	prefix              string
	keyID               string
	key                 []byte
	actor, name, ip     string
	nonce, ts           string
	contentType         string
	deadline            string
}

func (e *env) web(method, path string, body any, actor string, name string) call {
	var b []byte
	if body != nil {
		b, _ = json.Marshal(body)
	}
	return call{method: method, path: path, body: b, prefix: sign.PrefixTg, keyID: "web-1", key: webKey, actor: actor, name: name, ip: "-"}
}

func user(id, role string) string {
	return "user:" + id + ":" + role
}

func (e *env) do(c call) (int, map[string]any) {
	e.t.Helper()
	if c.nonce == "" {
		c.nonce = sign.Nonce()
	}
	if c.ts == "" {
		c.ts = strconv.FormatInt(e.clock.Now().Unix(), 10)
	}
	cq, _ := sign.CanonicalQuery(c.query)
	f := sign.Fields{Prefix: c.prefix, Method: c.method, Path: c.path, Query: cq, Timestamp: c.ts, Nonce: c.nonce, KeyID: c.keyID,
		Actor: c.actor, ActorName: c.name, ClientIP: c.ip, BodyHash: sign.BodyHash(c.body)}
	target := c.path
	if c.query != "" {
		target += "?" + c.query
	}
	req := httptest.NewRequest(c.method, target, bytes.NewReader(c.body))
	if c.body != nil {
		ct := c.contentType
		if ct == "" {
			ct = "application/json"
		}
		req.Header.Set("Content-Type", ct)
	}
	req.Header.Set(sign.HeaderKeyID, c.keyID)
	req.Header.Set(sign.HeaderTimestamp, c.ts)
	req.Header.Set(sign.HeaderNonce, c.nonce)
	req.Header.Set(sign.HeaderActor, c.actor)
	req.Header.Set(sign.HeaderActorName, c.name)
	req.Header.Set(sign.HeaderClientIP, c.ip)
	req.Header.Set(sign.HeaderSignature, hex.EncodeToString(sign.MAC(c.key, f.Canonical())))
	if c.deadline != "" {
		req.Header.Set(sign.HeaderDeadline, c.deadline)
	}
	rec := httptest.NewRecorder()
	e.server.ServeHTTP(rec, req)
	var out map[string]any
	if rec.Body.Len() > 0 {
		if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil {
			e.t.Fatalf("non-json body %q", rec.Body.String())
		}
	}
	return rec.Code, out
}

func code(out map[string]any) string {
	if e, ok := out["error"].(map[string]any); ok {
		c, _ := e["code"].(string)
		return c
	}
	return ""
}

func TestSignatureChecks(t *testing.T) {
	e := setup(t)
	base := e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev")
	if status, _ := e.do(base); status != 200 {
		t.Fatalf("valid request %d", status)
	}
	cases := map[string]struct {
		mutate func(*call)
		reason string
	}{
		"core prefix":     {func(c *call) { c.prefix = sign.PrefixCore }, "signature"},
		"pay prefix":      {func(c *call) { c.prefix = sign.PrefixPay }, "signature"},
		"wrong key":       {func(c *call) { c.key = payKey }, "signature"},
		"unknown key":     {func(c *call) { c.keyID = "web-2" }, "unknown_key"},
		"tgbot key":       {func(c *call) { c.keyID = "tgbot-1" }, "unknown_key"},
		"bad key id":      {func(c *call) { c.keyID = "core-1" }, "headers"},
		"old":             {func(c *call) { c.ts = strconv.FormatInt(e.clock.Now().Unix()-61, 10) }, "skew"},
		"future":          {func(c *call) { c.ts = strconv.FormatInt(e.clock.Now().Unix()+61, 10) }, "skew"},
		"bad nonce":       {func(c *call) { c.nonce = "short" }, "headers"},
		"client ip":       {func(c *call) { c.ip = "203.0.113.7" }, "actor"},
		"anon":            {func(c *call) { c.actor, c.name = "anon", "-" }, "actor"},
		"service actor":   {func(c *call) { c.actor, c.name = "service:pay", "-" }, "actor"},
		"bad role":        {func(c *call) { c.actor = "user:" + self + ":owner" }, "actor"},
		"bad name":        {func(c *call) { c.name = "Ayla Dev" }, "actor"},
		"pay as user":     {func(c *call) { c.keyID, c.key = "pay-1", payKey }, "actor"},
		"pay named actor": {func(c *call) { c.keyID, c.key, c.actor, c.name = "pay-1", payKey, "service:pay", "pay" }, "actor"},
	}
	for name, cs := range cases {
		c := base
		c.nonce = ""
		cs.mutate(&c)
		status, out := e.do(c)
		if status != 401 || code(out) != "unauthorized" || out["error"].(map[string]any)["message"] != "Request signature is invalid." {
			t.Errorf("%s: %d %v", name, status, out)
		}
		if e.reg.Value("doxland_tg_hmac_failures_total", cs.reason) == 0 {
			t.Errorf("%s: reason %s not counted", name, cs.reason)
		}
	}
	replay := base
	replay.nonce = "AAAAAAAAAAAAAAAAAAAAAA"
	if status, _ := e.do(replay); status != 200 {
		t.Fatal("first use refused")
	}
	if status, _ := e.do(replay); status != 401 || e.reg.Value("doxland_tg_hmac_failures_total", "replay") != 1 {
		t.Fatal("replay accepted")
	}
	dup := base
	dup.query = "a=1&a=2"
	if status, out := e.do(dup); status != 400 || code(out) != "bad_request" {
		t.Fatalf("duplicate query: %d", status)
	}
	expired := base
	expired.deadline = strconv.FormatInt(e.clock.Now().Add(-time.Second).UnixMilli(), 10)
	if status, out := e.do(expired); status != 504 || code(out) != "timeout" {
		t.Fatalf("expired deadline: %d", status)
	}
}

func TestCallerMatrix(t *testing.T) {
	e := setup(t)
	pay := func(method, path string, body any) call {
		var b []byte
		if body != nil {
			b, _ = json.Marshal(body)
		}
		return call{method: method, path: path, body: b, prefix: sign.PrefixTg, keyID: "pay-1", key: payKey, actor: "service:pay", name: "-", ip: "-"}
	}
	cases := []struct {
		c    call
		want int
	}{
		{pay("POST", "/internal/v1/links/tokens", map[string]any{}), 403},
		{pay("GET", "/internal/v1/status", nil), 403},
		{e.web("POST", "/internal/v1/stars/refunds", map[string]any{"refund_id": self, "charge_id": "c", "payer_tg_id": 1}, user(self, "admin"), "qa_admin"), 403},
		{e.web("POST", "/internal/v1/notify", map[string]any{}, user(self, "admin"), "qa_admin"), 403},
		{e.web("GET", "/internal/v1/status", nil, user(self, "user"), "ayla_dev"), 403},
		{e.web("GET", "/internal/v1/status", nil, user(self, "moderator"), "qa_mod"), 200},
		{e.web("GET", "/internal/v1/channel/announcements", nil, user(self, "user"), "ayla_dev"), 403},
		{e.web("GET", "/internal/v1/channel/announcements/AAAAAAAAAAAA", nil, user(self, "user"), "ayla_dev"), 403},
		{pay("GET", "/internal/v1/channel/announcements/AAAAAAAAAAAA", nil), 403},
		{e.web("GET", "/internal/v1/channel/announcements/AAAAAAAAAAAA", nil, user(self, "moderator"), "qa_mod"), 404},
		{e.web("GET", "/internal/v1/channel/announcements/AAAA", nil, user(self, "moderator"), "qa_mod"), 404},
		{e.web("GET", "/internal/v1/audit", nil, user(self, "moderator"), "qa_mod"), 403},
		{e.web("GET", "/internal/v1/audit", nil, user(self, "admin"), "qa_admin"), 200},
		{e.web("POST", "/internal/v1/audit/verify", map[string]any{}, user(self, "moderator"), "qa_mod"), 403},
		{e.web("GET", "/internal/v1/links/"+other, nil, user(self, "user"), "ayla_dev"), 404},
		{e.web("GET", "/internal/v1/links/"+other, nil, user(self, "moderator"), "qa_mod"), 200},
		{e.web("POST", "/internal/v1/links/"+other+"/visibility", map[string]any{"hidden": true}, user(self, "admin"), "qa_admin"), 404},
		{e.web("POST", "/internal/v1/links/"+other+"/unlink", map[string]any{"reason": nil}, user(self, "user"), "ayla_dev"), 404},
		{e.web("POST", "/internal/v1/links/"+other+"/unlink", map[string]any{"reason": nil}, user(self, "admin"), "qa_admin"), 422},
		{e.web("POST", "/internal/v1/links/"+other+"/unlink", map[string]any{"reason": "abuse report"}, user(self, "admin"), "qa_admin"), 404},
		{e.web("POST", "/internal/v1/users/"+other+"/erase", map[string]any{}, user(self, "user"), "ayla_dev"), 404},
		{e.web("POST", "/internal/v1/users/"+other+"/erase", map[string]any{}, user(self, "admin"), "qa_admin"), 204},
		{e.web("DELETE", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev"), 405},
		{e.web("GET", "/internal/v1/nope", nil, user(self, "user"), "ayla_dev"), 404},
	}
	for i, c := range cases {
		if status, out := e.do(c.c); status != c.want {
			t.Errorf("case %d %s %s: %d %v", i, c.c.method, c.c.path, status, out)
		}
	}
}

func TestStrictBodies(t *testing.T) {
	e := setup(t)
	c := e.web("POST", "/internal/v1/links/"+self+"/visibility", nil, user(self, "user"), "ayla_dev")
	c.body = []byte(`{"hidden":true,"extra":1}`)
	if status, out := e.do(c); status != 422 || out["error"].(map[string]any)["fields"].(map[string]any)["extra"] == nil {
		t.Fatalf("unknown member: %d %v", status, out)
	}
	c.body = []byte(`{"hidden":true,"hidden":false}`)
	if status, _ := e.do(c); status != 400 {
		t.Fatalf("duplicate key: %d", status)
	}
	c.body = []byte(`{}`)
	if status, out := e.do(c); status != 422 || out["error"].(map[string]any)["fields"].(map[string]any)["hidden"] == nil {
		t.Fatalf("missing member: %d", status)
	}
	c.body = []byte(`{"hidden":"yes"}`)
	if status, _ := e.do(c); status != 422 {
		t.Fatalf("wrong type: %d", status)
	}
	c.body = []byte(`{"hidden":`)
	if status, out := e.do(c); status != 400 || code(out) != "invalid_json" {
		t.Fatalf("broken json: %d", status)
	}
	c.body = []byte(`{"hidden":true}`)
	c.contentType = "text/plain"
	if status, _ := e.do(c); status != 415 {
		t.Fatalf("content type: %d", status)
	}
	c.contentType = ""
	c.body = []byte(`{"hidden":"` + strings.Repeat("x", bodyCap) + `"}`)
	if status, _ := e.do(c); status != 413 {
		t.Fatalf("body cap: %d", status)
	}
	g := e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev")
	g.body = []byte("x")
	if status, _ := e.do(g); status != 400 {
		t.Fatalf("GET with body: %d", status)
	}
	if status, out := e.do(c); status != 413 || code(out) != "payload_too_large" {
		t.Fatalf("%d %v", status, out)
	}
}

func TestTokensAndLinkObject(t *testing.T) {
	e := setup(t)
	status, out := e.do(e.web("POST", "/internal/v1/links/tokens", map[string]any{}, user(self, "user"), "ayla_dev"))
	if status != 201 || !strings.HasPrefix(out["deep_link"].(string), "https://t.me/doxlandnet_bot?start=lk_") || out["seconds_left"].(float64) != 600 {
		t.Fatalf("%d %v", status, out)
	}
	status, out = e.do(e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev"))
	pending, _ := out["pending"].(map[string]any)
	if status != 200 || out["linked"] != false || pending == nil || pending["seconds_left"].(float64) != 600 || out["username"] != nil {
		t.Fatalf("pending link %v", out)
	}
	for i := 0; i < 9; i++ {
		if status, _ := e.do(e.web("POST", "/internal/v1/links/tokens", map[string]any{}, user(self, "user"), "ayla_dev")); status != 201 {
			t.Fatalf("token %d: %d", i, status)
		}
	}
	status, out = e.do(e.web("POST", "/internal/v1/links/tokens", map[string]any{}, user(self, "user"), "ayla_dev"))
	if status != 429 || out["error"].(map[string]any)["retry_after"] == nil {
		t.Fatalf("eleventh token %d %v", status, out)
	}
	if n := countRows(e, "SELECT count(*) FROM link_tokens WHERE user_id = $1", self); n != 1 {
		t.Fatalf("%d tokens kept", n)
	}
	now := e.clock.Now()
	fields := map[string]string{"id": "4242", "username": "ayla_tg", "first_name": "Ayla", "auth_date": strconv.FormatInt(now.Unix(), 10)}
	fields["hash"] = widget.Sign(fakeTok, fields)
	status, out = e.do(e.web("POST", "/internal/v1/links/widget", map[string]any{"fields": fields}, user(self, "user"), "ayla_dev"))
	if status != 200 || out["linked"] != true || out["method"] != "widget" || out["username"] != nil || out["handle_shown"] != false {
		t.Fatalf("widget link %d %v", status, out)
	}
	if n := countRows(e, "SELECT count(*) FROM users WHERE tag = $1 AND username_sealed IS NULL", e.tag(4242)); n != 1 {
		t.Fatal("widget username stored before the user talked to the bot")
	}
	status, out = e.do(e.web("POST", "/internal/v1/links/widget", map[string]any{"fields": fields}, user(other, "user"), "deniz_ops"))
	if status != 422 || code(out) != "widget_invalid" {
		t.Fatalf("replay %d %v", status, out)
	}
	fields["auth_date"] = strconv.FormatInt(now.Unix()-1, 10)
	fields["hash"] = widget.Sign(fakeTok, fields)
	if status, out := e.do(e.web("POST", "/internal/v1/links/widget", map[string]any{"fields": fields}, user(other, "user"), "deniz_ops")); status != 409 ||
		code(out) != "telegram_taken" {
		t.Fatalf("taken %d %v", status, out)
	}
	if status, out := e.do(e.web("POST", "/internal/v1/links/tokens", map[string]any{}, user(self, "user"), "ayla_dev")); status != 409 ||
		code(out) != "already_linked" {
		t.Fatalf("token after link %d %v", status, out)
	}
	status, out = e.do(e.web("POST", "/internal/v1/links/"+self+"/visibility", map[string]any{"hidden": true}, user(self, "user"), "ayla_dev"))
	if status != 200 || out["hidden"] != true {
		t.Fatalf("visibility %v", out)
	}
	e.widget.Enabled = false
	if status, _ := e.do(e.web("POST", "/internal/v1/links/widget", map[string]any{"fields": fields}, user(other, "user"), "deniz_ops")); status != 404 {
		t.Fatal("disabled widget answers")
	}
	if status, _ := e.do(e.web("POST", "/internal/v1/users/"+self+"/erase", map[string]any{}, user(self, "user"), "ayla_dev")); status != 204 {
		t.Fatal("erase")
	}
	if status, out := e.do(e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev")); status != 200 || out["linked"] != false {
		t.Fatalf("after erase %v", out)
	}
	var reason string
	if err := e.db.Pool.QueryRow(context.Background(), "SELECT reason FROM audit WHERE action = 'link.remove'").Scan(&reason); err != nil || reason != "erase" {
		t.Fatalf("erase audit %q", reason)
	}
	if status, out := e.do(e.web("POST", "/internal/v1/links/"+self+"/unlink", map[string]any{"reason": nil}, user(self, "user"), "ayla_dev")); status != 404 ||
		code(out) != "not_linked" {
		t.Fatalf("unlink unlinked %d %v", status, out)
	}
}

func countRows(e *env, q string, args ...any) int {
	e.t.Helper()
	var n int
	if err := e.db.Pool.QueryRow(context.Background(), q, args...).Scan(&n); err != nil {
		e.t.Fatal(err)
	}
	return n
}

func TestPayRoutes(t *testing.T) {
	e := setup(t)
	pay := func(path string, body any) (int, map[string]any) {
		b, _ := json.Marshal(body)
		return e.do(call{method: "POST", path: path, body: b, prefix: sign.PrefixTg, keyID: "pay-1", key: payKey, actor: "service:pay", name: "-", ip: "-"})
	}
	expires := e.clock.Now().Add(30 * time.Minute).Format(time.RFC3339)
	link := map[string]any{"order_id": self, "user_id": other, "username": "ayla_dev", "product": "rich", "rank_to": "rich", "stars": 1000,
		"expires_at": expires, "locale": "tr"}
	status, out := pay("/internal/v1/stars/invoice-links", link)
	if status != 200 || !strings.HasPrefix(out["link"].(string), "https://t.me/$") {
		t.Fatalf("%d %v", status, out)
	}
	link["product"] = "upgrade"
	if status, _ := pay("/internal/v1/stars/invoice-links", link); status != 422 {
		t.Fatalf("product and rank mismatch %d", status)
	}
	link["product"], link["stars"] = "rich", 0
	if status, _ := pay("/internal/v1/stars/invoice-links", link); status != 422 {
		t.Fatal("zero stars")
	}
	if status, _ := pay("/internal/v1/stars/refunds", map[string]any{"refund_id": self, "charge_id": "stxn_abc", "payer_tg_id": 42}); status != 202 {
		t.Fatal("refund")
	}
	if status, _ := pay("/internal/v1/stars/refunds", map[string]any{"refund_id": self, "charge_id": "bad charge", "payer_tg_id": 42}); status != 422 {
		t.Fatal("bad refund")
	}
	if status, _ := pay("/internal/v1/notify", map[string]any{"user_id": self, "template": "rank_active", "rank": "rich", "version": 3}); status != 202 {
		t.Fatal("notify unlinked")
	}
	if n := countRows(e, "SELECT count(*) FROM ops WHERE kind = 'dm'"); n != 0 {
		t.Fatal("dm for an unlinked account")
	}
	if err := pgx.BeginFunc(context.Background(), e.db.Pool, func(tx pgx.Tx) error {
		if err := e.links.EnsureUser(context.Background(), tx, e.tag(42), 42, e.clock.Now()); err != nil {
			return err
		}
		if _, err := tx.Exec(context.Background(), "UPDATE users SET language_code = 'tr' WHERE tag = $1", e.tag(42)); err != nil {
			return err
		}
		_, err := tx.Exec(context.Background(), "INSERT INTO links (user_id, doxland_username, tg_tag, method) VALUES ($1, 'ayla_dev', $2, 'deep_link')",
			self, e.tag(42))
		return err
	}); err != nil {
		t.Fatal(err)
	}
	for range 3 {
		if status, _ := pay("/internal/v1/notify", map[string]any{"user_id": self, "template": "rank_active", "rank": "rich", "version": 3}); status != 202 {
			t.Fatal("notify")
		}
	}
	var opID int64
	var day time.Time
	var sealed []byte
	if err := e.db.Pool.QueryRow(context.Background(), "SELECT id, key_day, payload_sealed FROM ops WHERE idem_key = $1",
		"dm:rank_active:"+self+":3").Scan(&opID, &day, &sealed); err != nil {
		t.Fatal(err)
	}
	if payload, err := ops.Open(context.Background(), e.db.Pool, e.store, opID, day, sealed); err != nil ||
		!strings.Contains(string(payload), "doxland'deki rich rütbeniz etkin.") {
		t.Fatalf("notify dm %q %v", payload, err)
	}
	if n := countRows(e, "SELECT count(*) FROM ops WHERE kind = 'dm'"); n != 1 {
		t.Fatalf("replayed notify sent %d", n)
	}
	for _, bad := range []map[string]any{
		{"user_id": self, "template": "marketing", "rank": "rich", "version": 1},
		{"user_id": self, "template": "rank_active", "rank": "staff", "version": 1},
		{"user_id": self, "template": "rank_active", "rank": "rich", "version": 0},
		{"user_id": "x", "template": "rank_active", "rank": "rich", "version": 1},
	} {
		if status, _ := pay("/internal/v1/notify", bad); status != 422 {
			t.Errorf("%v accepted", bad)
		}
	}
}

func TestAnnouncementLogAndAudit(t *testing.T) {
	e := setup(t)
	ctx := context.Background()
	for i := range 5 {
		id := "AAAAAAAAAAA" + strconv.Itoa(i)
		if _, err := e.db.Pool.Exec(ctx, `INSERT INTO announcements (paste_id, state, paste_created_at, updated_at) VALUES ($1, 'tracking', now(), $2)`,
			id, e.clock.Now().Add(time.Duration(i)*time.Second)); err != nil {
			t.Fatal(err)
		}
	}
	c := e.web("GET", "/internal/v1/channel/announcements", nil, user(self, "moderator"), "qa_mod")
	c.query = "limit=2"
	status, out := e.do(c)
	items := out["items"].([]any)
	if status != 200 || len(items) != 2 || items[0].(map[string]any)["paste_id"] != "AAAAAAAAAAA4" || out["next"] == nil {
		t.Fatalf("%d %v", status, out)
	}
	c.query = "limit=2&after=" + out["next"].(string)
	_, out = e.do(c)
	if items := out["items"].([]any); len(items) != 2 || items[0].(map[string]any)["paste_id"] != "AAAAAAAAAAA2" {
		t.Fatalf("second page %v", out)
	}
	cursor := out["next"].(string)
	c.query = "state=tracking&after=" + cursor
	if status, out := e.do(c); status != 400 || code(out) != "invalid_cursor" {
		t.Fatalf("cursor of another purpose %d", status)
	}
	flipped := "A"
	if strings.HasSuffix(cursor, "A") {
		flipped = "B"
	}
	c.query = "after=" + cursor[:len(cursor)-1] + flipped
	if status, _ := e.do(c); status != 400 {
		t.Fatal("tampered cursor")
	}
	c.query = "limit=101"
	if status, _ := e.do(c); status != 422 {
		t.Fatal("limit")
	}
	c.query = "state=bogus"
	if status, _ := e.do(c); status != 422 {
		t.Fatal("state")
	}
	one := e.web("GET", "/internal/v1/channel/announcements/AAAAAAAAAAA3", nil, user(self, "moderator"), "qa_mod")
	if status, out := e.do(one); status != 200 || out["paste_id"] != "AAAAAAAAAAA3" || out["state"] != "tracking" || out["message_url"] != nil {
		t.Fatalf("one announcement %d %v", status, out)
	}
	one = e.web("GET", "/internal/v1/channel/announcements/AAAAAAAAAAA9", nil, user(self, "moderator"), "qa_mod")
	if status, _ := e.do(one); status != 404 {
		t.Fatalf("unknown announcement %d", status)
	}
	if err := e.links.Erase(ctx, self, audit.System); err != nil {
		t.Fatal(err)
	}
	if _, err := e.links.IssueToken(ctx, self, "ayla_dev", audit.Actor{Type: audit.ActorUser, ID: self, Name: "ayla_dev"}); err != nil {
		t.Fatal(err)
	}
	a := e.web("GET", "/internal/v1/audit", nil, user(self, "admin"), "qa_admin")
	status, out = e.do(a)
	if status != 200 || len(out["items"].([]any)) != 1 || out["next_before"] != nil {
		t.Fatalf("audit %v", out)
	}
	entry := out["items"].([]any)[0].(map[string]any)
	if entry["action"] != "link.token" || len(entry["hash"].(string)) != 64 || !strings.HasSuffix(entry["at"].(string), "Z") {
		t.Fatalf("entry %v", entry)
	}
	v := e.web("POST", "/internal/v1/audit/verify", map[string]any{}, user(self, "admin"), "qa_admin")
	if status, out := e.do(v); status != 200 || out["ok"] != true || out["first_bad_seq"] != nil {
		t.Fatalf("verify %v", out)
	}
	if _, err := e.db.Owner.Exec(ctx, "ALTER TABLE audit DISABLE TRIGGER audit_no_change"); err != nil {
		t.Fatal(err)
	}
	if _, err := e.db.Owner.Exec(ctx, "UPDATE audit SET reason = 'forged'"); err != nil {
		t.Fatal(err)
	}
	if status, out := e.do(e.web("POST", "/internal/v1/audit/verify", map[string]any{}, user(self, "admin"), "qa_admin")); status != 200 ||
		out["ok"] != false || out["first_bad_seq"].(float64) != 1 {
		t.Fatalf("tamper not detected %v", out)
	}
}

func TestWebhook(t *testing.T) {
	e := setup(t)
	reg := e.reg
	stored := 0
	intake := &updates.Intake{Pool: e.db.Pool, Metrics: reg, Log: slog.New(slog.NewJSONHandler(io.Discard, nil)), Now: e.clock.Now, Wake: func() { stored++ },
		Keys: e.store, Ready: e.keys.Ready}
	h := NewWebhook(strings.Repeat("s", 40), intake.Webhook, reg, slog.New(slog.NewJSONHandler(io.Discard, nil)))
	post := func(path, secret, ctype string, body []byte, method string) int {
		req := httptest.NewRequest(method, path, bytes.NewReader(body))
		if secret != "" {
			req.Header.Set(SecretHeader, secret)
		}
		if ctype != "" {
			req.Header.Set("Content-Type", ctype)
		}
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Body.Len() != 0 {
			t.Fatalf("webhook body %q", rec.Body.String())
		}
		return rec.Code
	}
	update := []byte(`{"update_id":10,"message":{"message_id":1,"date":1,"chat":{"id":5,"type":"private"},"from":{"id":5,"is_bot":false,"first_name":"x"},"text":"/help"}}`)
	secret := strings.Repeat("s", 40)
	cases := []struct {
		path, secret, ctype, method string
		body                        []byte
		want                        int
	}{
		{"/tg/hook", strings.Repeat("s", 39) + "t", "application/json", "POST", update, 401},
		{"/tg/hook", "", "application/json", "POST", update, 401},
		{"/tg/hook", secret + "s", "application/json", "POST", update, 401},
		{"/tg/hook", secret, "text/plain", "POST", update, 415},
		{"/tg/hook", secret, "application/json", "GET", nil, 405},
		{"/tg/hooks", secret, "application/json", "POST", update, 404},
		{"/tg/hook?x=1", secret, "application/json", "POST", update, 404},
		{"/tg/hook", secret, "application/json", "POST", make([]byte, updates.MaxUpdateBytes+1), 413},
		{"/tg/hook", secret, "application/json", "POST", []byte(`{"no_id":1}`), 400},
		{"/tg/hook", secret, "application/json; charset=utf-8", "POST", update, 200},
		{"/tg/hook", secret, "application/json", "POST", update, 200},
	}
	for i, c := range cases {
		if got := post(c.path, c.secret, c.ctype, c.body, c.method); got != c.want {
			t.Errorf("case %d: %d want %d", i, got, c.want)
		}
	}
	if reg.Value("doxland_tg_webhook_auth_failures_total") != 3 {
		t.Fatalf("auth failures %v", reg.Value("doxland_tg_webhook_auth_failures_total"))
	}
	if n := countRows(e, "SELECT count(*) FROM updates WHERE update_id = 10 AND kind = 'command'"); n != 1 {
		t.Fatalf("stored %d", n)
	}
	if reg.Value("doxland_tg_updates_total", "command", "duplicate") != 1 {
		t.Fatal("duplicate not counted")
	}
	broken := []byte(`{"update_id":11,"message":{"message_id":"x"}}`)
	if got := post("/tg/hook", secret, "application/json", broken, "POST"); got != 200 {
		t.Fatalf("malformed update with an id: %d", got)
	}
	if n := countRows(e, "SELECT count(*) FROM updates WHERE update_id = 11 AND kind = 'ignored' AND state = 'done'"); n != 1 {
		t.Fatal("malformed update not recorded as ignored")
	}
	e.db.Pool.Close()
	if got := post("/tg/hook", secret, "application/json", []byte(`{"update_id":12}`), "POST"); got != 503 {
		t.Fatalf("database down: %d", got)
	}
}

func TestHealth(t *testing.T) {
	reg := metrics.New(metrics.Table)
	ready := true
	h := &Health{Metrics: reg, Ready: func(context.Context) bool { return ready }}
	get := func(path string) (int, string) {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		return rec.Code, rec.Body.String()
	}
	if c, _ := get("/healthz"); c != 200 {
		t.Fatal("healthz")
	}
	if c, _ := get("/readyz"); c != 200 {
		t.Fatal("readyz")
	}
	ready = false
	if c, _ := get("/readyz"); c != 503 {
		t.Fatal("not ready")
	}
	if c, body := get("/metrics"); c != 200 || !strings.Contains(body, "doxland_tg_leader") {
		t.Fatal("metrics")
	}
	if c, _ := get("/other"); c != 404 {
		t.Fatal("other path")
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest("POST", "/metrics", nil))
	if rec.Code != 405 {
		t.Fatal("post")
	}
}

func TestReason(t *testing.T) {
	cases := map[string]string{"": "required", "  ": "required", "a\x00b": "contains_nul", "a\tb": "invalid", "a\u202eb": "invalid",
		strings.Repeat("x", 501): "too_long", "\xff": "invalid"}
	for in, want := range cases {
		if _, code := Reason(in); code != want {
			t.Errorf("%q: %q", in, code)
		}
	}
	if v, code := Reason("  spam ring  "); code != "" || v != "spam ring" {
		t.Fatal("trim")
	}
	if _, code := Reason("حساب مسيء"); code != "" {
		t.Fatal("rtl text refused")
	}
}

func TestSealedKeyServiceAnswers503(t *testing.T) {
	e := setup(t)
	e.keyd.SetUnsealed(false)
	e.keys.PollOnce(context.Background())
	status, out := e.do(e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev"))
	if status != 503 || code(out) != "service_unavailable" {
		t.Fatalf("sealed: %d %v", status, out)
	}
	e.keyd.SetUnsealed(true)
	e.keys.PollOnce(context.Background())
	if status, _ := e.do(e.web("GET", "/internal/v1/links/"+self, nil, user(self, "user"), "ayla_dev")); status != 200 {
		t.Fatalf("unsealed: %d", status)
	}
}
