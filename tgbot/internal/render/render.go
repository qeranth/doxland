package render

import (
	"errors"
	"regexp"
	"strconv"
	"strings"
	"unicode/utf16"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/jsonx"
)

const (
	MaxChars        = 4096
	SingleTitleMax  = 120
	DigestTitleMax  = 60
	DigestMax       = 10
	MaxPhotos       = 32
	digestButtonRow = 5
)

var (
	pasteID  = regexp.MustCompile(`^[0-9A-Za-z]{12}$`)
	username = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	handle   = regexp.MustCompile(`^[A-Za-z0-9_]{4,32}$`)
)

var (
	ErrInvalid  = errors.New("render: invalid item")
	ErrTooLong  = errors.New("render: post longer than 4096 characters")
	ErrNoItems  = errors.New("render: digest without items")
	ErrTooMany  = errors.New("render: digest with more than 10 items")
	proseKinds  = map[string]bool{"text": true, "markdown": true, "mixed": true}
	knownKinds  = map[string]bool{"text": true, "code": true, "mixed": true, "data": true, "log": true, "diff": true, "markdown": true, "art": true}
	knownRanks  = map[string]bool{"": true, "rich": true, "elite": true}
	htmlEscaper = strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", `"`, "&quot;")
)

type AuthorKind int

const (
	AuthorGuest AuthorKind = iota
	AuthorProfile
	AuthorHandle
)

type Author struct {
	Kind     AuthorKind
	Username string
	Handle   string
}

type Item struct {
	PasteID string
	Title   string
	Kind    string
	Lang    string
	Lines   int64
	Size    int64
	Author  Author
	Rank    string
	Photos  int64
	Removed bool
}

type Post struct {
	Text     string
	Keyboard botapi.InlineKeyboardMarkup
	Hash     [32]byte
	Plain    string
	PasteIDs []string
}

type Renderer struct {
	Catalog *i18n.Catalog
	Locale  string
	Base    string
	Tag     func(canonical []byte) ([32]byte, error)
}

func EscapeHTML(s string) string {
	return htmlEscaper.Replace(s)
}

func (r Renderer) t(key string) string {
	return r.Catalog.Raw(r.Locale, key)
}

func (r Renderer) pasteURL(id string) string {
	return r.Base + "/p/" + id
}

func (r Renderer) validate(it Item) error {
	if !pasteID.MatchString(it.PasteID) || it.Lines < 0 || it.Size < 0 || it.Photos < 0 || it.Photos > MaxPhotos || !knownRanks[it.Rank] {
		return ErrInvalid
	}
	if it.Kind != "" && !knownKinds[it.Kind] {
		return ErrInvalid
	}
	switch it.Author.Kind {
	case AuthorGuest:
	case AuthorProfile:
		if !username.MatchString(it.Author.Username) {
			return ErrInvalid
		}
	case AuthorHandle:
		if !handle.MatchString(it.Author.Handle) || !username.MatchString(it.Author.Username) {
			return ErrInvalid
		}
	default:
		return ErrInvalid
	}
	return nil
}

func (r Renderer) title(raw string, limit int) string {
	t := CleanTitle(raw, limit)
	if t == "" {
		return r.t("bot.channel.untitled")
	}
	return t
}

func (r Renderer) author(a Author) string {
	switch a.Kind {
	case AuthorHandle:
		return EscapeHTML("@" + a.Handle)
	case AuthorProfile:
		return `<a href="` + EscapeHTML(r.Base+"/u/"+a.Username) + `">` + EscapeHTML(a.Username) + `</a>`
	}
	return EscapeHTML(r.t("bot.channel.anonymous"))
}

func badge(rank string) string {
	if rank == "" {
		return ""
	}
	return " " + EscapeHTML("["+rank+"]")
}

func (r Renderer) by(a Author) string {
	label := r.t("bot.channel.by")
	before, after, ok := strings.Cut(label, ":author")
	if !ok {
		return EscapeHTML(label) + " " + r.author(a)
	}
	return EscapeHTML(before) + r.author(a) + EscapeHTML(after)
}

func (r Renderer) link(id, text string) string {
	return `<a href="` + EscapeHTML(r.pasteURL(id)) + `">` + EscapeHTML(text) + `</a>`
}

func Code(text string) string {
	return "<code>" + EscapeHTML(text) + "</code>"
}

func (r Renderer) photos(n int64) string {
	if n <= 0 {
		return ""
	}
	return EscapeHTML(i18n.Substitute(r.t("bot.channel.photos"), map[string]string{"count": strconv.FormatInt(n, 10)}))
}

func (r Renderer) lines(n int64) string {
	return EscapeHTML(i18n.Substitute(r.t("bot.channel.lines"), map[string]string{"n": strconv.FormatInt(n, 10)}))
}

func (r Renderer) kind(k string) string {
	if k == "" {
		return ""
	}
	return EscapeHTML(r.t("public.kinds." + k))
}

func (r Renderer) language(kind, lang string) string {
	if !proseKinds[kind] || lang == "" || lang == "und" {
		return ""
	}
	name := r.Catalog.Native(lang)
	if name == "" {
		return ""
	}
	return EscapeHTML(name)
}

func Size(bytes int64, locale string) string {
	if bytes < 1024 {
		return strconv.FormatInt(bytes, 10) + " B"
	}
	unit := "KiB"
	tenths := (bytes*20 + 1024) / 2048
	if tenths >= 10240 {
		unit = "MiB"
		tenths = (bytes*20 + 1048576) / 2097152
	}
	return strconv.FormatInt(tenths/10, 10) + i18n.DecimalSeparator(locale) + strconv.FormatInt(tenths%10, 10) + " " + unit
}

func joinParts(parts ...string) string {
	var kept []string
	for _, p := range parts {
		if p != "" {
			kept = append(kept, p)
		}
	}
	return strings.Join(kept, " · ")
}

func (r Renderer) Single(it Item) (Post, error) {
	if err := r.validate(it); err != nil {
		return Post{}, err
	}
	var b strings.Builder
	b.WriteString(Code(r.title(it.Title, SingleTitleMax)) + " · " + r.link(it.PasteID, r.t("bot.channel.open")))
	b.WriteByte('\n')
	b.WriteString(joinParts(r.kind(it.Kind), r.language(it.Kind, it.Lang), r.lines(it.Lines), EscapeHTML(Size(it.Size, r.Locale)),
		r.photos(it.Photos)))
	b.WriteByte('\n')
	b.WriteString(r.by(it.Author) + badge(it.Rank))
	kb := botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{{
		{Text: r.t("bot.channel.open"), URL: r.pasteURL(it.PasteID)},
	}}}
	return r.finish(b.String(), kb, []string{it.PasteID})
}

func (r Renderer) Digest(items []Item) (Post, error) {
	if len(items) == 0 {
		return Post{}, ErrNoItems
	}
	if len(items) > DigestMax {
		return Post{}, ErrTooMany
	}
	var b strings.Builder
	b.WriteString("<b>" + EscapeHTML(r.t("bot.channel.digest")) + "</b>")
	var buttons []botapi.InlineKeyboardButton
	var ids []string
	live := 0
	for i, it := range items {
		if err := r.validate(it); err != nil {
			return Post{}, err
		}
		n := strconv.Itoa(i + 1)
		b.WriteByte('\n')
		if it.Removed {
			b.WriteString(n + ". " + EscapeHTML(r.t("bot.channel.removed")))
			continue
		}
		live++
		b.WriteString(r.link(it.PasteID, n) + ". " + Code(r.title(it.Title, DigestTitleMax)) + " — ")
		b.WriteString(joinParts(r.kind(it.Kind), r.lines(it.Lines), r.photos(it.Photos), r.author(it.Author)+badge(it.Rank)))
		buttons = append(buttons, botapi.InlineKeyboardButton{Text: n, URL: r.pasteURL(it.PasteID)})
		ids = append(ids, it.PasteID)
	}
	if live == 0 {
		return Post{}, ErrNoItems
	}
	kb := botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{}}
	for i := 0; i < len(buttons); i += digestButtonRow {
		kb.InlineKeyboard = append(kb.InlineKeyboard, buttons[i:min(i+digestButtonRow, len(buttons))])
	}
	return r.finish(b.String(), kb, ids)
}

func (r Renderer) Removed() Post {
	p, err := r.finish(EscapeHTML(r.t("bot.channel.removed")), botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{}}, nil)
	if err != nil {
		panic(err)
	}
	return p
}

func (r Renderer) finish(text string, kb botapi.InlineKeyboardMarkup, ids []string) (Post, error) {
	plain, err := Plain(text)
	if err != nil {
		return Post{}, err
	}
	if len(utf16.Encode([]rune(plain))) > MaxChars {
		return Post{}, ErrTooLong
	}
	tag, err := r.Tag(Canonical(text, kb))
	if err != nil {
		return Post{}, err
	}
	return Post{Text: text, Keyboard: kb, Hash: tag, Plain: plain, PasteIDs: ids}, nil
}

func Canonical(text string, kb botapi.InlineKeyboardMarkup) []byte {
	rows := make([]any, 0, len(kb.InlineKeyboard))
	for _, row := range kb.InlineKeyboard {
		cells := make([]any, 0, len(row))
		for _, btn := range row {
			cells = append(cells, map[string]any{"text": btn.Text, "url": btn.URL})
		}
		rows = append(rows, cells)
	}
	b, err := jsonx.Canonical(map[string]any{"text": text, "keyboard": rows})
	if err != nil {
		panic(err)
	}
	return b
}

var plainTags = map[string]bool{"b": true, "/b": true, "code": true, "/code": true, "/a": true}

var entityRef = map[string]string{"&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": `"`}

func Plain(html string) (string, error) {
	var b strings.Builder
	for i := 0; i < len(html); {
		switch html[i] {
		case '<':
			j := strings.IndexByte(html[i:], '>')
			if j < 0 {
				return "", ErrInvalid
			}
			tag := html[i+1 : i+j]
			if !plainTags[tag] && !strings.HasPrefix(tag, `a href="`) {
				return "", ErrInvalid
			}
			i += j + 1
		case '&':
			j := strings.IndexByte(html[i:], ';')
			if j < 0 {
				return "", ErrInvalid
			}
			v, ok := entityRef[html[i:i+j+1]]
			if !ok {
				return "", ErrInvalid
			}
			b.WriteString(v)
			i += j + 1
		default:
			b.WriteByte(html[i])
			i++
		}
	}
	return b.String(), nil
}

func PasteIDs(urls []string, base string) []string {
	var out []string
	prefix := base + "/p/"
	for _, u := range urls {
		if id, ok := strings.CutPrefix(u, prefix); ok && pasteID.MatchString(id) {
			out = append(out, id)
		}
	}
	return out
}
