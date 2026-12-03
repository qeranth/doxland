package integration_test

import (
	"context"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/channel"
	"doxland/tgbot/internal/fakeapi"
	"doxland/tgbot/internal/testkit"
)

const authorID = "0199a2b4-1c3d-7e5f-8a9b-00000000a001"

func author(p *testkit.Paste) {
	p.AuthorID, p.AuthorName = authorID, "alice_01"
}

func (h *harness) publish(id string, mutate func(*testkit.Paste)) msg {
	h.t.Helper()
	h.paste(id, mutate)
	h.settle()
	h.wantState(id, "tracking", "holding")
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.wantState(id, "tracking", "scan")
	h.clean(id)
	h.settle()
	h.clock.Advance(11 * time.Second)
	h.settle()
	h.wantState(id, "live", "")
	return h.announced(id)
}

func TestAnnouncementLifecycle(t *testing.T) {
	h := newHarness(t)
	m := h.publish(testkit.ID(1), author)
	want := "notes AAAAAAAAAAA1 · open\ntext · english · lines: 12 · 2.0 KiB\nby alice_01"
	if m.Text != want {
		t.Fatalf("post %q", m.Text)
	}
	var links []string
	for _, e := range m.Entities {
		if e.Type == "text_link" {
			links = append(links, e.URL)
		}
	}
	if len(m.Entities) != 3 || len(links) != 2 || links[0] != base+"/p/"+testkit.ID(1) || links[1] != base+"/u/alice_01" {
		t.Fatalf("entities %+v", m.Entities)
	}
	if m.ReplyMarkup == nil || m.ReplyMarkup.InlineKeyboard[0][0].Text != "open" {
		t.Fatalf("keyboard %+v", m.ReplyMarkup)
	}
	call := h.calls("sendMessage")
	if len(call) != 1 || !strings.Contains(string(call[0].Params), `"link_preview_options":{"is_disabled":true}`) ||
		!strings.Contains(string(call[0].Params), `"parse_mode":"HTML"`) {
		t.Fatalf("send params %s", call[0].Params)
	}
	h.core.Update(testkit.ID(1), func(p *testkit.Paste) { p.Title = "renamed <b>notes</b>" })
	h.core.Feed(testkit.ID(1), "", "edited")
	h.settle()
	edited := h.channelPosts()[0]
	if !strings.HasPrefix(edited.Text, "renamed <b>notes</b> · open\n") {
		t.Fatalf("edit not applied: %q", edited.Text)
	}
	h.core.Feed(testkit.ID(1), "", "edited")
	h.settle()
	if n := len(h.calls("editMessageText")); n != 1 {
		t.Fatalf("unchanged facts edited the post %d times", n)
	}
	h.core.Update(testkit.ID(1), func(p *testkit.Paste) { p.Status = "deleted" })
	h.core.Feed(testkit.ID(1), "", "deleted")
	h.settle()
	h.wantState(testkit.ID(1), "retracted", "gone")
	if len(h.channelPosts()) != 0 {
		t.Fatal("deleted paste still in the channel")
	}
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'deleted'"); n != 1 {
		t.Fatalf("channel message state")
	}
}

func TestQuickDeleteNeverPosts(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(2), author)
	h.settle()
	h.core.Update(testkit.ID(2), func(p *testkit.Paste) { p.Status = "deleted"; p.Verdict = "clean" })
	h.core.Feed(testkit.ID(2), "", "deleted")
	h.settle()
	h.clock.Advance(10 * time.Minute)
	h.settle()
	h.wantState(testkit.ID(2), "dropped", "gone")
	if len(h.calls("sendMessage")) != 0 {
		t.Fatal("deleted paste posted")
	}
}

func TestNeverAnnounced(t *testing.T) {
	h := newHarness(t)
	cases := map[string]struct {
		mutate func(*testkit.Paste)
		state  string
		reason string
	}{
		"unlisted":  {func(p *testkit.Paste) { p.Visibility = "unlisted" }, "skipped", "not_public"},
		"private":   {func(p *testkit.Paste) { p.Visibility = "private" }, "skipped", "not_public"},
		"encrypted": {func(p *testkit.Paste) { p.Encrypted = true }, "skipped", "protected"},
		"password":  {func(p *testkit.Paste) { p.HasPassword = true }, "skipped", "protected"},
		"burn":      {func(p *testkit.Paste) { p.BurnAfterRead = true }, "skipped", "protected"},
		"views":     {func(p *testkit.Paste) { n := int64(3); p.MaxViews = &n }, "skipped", "protected"},
		"bio":       {func(p *testkit.Paste) { p.Purpose = testkit.Str("bio") }, "skipped", "protected"},
		"expiring": {func(p *testkit.Paste) {
			e := h.clock.Now().Add(50 * time.Minute)
			p.ExpiresAt = &e
		}, "skipped", "expiring"},
		"flagged":    {func(p *testkit.Paste) { p.BlockingFlags = []string{"personal_data"} }, "skipped", "flagged"},
		"secret":     {func(p *testkit.Paste) { p.BlockingFlags = []string{"secret_leak"} }, "skipped", "flagged"},
		"reported":   {func(p *testkit.Paste) { p.OpenReports = 1 }, "skipped", "reported"},
		"hidden":     {func(p *testkit.Paste) { p.Status = "hidden" }, "skipped", "moderated"},
		"removed":    {func(p *testkit.Paste) { p.Status = "removed" }, "skipped", "moderated"},
		"banned":     {func(p *testkit.Paste) { author(p); p.Banned = true }, "skipped", "author"},
		"restricted": {func(p *testkit.Paste) { author(p); p.Restricted = true }, "skipped", "author"},
		"suppressed": {func(p *testkit.Paste) { p.Suppressed = true }, "skipped", "suppressed"},
		"incomplete": {func(p *testkit.Paste) { p.Verdict = "incomplete" }, "skipped", "scan"},
		"pending":    {func(p *testkit.Paste) {}, "skipped", "scan"},
	}
	i := 100
	ids := map[string]string{}
	for name, c := range cases {
		i++
		id := testkit.ID(i)
		ids[name] = id
		h.paste(id, func(p *testkit.Paste) {
			if name != "pending" && name != "incomplete" {
				p.Verdict = "clean"
			}
			c.mutate(p)
		})
	}
	h.settle()
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.clock.Advance(6 * time.Hour)
	h.settle()
	for name, c := range cases {
		gotState, gotReason := h.state(ids[name])
		if gotState != c.state || gotReason != c.reason {
			t.Errorf("%s: %s/%s, want %s/%s", name, gotState, gotReason, c.state, c.reason)
		}
	}
	if n := len(h.calls("sendMessage")); n != 0 {
		t.Fatalf("%d posts for ineligible pastes", n)
	}
}

func TestRetractionsPropagate(t *testing.T) {
	h := newHarness(t)
	causes := []struct {
		name   string
		apply  func(id string)
		reason string
	}{
		{"flag", func(id string) {
			h.core.Update(id, func(p *testkit.Paste) { p.BlockingFlags = []string{"malicious_link"} })
			h.core.Feed(id, "", "flag")
		}, "flagged"},
		{"hide", func(id string) {
			h.core.Update(id, func(p *testkit.Paste) { p.Status = "hidden" })
			h.core.Feed(id, "", "status")
		}, "moderated"},
		{"severe report", func(id string) {
			h.core.Update(id, func(p *testkit.Paste) { p.OpenReports, p.SevereReports = 1, 1 })
			h.core.Feed(id, "", "report")
		}, "reported"},
		{"suppression", func(id string) {
			h.core.Update(id, func(p *testkit.Paste) { p.Suppressed = true })
			h.core.Feed(id, "", "suppression")
		}, "suppressed"},
		{"visibility", func(id string) {
			h.core.Update(id, func(p *testkit.Paste) { p.Visibility = "unlisted" })
			h.core.Feed(id, "", "edited")
		}, "not_public"},
	}
	for i, c := range causes {
		id := testkit.ID(200 + i)
		h.publish(id, nil)
		c.apply(id)
		h.settle()
		h.wantState(id, "retracted", c.reason)
		for _, m := range h.channelPosts() {
			if containsID(m, id) {
				t.Fatalf("%s: post still live", c.name)
			}
		}
		h.clock.Advance(time.Hour)
	}
	id := testkit.ID(299)
	h.publish(id, nil)
	h.core.Update(id, func(p *testkit.Paste) { p.OpenReports = 1 })
	h.core.Feed(id, "", "report")
	h.settle()
	h.wantState(id, "live", "")
}

func TestBanRetractsAllAuthorPosts(t *testing.T) {
	h := newHarness(t)
	h.publish(testkit.ID(300), author)
	h.clock.Advance(30 * time.Minute)
	h.publish(testkit.ID(301), author)
	h.clock.Advance(8 * 24 * time.Hour)
	for _, id := range []string{testkit.ID(300), testkit.ID(301)} {
		h.core.Update(id, func(p *testkit.Paste) { p.Banned = true })
	}
	h.core.Feed("", authorID, "ban")
	h.settle()
	h.wantState(testkit.ID(300), "retracted", "author")
	h.wantState(testkit.ID(301), "retracted", "author")
	if len(h.channelPosts()) != 0 {
		t.Fatal("banned author's posts stay")
	}
}

func TestExpiryRetracts(t *testing.T) {
	h := newHarness(t)
	h.publish(testkit.ID(400), func(p *testkit.Paste) {
		e := h.clock.Now().Add(3 * time.Hour)
		p.ExpiresAt = &e
	})
	h.clock.Advance(3 * time.Hour)
	h.settle()
	h.wantState(testkit.ID(400), "retracted", "expired")
}

func TestDigestBurstAndItemRemoval(t *testing.T) {
	h := newHarness(t)
	var ids []string
	for i := range 5 {
		id := testkit.ID(500 + i)
		ids = append(ids, id)
		h.paste(id, func(p *testkit.Paste) { p.Verdict = "clean"; p.Title = "burst " + id })
	}
	h.settle()
	h.clock.Advance(121 * time.Second)
	h.settle()
	posts := h.channelPosts()
	if len(posts) != 1 || !strings.HasPrefix(posts[0].Text, "new pastes\n1. burst ") || strings.Count(posts[0].Text, "\n") != 5 {
		t.Fatalf("digest %+v", posts)
	}
	if len(posts[0].ReplyMarkup.InlineKeyboard) != 1 || len(posts[0].ReplyMarkup.InlineKeyboard[0]) != 5 {
		t.Fatalf("digest buttons %+v", posts[0].ReplyMarkup)
	}
	h.core.Update(ids[1], func(p *testkit.Paste) { p.Status = "removed" })
	h.core.Feed(ids[1], "", "status")
	h.settle()
	post := h.channelPosts()[0]
	if !strings.Contains(post.Text, "\n2. [removed]\n") || len(post.ReplyMarkup.InlineKeyboard[0]) != 4 {
		t.Fatalf("item removal %q", post.Text)
	}
	h.wantState(ids[1], "retracted", "moderated")
	for _, id := range ids {
		if id == ids[1] {
			continue
		}
		h.core.Update(id, func(p *testkit.Paste) { p.Status = "deleted" })
		h.core.Feed(id, "", "deleted")
	}
	h.settle()
	if len(h.channelPosts()) != 0 {
		t.Fatal("fully retracted digest not deleted")
	}
	for _, id := range ids {
		if s, _ := h.state(id); s != "retracted" {
			t.Fatalf("%s %s", id, s)
		}
	}
}

func TestCapsPerAuthorAndNetwork(t *testing.T) {
	h := newHarness(t)
	for i := range 4 {
		id := testkit.ID(600 + i)
		h.paste(id, func(p *testkit.Paste) { author(p); p.Verdict = "clean" })
		h.clock.Advance(time.Second)
	}
	h.settle()
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.wantState(testkit.ID(603), "skipped", "capped")
	for i := range 3 {
		if s, _ := h.state(testkit.ID(600 + i)); s != "live" {
			t.Fatalf("paste %d %s", i, s)
		}
	}
	tag := "abcdefabcdefabcd"
	for i := range 6 {
		id := testkit.ID(700 + i)
		h.paste(id, func(p *testkit.Paste) { p.Verdict = "clean"; p.NetworkTag = &tag })
		h.clock.Advance(time.Second)
	}
	h.settle()
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.wantState(testkit.ID(705), "skipped", "capped")
}

func TestRanksNeverChangeDecisions(t *testing.T) {
	results := map[string][]string{}
	for _, rank := range []string{"", "rich", "elite"} {
		h := newHarness(t)
		var r *string
		if rank != "" {
			r = testkit.Str(rank)
		}
		for i := range 5 {
			id := testkit.ID(800 + i)
			h.paste(id, func(p *testkit.Paste) { author(p); p.Rank = r; p.Verdict = "clean" })
		}
		h.paste(testkit.ID(805), func(p *testkit.Paste) { author(p); p.Rank = r; p.BlockingFlags = []string{"spam"} })
		h.settle()
		h.clock.Advance(121 * time.Second)
		h.settle()
		var states []string
		for i := range 6 {
			s, reason := h.state(testkit.ID(800 + i))
			states = append(states, s+"/"+reason)
		}
		results[rank] = states
		post := h.channelPosts()
		if len(post) != 1 {
			t.Fatalf("rank %q: %d posts", rank, len(post))
		}
		if rank != "" && !strings.Contains(post[0].Text, "["+rank+"]") {
			t.Fatalf("badge missing for %s: %q", rank, post[0].Text)
		}
	}
	for _, rank := range []string{"rich", "elite"} {
		for i := range results[""] {
			if results[rank][i] != results[""][i] {
				t.Fatalf("rank %s changed decisions: %v vs %v", rank, results[rank], results[""])
			}
		}
	}
}

func TestRateLimitPausesChannel(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(900), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.fault("sendMessage", "429", 30, 1)
	h.clock.Advance(121 * time.Second)
	h.settle()
	if len(h.channelPosts()) != 0 {
		t.Fatal("posted despite 429")
	}
	var paused *time.Time
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT channel_paused_until FROM bot_state").Scan(&paused); err != nil || paused == nil {
		t.Fatalf("pause not stored: %v", err)
	}
	if n := h.count("SELECT attempts FROM ops WHERE kind = 'send'"); n != 0 {
		t.Fatalf("429 counted as an attempt: %d", n)
	}
	h.clock.Advance(31 * time.Second)
	h.settle()
	if len(h.channelPosts()) != 1 {
		t.Fatal("not posted after the pause")
	}
}

func TestAmbiguousSendEndsWithOnePost(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(950), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.fault("sendMessage", "reset_after", 0, 1)
	h.clock.Advance(121 * time.Second)
	h.settle()
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'ambiguous'"); n != 1 {
		t.Fatalf("ambiguous rows %d", n)
	}
	if err := h.sender.ReconcileOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	for range 4 {
		h.settle()
		h.clock.Advance(3 * time.Second)
	}
	live := h.channelPosts()
	if len(live) != 1 {
		t.Fatalf("%d live posts after resolving an ambiguous send", len(live))
	}
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'deleted'"); n != 1 {
		t.Fatal("duplicate not recorded as deleted")
	}
	if n := len(h.botMessages(fakeapi.ProbeID)); n != 0 {
		t.Fatalf("probe copies left: %d", n)
	}
	if n := len(h.calls("forwardMessage")); n != 1 {
		t.Fatalf("%d probes", n)
	}
	if h.reg.Value("doxland_tg_ambiguous_total", "resolved_duplicate") != 1 {
		t.Fatal("duplicate metric")
	}
	h.wantState(testkit.ID(950), "live", "")
}

func TestAmbiguousWithoutLandedPost(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(960), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.fault("sendMessage", "500", 0, 1)
	h.clock.Advance(121 * time.Second)
	h.settle()
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'ambiguous'"); n != 1 {
		t.Fatalf("ambiguous rows %d", n)
	}
	if err := h.sender.ReconcileOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if len(h.channelPosts()) != 1 || h.count("SELECT count(*) FROM channel_messages WHERE state = 'vanished'") != 1 {
		t.Fatal("clean resolution")
	}
}

func TestAmbiguousWithoutProbeChatIsOrphaned(t *testing.T) {
	h := newHarness(t, withoutProbe)
	h.paste(testkit.ID(970), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.fault("sendMessage", "reset_after", 0, 1)
	h.clock.Advance(121 * time.Second)
	h.settle()
	if err := h.sender.ReconcileOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'orphaned'"); n != 1 {
		t.Fatal("not orphaned")
	}
	if h.reg.Value("doxland_tg_ambiguous_total", "orphaned") != 1 {
		t.Fatal("orphan metric")
	}
}

func TestOldPostEditedToRemoved(t *testing.T) {
	h := newHarness(t)
	m := h.publish(testkit.ID(980), nil)
	h.ctl("POST", "/chats/-1001000000001/age", map[string]any{"message_id": m.MessageID, "hours": 49})
	h.core.Update(testkit.ID(980), func(p *testkit.Paste) { p.Status = "removed" })
	h.core.Feed(testkit.ID(980), "", "status")
	h.settle()
	posts := h.channelPosts()
	if len(posts) != 1 || posts[0].Text != "[removed]" || (posts[0].ReplyMarkup != nil && len(posts[0].ReplyMarkup.InlineKeyboard) != 0) {
		t.Fatalf("edit_removed %+v", posts)
	}
	h.wantState(testkit.ID(980), "retracted", "moderated")
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'retracted'"); n != 1 {
		t.Fatal("message state")
	}
}

func TestManuallyRemovedPostVanishes(t *testing.T) {
	h := newHarness(t)
	m := h.publish(testkit.ID(985), nil)
	if err := h.bot.Call(h.ctx, "deleteMessage", map[string]any{"chat_id": fakeapi.ChannelID, "message_id": m.MessageID}, nil); err != nil {
		t.Fatal(err)
	}
	h.core.Update(testkit.ID(985), func(p *testkit.Paste) { p.Status = "deleted" })
	h.core.Feed(testkit.ID(985), "", "deleted")
	h.settle()
	h.wantState(testkit.ID(985), "retracted", "gone")
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'vanished'"); n != 1 {
		t.Fatal("vanished")
	}
}

func TestRetractionsRunFirst(t *testing.T) {
	h := newHarness(t)
	h.publish(testkit.ID(990), nil)
	h.paste(testkit.ID(991), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.clock.Advance(121 * time.Second)
	h.core.Update(testkit.ID(990), func(p *testkit.Paste) { p.Status = "deleted" })
	h.core.Feed(testkit.ID(990), "", "deleted")
	if _, err := h.announcer.FeedOnce(h.ctx); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if _, err := h.announcer.DecideOnce(h.ctx); err != nil {
			t.Fatal(err)
		}
	}
	h.clock.Advance(11 * time.Second)
	h.sender.ChannelStep(h.ctx)
	var order []string
	for _, c := range h.calls("") {
		if c.Method == "deleteMessage" || c.Method == "sendMessage" {
			order = append(order, c.Method)
		}
	}
	if len(order) < 3 || order[1] != "deleteMessage" || order[2] != "sendMessage" {
		t.Fatalf("order %v", order)
	}
}

func TestChannelRightsLostPauses(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(995), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.ctl("POST", "/chats/-1001000000001/rights", map[string]any{"can_post_messages": false, "can_edit_messages": false, "can_delete_messages": false})
	h.clock.Advance(121 * time.Second)
	h.settle()
	if h.rights {
		t.Fatal("rights not marked lost")
	}
	h.wantState(testkit.ID(995), "queued", "")
}

func TestFeedGapResync(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(1001), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.core.Prune(1)
	h.core.Put(&testkit.Paste{ID: testkit.ID(1002), CreatedAt: h.clock.Now(), Title: "missed", Verdict: "clean"})
	h.core.Feed(testkit.ID(1002), "", "verdict")
	h.settle()
	if h.core.Calls("recent") == 0 {
		t.Fatal("no resync after the gap")
	}
	var after int64
	if err := h.db.Pool.QueryRow(h.ctx, "SELECT feed_after FROM bot_state").Scan(&after); err != nil || after != 2 {
		t.Fatalf("feed_after %d %v", after, err)
	}
	for _, id := range []string{testkit.ID(1001), testkit.ID(1002)} {
		if s, _ := h.state(id); s == "" {
			t.Fatalf("%s not tracked after resync", id)
		}
	}
}

func TestCoreDownStopsDeciding(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(1100), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.core.SetDown(true)
	h.clock.Advance(121 * time.Second)
	if _, err := h.announcer.DecideOnce(h.ctx); err == nil {
		t.Fatal("decided without facts")
	}
	h.wantState(testkit.ID(1100), "tracking", "holding")
	h.core.SetDown(false)
	h.settle()
	h.wantState(testkit.ID(1100), "live", "")
	if h.core.BadCalls() != 0 {
		t.Fatal("unsigned or mis-signed calls to core")
	}
}

func TestHandleShownAndFreshness(t *testing.T) {
	h := newHarness(t)
	h.linkUser(authorID, "alice_01", 42, "alice_tg")
	m := h.publish(testkit.ID(1200), author)
	if !strings.HasSuffix(m.Text, "\nby @alice_tg") {
		t.Fatalf("handle not shown: %q", m.Text)
	}
	h.user(77, "alice_tg", "en")
	h.send(77, "/help")
	h.pump()
	h.settle()
	post := h.channelPosts()[0]
	if !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("stale handle still shown: %q", post.Text)
	}
	if n := h.count("SELECT count(*) FROM users WHERE username_tag = $1", h.usernameTag("alice_tg")); n != 1 {
		t.Fatal("username not unique")
	}
	h.user(42, "alice_new", "en")
	h.clock.Advance(2 * time.Hour)
	h.core.Feed(testkit.ID(1200), "", "edited")
	h.settle()
	post = h.channelPosts()[0]
	if !strings.HasSuffix(post.Text, "\nby @alice_new") {
		t.Fatalf("getChat refresh not applied: %q", post.Text)
	}
	if len(h.calls("getChat")) == 0 {
		t.Fatal("no getChat refresh")
	}
	if _, err := h.links.SetHidden(h.ctx, authorID, true, testActor(authorID, "alice_01")); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if post = h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("hidden handle shown: %q", post.Text)
	}
	if _, err := h.links.SetHidden(h.ctx, authorID, false, testActor(authorID, "alice_01")); err != nil {
		t.Fatal(err)
	}
	h.ctl("POST", "/users", map[string]any{"id": 42, "username": "alice_new", "first_name": "a", "blocked": true})
	h.clock.Advance(2 * time.Hour)
	h.core.Feed(testkit.ID(1200), "", "edited")
	h.settle()
	if post = h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("blocked user's handle shown: %q", post.Text)
	}
}

func TestAnnouncementsOffKeepsRetracting(t *testing.T) {
	h := newHarness(t)
	h.publish(testkit.ID(1300), nil)
	h.announcer.Enabled = false
	h.sender.Enabled = false
	h.paste(testkit.ID(1301), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.core.Update(testkit.ID(1300), func(p *testkit.Paste) { p.Status = "deleted" })
	h.core.Feed(testkit.ID(1300), "", "deleted")
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.wantState(testkit.ID(1300), "retracted", "gone")
	if len(h.channelPosts()) != 0 || len(h.calls("sendMessage")) != 1 {
		t.Fatal("posted while announcements are off")
	}
}

func TestPermanentSendFailureEndsStale(t *testing.T) {
	h := newHarness(t)
	h.paste(testkit.ID(1400), func(p *testkit.Paste) { p.Verdict = "clean" })
	h.settle()
	h.fault("sendMessage", "400", 0, 1)
	h.clock.Advance(121 * time.Second)
	h.settle()
	h.wantState(testkit.ID(1400), "tracking", "")
	if h.reg.Value("doxland_tg_posts_total", "single", "failed") != 1 {
		t.Fatal("failure not counted")
	}
	if n := h.count("SELECT count(*) FROM channel_messages WHERE state = 'vanished'"); n != 1 {
		t.Fatal("failed message not closed")
	}
	h.clock.Advance(6 * time.Hour)
	h.settle()
	h.wantState(testkit.ID(1400), "skipped", "stale")
	if len(h.channelPosts()) != 0 {
		t.Fatal("posted after a permanent failure")
	}
}

func TestWithdrawnHandleLeavesPostsOfAnyAge(t *testing.T) {
	h := newHarness(t)
	h.linkUser(authorID, "alice_01", 42, "alice_tg")
	if m := h.publish(testkit.ID(1260), author); !strings.HasSuffix(m.Text, "\nby @alice_tg") {
		t.Fatalf("handle not shown: %q", m.Text)
	}
	h.clock.Advance(8 * 24 * time.Hour)
	h.core.Update(testkit.ID(1260), func(p *testkit.Paste) { p.Title = "renamed after a week" })
	h.core.Feed(testkit.ID(1260), "", "edited")
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby @alice_tg") || strings.Contains(post.Text, "renamed after a week") {
		t.Fatalf("post older than the edit window changed: %q", post.Text)
	}
	if _, err := h.links.SetHidden(h.ctx, authorID, true, testActor(authorID, "alice_01")); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("hidden handle left on an old post: %q", post.Text)
	}
	if n := h.count("SELECT count(*) FROM announcements WHERE identity_changed"); n != 0 {
		t.Fatalf("%d identity marks left after the edit", n)
	}
	if _, err := h.links.SetHidden(h.ctx, authorID, false, testActor(authorID, "alice_01")); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("showing the handle again rewrote an old post: %q", post.Text)
	}
	if _, err := h.links.Unlink(h.ctx, authorID, testActor(authorID, "alice_01"), ""); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("unlinked handle shown: %q", post.Text)
	}
}

func TestUnlinkAndRenameReachOldPosts(t *testing.T) {
	h := newHarness(t)
	h.linkUser(authorID, "alice_01", 42, "alice_tg")
	h.publish(testkit.ID(1270), author)
	h.clock.Advance(30 * 24 * time.Hour)
	h.user(42, "alice_new", "en")
	h.send(42, "/help")
	h.pump()
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby @alice_new") {
		t.Fatalf("renamed handle not replaced on an old post: %q", post.Text)
	}
	if _, err := h.links.Unlink(h.ctx, authorID, testActor(authorID, "alice_01"), ""); err != nil {
		t.Fatal(err)
	}
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby alice_01") {
		t.Fatalf("unlinked handle left on an old post: %q", post.Text)
	}
}

func TestDailyRefreshReachesAuthorsOfOldPosts(t *testing.T) {
	h := newHarness(t)
	h.linkUser(authorID, "alice_01", 42, "alice_tg")
	h.publish(testkit.ID(1280), author)
	h.clock.Advance(30 * 24 * time.Hour)
	h.user(42, "alice_new", "en")
	before := len(h.calls("getChat"))
	if err := h.announcer.RefreshLinked(h.ctx, 0); err != nil {
		t.Fatal(err)
	}
	if len(h.calls("getChat")) != before+1 {
		t.Fatal("the author of an old post was not refreshed")
	}
	h.settle()
	if post := h.channelPosts()[0]; !strings.HasSuffix(post.Text, "\nby @alice_new") {
		t.Fatalf("stale handle left on an old post: %q", post.Text)
	}
	if _, err := h.links.SetHidden(h.ctx, authorID, true, testActor(authorID, "alice_01")); err != nil {
		t.Fatal(err)
	}
	h.settle()
	before = len(h.calls("getChat"))
	if err := h.announcer.RefreshLinked(h.ctx, 0); err != nil {
		t.Fatal(err)
	}
	if len(h.calls("getChat")) != before {
		t.Fatal("a hidden link of an old post was refreshed")
	}
}

func TestFeedIsReadOnlyWhileAnnouncementsAreOn(t *testing.T) {
	if channel.FeedInterval != 30*time.Second {
		t.Fatalf("feed read every %v, want 30s", channel.FeedInterval)
	}
	off := newHarness(t, func(o *options) { o.announce = false })
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	off.announcer.FeedLoop(ctx)
	if ctx.Err() != nil || off.core.Calls("feed") != 0 {
		t.Fatalf("announcements off: the loop kept running or read the feed %d times", off.core.Calls("feed"))
	}
	on := newHarness(t)
	ctx, cancel = context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		on.announcer.FeedLoop(ctx)
		close(done)
	}()
	deadline := time.Now().Add(3 * time.Second)
	for on.core.Calls("feed") == 0 && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	time.Sleep(time.Second)
	cancel()
	<-done
	if got := on.core.Calls("feed"); got != 1 {
		t.Fatalf("announcements on: %d feed reads within a second, want 1", got)
	}
}
