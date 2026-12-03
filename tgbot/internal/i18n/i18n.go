package i18n

import (
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"unicode/utf8"

	"doxland/tgbot/internal/config"
)

//go:embed catalog.json
var embedded []byte

const (
	Source        = "en"
	maxValueBytes = 4096
)

var Keys = []string{
	"bot.commands.start", "bot.commands.link", "bot.commands.status", "bot.commands.buy", "bot.commands.hide",
	"bot.commands.show", "bot.commands.unlink", "bot.commands.language", "bot.commands.privacy", "bot.commands.terms",
	"bot.commands.paysupport", "bot.commands.help",
	"bot.start.welcome",
	"bot.link.how", "bot.link.confirm", "bot.link.button_ok", "bot.link.button_no", "bot.link.done", "bot.link.invalid",
	"bot.link.already", "bot.link.other_account", "bot.link.account_taken", "bot.link.cancelled",
	"bot.status.linked", "bot.status.none", "bot.status.shown", "bot.status.hidden",
	"bot.rank.none",
	"bot.unlink.confirm", "bot.unlink.button_ok", "bot.unlink.done", "bot.unlink.cancelled",
	"bot.hide.done", "bot.show.done",
	"bot.buy.needs_link", "bot.buy.choose", "bot.buy.button", "bot.buy.button_upgrade", "bot.buy.none_available",
	"bot.buy.unavailable",
	"bot.invoice.title", "bot.invoice.description", "bot.invoice.label",
	"bot.precheck.not_available", "bot.precheck.expired", "bot.precheck.wrong_payer", "bot.precheck.try_again",
	"bot.paid.done", "bot.paid.gift", "bot.paid.refunded_auto",
	"bot.refund.done",
	"bot.notify.rank_active", "bot.notify.rank_removed",
	"bot.notify.digest", "bot.notify.more", "bot.notify.open", "bot.notify.protected", "bot.notify.comment", "bot.notify.reply",
	"bot.notify.mention", "bot.notify.reaction", "bot.notify.follow", "bot.notify.milestone", "bot.notify.following_paste",
	"bot.notify.following_more", "bot.notify.badge", "bot.notify.contest", "bot.notify.contest_events.accepted",
	"bot.notify.contest_events.refused", "bot.notify.contest_events.disqualified", "bot.notify.contest_events.voting",
	"bot.notify.contest_events.place", "bot.notify.moderation", "bot.notify.legacy", "bot.notify.someone", "bot.notify.untitled",
	"bot.notify.message", "bot.notify.open_messages", "bot.notify.crew_invite", "bot.notify.crew_request", "bot.notify.today",
	"bot.notify.group", "bot.notify.group_invite", "bot.notify.group_added", "bot.notify.friend_request", "bot.notify.friend_accepted",
	"bot.buttons.open_groups", "bot.buttons.open_friends",
	"bot.language.choose", "bot.language.auto", "bot.language.done",
	"bot.privacy", "bot.terms", "bot.paysupport", "bot.help", "bot.unknown", "bot.rate_limited", "bot.error",
	"bot.channel.by", "bot.channel.anonymous", "bot.channel.lines", "bot.channel.open", "bot.channel.digest",
	"bot.channel.removed", "bot.channel.untitled", "bot.channel.photos",
	"public.kinds.text", "public.kinds.code", "public.kinds.mixed", "public.kinds.data", "public.kinds.log",
	"public.kinds.diff", "public.kinds.markdown", "public.kinds.art",
}

var placeholder = regexp.MustCompile(`:([A-Za-z][A-Za-z0-9_]*)`)

type document struct {
	V        int                          `json:"v"`
	Locales  map[string]map[string]string `json:"locales"`
	Native   map[string]string            `json:"native"`
	Fallback []string                     `json:"fallback"`
}

type Catalog struct {
	messages map[string]map[string]string
	native   map[string]string
	fallback []string
}

func Embedded() (*Catalog, error) {
	return Parse(embedded)
}

func Parse(data []byte) (*Catalog, error) {
	var doc document
	dec := json.NewDecoder(strings.NewReader(string(data)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&doc); err != nil {
		return nil, fmt.Errorf("i18n: catalogue is not valid: %w", err)
	}
	if doc.V != 1 {
		return nil, errors.New("i18n: unsupported catalogue version")
	}
	en, ok := doc.Locales[Source]
	if !ok {
		return nil, errors.New("i18n: catalogue lacks the source locale")
	}
	for _, k := range Keys {
		if _, ok := en[k]; !ok {
			return nil, fmt.Errorf("i18n: source locale lacks %s", k)
		}
	}
	for _, code := range config.Locales {
		msgs, ok := doc.Locales[code]
		if !ok {
			return nil, fmt.Errorf("i18n: catalogue lacks locale %s", code)
		}
		name := doc.Native[code]
		if err := checkValue(name); err != nil || strings.Contains(name, ":") {
			return nil, fmt.Errorf("i18n: native name of %s: invalid", code)
		}
		for k, english := range en {
			v, ok := msgs[k]
			if !ok {
				return nil, fmt.Errorf("i18n: %s lacks %s", code, k)
			}
			if err := checkValue(v); err != nil {
				return nil, fmt.Errorf("i18n: %s %s: %w", code, k, err)
			}
			if !slices.Equal(placeholders(v), placeholders(english)) {
				return nil, fmt.Errorf("i18n: %s %s: placeholders differ from %s", code, k, Source)
			}
		}
		for k := range msgs {
			if _, ok := en[k]; !ok {
				return nil, fmt.Errorf("i18n: %s has %s that %s lacks", code, k, Source)
			}
		}
	}
	if len(doc.Locales) != len(config.Locales) || len(doc.Native) != len(config.Locales) {
		return nil, errors.New("i18n: catalogue has locales outside the registry")
	}
	for _, f := range doc.Fallback {
		if !config.IsLocale(f) || f == Source {
			return nil, errors.New("i18n: invalid fallback locale")
		}
	}
	return &Catalog{messages: doc.Locales, native: doc.Native, fallback: doc.Fallback}, nil
}

func checkValue(v string) error {
	if v == "" || strings.TrimSpace(v) == "" {
		return errors.New("empty value")
	}
	if len(v) > maxValueBytes {
		return errors.New("value longer than 4096 bytes")
	}
	if !utf8.ValidString(v) {
		return errors.New("value is not utf-8")
	}
	for _, r := range v {
		if r == '\n' {
			continue
		}
		if r < 0x20 || r >= 0x7f && r <= 0x9f || r >= 0x202a && r <= 0x202e || r >= 0x2066 && r <= 0x2069 || r == 0xfeff {
			return errors.New("value contains a control character")
		}
	}
	if strings.Contains(v, "|") {
		return errors.New("value contains a plural separator")
	}
	return nil
}

func placeholders(v string) []string {
	var out []string
	for _, m := range placeholder.FindAllStringSubmatch(v, -1) {
		if !slices.Contains(out, m[1]) {
			out = append(out, m[1])
		}
	}
	slices.Sort(out)
	return out
}

func (c *Catalog) Fallback() []string {
	return slices.Clone(c.fallback)
}

func (c *Catalog) Native(locale string) string {
	return c.native[locale]
}

func (c *Catalog) Raw(locale, key string) string {
	if m, ok := c.messages[locale]; ok {
		if v, ok := m[key]; ok {
			return v
		}
	}
	return c.messages[Source][key]
}

func (c *Catalog) Lookup(locale, key string) (string, bool) {
	if m, ok := c.messages[locale]; ok {
		if v, ok := m[key]; ok {
			return v, true
		}
	}
	v, ok := c.messages[Source][key]
	return v, ok
}

func (c *Catalog) T(locale, key string, params map[string]string) string {
	return Substitute(c.Raw(locale, key), params)
}

func Substitute(v string, params map[string]string) string {
	if len(params) == 0 || !strings.Contains(v, ":") {
		return v
	}
	var b strings.Builder
	for i := 0; i < len(v); {
		if v[i] != ':' || i+1 >= len(v) || !isLetter(v[i+1]) {
			b.WriteByte(v[i])
			i++
			continue
		}
		j := i + 2
		for j < len(v) && (isLetter(v[j]) || v[j] >= '0' && v[j] <= '9' || v[j] == '_') {
			j++
		}
		if val, ok := params[v[i+1:j]]; ok {
			b.WriteString(val)
		} else {
			b.WriteString(v[i:j])
		}
		i = j
	}
	return b.String()
}

func isLetter(c byte) bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z'
}

type entry struct {
	code    string
	aliases []string
	exclude []string
}

var registry = []entry{
	{"ar", []string{"ar"}, nil}, {"bn", []string{"bn"}, nil}, {"cs", []string{"cs"}, nil}, {"de", []string{"de"}, nil},
	{"en", []string{"en"}, nil}, {"es", []string{"es"}, nil}, {"fa", []string{"fa"}, nil},
	{"fil", []string{"fil", "tl"}, nil}, {"fr", []string{"fr"}, nil}, {"hi", []string{"hi"}, nil},
	{"id", []string{"id", "in"}, nil}, {"it", []string{"it"}, nil}, {"ja", []string{"ja"}, nil}, {"ko", []string{"ko"}, nil},
	{"ms", []string{"ms"}, nil}, {"nl", []string{"nl"}, nil}, {"pl", []string{"pl"}, nil}, {"pt-BR", []string{"pt"}, nil},
	{"ro", []string{"ro", "mo"}, nil}, {"ru", []string{"ru"}, nil}, {"sw", []string{"sw"}, nil}, {"th", []string{"th"}, nil},
	{"tr", []string{"tr"}, nil}, {"uk", []string{"uk"}, nil}, {"ur", []string{"ur"}, nil}, {"vi", []string{"vi"}, nil},
	{"zh-CN", []string{"zh"}, []string{"zh-hant", "zh-tw", "zh-hk", "zh-mo"}},
}

var tagPattern = regexp.MustCompile(`^[A-Za-z]{1,8}(-[A-Za-z0-9]{1,8})*$`)

func Negotiate(tag string) string {
	if len(tag) > 64 || !tagPattern.MatchString(tag) {
		return ""
	}
	t := strings.ToLower(tag)
	var prefixes []string
	for p := t; ; {
		prefixes = append(prefixes, p)
		i := strings.LastIndexByte(p, '-')
		if i < 0 {
			break
		}
		p = p[:i]
	}
	for _, p := range prefixes {
		for _, e := range registry {
			if slices.Contains(e.exclude, p) {
				return ""
			}
		}
	}
	for _, p := range prefixes {
		for _, e := range registry {
			if strings.ToLower(e.code) == p || slices.Contains(e.aliases, p) {
				return e.code
			}
		}
	}
	return ""
}

func Locale(override, languageCode string) string {
	if config.IsLocale(override) {
		return override
	}
	if l := Negotiate(languageCode); l != "" {
		return l
	}
	return Source
}

func CommandLanguage(locale string) string {
	if locale == "fil" {
		return "tl"
	}
	code, _, _ := strings.Cut(locale, "-")
	return code
}

var decimalComma = []string{"cs", "de", "es", "fr", "id", "it", "nl", "pl", "pt-BR", "ro", "ru", "tr", "uk", "vi"}

func DecimalSeparator(locale string) string {
	if slices.Contains(decimalComma, locale) {
		return ","
	}
	return "."
}
