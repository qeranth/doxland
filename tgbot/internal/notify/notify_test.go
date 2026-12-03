package notify

import (
	"slices"
	"strings"
	"testing"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/fakeapi"
	"doxland/tgbot/internal/i18n"
)

func service(t *testing.T) *Service {
	t.Helper()
	c, err := i18n.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	return &Service{Catalog: c}
}

func ptr[T any](v T) *T {
	return &v
}

type delivered struct {
	text  string
	codes []string
	auto  []botapi.MessageEntity
}

func deliver(t *testing.T, html string) delivered {
	t.Helper()
	text, entities, err := fakeapi.ParseHTML(html)
	if err != nil {
		t.Fatalf("not valid Telegram HTML: %v\n%s", err, html)
	}
	out := delivered{text: text, auto: fakeapi.Detect(text, entities)}
	for _, e := range entities {
		if e.Type == "code" {
			out.codes = append(out.codes, fakeapi.Slice(text, e))
		}
	}
	return out
}

func TestRenderEveryTypeInEnglishAndTurkish(t *testing.T) {
	s := service(t)
	pub := &Paste{ID: "AAAAAAAAAAA1", Title: ptr("grocery list"), Photos: ptr(int64(3))}
	who := &Actor{UserID: "u", Username: "deniz_ops"}
	items := []Notification{
		{Type: "comment", Actor: who, Paste: pub},
		{Type: "reply", Actor: who, Paste: pub},
		{Type: "mention", Actor: who, Paste: pub},
		{Type: "reaction", Count: 4, Paste: pub},
		{Type: "follow", Actor: who},
		{Type: "milestone", Threshold: ptr(int64(100)), Paste: pub},
		{Type: "following_paste", Actor: who, Paste: &Paste{ID: "AAAAAAAAAAA2"}},
		{Type: "following_more", Count: 7},
		{Type: "badge", Badge: ptr("first_paste")},
		{Type: "contest", Contest: &Contest{Week: "2026-11-02", Theme: "cats"}, Event: ptr("voting")},
	}
	golden := map[string][]string{
		"en": {"new on doxland:",
			`· deniz_ops commented on "grocery list" · photos: 3`,
			`· deniz_ops replied to your comment on "grocery list" · photos: 3`,
			`· deniz_ops mentioned you on "grocery list" · photos: 3`,
			`· new reactions on "grocery list": 4 · photos: 3`,
			"· deniz_ops started following you",
			`· "grocery list" reached 100 views`,
			`· deniz_ops posted "untitled paste"`,
			"· people you follow posted more pastes: 7",
			"· new badge: first paste",
			`· contest "cats": voting has started`},
		"tr": {"doxland'de yeni:",
			`· deniz_ops, "grocery list" için yorum yaptı · 3 fotoğraf`,
			`· deniz_ops, "grocery list" üzerindeki yorumunuza yanıt verdi · 3 fotoğraf`,
			`· deniz_ops, "grocery list" üzerinde sizden bahsetti · 3 fotoğraf`,
			`· "grocery list" için yeni tepkiler: 4 · 3 fotoğraf`,
			"· deniz_ops sizi takip etmeye başladı",
			`· "grocery list" 100 görüntülemeye ulaştı`,
			`· deniz_ops, "başlıksız paste" paylaştı`,
			"· takip ettikleriniz daha fazla paste paylaştı: 7",
			"· yeni rozet: ilk paste",
			`· "cats" yarışması: oylama başladı`},
	}
	for locale, want := range golden {
		got, ok := s.Render(locale, items, nil)
		if !ok || !got.Inbox || len(got.Kinds) != 0 {
			t.Fatalf("%s: not rendered", locale)
		}
		d := deliver(t, got.Text)
		if d.text != strings.Join(want, "\n") {
			t.Errorf("%s:\n%s\nwant:\n%s", locale, d.text, strings.Join(want, "\n"))
		}
		if len(d.codes) != 7 || d.codes[0] != "grocery list" || d.codes[6] != "cats" {
			t.Errorf("%s: titles not in code entities: %q", locale, d.codes)
		}
	}
	more, _ := s.Render("en", append(items, Notification{Type: "moderation"}, Notification{Type: "legacy"}), nil)
	if !strings.HasSuffix(more.Text, "\n\nmore in your inbox: 2") {
		t.Fatalf("overflow: %q", more.Text)
	}
}

func TestTitlesNeverBecomeLinksMentionsOrCommands(t *testing.T) {
	s := service(t)
	titles := []string{
		"read https://example.invalid/x now", "ask @someone_else", "the #weekend list", "type /start please", "mail qa@example.invalid",
		"call +90 555 010 00 00", "buy $DOX", "<b>bold</b> & \"quoted\"", "www.example.invalid", "a :count placeholder",
	}
	for _, locale := range []string{"en", "tr"} {
		for _, title := range titles {
			p := &Paste{ID: "AAAAAAAAAAA1", Title: ptr(title)}
			for _, n := range []Notification{
				{Type: "comment", Actor: &Actor{Username: "deniz_ops"}, Paste: p},
				{Type: "today", Paste: p},
				{Type: "contest", Contest: &Contest{Theme: title}, Event: ptr("voting")},
			} {
				out, ok := s.Render(locale, []Notification{n}, nil)
				if !ok {
					t.Fatalf("%s %s: not rendered", locale, n.Type)
				}
				d := deliver(t, out.Text)
				if len(d.auto) != 0 {
					t.Errorf("%s %s %q: Telegram would turn %v into an entity", locale, n.Type, title, d.auto)
				}
				if !slices.Contains(d.codes, Clean(title, TitleRunes)) {
					t.Errorf("%s %s %q: title not inside a code entity: %q", locale, n.Type, title, d.codes)
				}
			}
		}
	}
}

func TestMessagesCrewsAndTheDay(t *testing.T) {
	s := service(t)
	items := []Notification{
		{Type: "message", Count: 3},
		{Type: "message", Count: 1},
		{Type: "crew_invite", Crew: &Crew{Tag: "ink"}},
		{Type: "crew_request", Crew: &Crew{Tag: "ab12"}},
		{Type: "today", Paste: &Paste{ID: "AAAAAAAAAAA1", Title: ptr("the night bus"), Photos: ptr(int64(1))}},
	}
	want := map[string]string{
		"en": "new on doxland:\n· you have new messages on doxland.\n· you were invited to the crew <INK> on doxland.\n" +
			"· someone asked to join your crew <AB12>.\n· your paste the night bus is the paste of the day on doxland. · photos: 1",
		"tr": "doxland'de yeni:\n· doxland'de yeni mesajlarınız var.\n· doxland'de <INK> ekibine davet edildiniz.\n" +
			"· biri <AB12> ekibinize katılmak istedi.\n· the night bus paste'iniz doxland'de günün paste'i oldu. · 1 fotoğraf",
	}
	for locale, text := range want {
		out, ok := s.Render(locale, items, allDue)
		if !ok || !out.Inbox || !slices.Equal(out.Kinds, []string{KindMessage}) {
			t.Fatalf("%s: %+v", locale, out)
		}
		d := deliver(t, out.Text)
		if d.text != text || !slices.Equal(d.codes, []string{"<INK>", "<AB12>", "the night bus"}) {
			t.Errorf("%s:\n%s\n%q", locale, d.text, d.codes)
		}
	}
	quiet, ok := s.Render("en", items[:2], nil)
	if ok {
		t.Fatalf("a throttled message notice was rendered: %q", quiet.Text)
	}
	only, ok := s.Render("en", items[:1], allDue)
	if !ok || only.Inbox || !slices.Equal(only.Kinds, []string{KindMessage}) || only.Paths[KindMessage] != "/messages" {
		t.Fatalf("a message notice alone: %+v", only)
	}
	for _, n := range []Notification{
		{Type: "message", Actor: &Actor{Username: "deniz_ops"}},
		{Type: "message", Paste: &Paste{ID: "AAAAAAAAAAA1", Title: ptr("preview")}},
		{Type: "crew_invite"},
		{Type: "crew_invite", Crew: &Crew{Tag: "INK"}},
		{Type: "crew_request", Crew: &Crew{Tag: "toolong"}},
		{Type: "crew_request", Crew: &Crew{Tag: "<b>"}},
		{Type: "today"},
	} {
		if got, ok := s.Render("en", []Notification{n}, allDue); ok {
			t.Errorf("%+v rendered %q", n, got.Text)
		}
	}
}

func TestProtectedPastesNeverNameTheirPaste(t *testing.T) {
	s := service(t)
	for _, kind := range Types {
		if _, ok := socials[kind]; ok || kind == "crew_invite" || kind == "crew_request" {
			continue
		}
		n := Notification{Type: kind, Actor: &Actor{Username: "deniz_ops"}, Count: 2, Threshold: ptr(int64(10)), Badge: ptr("first_paste"),
			Paste: &Paste{ID: "SECRETPASTE1", Title: ptr("secret plans"), Protected: true, Photos: ptr(int64(4))}}
		got, ok := s.Render("en", []Notification{n}, allDue)
		if !ok || deliver(t, got.Text).text != "new on doxland:\n· something happened on one of your encrypted pastes." {
			t.Errorf("%s: %q", kind, got.Text)
		}
	}
}

func TestRenderRefusesWhatItCannotSay(t *testing.T) {
	s := service(t)
	for _, n := range []Notification{
		{Type: "unknown"},
		{Type: "comment"},
		{Type: "milestone", Paste: &Paste{ID: "x"}},
		{Type: "milestone", Paste: &Paste{ID: "x"}, Threshold: ptr(int64(0))},
		{Type: "badge"},
		{Type: "badge", Badge: ptr("Bad Badge")},
		{Type: "contest", Event: ptr("place"), Contest: &Contest{Theme: "x"}},
		{Type: "contest", Event: ptr("nope"), Contest: &Contest{Theme: "x"}},
		{Type: "contest", Event: ptr("voting")},
	} {
		if got, ok := s.Render("en", []Notification{n}, allDue); ok {
			t.Errorf("%+v rendered %q", n, got.Text)
		}
	}
}

var allDue = map[string]bool{KindMessage: true, KindGroup: true, KindFriend: true}

func TestGroupAndFriendNoticesNeverCarryANameAGroupOrAPreview(t *testing.T) {
	s := service(t)
	items := []Notification{
		{Type: "group", Count: 4},
		{Type: "group_invite"},
		{Type: "group_added"},
		{Type: "group", Count: 1},
		{Type: "friend_request"},
		{Type: "friend_accepted"},
		{Type: "message_waiting"},
		{Type: "message"},
	}
	want := map[string]string{
		"en": "new on doxland:\n· you have new messages in your doxland groups.\n· you were invited to a group on doxland.\n" +
			"· you were added to a group on doxland.\n· you have a new friend request on doxland.\n" +
			"· someone accepted your friend request on doxland.\n· you have new messages on doxland.",
		"tr": "doxland'de yeni:\n· doxland gruplarınızda yeni mesajlar var.\n· doxland'de bir gruba davet edildiniz.\n" +
			"· doxland'de bir gruba eklendiniz.\n· doxland'de yeni bir arkadaşlık isteğiniz var.\n" +
			"· doxland'de biri arkadaşlık isteğinizi kabul etti.\n· doxland'de yeni mesajlarınız var.",
	}
	for locale, text := range want {
		out, ok := s.Render(locale, items, allDue)
		if !ok || out.Inbox || !slices.Equal(out.Kinds, Kinds) {
			t.Fatalf("%s: %+v", locale, out)
		}
		if d := deliver(t, out.Text); d.text != text || len(d.codes) != 0 || len(d.auto) != 0 {
			t.Errorf("%s:\n%s", locale, d.text)
		}
		if out.Paths[KindGroup] != "/groups/invites" || out.Paths[KindFriend] != "/friends/requests" || out.Paths[KindMessage] != "/messages" {
			t.Errorf("%s: paths %v", locale, out.Paths)
		}
	}
	named := []Notification{
		{Type: "group", Actor: &Actor{Username: "deniz_ops"}},
		{Type: "group_invite", Crew: &Crew{Tag: "ink"}},
		{Type: "group_added", Paste: &Paste{ID: "AAAAAAAAAAA1", Title: ptr("weekend climbers")}},
		{Type: "friend_request", Actor: &Actor{Username: "deniz_ops"}},
		{Type: "friend_accepted", Event: ptr("accepted")},
		{Type: "message_waiting", Actor: &Actor{Username: "deniz_ops"}},
		{Type: "group", Codes: []string{"weekend"}},
	}
	for _, n := range named {
		if got, ok := s.Render("en", []Notification{n}, allDue); ok {
			t.Errorf("%+v rendered %q", n, got.Text)
		}
	}
	accepted, ok := s.Render("en", []Notification{{Type: "friend_accepted"}, {Type: "group_added"}}, allDue)
	if !ok || accepted.Paths[KindFriend] != "/friends" || accepted.Paths[KindGroup] != "/groups" {
		t.Fatalf("paths without a request or an invitation: %v", accepted.Paths)
	}
	only, ok := s.Render("en", items, map[string]bool{KindFriend: true})
	if !ok || !slices.Equal(only.Kinds, []string{KindFriend}) || strings.Contains(only.Text, "group") || strings.Contains(only.Text, "messages") {
		t.Fatalf("only due kinds may render: %+v", only)
	}
}

func TestKeyboardKeepsTwoButtonsPerRow(t *testing.T) {
	s := service(t)
	s.Base = "https://paste.example"
	out, ok := s.Render("en", []Notification{{Type: "follow"}, {Type: "message"}, {Type: "group_invite"}, {Type: "friend_request"}}, allDue)
	if !ok {
		t.Fatal("not rendered")
	}
	kb := s.keyboard("en", out)
	if len(kb.InlineKeyboard) != 2 || len(kb.InlineKeyboard[0]) != 2 || len(kb.InlineKeyboard[1]) != 2 {
		t.Fatalf("rows %+v", kb.InlineKeyboard)
	}
	want := []botapi.InlineKeyboardButton{
		{Text: "open inbox", URL: "https://paste.example/inbox"},
		{Text: "open messages", URL: "https://paste.example/messages"},
		{Text: "open groups", URL: "https://paste.example/groups/invites"},
		{Text: "open friends", URL: "https://paste.example/friends/requests"},
	}
	got := append(append([]botapi.InlineKeyboardButton(nil), kb.InlineKeyboard[0]...), kb.InlineKeyboard[1]...)
	for i, b := range want {
		if got[i].Text != b.Text || got[i].URL != b.URL {
			t.Errorf("button %d: %+v, want %+v", i, got[i], b)
		}
	}
	tr := s.keyboard("tr", Rendered{Kinds: []string{KindGroup, KindFriend}, Paths: map[string]string{KindGroup: "/groups", KindFriend: "/friends"}})
	if tr.InlineKeyboard[0][0].Text != "grupları aç" || tr.InlineKeyboard[0][1].Text != "arkadaşları aç" {
		t.Fatalf("turkish buttons %+v", tr.InlineKeyboard)
	}
}

func TestCleanTitles(t *testing.T) {
	cases := map[string]string{
		"plain":                       "plain",
		"  spaced\t\n out  ":          "spaced out",
		"bidi\u202eevil\u2066x\u2069": "bidievilx",
		"bell\x07 and \x1b[31mred":    "bell and [31mred",
		"zero\u200bwidth":             "zerowidth",
		strings.Repeat("a", 70):       strings.Repeat("a", 64) + "…",
		"\xff\xfe":                    "",
	}
	for in, want := range cases {
		if got := Clean(in, 64); got != want {
			t.Errorf("Clean(%q) = %q, want %q", in, got, want)
		}
	}
	if got := Clean(strings.Repeat("ab ", 30), 10); got != "ab ab ab a…" {
		t.Errorf("rune limit with spaces: %q", got)
	}
}

func TestPageChecks(t *testing.T) {
	s := service(t)
	ok := Page{Items: []Item{{Seq: 3, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}, {Seq: 5, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}}, Tail: 5}
	if through, err := s.check(ok, 2); err != nil || through != 5 {
		t.Fatalf("valid page: %d %v", through, err)
	}
	for name, p := range map[string]Page{
		"not after the cursor": {Items: []Item{{Seq: 2, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}}, Tail: 2},
		"not increasing":       {Items: []Item{{Seq: 5, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}, {Seq: 4, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}}, Tail: 5},
		"bad user":             {Items: []Item{{Seq: 3, UserID: "../x"}}, Tail: 3},
		"tail behind":          {Items: []Item{{Seq: 3, UserID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"}}, Tail: 1},
		"too many":             {Items: make([]Item, PageLimit+1)},
	} {
		if _, err := s.check(p, 2); err == nil {
			t.Errorf("%s accepted", name)
		}
	}
}

func TestJitterStaysInTheWindow(t *testing.T) {
	for range 1000 {
		if j := jitter(); j < 0 || j > MaxJitter {
			t.Fatalf("jitter %s", j)
		}
	}
}
