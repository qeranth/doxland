package integration_test

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/announce"
	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/channel"
	"doxland/tgbot/internal/commands"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/fakeapi"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/notify"
	"doxland/tgbot/internal/payclient"
	"doxland/tgbot/internal/rpc"
	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/sender"
	"doxland/tgbot/internal/sign"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/testkit"
	"doxland/tgbot/internal/updates"
)

const (
	botToken     = "7000000001:QA-fake-token-for-tests-only-aaaaaaaa"
	controlToken = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	base         = "http://127.0.0.1:21080"
)

type harness struct {
	t         *testing.T
	ctx       context.Context
	db        *testkit.DB
	clock     *testkit.Clock
	fake      *fakeapi.Fake
	control   *fakeapi.Control
	core      *testkit.Core
	pay       *testkit.Pay
	bot       *botapi.Client
	catalog   *i18n.Catalog
	reg       *metrics.Registry
	links     *links.Service
	stars     *stars.Service
	announcer *channel.Announcer
	sender    *sender.Sender
	commands  *commands.Bot
	workers   *updates.Workers
	intake    *updates.Intake
	rights    bool
	revoked   bool
	payloadK  []byte
	pepper    []byte
	keyd      *testkit.Keyd
	keys      *keyd.Keys
	store     *keystore.Store
	notifier  *notify.Service
}

type options struct {
	probe    bool
	announce bool
}

func newHarness(t *testing.T, opts ...func(*options)) *harness {
	t.Helper()
	o := options{probe: true, announce: true}
	for _, f := range opts {
		f(&o)
	}
	db := testkit.Migrated(t)
	clock := testkit.NewClock(time.Now().UTC().Truncate(time.Second))
	fake := fakeapi.New(botToken)
	api := httptest.NewServer(fake)
	t.Cleanup(api.Close)
	apiURL, _ := url.Parse(api.URL)
	h := &harness{t: t, ctx: context.Background(), db: db, clock: clock, fake: fake, rights: true,
		control:  &fakeapi.Control{Fake: fake, Token: controlToken, Client: http.DefaultClient},
		core:     testkit.NewCore(t, clock.Now),
		pay:      testkit.NewPay(t, clock.Now),
		reg:      metrics.New(metrics.Table),
		payloadK: []byte("payload-key-0123456789abcdef0123"),
		pepper:   []byte("token-pepper-0123456789abcdef012"),
	}
	var err error
	if h.catalog, err = i18n.Embedded(); err != nil {
		t.Fatal(err)
	}
	h.bot = botapi.New(apiURL, botToken, func(method string, kind botapi.Kind, seconds float64) {
		h.reg.Inc("doxland_tg_api_calls_total", method, string(kind))
	})
	h.bot.SetChannelMatcher(func(chat any) bool {
		id, ok := chat.(int64)
		return ok && id == fakeapi.ChannelID
	})
	db.BotState(t, fake.BotID(), fakeapi.BotUsername, fakeapi.ChannelID)
	log := slog.New(slog.NewJSONHandler(io.Discard, nil))
	now := clock.Now
	h.keyd = testkit.NewKeyd(t)
	h.keys = h.keyd.Keys(now)
	h.store = &keystore.Store{Keys: h.keys}
	ready := h.keys.Ready
	probe := int64(0)
	if o.probe {
		probe = fakeapi.ProbeID
	}
	core := coreclient.New(rpc.New(h.core.URL(), sign.Signer{Prefix: sign.PrefixCore, KeyID: h.core.KeyID, Key: h.core.Key,
		Actor: "service:announcer", ActorName: "-"}))
	pay := payclient.New(rpc.New(h.pay.URL(), sign.Signer{Prefix: sign.PrefixPay, KeyID: h.pay.KeyID, Key: h.pay.Key,
		Actor: "service:tgbot", ActorName: "-"}))
	h.links = &links.Service{Pool: db.Pool, Store: h.store, Pepper: h.pepper, BotUsername: func() string { return fakeapi.BotUsername }, Now: now}
	h.sender = &sender.Sender{Pool: db.Pool, Bot: h.bot, Links: h.links, Metrics: h.reg, Log: log, Now: now,
		ChatID: func() int64 { return fakeapi.ChannelID }, ProbeChat: probe, Enabled: o.announce, RightsOK: func() bool { return h.rights },
		OnForbidden: func() { h.rights = false }, OnRevoked: func() { h.revoked = true }, Keys: h.store, Ready: ready}
	h.sender.Init()
	h.stars = &stars.Service{Pool: db.Pool, Key: h.payloadK, BotID: fake.BotID, Bot: h.bot, Pay: pay, Catalog: h.catalog, Links: h.links,
		Enabled: true, Now: now, Metrics: h.reg, Log: log, Wake: h.sender.Wake, Keys: h.store}
	h.sender.Stars = h.stars
	h.announcer = &channel.Announcer{Pool: db.Pool, Core: core, Links: h.links, Bot: h.bot, Catalog: h.catalog,
		Config: announce.DefaultConfig(120*time.Second, 6*time.Hour), Base: base, Locale: "en", ChatID: func() int64 { return fakeapi.ChannelID },
		Metrics: h.reg, Log: log, Now: now, WakeSender: h.sender.Wake, Enabled: o.announce, Keys: h.store}
	h.announcer.Init()
	h.sender.Announcer = h.announcer
	h.commands = &commands.Bot{Pool: db.Pool, Bot: h.bot, Catalog: h.catalog, Links: h.links, Stars: h.stars, Pay: pay, Metrics: h.reg,
		Log: log, Now: now, Wake: h.sender.Wake, Base: base, BotUsername: func() string { return fakeapi.BotUsername }, StarsEnabled: true,
		ChannelID: func() int64 { return fakeapi.ChannelID }, ProbeChatID: probe, OnChannel: func() {}, Keys: h.store}
	h.commands.Init()
	h.workers = &updates.Workers{Pool: db.Pool, Handle: h.commands.Handle, Metrics: h.reg, Log: log, Now: now, Keys: h.store, Ready: ready}
	h.intake = &updates.Intake{PollTimeout: 0, Pool: db.Pool, Bot: h.bot, Metrics: h.reg, Log: log, Now: now, Wake: func() {}, Keys: h.store,
		Ready: ready}
	h.notifier = &notify.Service{Pool: db.Pool, Links: h.links, Keys: h.store, Catalog: h.catalog, Metrics: h.reg, Log: log, Now: now,
		Base: base, Wake: h.sender.Wake, Ready: ready, Messages: true,
		Core: rpc.New(h.core.URL(), sign.Signer{Prefix: sign.PrefixCore, KeyID: h.core.KeyID, Key: h.core.Key, Actor: "service:notifier",
			ActorName: "-"})}
	return h
}

func (h *harness) usernameTag(name string) []byte {
	h.t.Helper()
	t, err := h.keys.Tagger(h.ctx)
	if err != nil {
		h.t.Fatal(err)
	}
	return t.Username(name)
}

func (h *harness) sealedPayload(table, idem string) string {
	h.t.Helper()
	var id int64
	var day time.Time
	var sealed []byte
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT id, key_day, payload_sealed FROM "+table+" WHERE idem_key = $1", idem).Scan(&id, &day,
		&sealed); err != nil {
		h.t.Fatal(err)
	}
	p := seal.OpPayload
	if table == "pay_reports" {
		p = seal.PayReportPayload
	}
	b, err := h.store.OpenDay(h.ctx, h.db.Pool, day, p, keystore.PayloadBinding(table, id), sealed)
	if err != nil {
		h.t.Fatal(err)
	}
	return string(b)
}

func (h *harness) tag(tg int64) []byte {
	h.t.Helper()
	tag, err := h.links.UserTag(h.ctx, tg)
	if err != nil {
		h.t.Fatal(err)
	}
	return tag
}

func withoutProbe(o *options) { o.probe = false }

func (h *harness) ctl(method, path string, body any) []byte {
	h.t.Helper()
	var buf bytes.Buffer
	if body != nil {
		_ = json.NewEncoder(&buf).Encode(body)
	}
	req := httptest.NewRequest(method, path, &buf)
	req.Header.Set("Authorization", "Bearer "+controlToken)
	rec := httptest.NewRecorder()
	h.control.ServeHTTP(rec, req)
	if rec.Code != 200 {
		h.t.Fatalf("control %s %s: %d %s", method, path, rec.Code, rec.Body.String())
	}
	return rec.Body.Bytes()
}

func (h *harness) user(id int64, username, lang string) {
	h.ctl("POST", "/users", map[string]any{"id": id, "username": username, "first_name": "user", "language_code": lang})
}

func (h *harness) send(from int64, text string) {
	h.ctl("POST", "/updates", map[string]any{"type": "message", "from": from, "text": text})
}

func (h *harness) press(from, messageID int64, data string) {
	h.ctl("POST", "/updates", map[string]any{"type": "callback_query", "from": from, "message_id": messageID, "data": data})
}

func (h *harness) pump() {
	h.t.Helper()
	for range 3 {
		if err := h.intake.PollOnce(h.ctx); err != nil {
			h.t.Fatalf("poll: %v", err)
		}
		if err := h.workers.DrainAll(h.ctx); err != nil {
			h.t.Fatalf("drain: %v", err)
		}
		h.clock.Advance(1100 * time.Millisecond)
		h.sender.PrivateStep(h.ctx)
	}
}

type msg = fakeapi.MessageView

func (h *harness) messages(chat int64) []msg {
	h.t.Helper()
	var out []msg
	if err := json.Unmarshal(h.ctl("GET", "/chats/"+strconv.FormatInt(chat, 10)+"/messages", nil), &out); err != nil {
		h.t.Fatal(err)
	}
	return out
}

func (h *harness) botMessages(chat int64) []msg {
	var out []msg
	for _, m := range h.messages(chat) {
		if m.FromBot && !m.Deleted {
			out = append(out, m)
		}
	}
	return out
}

func (h *harness) last(chat int64) msg {
	h.t.Helper()
	list := h.botMessages(chat)
	if len(list) == 0 {
		h.t.Fatalf("no bot message in %d", chat)
	}
	return list[len(list)-1]
}

func (h *harness) settle() {
	h.t.Helper()
	for range 4 {
		if _, err := h.announcer.FeedOnce(h.ctx); err != nil {
			h.t.Fatalf("feed: %v", err)
		}
		for {
			n, err := h.announcer.DecideOnce(h.ctx)
			if err != nil {
				h.t.Fatalf("decide: %v", err)
			}
			if n == 0 {
				break
			}
			if n < 100 {
				break
			}
		}
		h.sender.ChannelStep(h.ctx)
		h.sender.ProbeStep(h.ctx)
		h.sender.PrivateStep(h.ctx)
		h.clock.Advance(4 * time.Second)
	}
}

func (h *harness) state(pasteID string) (string, string) {
	h.t.Helper()
	var state string
	var reason *string
	err := h.db.Pool.QueryRow(h.ctx, "SELECT state, reason FROM announcements WHERE paste_id = $1", pasteID).Scan(&state, &reason)
	if err != nil {
		return "", ""
	}
	if reason == nil {
		return state, ""
	}
	return state, *reason
}

func (h *harness) wantState(pasteID, state, reason string) {
	h.t.Helper()
	gotState, gotReason := h.state(pasteID)
	if gotState != state || gotReason != reason {
		h.t.Fatalf("%s: state %s/%s, want %s/%s", pasteID, gotState, gotReason, state, reason)
	}
}

func (h *harness) channelPosts() []msg {
	return h.botMessages(fakeapi.ChannelID)
}

func (h *harness) calls(method string) []fakeapi.Call {
	var out []fakeapi.Call
	if err := json.Unmarshal(h.ctl("GET", "/calls?method="+method, nil), &out); err != nil {
		h.t.Fatal(err)
	}
	return out
}

func (h *harness) fault(method, mode string, retryAfter, count int) {
	h.ctl("POST", "/faults", map[string]any{"method": method, "mode": mode, "retry_after": retryAfter, "count": count})
}

func (h *harness) paste(id string, mutate func(*testkit.Paste)) {
	p := &testkit.Paste{ID: id, CreatedAt: h.clock.Now(), Title: "notes " + id, Kind: testkit.Str("text"), Lang: testkit.Str("en"),
		Lines: 12, Size: 2048}
	if mutate != nil {
		mutate(p)
	}
	h.core.Put(p)
	h.core.Feed(id, "", "created")
}

func (h *harness) clean(id string) {
	h.core.Update(id, func(p *testkit.Paste) { p.Verdict = "clean" })
	h.core.Feed(id, "", "verdict")
}

func (h *harness) announced(id string) msg {
	h.t.Helper()
	for _, m := range h.channelPosts() {
		if strings.Contains(m.Text, "notes "+id) || containsID(m, id) {
			return m
		}
	}
	h.t.Fatalf("%s not in the channel", id)
	return msg{}
}

func containsID(m msg, id string) bool {
	for _, e := range m.Entities {
		if strings.HasSuffix(e.URL, "/p/"+id) {
			return true
		}
	}
	return false
}

func (h *harness) count(query string, args ...any) int {
	h.t.Helper()
	var n int
	if err := h.db.Pool.QueryRow(h.ctx, query, args...).Scan(&n); err != nil {
		h.t.Fatal(err)
	}
	return n
}

func (h *harness) linkUser(userID, username string, tg int64, tgName string) {
	h.t.Helper()
	h.user(tg, tgName, "en")
	tok, err := h.links.IssueToken(h.ctx, userID, username, testActor(userID, username))
	if err != nil {
		h.t.Fatal(err)
	}
	param := tok.DeepLink[strings.Index(tok.DeepLink, "start=")+6:]
	h.send(tg, "/start "+param)
	h.pump()
	confirm := h.last(tg)
	if len(confirm.ReplyMarkup.InlineKeyboard) == 0 {
		h.t.Fatalf("no confirmation buttons: %q", confirm.Text)
	}
	h.press(tg, confirm.MessageID, confirm.ReplyMarkup.InlineKeyboard[0][0].CallbackData)
	h.pump()
	if l, err := h.links.ByUser(h.ctx, h.db.Pool, userID); err != nil || l == nil {
		h.t.Fatalf("link not created: %v", err)
	}
}
