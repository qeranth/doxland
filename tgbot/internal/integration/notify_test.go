package integration_test

import (
	"strconv"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/notify"
)

func note(kind string, fields map[string]any) map[string]any {
	n := map[string]any{"id": "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b00", "type": kind, "created_at": "2026-11-04T10:00:00Z",
		"updated_at": "2026-11-04T10:00:00Z", "read": false, "count": 1, "actor": nil, "paste": nil, "comment_id": nil, "codes": []string{},
		"threshold": nil, "badge": nil, "contest": nil, "event": nil}
	for k, v := range fields {
		n[k] = v
	}
	return n
}

func actor(name string) map[string]any {
	return map[string]any{"user_id": userB, "username": name, "rank": nil}
}

func paste(id string, title any, protected bool) map[string]any {
	return map[string]any{"id": id, "title": title, "protected": protected}
}

func (h *harness) notifyRun() {
	h.t.Helper()
	if err := h.notifier.RunOnce(h.ctx); err != nil {
		h.t.Fatalf("notify run: %v", err)
	}
	h.clock.Advance(1100 * time.Millisecond)
	h.sender.PrivateStep(h.ctx)
}

func TestNotificationDigestInTheBotLocale(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	if _, err := h.db.Pool.Exec(h.ctx, "UPDATE users SET language_code = 'tr' WHERE tag = $1", h.tag(42)); err != nil {
		t.Fatal(err)
	}
	before := len(h.botMessages(42))
	h.core.Notify(userA, note("comment", map[string]any{"actor": actor("deniz_ops"),
		"paste": paste("AAAAAAAAAAA1", "grocery\u202e list\x07\n  for sunday", false)}))
	h.core.Notify(userA, note("reaction", map[string]any{"count": 3, "paste": paste("SECRETPASTE1", "my secret plans", true)}))
	h.core.Notify(userA, note("follow", map[string]any{"actor": actor("Not Valid!")}))
	h.core.Notify(userA, note("teleport", map[string]any{"actor": actor("deniz_ops")}))
	last := h.core.Notify(userA, note("contest", map[string]any{"contest": map[string]any{"week": "2026-11-02", "theme": "cats", "place": 2},
		"event": "place"}))
	h.notifyRun()
	msgs := h.botMessages(42)
	if len(msgs) != before+1 {
		t.Fatalf("want one digest, got %d new messages", len(msgs)-before)
	}
	got := msgs[len(msgs)-1]
	want := strings.Join([]string{
		"doxland'de yeni:",
		`· deniz_ops, "grocery list for sunday" için yorum yaptı`,
		"· şifreli paste'lerinizden birinde bir şey oldu.",
		"· biri sizi takip etmeye başladı",
		`· "cats" yarışması: katılımınızın sırası: 2`,
	}, "\n")
	if got.Text != want {
		t.Fatalf("digest:\n%s\nwant:\n%s", got.Text, want)
	}
	if strings.Contains(got.Text, "secret") || strings.Contains(got.Text, "SECRETPASTE1") {
		t.Fatal("a protected paste leaked into Telegram")
	}
	kb := got.ReplyMarkup.InlineKeyboard
	if len(kb) != 1 || len(kb[0]) != 1 || kb[0][0].URL != base+"/inbox" || kb[0][0].Text != "gelen kutusunu aç" {
		t.Fatalf("button %+v", kb)
	}
	if h.core.Acked != last || h.core.PendingNotes() != 0 {
		t.Fatalf("acked %d of %d", h.core.Acked, last)
	}
	if n := h.count("SELECT count(*) FROM bot_state WHERE notify_after = $1 AND notify_run_at IS NOT NULL", last); n != 1 {
		t.Fatal("cursor not stored")
	}
	if h.reg.Value("doxland_tg_notify_dm_total", "sent") != 1 || h.reg.Value("doxland_tg_notify_items_total") != 5 {
		t.Fatal("metrics")
	}
	payload := h.sealedPayload("ops", "dm:notify:"+userA+":"+strconv.FormatInt(last, 10))
	if !strings.Contains(payload, "cats") {
		t.Fatal("the queued DM must be readable through its sealed payload")
	}
}

func TestDigestShowsTenItemsAndCountsTheRest(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	for i := range 13 {
		h.core.Notify(userA, note("milestone", map[string]any{"threshold": 10, "paste": paste(strconv.Itoa(i), "p"+strconv.Itoa(i), false)}))
	}
	h.notifyRun()
	got := h.last(42).Text
	lines := strings.Split(got, "\n")
	if lines[0] != "new on doxland:" || len(lines) != 13 || lines[1] != `· "p0" reached 10 views` || lines[12] != "more in your inbox: 3" {
		t.Fatalf("digest:\n%s", got)
	}
}

func TestDigestIsIdempotentPerAccountAndSeq(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.core.Notify(userA, note("badge", map[string]any{"badge": "first_paste"}))
	if err := h.notifier.RunOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	ops := h.count("SELECT count(*) FROM ops WHERE kind = 'dm' AND idem_key LIKE 'dm:notify:%'")
	if _, err := h.db.Pool.Exec(h.ctx, "UPDATE bot_state SET notify_after = 0"); err != nil {
		t.Fatal(err)
	}
	h.core.Notify(userA, note("badge", map[string]any{"badge": "first_paste"}))
	if err := h.notifier.RunOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	if n := h.count("SELECT count(*) FROM ops WHERE kind = 'dm' AND idem_key LIKE 'dm:notify:%'"); n != ops+1 || ops != 1 {
		t.Fatalf("dm ops %d then %d", ops, n)
	}
}

func TestUnlinkedAndBlockedAccountsGetNothing(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.core.Notify(userB, note("follow", map[string]any{"actor": actor("ayla_dev")}))
	if _, err := h.db.Pool.Exec(h.ctx, "UPDATE users SET blocked_bot = true WHERE tag = $1", h.tag(42)); err != nil {
		t.Fatal(err)
	}
	h.core.Notify(userA, note("follow", map[string]any{"actor": actor("deniz_ops")}))
	h.notifyRun()
	if n := h.count("SELECT count(*) FROM ops WHERE idem_key LIKE 'dm:notify:%'"); n != 0 {
		t.Fatalf("%d digests queued", n)
	}
	if h.reg.Value("doxland_tg_notify_dm_total", "unlinked") != 1 || h.reg.Value("doxland_tg_notify_dm_total", "blocked") != 1 {
		t.Fatal("skip metrics")
	}
	if h.core.PendingNotes() != 0 {
		t.Fatal("skipped items must still be acknowledged")
	}
}

func TestNothingRendersMeansNoMessage(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	before := len(h.botMessages(42))
	h.core.Notify(userA, note("comment", map[string]any{"actor": actor("deniz_ops")}))
	h.core.Notify(userA, note("contest", map[string]any{"contest": map[string]any{"week": "2026-11-02", "theme": "cats"}, "event": "exploded"}))
	h.notifyRun()
	if len(h.botMessages(42)) != before || h.reg.Value("doxland_tg_notify_dm_total", "skipped") != 1 {
		t.Fatal("an empty digest was sent")
	}
}

func TestLinkStateIsReportedToCore(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	if err := h.notifier.ReportLinks(h.ctx); err != nil {
		t.Fatal(err)
	}
	if linked, ok := h.core.LinkState(userA); !ok || !linked {
		t.Fatal("link not reported")
	}
	if n := h.count("SELECT count(*) FROM notify_links"); n != 0 {
		t.Fatal("reported rows must be removed")
	}
	if _, err := h.links.Unlink(h.ctx, userA, testActor(userA, "ayla_dev"), ""); err != nil {
		t.Fatal(err)
	}
	h.core.SetDown(true)
	if err := h.notifier.ReportLinks(h.ctx); err != nil {
		t.Fatal(err)
	}
	if n := h.count("SELECT count(*) FROM notify_links WHERE attempts = 1 AND next_at > $1 AND last_error = 'service_unavailable'", h.clock.Now()); n != 1 {
		t.Fatal("a failed report must be retried later")
	}
	h.core.SetDown(false)
	h.clock.Advance(time.Hour)
	if err := h.notifier.ReportLinks(h.ctx); err != nil {
		t.Fatal(err)
	}
	if linked, ok := h.core.LinkState(userA); !ok || linked {
		t.Fatal("unlink not reported")
	}
	h.core.Unknown = map[string]bool{userB: true}
	if _, err := h.db.Pool.Exec(h.ctx, "INSERT INTO notify_links (user_id, linked) VALUES ($1, true)", userB); err != nil {
		t.Fatal(err)
	}
	if err := h.notifier.ReportLinks(h.ctx); err != nil {
		t.Fatal(err)
	}
	if n := h.count("SELECT count(*) FROM notify_links"); n != 0 || h.reg.Value("doxland_tg_notify_link_reports_total", "gone") != 1 {
		t.Fatal("an account core does not know must be dropped")
	}
}

func TestSealedKeyServicePausesTheBot(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	h.core.Notify(userA, note("follow", map[string]any{"actor": actor("deniz_ops")}))
	h.keyd.SetUnsealed(false)
	h.keys.PollOnce(h.ctx)
	if h.keys.Ready() {
		t.Fatal("ready while sealed")
	}
	if err := h.notifier.RunOnce(h.ctx); err == nil {
		t.Fatal("a digest was queued while the key service is sealed")
	}
	h.send(42, "/status")
	if err := h.intake.PollOnce(h.ctx); err == nil {
		t.Fatal("updates must stay at Telegram while sealed")
	}
	if err := h.workers.DrainAll(h.ctx); err != nil {
		t.Fatal(err)
	}
	if next := h.sender.PrivateStep(h.ctx); next <= 0 {
		t.Fatal("sender must idle while sealed")
	}
	h.keyd.SetUnsealed(true)
	h.keys.PollOnce(h.ctx)
	h.notifyRun()
	h.pump()
	if !strings.Contains(h.last(42).Text, "deniz_ops") && !strings.Contains(strings.Join(texts(h.botMessages(42)), "\n"), "deniz_ops") {
		t.Fatal("the digest must be delivered after unsealing")
	}
}

func texts(ms []msg) []string {
	out := make([]string, len(ms))
	for i, m := range ms {
		out[i] = m.Text
	}
	return out
}

func TestNoTelegramPlaintextAtRest(t *testing.T) {
	h := newHarness(t)
	const handle = "Canary_Handle_Q9"
	h.linkUser(userA, "ayla_dev", 4242424242, handle)
	h.send(4242424242, "/status")
	h.pump()
	h.core.Notify(userA, note("comment", map[string]any{"actor": actor("deniz_ops"), "paste": paste("AAAAAAAAAAA1", "canary title zq7", false)}))
	h.notifyRun()
	rows, err := h.db.Owner.Query(h.ctx, "SELECT table_name FROM information_schema.tables WHERE table_schema = $1 AND table_type = 'BASE TABLE'",
		h.db.Schema)
	if err != nil {
		t.Fatal(err)
	}
	var tables []string
	for rows.Next() {
		var name string
		if err := rows.Scan(&name); err != nil {
			t.Fatal(err)
		}
		tables = append(tables, name)
	}
	rows.Close()
	for _, table := range tables {
		var dump *string
		if err := h.db.Owner.QueryRow(h.ctx, "SELECT string_agg(row_to_json(t)::text, '\n') FROM "+table+" t").Scan(&dump); err != nil {
			t.Fatal(err)
		}
		if dump == nil {
			continue
		}
		for _, canary := range []string{"4242424242", handle, strings.ToLower(handle), "canary title zq7", "deniz_ops"} {
			if strings.Contains(*dump, canary) {
				t.Errorf("table %s holds %q in clear", table, canary)
			}
		}
	}
	if len(tables) < 10 {
		t.Fatalf("only %d tables scanned", len(tables))
	}
	if notify.Clean("a\u202eb\u200bc", 10) != "abc" {
		t.Fatal("format characters must be removed")
	}
}

func TestMessageNoticesAreThrottledAcrossRestartsAndTitlesStayInert(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	before := len(h.botMessages(42))
	h.core.Notify(userA, note("message", map[string]any{"count": 2}))
	h.core.Notify(userA, note("today", map[string]any{"paste": paste("AAAAAAAAAAA1", "visit https://example.invalid @someone #tag /start", false)}))
	h.notifyRun()
	msgs := h.botMessages(42)
	if len(msgs) != before+1 {
		t.Fatalf("want one notice, got %d", len(msgs)-before)
	}
	got := msgs[len(msgs)-1]
	want := "new on doxland:\n· you have new messages on doxland.\n" +
		"· your paste visit https://example.invalid @someone #tag /start is the paste of the day on doxland."
	if got.Text != want {
		t.Fatalf("notice:\n%s\nwant:\n%s", got.Text, want)
	}
	for _, e := range got.Entities {
		if e.Type != "code" {
			t.Fatalf("Telegram turned part of the notice into %s", e.Type)
		}
	}
	kb := got.ReplyMarkup.InlineKeyboard
	if len(kb) != 1 || len(kb[0]) != 2 || kb[0][1].URL != base+"/messages" || kb[0][1].Text != "open messages" {
		t.Fatalf("buttons %+v", kb)
	}
	if n := h.count("SELECT count(*) FROM notify_throttle WHERE kind = 'message'"); n != 1 {
		t.Fatalf("throttle rows %d", n)
	}
	h.core.Notify(userA, note("message", nil))
	h.notifyRun()
	if len(h.botMessages(42)) != before+1 || h.reg.Value("doxland_tg_notify_throttled_total", "message") != 1 {
		t.Fatal("a second message notice within 30 minutes")
	}
	h.clock.Advance(notify.MessageEvery)
	h.core.Notify(userA, note("message", nil))
	h.notifyRun()
	if len(h.botMessages(42)) != before+2 {
		t.Fatal("no message notice after the interval")
	}
	h.clock.Advance(notify.MessageEvery + time.Minute)
	h.notifyRun()
	if n := h.count("SELECT count(*) FROM notify_throttle"); n != 0 {
		t.Fatalf("stale throttle rows kept: %d", n)
	}
}

func TestGroupAndFriendNoticesKeepTheirOwnIntervalsAndNoNames(t *testing.T) {
	h := newHarness(t)
	h.linkUser(userA, "ayla_dev", 42, "ayla_tg")
	before := len(h.botMessages(42))
	h.core.Notify(userA, note("group", map[string]any{"count": 3}))
	h.core.Notify(userA, note("group_invite", nil))
	h.core.Notify(userA, note("friend_request", nil))
	h.core.Notify(userA, note("friend_request", map[string]any{"actor": actor("deniz_ops")}))
	h.notifyRun()
	msgs := h.botMessages(42)
	if len(msgs) != before+1 {
		t.Fatalf("want one notice, got %d", len(msgs)-before)
	}
	got := msgs[len(msgs)-1]
	want := "new on doxland:\n· you have new messages in your doxland groups.\n· you were invited to a group on doxland.\n" +
		"· you have a new friend request on doxland."
	if got.Text != want || strings.Contains(got.Text, "deniz_ops") || len(got.Entities) != 0 {
		t.Fatalf("notice:\n%s", got.Text)
	}
	kb := got.ReplyMarkup.InlineKeyboard
	if len(kb) != 1 || len(kb[0]) != 2 || kb[0][0].URL != base+"/groups/invites" || kb[0][1].URL != base+"/friends/requests" ||
		kb[0][0].Text != "open groups" || kb[0][1].Text != "open friends" {
		t.Fatalf("buttons %+v", kb)
	}
	if h.count("SELECT count(*) FROM notify_throttle WHERE kind IN ('group', 'friend')") != 2 ||
		h.reg.Value("doxland_tg_notify_dropped_total", "friend", "named") != 1 ||
		h.reg.Value("doxland_tg_notify_total", "group") != 1 || h.reg.Value("doxland_tg_notify_total", "friend") != 1 {
		t.Fatal("throttle rows or counters wrong")
	}
	h.core.Notify(userA, note("group", nil))
	h.core.Notify(userA, note("friend_accepted", nil))
	h.core.Notify(userA, note("message", nil))
	h.notifyRun()
	msgs = h.botMessages(42)
	if len(msgs) != before+2 || msgs[len(msgs)-1].Text != "new on doxland:\n· you have new messages on doxland." {
		t.Fatalf("throttled kinds were sent again: %q", msgs[len(msgs)-1].Text)
	}
	if h.reg.Value("doxland_tg_notify_throttled_total", "group") != 1 || h.reg.Value("doxland_tg_notify_throttled_total", "friend") != 1 {
		t.Fatal("throttles not counted per kind")
	}
	h.clock.Advance(notify.MessageEvery)
	h.notifier.Messages = false
	h.core.Notify(userA, note("group", nil))
	h.core.Notify(userA, note("message_waiting", nil))
	h.core.Notify(userA, note("friend_accepted", nil))
	h.notifyRun()
	msgs = h.botMessages(42)
	if len(msgs) != before+3 || msgs[len(msgs)-1].Text != "new on doxland:\n· someone accepted your friend request on doxland." {
		t.Fatalf("with messages off: %q", msgs[len(msgs)-1].Text)
	}
	if kb := msgs[len(msgs)-1].ReplyMarkup.InlineKeyboard; len(kb) != 1 || len(kb[0]) != 1 || kb[0][0].URL != base+"/friends" {
		t.Fatalf("buttons with messages off %+v", kb)
	}
	if h.reg.Value("doxland_tg_notify_dropped_total", "group", "off") != 1 || h.reg.Value("doxland_tg_notify_dropped_total", "message", "off") != 1 {
		t.Fatal("switched-off kinds not counted")
	}
}
