package render

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"strings"
	"testing"
	"unicode/utf8"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/fakeapi"
	"doxland/tgbot/internal/i18n"
)

const base = "https://doxland.example"

func renderer(t *testing.T, locale string) Renderer {
	t.Helper()
	c, err := i18n.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	return Renderer{Catalog: c, Locale: locale, Base: base, Tag: testTag}
}

func keyboard(kb botapi.InlineKeyboardMarkup) string {
	b, _ := json.Marshal(kb)
	return string(b)
}

func TestSingleGolden(t *testing.T) {
	it := Item{PasteID: "Ab3dE5gH9jK1", Title: "nginx notes", Kind: "text", Lang: "de", Lines: 48, Size: 1234,
		Author: Author{Kind: AuthorProfile, Username: "alice_01"}, Rank: "elite"}
	cases := map[string][2]string{
		"en": {
			"<code>nginx notes</code> · <a href=\"https://doxland.example/p/Ab3dE5gH9jK1\">open</a>\ntext · deutsch · lines: 48 · 1.2 KiB\nby <a href=\"https://doxland.example/u/alice_01\">alice_01</a> [elite]",
			`{"inline_keyboard":[[{"text":"open","url":"https://doxland.example/p/Ab3dE5gH9jK1"}]]}`,
		},
		"tr": {
			"<code>nginx notes</code> · <a href=\"https://doxland.example/p/Ab3dE5gH9jK1\">aç</a>\nmetin · deutsch · 48 satır · 1,2 KiB\nyazan: <a href=\"https://doxland.example/u/alice_01\">alice_01</a> [elite]",
			`{"inline_keyboard":[[{"text":"aç","url":"https://doxland.example/p/Ab3dE5gH9jK1"}]]}`,
		},
	}
	for locale, want := range cases {
		p, err := renderer(t, locale).Single(it)
		if err != nil {
			t.Fatal(err)
		}
		if p.Text != want[0] {
			t.Errorf("%s text:\n got %q\nwant %q", locale, p.Text, want[0])
		}
		if keyboard(p.Keyboard) != want[1] {
			t.Errorf("%s keyboard: %s", locale, keyboard(p.Keyboard))
		}
		if len(p.PasteIDs) != 1 || p.PasteIDs[0] != it.PasteID {
			t.Errorf("paste ids: %v", p.PasteIDs)
		}
	}
}

func TestSingleVariants(t *testing.T) {
	r := renderer(t, "en")
	cases := []struct {
		it   Item
		want string
	}{
		{Item{PasteID: "AAAAAAAAAAA1", Title: "", Kind: "code", Lang: "en", Lines: 3, Size: 10, Author: Author{Kind: AuthorGuest}},
			"<code>untitled</code> · <a href=\"https://doxland.example/p/AAAAAAAAAAA1\">open</a>\ncode · lines: 3 · 10 B\nby anonymous"},
		{Item{PasteID: "AAAAAAAAAAA2", Title: "x", Lang: "und", Kind: "markdown", Lines: 1, Size: 1048575,
			Author: Author{Kind: AuthorHandle, Username: "bob_1", Handle: "Bob_TG"}, Rank: "rich"},
			"<code>x</code> · <a href=\"https://doxland.example/p/AAAAAAAAAAA2\">open</a>\nformatted text · lines: 1 · 1.0 MiB\nby @Bob_TG [rich]"},
		{Item{PasteID: "AAAAAAAAAAA3", Title: "pending", Lines: 0, Size: 2097152, Author: Author{Kind: AuthorGuest}},
			"<code>pending</code> · <a href=\"https://doxland.example/p/AAAAAAAAAAA3\">open</a>\nlines: 0 · 2.0 MiB\nby anonymous"},
	}
	for _, c := range cases {
		p, err := r.Single(c.it)
		if err != nil {
			t.Fatal(err)
		}
		if p.Text != c.want {
			t.Errorf("got  %q\nwant %q", p.Text, c.want)
		}
	}
}

func TestDigestGolden(t *testing.T) {
	items := []Item{
		{PasteID: "AAAAAAAAAAA1", Title: "first", Kind: "code", Lines: 3, Author: Author{Kind: AuthorHandle, Username: "alice_01", Handle: "alice_tg"}, Rank: "rich"},
		{PasteID: "AAAAAAAAAAA2", Removed: true},
		{PasteID: "AAAAAAAAAAA3", Title: "", Lines: 1, Author: Author{Kind: AuthorGuest}},
	}
	p, err := renderer(t, "en").Digest(items)
	if err != nil {
		t.Fatal(err)
	}
	want := "<b>new pastes</b>\n<a href=\"https://doxland.example/p/AAAAAAAAAAA1\">1</a>. <code>first</code> — code · lines: 3 · @alice_tg [rich]\n2. [removed]\n<a href=\"https://doxland.example/p/AAAAAAAAAAA3\">3</a>. <code>untitled</code> — lines: 1 · anonymous"
	if p.Text != want {
		t.Fatalf("got  %q\nwant %q", p.Text, want)
	}
	if got := keyboard(p.Keyboard); got != `{"inline_keyboard":[[{"text":"1","url":"https://doxland.example/p/AAAAAAAAAAA1"},{"text":"3","url":"https://doxland.example/p/AAAAAAAAAAA3"}]]}` {
		t.Fatalf("keyboard %s", got)
	}
	tr, err := renderer(t, "tr").Digest(items)
	if err != nil {
		t.Fatal(err)
	}
	wantTR := "<b>yeni paste'ler</b>\n<a href=\"https://doxland.example/p/AAAAAAAAAAA1\">1</a>. <code>first</code> — kod · 3 satır · @alice_tg [rich]\n2. [kaldırıldı]\n<a href=\"https://doxland.example/p/AAAAAAAAAAA3\">3</a>. <code>başlıksız</code> — 1 satır · anonim"
	if tr.Text != wantTR {
		t.Fatalf("tr got %q", tr.Text)
	}
}

func TestDigestButtonsAndRemoval(t *testing.T) {
	var items []Item
	for i := range 10 {
		items = append(items, Item{PasteID: "AAAAAAAAAA" + string(rune('A'+i)) + "1", Title: "t", Lines: 1, Author: Author{Kind: AuthorGuest}})
	}
	p, err := renderer(t, "en").Digest(items)
	if err != nil {
		t.Fatal(err)
	}
	if len(p.Keyboard.InlineKeyboard) != 2 || len(p.Keyboard.InlineKeyboard[0]) != 5 || len(p.Keyboard.InlineKeyboard[1]) != 5 {
		t.Fatalf("rows: %+v", p.Keyboard)
	}
	for i := range items {
		items[i].Removed = true
	}
	if _, err := renderer(t, "en").Digest(items); !errors.Is(err, ErrNoItems) {
		t.Fatalf("all removed: %v", err)
	}
	if _, err := renderer(t, "en").Digest(append(items, items[0])); !errors.Is(err, ErrTooMany) {
		t.Fatalf("eleven items: %v", err)
	}
	if _, err := renderer(t, "en").Digest(nil); !errors.Is(err, ErrNoItems) {
		t.Fatal("empty digest")
	}
}

func TestHostileTitles(t *testing.T) {
	r := renderer(t, "en")
	cases := map[string]string{
		`<script>alert("x")</script>`:              `&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;`,
		`&amp; &lt; ]]> <![CDATA[ x ]]>`:           `&amp;amp; &amp;lt; ]]&gt; &lt;![CDATA[ x ]]&gt;`,
		`"quoted" 'single'`:                        `&quot;quoted&quot; 'single'`,
		"a\u200bb\u202ec\u2066d\u00ade\ufeff":      "abcde",
		"line\nbreak\ttab\x01ctl":                  "line break tab ctl",
		"https://evil.example/x @admin #tag $CASH": "https://evil.example/x @admin #tag $CASH",
		"עברית mixed English":                      "עברית mixed English",
		"\u200b\u200c\u2060":                       "untitled",
		"<b>bold</b><a href=\"x\">":                "&lt;b&gt;bold&lt;/b&gt;&lt;a href=&quot;x&quot;&gt;",
		"   spaced    out   ":                      "spaced out",
	}
	for title, want := range cases {
		p, err := r.Single(Item{PasteID: "AAAAAAAAAAA1", Title: title, Kind: "text", Lines: 1, Author: Author{Kind: AuthorGuest}})
		if err != nil {
			t.Fatalf("%q: %v", title, err)
		}
		first := strings.SplitN(p.Text, "\n", 2)[0]
		wantLine := `<code>` + want + `</code> · <a href="https://doxland.example/p/AAAAAAAAAAA1">open</a>`
		if first != wantLine {
			t.Errorf("%q:\n got %q\nwant %q", title, first, wantLine)
		}
		if strings.Count(p.Text, "<a ") != 1 || strings.Count(p.Text, "<code>") != 1 {
			t.Errorf("%q: injected markup in %q", title, p.Text)
		}
		plain, err := Plain(p.Text)
		if err != nil || strings.ContainsAny(plain, "\u200b\u202e\u2066") {
			t.Errorf("%q: plain %q %v", title, plain, err)
		}
	}
}

func TestHostileUsernamesRefused(t *testing.T) {
	r := renderer(t, "en")
	for _, a := range []Author{
		{Kind: AuthorProfile, Username: `alice"><b>`},
		{Kind: AuthorHandle, Username: "alice_01", Handle: "a<b>"},
		{Kind: AuthorHandle, Username: "alice_01", Handle: "abc"},
		{Kind: AuthorProfile, Username: "ALICE"},
		{Kind: AuthorKind(9)},
	} {
		if _, err := r.Single(Item{PasteID: "AAAAAAAAAAA1", Author: a}); !errors.Is(err, ErrInvalid) {
			t.Errorf("%+v accepted", a)
		}
	}
	for _, it := range []Item{
		{PasteID: "AAAAAAAAAAA1/../x", Author: Author{Kind: AuthorGuest}},
		{PasteID: "AAAAAAAAAAA1", Kind: "html", Author: Author{Kind: AuthorGuest}},
		{PasteID: "AAAAAAAAAAA1", Rank: "staff", Author: Author{Kind: AuthorGuest}},
		{PasteID: "AAAAAAAAAAA1", Lines: -1, Author: Author{Kind: AuthorGuest}},
	} {
		if _, err := r.Single(it); !errors.Is(err, ErrInvalid) {
			t.Errorf("%+v accepted", it)
		}
	}
}

func TestTitleCutAtGraphemes(t *testing.T) {
	a := strings.Repeat("a", 118)
	cases := []struct {
		in    string
		limit int
		want  string
	}{
		{a + "bc", 120, a + "bc"},
		{a + "bcd", 120, a + "b…"},
		{a + "😀😀😀", 120, a + "😀…"},
		{a + "e\u0301e\u0301", 120, a + "…"},
		{strings.Repeat("a", 117) + "🇹🇷🇹🇷", 120, strings.Repeat("a", 117) + "🇹🇷…"},
		{strings.Repeat("a", 118) + "🇹🇷🇹🇷", 120, strings.Repeat("a", 118) + "…"},
		{strings.Repeat("a", 116) + "🇹🇷🇹🇷", 120, strings.Repeat("a", 116) + "🇹🇷🇹🇷"},
		{strings.Repeat("가", 70), 60, strings.Repeat("가", 59) + "…"},
		{strings.Repeat("\u1100\u1161", 40), 60, strings.Repeat("\u1100\u1161", 29) + "…"},
		{strings.Repeat("a ", 70), 60, strings.TrimSpace(strings.Repeat("a ", 30)) + "…"},
	}
	for _, c := range cases {
		got := CleanTitle(c.in, c.limit)
		if got != c.want {
			t.Errorf("%q: got %q want %q", c.in, got, c.want)
		}
		if utf8.RuneCountInString(got) > c.limit {
			t.Errorf("%q: longer than %d", got, c.limit)
		}
	}
}

func TestSize(t *testing.T) {
	cases := map[int64][2]string{
		0:       {"0 B", "0 B"},
		1023:    {"1023 B", "1023 B"},
		1024:    {"1.0 KiB", "1,0 KiB"},
		1536:    {"1.5 KiB", "1,5 KiB"},
		1048575: {"1.0 MiB", "1,0 MiB"},
		1572864: {"1.5 MiB", "1,5 MiB"},
	}
	for n, want := range cases {
		if got := Size(n, "en"); got != want[0] {
			t.Errorf("%d en: %s", n, got)
		}
		if got := Size(n, "de"); got != want[1] {
			t.Errorf("%d de: %s", n, got)
		}
	}
}

func TestLengthBound(t *testing.T) {
	if _, err := testRenderer.finish(strings.Repeat("x", MaxChars+1), botapi.InlineKeyboardMarkup{}, nil); !errors.Is(err, ErrTooLong) {
		t.Fatal("4097 characters accepted")
	}
	if _, err := testRenderer.finish(strings.Repeat("😀", MaxChars/2+1), botapi.InlineKeyboardMarkup{}, nil); !errors.Is(err, ErrTooLong) {
		t.Fatal("utf-16 length not enforced")
	}
	if _, err := testRenderer.finish(strings.Repeat("x", MaxChars), botapi.InlineKeyboardMarkup{}, nil); err != nil {
		t.Fatal(err)
	}
	var items []Item
	for i := range 10 {
		items = append(items, Item{PasteID: "AAAAAAAAAA" + string(rune('A'+i)) + "1", Title: strings.Repeat("😀", 200), Lines: 1 << 40,
			Author: Author{Kind: AuthorHandle, Username: strings.Repeat("a", 24), Handle: strings.Repeat("b", 32)}, Rank: "elite", Kind: "markdown"})
	}
	p, err := renderer(t, "en").Digest(items)
	if err != nil {
		t.Fatal(err)
	}
	if n := len([]rune(p.Plain)); n > MaxChars {
		t.Fatalf("digest plain length %d", n)
	}
}

var testRenderer = Renderer{Tag: testTag}

func testTag(canonical []byte) ([32]byte, error) {
	m := hmac.New(sha256.New, []byte("rendered-tag-key"))
	m.Write(canonical)
	var out [32]byte
	copy(out[:], m.Sum(nil))
	return out, nil
}

func Hash(text string, kb botapi.InlineKeyboardMarkup) [32]byte {
	h, _ := testTag(Canonical(text, kb))
	return h
}

func TestHashCoversTextAndKeyboard(t *testing.T) {
	kb := botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{{{Text: "open", URL: base + "/p/AAAAAAAAAAA1"}}}}
	h1 := Hash("a", kb)
	kb2 := botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{{{Text: "open", URL: base + "/p/AAAAAAAAAAA2"}}}}
	if h1 == Hash("b", kb) || h1 == Hash("a", kb2) || h1 != Hash("a", kb) {
		t.Fatal("hash does not bind text and keyboard")
	}
}

func TestPlainAndPasteIDs(t *testing.T) {
	plain, err := Plain(`<b>x &amp; y</b> <a href="` + base + `/p/AAAAAAAAAAA1">t</a>`)
	if err != nil || plain != "x & y t" {
		t.Fatalf("%q %v", plain, err)
	}
	for _, bad := range []string{"<i>x</i>", "&nbsp;", "<b", "&amp"} {
		if _, err := Plain(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
	ids := PasteIDs([]string{base + "/p/AAAAAAAAAAA1", base + "/u/alice", "https://other.example/p/AAAAAAAAAAA2", base + "/p/short"}, base)
	if len(ids) != 1 || ids[0] != "AAAAAAAAAAA1" {
		t.Fatalf("%v", ids)
	}
}

func TestRemovedPost(t *testing.T) {
	p := renderer(t, "en").Removed()
	if p.Text != "[removed]" || len(p.Keyboard.InlineKeyboard) != 0 {
		t.Fatalf("%+v", p)
	}
}

func TestChannelTitlesStayInertThroughTheBotAPI(t *testing.T) {
	titles := []string{"read https://example.invalid/x now", "ask @someone_else", "the #weekend list", "type /start please",
		"mail qa@example.invalid", "call +90 555 010 00 00", "buy $DOX", "www.example.invalid"}
	for _, locale := range []string{"en", "tr"} {
		r := renderer(t, locale)
		var items []Item
		for i, title := range titles {
			it := Item{PasteID: "AAAAAAAAAA" + string(rune('A'+i)) + "1", Title: title, Kind: "text", Lines: 2, Photos: int64(i),
				Author: Author{Kind: AuthorProfile, Username: "alice_01"}}
			items = append(items, it)
			p, err := r.Single(it)
			if err != nil {
				t.Fatal(err)
			}
			text, entities, err := fakeapi.ParseHTML(p.Text)
			if err != nil {
				t.Fatalf("%s %q: %v", locale, title, err)
			}
			if auto := fakeapi.Detect(text, entities); len(auto) != 0 {
				t.Errorf("%s %q: Telegram would add %v", locale, title, auto)
			}
			if entities[0].Type != "code" || fakeapi.Slice(text, entities[0]) != title {
				t.Errorf("%s %q: title not in a code entity: %v", locale, title, entities)
			}
			if i > 0 && !strings.Contains(text, r.photos(int64(i))) {
				t.Errorf("%s %q: photo count missing in %q", locale, title, text)
			}
		}
		p, err := r.Digest(items)
		if err != nil {
			t.Fatal(err)
		}
		text, entities, err := fakeapi.ParseHTML(p.Text)
		if err != nil {
			t.Fatal(err)
		}
		if auto := fakeapi.Detect(text, entities); len(auto) != 0 {
			t.Errorf("%s digest: Telegram would add %v", locale, auto)
		}
	}
}
