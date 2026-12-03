package i18n

import (
	"encoding/json"
	"strings"
	"testing"

	"doxland/tgbot/internal/config"
)

func TestEmbeddedCatalog(t *testing.T) {
	c, err := Embedded()
	if err != nil {
		t.Fatal(err)
	}
	for _, l := range config.Locales {
		if c.Native(l) == "" {
			t.Errorf("no native name for %s", l)
		}
		for _, k := range Keys {
			if c.Raw(l, k) == "" {
				t.Errorf("%s lacks %s", l, k)
			}
		}
	}
	if c.Native("tr") != "türkçe" || c.Native("ar") != "العربية" {
		t.Fatal("native names")
	}
	if got := c.T("tr", "bot.paid.done", map[string]string{"stars": "1000", "username": "ayla_dev", "rank": "rich"}); got != "ödeme alındı: 1000 yıldız. ayla_dev artık rich." {
		t.Fatalf("%q", got)
	}
	if got := c.T("xx", "bot.unknown", nil); got != c.Raw(Source, "bot.unknown") {
		t.Fatal("unknown locale must render english")
	}
	if got := c.T("en", "bot.nope", nil); got != "" {
		t.Fatal("unknown key must render nothing")
	}
	if c.Raw("en", "bot.help") != c.Raw("tr", "bot.help") {
		t.Fatal("help is the same in every locale")
	}
}

func TestNegotiate(t *testing.T) {
	cases := map[string]string{
		"en": "en", "EN-us": "en", "pt-br": "pt-BR", "pt-PT": "pt-BR", "pt": "pt-BR", "tl": "fil", "fil": "fil", "in": "id",
		"id": "id", "mo": "ro", "zh": "zh-CN", "zh-hans": "zh-CN", "zh-CN": "zh-CN", "zh-hans-hk": "zh-CN", "zh-hant": "",
		"zh-TW": "", "zh-hk": "", "zh-mo": "", "zh-hant-cn": "", "xx": "", "": "", "de-AT": "de", "fa-IR": "fa", "ur": "ur",
		"en_US": "", "a-very-long-tag-that-is-not-valid-at-all": "", "123": "",
	}
	for _, l := range config.Locales {
		cases[l] = l
		cases[strings.ToLower(l)] = l
	}
	for tag, want := range cases {
		if got := Negotiate(tag); got != want {
			t.Errorf("Negotiate(%q) = %q, want %q", tag, got, want)
		}
	}
	if Locale("tr", "de") != "tr" || Locale("", "de") != "de" || Locale("", "zh-hant") != "en" || Locale("klingon", "") != "en" {
		t.Fatal("locale order")
	}
}

func TestCommandLanguage(t *testing.T) {
	want := map[string]string{"en": "en", "pt-BR": "pt", "zh-CN": "zh", "fil": "tl", "tr": "tr", "ur": "ur"}
	for l, code := range want {
		if got := CommandLanguage(l); got != code {
			t.Errorf("%s: %s", l, got)
		}
	}
	seen := map[string]bool{}
	for _, l := range config.Locales {
		code := CommandLanguage(l)
		if len(code) != 2 || seen[code] {
			t.Errorf("command language %q for %s", code, l)
		}
		seen[code] = true
	}
}

func TestSubstitute(t *testing.T) {
	cases := []struct {
		in   string
		p    map[string]string
		want string
	}{
		{":username is :rank", map[string]string{"username": "a", "rank": "b"}, "a is b"},
		{":url and :urlx", map[string]string{"url": "U"}, "U and :urlx"},
		{"time 10:30 :n", map[string]string{"n": "5"}, "time 10:30 5"},
		{":rank", map[string]string{"rank": ":username"}, ":username"},
		{"trailing:", map[string]string{"x": "y"}, "trailing:"},
	}
	for _, c := range cases {
		if got := Substitute(c.in, c.p); got != c.want {
			t.Errorf("%q: %q", c.in, got)
		}
	}
}

func mutate(t *testing.T, f func(doc map[string]any)) []byte {
	t.Helper()
	var doc map[string]any
	if err := json.Unmarshal(embedded, &doc); err != nil {
		t.Fatal(err)
	}
	f(doc)
	b, err := json.Marshal(doc)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func locale(doc map[string]any, l string) map[string]any {
	return doc["locales"].(map[string]any)[l].(map[string]any)
}

func TestParseRefusals(t *testing.T) {
	cases := map[string]func(map[string]any){
		"missing source key":      func(d map[string]any) { delete(locale(d, "en"), "bot.help") },
		"missing locale key":      func(d map[string]any) { delete(locale(d, "tr"), "bot.help") },
		"extra locale key":        func(d map[string]any) { locale(d, "tr")["bot.extra"] = "x" },
		"empty value":             func(d map[string]any) { locale(d, "tr")["bot.help"] = " " },
		"control character":       func(d map[string]any) { locale(d, "tr")["bot.help"] = "a\x07b" },
		"bidi override":           func(d map[string]any) { locale(d, "tr")["bot.help"] = "a\u202eb" },
		"plural separator":        func(d map[string]any) { locale(d, "tr")["bot.help"] = "a|b" },
		"placeholder mismatch":    func(d map[string]any) { locale(d, "tr")["bot.link.how"] = "open :link" },
		"missing placeholder":     func(d map[string]any) { locale(d, "tr")["bot.link.how"] = "open the page" },
		"value too long":          func(d map[string]any) { locale(d, "tr")["bot.help"] = strings.Repeat("x", 4097) },
		"missing locale":          func(d map[string]any) { delete(d["locales"].(map[string]any), "ja") },
		"unregistered locale":     func(d map[string]any) { d["locales"].(map[string]any)["xx"] = locale(d, "en") },
		"missing native":          func(d map[string]any) { delete(d["native"].(map[string]any), "ja") },
		"bad version":             func(d map[string]any) { d["v"] = 2 },
		"unknown member":          func(d map[string]any) { d["extra"] = true },
		"fallback outside":        func(d map[string]any) { d["fallback"] = []string{"xx"} },
		"source in fallback":      func(d map[string]any) { d["fallback"] = []string{"en"} },
		"native with placeholder": func(d map[string]any) { d["native"].(map[string]any)["ja"] = ":x" },
	}
	for name, f := range cases {
		if _, err := Parse(mutate(t, f)); err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
	if _, err := Parse(mutate(t, func(map[string]any) {})); err != nil {
		t.Fatalf("round trip refused: %v", err)
	}
	if _, err := Parse([]byte("{")); err == nil {
		t.Fatal("broken json accepted")
	}
}

func TestDecimalSeparator(t *testing.T) {
	for _, l := range []string{"cs", "de", "es", "fr", "id", "it", "nl", "pl", "pt-BR", "ro", "ru", "tr", "uk", "vi"} {
		if DecimalSeparator(l) != "," {
			t.Errorf("%s", l)
		}
	}
	for _, l := range []string{"en", "ja", "ar", "zh-CN", "hi"} {
		if DecimalSeparator(l) != "." {
			t.Errorf("%s", l)
		}
	}
}
