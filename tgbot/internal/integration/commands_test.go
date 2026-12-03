package integration_test

import (
	"context"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/updates"
)

const (
	userA = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	userB = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c"
)

func testActor(userID, username string) audit.Actor {
	return audit.Actor{Type: audit.ActorUser, ID: userID, Name: username}
}

func TestCommandRepliesEnglish(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	cases := []struct {
		text string
		want string
	}{
		{"/start", "doxland bot. i announce new public pastes in @doxlandnet and sell doxland ranks for telegram stars.\n/link links your doxland account. /help lists every command."},
		{"/start somethingelse", "doxland bot. i announce new public pastes in @doxlandnet and sell doxland ranks for telegram stars.\n/link links your doxland account. /help lists every command."},
		{"/link", "open http://127.0.0.1:21080/account/telegram and press [ link telegram ]. the page gives you a one-time link back to me."},
		{"/status", "no doxland account is linked. /link explains how."},
		{"/buy", "buying a rank needs a doxland account. register and link it: http://127.0.0.1:21080/account/telegram"},
		{"/hide", "no doxland account is linked. /link explains how."},
		{"/show", "no doxland account is linked. /link explains how."},
		{"/unlink", "no doxland account is linked. /link explains how."},
		{"/privacy", "while you use me i keep your telegram id, username and language, encrypted on our server. a link to doxland keeps them until you unlink, and lets me send you the notifications you switched on. payments keep the telegram charge id. details: http://127.0.0.1:21080/privacy"},
		{"/terms", "terms of service: http://127.0.0.1:21080/tos"},
		{"/paysupport", "questions about a payment: http://127.0.0.1:21080/contact (write the order reference). refunds are made by doxland staff."},
		{"/help", "/link · /status · /buy · /hide · /show · /unlink · /language · /privacy · /terms · /paysupport"},
		{"/HELP@doxlandnet_bot", "/link · /status · /buy · /hide · /show · /unlink · /language · /privacy · /terms · /paysupport"},
		{"/frobnicate", "unknown command. /help lists every command."},
		{"/start@otherbot", "unknown command. /help lists every command."},
		{"hello, can you help me", "unknown command. /help lists every command."},
		{"/start lk_short", "doxland bot. i announce new public pastes in @doxlandnet and sell doxland ranks for telegram stars.\n/link links your doxland account. /help lists every command."},
		{"/start lk_" + strings.Repeat("A", 43), "this link is invalid or expired. make a new one on your account page."},
	}
	for _, c := range cases {
		h.send(42, c.text)
		h.pump()
		h.clock.Advance(10 * time.Second)
		if got := h.last(42).Text; got != c.want {
			t.Errorf("%s:\n got %q\nwant %q", c.text, got, c.want)
		}
	}
	h.send(42, "/language")
	h.pump()
	lang := h.last(42)
	if lang.Text != "choose the bot language:" || len(lang.ReplyMarkup.InlineKeyboard) != 10 || lang.ReplyMarkup.InlineKeyboard[0][0].CallbackData != "lg:ar" ||
		lang.ReplyMarkup.InlineKeyboard[9][0].CallbackData != "lg:auto" || lang.ReplyMarkup.InlineKeyboard[0][0].Text != "العربية" {
		t.Fatalf("language keyboard %+v", lang.ReplyMarkup)
	}
	h.press(42, lang.MessageID, "lg:tr")
	h.pump()
	if got := h.last(42).Text; got != "dil ayarlandı." {
		t.Fatalf("language set: %q", got)
	}
	h.clock.Advance(10 * time.Second)
	h.send(42, "/status")
	h.pump()
	if got := h.last(42).Text; got != "bağlı doxland hesabı yok. nasıl bağlanacağını /link anlatır." {
		t.Fatalf("override not applied: %q", got)
	}
}

func TestCommandRepliesTurkish(t *testing.T) {
	h := newHarness(t)
	h.user(43, "deniz_tg", "tr")
	cases := map[string]string{
		"/start":      "doxland botu. yeni herkese açık paste'leri @doxlandnet kanalında duyururum ve telegram yıldızlarıyla doxland rütbesi satarım.\n/link doxland hesabınızı bağlar. /help tüm komutları listeler.",
		"/link":       "http://127.0.0.1:21080/account/telegram adresini açın ve [ telegram'ı bağla ] düğmesine basın. sayfa size bana dönen tek kullanımlık bir bağlantı verir.",
		"/terms":      "kullanım şartları: http://127.0.0.1:21080/tos",
		"/nope":       "bilinmeyen komut. tüm komutlar için /help.",
		"/paysupport": "bir ödemeyle ilgili sorular: http://127.0.0.1:21080/contact (sipariş numarasını yazın). iadeleri doxland yetkilileri yapar.",
	}
	for text, want := range cases {
		h.send(43, text)
		h.pump()
		h.clock.Advance(10 * time.Second)
		if got := h.last(43).Text; got != want {
			t.Errorf("%s:\n got %q\nwant %q", text, got, want)
		}
	}
}

func TestLinkingFlow(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "tr")
	tok, err := h.links.IssueToken(h.ctx, userA, "ayla_dev", testActor(userA, "ayla_dev"))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(tok.DeepLink, "https://t.me/doxlandnet_bot?start=lk_") || len(tok.DeepLink) != len("https://t.me/doxlandnet_bot?start=lk_")+43 {
		t.Fatalf("deep link %q", tok.DeepLink)
	}
	if n := h.count("SELECT count(*) FROM link_tokens WHERE token_hash = sha256(convert_to($1, 'UTF8'))", tok.DeepLink[37:]); n != 0 {
		t.Fatal("token stored unhashed")
	}
	param := tok.DeepLink[strings.Index(tok.DeepLink, "start=")+6:]
	h.send(42, "/start "+param)
	h.pump()
	confirm := h.last(42)
	if confirm.Text != "bu telegram hesabı ayla_dev doxland hesabına bağlansın mı?\ngizlemediğiniz sürece telegram kullanıcı adınız, o hesabın kanalda duyurulan paste'lerinin yanında gösterilir." {
		t.Fatalf("confirm %q", confirm.Text)
	}
	buttons := confirm.ReplyMarkup.InlineKeyboard[0]
	if buttons[0].Text != "[ bağla ]" || buttons[1].Text != "[ vazgeç ]" || !strings.HasPrefix(buttons[0].CallbackData, "lk:ok:") {
		t.Fatalf("buttons %+v", buttons)
	}
	h.user(99, "mallory_tg", "en")
	h.send(99, "/start "+param)
	h.pump()
	if got := h.last(99).Text; got != "this link is invalid or expired. make a new one on your account page." {
		t.Fatalf("second claimer: %q", got)
	}
	res, err := h.links.Confirm(h.ctx, 99, buttons[0].CallbackData[6:], true)
	if err != nil || res.Outcome != links.ConfirmInvalid {
		t.Fatalf("confirmation by another user: %+v %v", res, err)
	}
	h.press(42, confirm.MessageID, buttons[0].CallbackData)
	h.pump()
	edited := h.botMessages(42)
	var found bool
	for _, m := range edited {
		if m.MessageID == confirm.MessageID {
			found = m.Text == "ayla_dev hesabına bağlandı. kanalda kullanıcı adınız yerine doxland profilinizin gösterilmesi için /hide gönderin." &&
				(m.ReplyMarkup == nil || len(m.ReplyMarkup.InlineKeyboard) == 0)
		}
	}
	if !found {
		t.Fatalf("confirmation not edited to link.done: %+v", edited)
	}
	l, err := h.links.ByUser(h.ctx, h.db.Pool, userA)
	if err != nil || l == nil || l.TgUserID != 42 || l.Method != "deep_link" || *l.TgUsername != "ayla_tg" {
		t.Fatalf("link %+v %v", l, err)
	}
	h.send(42, "/start "+param)
	h.pump()
	if got := h.last(42).Text; got != "bu bağlantı geçersiz ya da süresi dolmuş. hesap sayfanızdan yenisini oluşturun." {
		t.Fatalf("reuse: %q", got)
	}
	if _, err := h.links.IssueToken(h.ctx, userA, "ayla_dev", testActor(userA, "ayla_dev")); err != links.ErrAlreadyLinked {
		t.Fatalf("token for linked account: %v", err)
	}
	h.clock.Advance(10 * time.Second)
	h.send(42, "/hide")
	h.pump()
	if got := h.last(42).Text; got != "kullanıcı adınız gizlendi. kanal bunun yerine doxland profilinizi gösterir." {
		t.Fatalf("hide %q", got)
	}
	h.pay.Rank[userA] = strPtr("rich")
	h.clock.Advance(10 * time.Second)
	h.send(42, "/status")
	h.pump()
	if got := h.last(42).Text; got != "bağlı hesap: ayla_dev · rütbe: rich · kanalda kullanıcı adı: gizli" {
		t.Fatalf("status %q", got)
	}
	h.clock.Advance(10 * time.Second)
	h.send(42, "/show")
	h.pump()
	h.clock.Advance(10 * time.Second)
	h.send(42, "/unlink")
	h.pump()
	ask := h.last(42)
	if ask.Text != "ayla_dev bu telegram hesabından ayrılsın mı?" || ask.ReplyMarkup.InlineKeyboard[0][0].CallbackData != "ul:ok" {
		t.Fatalf("unlink confirm %q", ask.Text)
	}
	h.press(42, ask.MessageID, "ul:ok")
	h.pump()
	if l, _ := h.links.ByUser(h.ctx, h.db.Pool, userA); l != nil {
		t.Fatal("still linked")
	}
	actions := map[string]int{}
	rows, _ := h.db.Pool.Query(h.ctx, "SELECT action FROM audit ORDER BY seq")
	for rows.Next() {
		var a string
		_ = rows.Scan(&a)
		actions[a]++
	}
	for _, a := range []string{"link.token", "link.create", "link.hide", "link.show", "link.remove"} {
		if actions[a] != 1 {
			t.Errorf("audit %s: %d", a, actions[a])
		}
	}
	if v, err := audit.Verify(h.ctx, h.db.Pool); err != nil || !v.OK || v.Checked < 5 {
		t.Fatalf("audit chain %+v %v", v, err)
	}
}

func strPtr(s string) *string { return &s }

func TestTokenExpiryAndCancel(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	tok, _ := h.links.IssueToken(h.ctx, userA, "ayla_dev", testActor(userA, "ayla_dev"))
	h.clock.Advance(601 * time.Second)
	h.send(42, "/start "+tok.DeepLink[strings.Index(tok.DeepLink, "start=")+6:])
	h.pump()
	if got := h.last(42).Text; got != "this link is invalid or expired. make a new one on your account page." {
		t.Fatalf("expired: %q", got)
	}
	tok, _ = h.links.IssueToken(h.ctx, userA, "ayla_dev", testActor(userA, "ayla_dev"))
	h.send(42, "/start "+tok.DeepLink[strings.Index(tok.DeepLink, "start=")+6:])
	h.pump()
	confirm := h.last(42)
	h.press(42, confirm.MessageID, confirm.ReplyMarkup.InlineKeyboard[0][1].CallbackData)
	h.pump()
	if n := h.count("SELECT count(*) FROM links"); n != 0 {
		t.Fatal("cancel linked")
	}
	if n := h.count("SELECT count(*) FROM link_tokens"); n != 0 {
		t.Fatal("cancel kept the token")
	}
	for _, m := range h.botMessages(42) {
		if m.MessageID == confirm.MessageID && m.Text != "cancelled. nothing was linked." {
			t.Fatalf("cancel text %q", m.Text)
		}
	}
}

func TestLinkingIsOneToOneUnderConcurrency(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	claims := make([]string, 0, 8)
	for i := range 8 {
		id := "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a" + string(rune('0'+i)) + "0"
		tok, err := h.links.IssueToken(h.ctx, id, "user_"+string(rune('a'+i)), testActor(id, "user_x"))
		if err != nil {
			t.Fatal(err)
		}
		c, err := h.links.Claim(h.ctx, 42, tok.DeepLink[strings.Index(tok.DeepLink, "start=")+6:])
		if err != nil || c.Outcome != links.ClaimConfirm {
			t.Fatalf("claim %d: %+v %v", i, c, err)
		}
		claims = append(claims, c.ClaimID)
	}
	var wg sync.WaitGroup
	results := make([]links.ConfirmOutcome, len(claims))
	for i, c := range claims {
		wg.Add(1)
		go func() {
			defer wg.Done()
			r, err := h.links.Confirm(context.Background(), 42, c, true)
			if err != nil {
				t.Error(err)
			}
			results[i] = r.Outcome
		}()
	}
	wg.Wait()
	done := 0
	for _, r := range results {
		if r == links.ConfirmDone {
			done++
		}
	}
	if done != 1 || h.count("SELECT count(*) FROM links WHERE tg_tag = $1", h.tag(42)) != 1 {
		t.Fatalf("%d links for one telegram account (%v)", done, results)
	}
}

func TestUnlinkWindowAndOwnership(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.send(42, "/unlink")
	h.pump()
	ask := h.last(42)
	h.clock.Advance(11 * time.Minute)
	h.press(42, ask.MessageID, "ul:ok")
	h.pump()
	if l, _ := h.links.ByUser(h.ctx, h.db.Pool, userA); l == nil {
		t.Fatal("stale confirmation unlinked")
	}
	if _, err := h.links.UnlinkTelegram(h.ctx, 77, h.clock.Now()); err != links.ErrNotLinked {
		t.Fatalf("other user unlinked: %v", err)
	}
	if _, err := h.links.Unlink(h.ctx, userA, audit.Actor{Type: audit.ActorAdmin, ID: userB, Name: "qa_admin"}, "abuse"); err != nil {
		t.Fatal(err)
	}
	var reason string
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT reason FROM audit WHERE action = 'link.remove'").Scan(&reason); err != nil || reason != "abuse" {
		t.Fatalf("admin reason %q %v", reason, err)
	}
}

func TestRateLimitedCommands(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	for range 14 {
		h.send(42, "/help")
	}
	h.pump()
	h.pump()
	h.pump()
	h.pump()
	h.pump()
	var limited, helps int
	for _, m := range h.botMessages(42) {
		switch m.Text {
		case "slow down a little.":
			limited++
		default:
			helps++
		}
	}
	if helps != 10 || limited != 1 {
		t.Fatalf("helps %d limited %d", helps, limited)
	}
}

func TestGroupsAreLeft(t *testing.T) {
	h := newHarness(t)
	h.ctl("POST", "/updates", map[string]any{"type": "my_chat_member", "from": 42, "chat": map[string]any{"id": -100555, "type": "supergroup", "title": "g"},
		"status": "member"})
	h.ctl("POST", "/updates", map[string]any{"type": "my_chat_member", "from": 42, "chat": map[string]any{"id": -1001000000002, "type": "channel"},
		"status": "administrator"})
	h.pump()
	calls := h.calls("leaveChat")
	if len(calls) != 1 || !strings.Contains(string(calls[0].Params), "-100555") {
		t.Fatalf("leaveChat calls %+v", calls)
	}
	h.user(42, "ayla_tg", "en")
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.ctl("POST", "/updates", map[string]any{"type": "my_chat_member", "from": 42, "chat": map[string]any{"id": 42, "type": "private"},
		"status": "kicked"})
	h.pump()
	if n := h.count("SELECT count(*) FROM users WHERE tag = $1 AND blocked_bot", h.tag(42)); n != 1 {
		t.Fatal("block not recorded")
	}
	h.send(42, "/help")
	h.pump()
	if n := h.count("SELECT count(*) FROM users WHERE tag = $1 AND blocked_bot", h.tag(42)); n != 0 {
		t.Fatal("block not cleared by a new update")
	}
}

func TestDuplicateUpdatesProcessedOnce(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	h.send(42, "/help")
	if err := h.intake.PollOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := h.db.Pool.Exec(h.ctx, "UPDATE bot_state SET update_offset = 0"); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if got := len(h.botMessages(42)); got != 1 {
		t.Fatalf("%d replies", got)
	}
	if n := h.count("SELECT count(*) FROM updates"); n != 1 {
		t.Fatalf("%d update rows", n)
	}
}

func TestPollingCommitsBeforeConfirming(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	h.send(42, "/help")
	if _, err := h.db.Owner.Exec(h.ctx, "REVOKE INSERT ON updates FROM doxland_tg"); err != nil {
		t.Fatal(err)
	}
	if err := h.intake.PollOnce(h.ctx); err == nil {
		t.Fatal("poll succeeded without storing")
	}
	var offset int64
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT update_offset FROM bot_state").Scan(&offset); err != nil || offset != 0 {
		t.Fatalf("offset advanced to %d before the update was stored", offset)
	}
	if _, err := h.db.Owner.Exec(h.ctx, "GRANT INSERT ON updates TO doxland_tg"); err != nil {
		t.Fatal(err)
	}
	h.pump()
	if got := h.last(42).Text; !strings.HasPrefix(got, "/link · /status") {
		t.Fatalf("update lost: %q", got)
	}
	calls := h.calls("getUpdates")
	if len(calls) < 3 || !strings.Contains(string(calls[1].Params), `"offset":0`) || strings.Contains(string(calls[2].Params), `"offset":0`) {
		t.Fatalf("offsets %s / %s", calls[1].Params, calls[2].Params)
	}
}

func TestWorkerRetriesAndDeadLetters(t *testing.T) {
	h := newHarness(t)
	h.user(42, "ayla_tg", "en")
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.pay.Down = true
	h.siteLink(orderA, userA, "rich", "rich", 1000)
	payer := int64(42)
	stored := updates.Classified{UpdateID: 999999, Kind: updates.KindPayment, Lane: updates.LanePayment, TgUserID: &payer,
		Payload: []byte(`{"from":{"id":42},"currency":"XTR","total_amount":1000,"invoice_payload":"` + h.invoicePayload(orderA) +
			`","telegram_payment_charge_id":"stxn_x","provider_payment_charge_id":null}`)}
	if err := pgx.BeginFunc(h.ctx, h.db.Pool, func(tx pgx.Tx) error {
		_, err := h.intake.Store(h.ctx, tx, []updates.Classified{stored})
		return err
	}); err != nil {
		t.Fatal(err)
	}
	for range 3 {
		if err := h.workers.DrainAll(h.ctx); err != nil {
			t.Fatal(err)
		}
		h.clock.Advance(10 * time.Minute)
	}
	var state, lastErr string
	var attempts int
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT state, attempts, last_error FROM updates WHERE update_id = 999999").Scan(&state, &attempts, &lastErr); err != nil {
		t.Fatal(err)
	}
	if state != "queued" || attempts != 3 || lastErr != "pay_unavailable" {
		t.Fatalf("payment while pay is down: %s %d %s", state, attempts, lastErr)
	}
	h.pay.Down = false
	if err := h.workers.DrainAll(h.ctx); err != nil {
		t.Fatal(err)
	}
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT state FROM updates WHERE update_id = 999999").Scan(&state); err != nil || state != "done" {
		t.Fatalf("payment not processed after pay returned: %s", state)
	}
	if len(h.pay.PaymentBodies) != 1 {
		t.Fatal("payment not delivered")
	}
}
