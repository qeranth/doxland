package commands

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/payclient"
	"doxland/tgbot/internal/ratelimit"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/updates"
)

const languageRow = 3

type Bot struct {
	Pool         *db.Pool
	Bot          *botapi.Client
	Catalog      *i18n.Catalog
	Links        *links.Service
	Stars        *stars.Service
	Pay          *payclient.Client
	Metrics      *metrics.Registry
	Log          *slog.Logger
	Now          func() time.Time
	Wake         func()
	Base         string
	BotUsername  func() string
	StarsEnabled bool
	ChannelID    func() int64
	ProbeChatID  int64
	OnChannel    func()
	Keys         *keystore.Store

	commandLimit  *ratelimit.GCRA
	callbackLimit *ratelimit.GCRA
	buyLimit      *ratelimit.GCRA
	claimLimit    *ratelimit.GCRA
	notice        *ratelimit.Notice
}

func (b *Bot) Init() {
	b.commandLimit = ratelimit.NewGCRA(20, time.Minute, 10)
	b.callbackLimit = ratelimit.NewGCRA(30, time.Minute, 10)
	b.buyLimit = ratelimit.NewGCRA(5, time.Hour, 5)
	b.claimLimit = ratelimit.NewGCRA(10, time.Hour, 10)
	b.notice = ratelimit.NewNotice(time.Minute)
}

func (b *Bot) Handle(ctx context.Context, s updates.Stored) error {
	switch s.Kind {
	case updates.KindCommand:
		var c updates.Command
		if err := json.Unmarshal(s.Payload, &c); err != nil {
			return nil
		}
		return b.command(ctx, s.UpdateID, c)
	case updates.KindCallback:
		var c updates.Callback
		if err := json.Unmarshal(s.Payload, &c); err != nil {
			return nil
		}
		return b.callback(ctx, s.UpdateID, c)
	case updates.KindPreCheckout:
		var q updates.PreCheckout
		if err := json.Unmarshal(s.Payload, &q); err != nil {
			return nil
		}
		locale, err := b.touch(ctx, q.From)
		if err != nil {
			locale = i18n.Source
		}
		b.Stars.Precheck(ctx, stars.PreCheckout{ID: q.ID, From: q.From.ID, Currency: q.Currency, Total: q.Total, Payload: q.Payload},
			s.ReceivedAt, locale)
		return nil
	case updates.KindPayment:
		var p updates.Payment
		if err := json.Unmarshal(s.Payload, &p); err != nil {
			return nil
		}
		if _, err := b.touch(ctx, p.From); err != nil {
			return &updates.Retry{Code: "database"}
		}
		err := b.Stars.HandlePayment(ctx, stars.Payment{From: p.From.ID, Currency: p.Currency, Total: p.Total, Payload: p.Payload,
			ChargeID: p.ChargeID, ProviderChargeID: p.ProviderChargeID}, "update")
		if err != nil {
			return &updates.Retry{Code: "pay_unavailable"}
		}
		return nil
	case updates.KindRefunded:
		var r updates.Refunded
		if err := json.Unmarshal(s.Payload, &r); err != nil {
			return nil
		}
		if _, err := b.touch(ctx, r.From); err != nil {
			return &updates.Retry{Code: "database"}
		}
		if err := b.Stars.ExternalRefund(ctx, r.ChargeID); err != nil {
			return &updates.Retry{Code: "database"}
		}
		return nil
	case updates.KindMembership:
		var m updates.Membership
		if err := json.Unmarshal(s.Payload, &m); err != nil {
			return nil
		}
		return b.membership(ctx, m)
	}
	return nil
}

func (b *Bot) touch(ctx context.Context, f updates.From) (string, error) {
	r, err := b.Links.Touch(ctx, links.From{ID: f.ID, Username: f.Username, LanguageCode: f.LanguageCode})
	if err != nil {
		return "", err
	}
	o, c := "", ""
	if r.Locale != nil {
		o = *r.Locale
	}
	if r.LanguageCode != nil {
		c = *r.LanguageCode
	}
	return i18n.Locale(o, c), nil
}

func (b *Bot) membership(ctx context.Context, m updates.Membership) error {
	active := m.Status == "member" || m.Status == "administrator" || m.Status == "creator" || m.Status == "restricted"
	switch m.ChatType {
	case "private":
		if m.Status == "kicked" {
			return retryOnErr(b.Links.SetBlocked(ctx, m.ChatID))
		}
		return nil
	case "group", "supergroup", "channel":
		if m.ChatID == b.ChannelID() && b.ChannelID() != 0 {
			b.OnChannel()
			return nil
		}
		if m.ChatID == b.ProbeChatID && b.ProbeChatID != 0 {
			return nil
		}
		if active {
			err := b.Bot.Call(ctx, "leaveChat", botapi.ChatRef{ChatID: m.ChatID}, nil)
			switch botapi.KindOf(err) {
			case botapi.KindOK, botapi.KindBadRequest, botapi.KindForbidden, botapi.KindForbiddenChat:
				return nil
			}
			return &updates.Retry{Code: "telegram"}
		}
	}
	return nil
}

func retryOnErr(err error) error {
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	return nil
}

func (b *Bot) url(path string) string {
	return b.Base + path
}

func (b *Bot) reply(ctx context.Context, chatID int64, idem string, text string, kb *botapi.InlineKeyboardMarkup) error {
	err := db.Tx(ctx, b.Pool, func(tx pgx.Tx) error {
		_, err := ops.QueueDM(ctx, tx, b.Keys, chatID, idem, ops.Message(chatID, text, kb), b.Now().UTC())
		return err
	})
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	b.Wake()
	return nil
}

func (b *Bot) edit(ctx context.Context, chatID, messageID int64, idem string, text string, kb *botapi.InlineKeyboardMarkup) error {
	err := db.Tx(ctx, b.Pool, func(tx pgx.Tx) error {
		_, err := ops.QueueDM(ctx, tx, b.Keys, chatID, idem, ops.Edit(chatID, messageID, text, kb), b.Now().UTC())
		return err
	})
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	b.Wake()
	return nil
}

func ParseCommand(text, botUsername string) (string, string, bool) {
	if !strings.HasPrefix(text, "/") {
		return "", "", false
	}
	head, rest, _ := strings.Cut(text, " ")
	name := head[1:]
	if at := strings.IndexByte(name, '@'); at >= 0 {
		if !strings.EqualFold(name[at+1:], botUsername) {
			return "", "", false
		}
		name = name[:at]
	}
	if name == "" || len(name) > 32 {
		return "", "", false
	}
	for i := 0; i < len(name); i++ {
		c := name[i]
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_') {
			return "", "", false
		}
	}
	return strings.ToLower(name), strings.TrimSpace(rest), true
}

func (b *Bot) limited(ctx context.Context, g *ratelimit.GCRA, from updates.From, chatID int64, updateID int64, locale string) (bool, error) {
	key := strconv.FormatInt(from.ID, 10)
	now := b.Now()
	if ok, _ := g.Allow(key, now); ok {
		return false, nil
	}
	b.Metrics.Inc("doxland_tg_rate_limited_total", "user")
	if b.notice.Due(key, now) {
		return true, b.reply(ctx, chatID, "dm:reply:"+itoa(updateID), b.Catalog.T(locale, "bot.rate_limited", nil), nil)
	}
	return true, nil
}

func itoa(n int64) string {
	return strconv.FormatInt(n, 10)
}

func (b *Bot) command(ctx context.Context, updateID int64, c updates.Command) error {
	locale, err := b.touch(ctx, c.From)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	if limited, err := b.limited(ctx, b.commandLimit, c.From, c.ChatID, updateID, locale); limited || err != nil {
		return err
	}
	name, param, ok := ParseCommand(c.Text, b.BotUsername())
	idem := "dm:reply:" + itoa(updateID)
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	if !ok {
		return b.reply(ctx, c.ChatID, idem, t("bot.unknown", nil), nil)
	}
	switch name {
	case "start":
		if links.IsTokenParam(param) {
			if limited, err := b.limited(ctx, b.claimLimit, c.From, c.ChatID, updateID, locale); limited || err != nil {
				return err
			}
			return b.claim(ctx, c, param, idem, locale)
		}
		return b.reply(ctx, c.ChatID, idem, t("bot.start.welcome", nil), nil)
	case "link":
		return b.reply(ctx, c.ChatID, idem, t("bot.link.how", map[string]string{"url": b.url("/account/telegram")}), nil)
	case "status":
		return b.status(ctx, c, idem, locale)
	case "buy":
		return b.buy(ctx, c, idem, locale)
	case "hide", "show":
		_, err := b.Links.SetHiddenTelegram(ctx, c.From.ID, name == "hide")
		if errors.Is(err, links.ErrNotLinked) {
			return b.reply(ctx, c.ChatID, idem, t("bot.status.none", nil), nil)
		}
		if err != nil {
			return &updates.Retry{Code: "database"}
		}
		if name == "hide" {
			b.Metrics.Inc("doxland_tg_links_total", "hide")
			return b.reply(ctx, c.ChatID, idem, t("bot.hide.done", nil), nil)
		}
		b.Metrics.Inc("doxland_tg_links_total", "show")
		return b.reply(ctx, c.ChatID, idem, t("bot.show.done", nil), nil)
	case "unlink":
		l, err := b.Links.ByTelegram(ctx, b.Pool, c.From.ID)
		if err != nil {
			return &updates.Retry{Code: "database"}
		}
		if l == nil {
			return b.reply(ctx, c.ChatID, idem, t("bot.status.none", nil), nil)
		}
		kb := &botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{{
			{Text: t("bot.unlink.button_ok", nil), CallbackData: "ul:ok"},
			{Text: t("bot.link.button_no", nil), CallbackData: "ul:no"},
		}}}
		return b.reply(ctx, c.ChatID, idem, t("bot.unlink.confirm", map[string]string{"username": l.Username}), kb)
	case "language":
		return b.reply(ctx, c.ChatID, idem, t("bot.language.choose", nil), b.languageKeyboard(locale))
	case "privacy":
		return b.reply(ctx, c.ChatID, idem, t("bot.privacy", map[string]string{"url": b.url("/privacy")}), nil)
	case "terms":
		return b.reply(ctx, c.ChatID, idem, t("bot.terms", map[string]string{"url": b.url("/tos")}), nil)
	case "paysupport":
		return b.reply(ctx, c.ChatID, idem, t("bot.paysupport", map[string]string{"url": b.url("/contact")}), nil)
	case "help":
		return b.reply(ctx, c.ChatID, idem, t("bot.help", nil), nil)
	}
	return b.reply(ctx, c.ChatID, idem, t("bot.unknown", nil), nil)
}

func (b *Bot) languageKeyboard(locale string) *botapi.InlineKeyboardMarkup {
	kb := &botapi.InlineKeyboardMarkup{}
	var row []botapi.InlineKeyboardButton
	for _, code := range config.Locales {
		row = append(row, botapi.InlineKeyboardButton{Text: b.Catalog.Native(code), CallbackData: "lg:" + code})
		if len(row) == languageRow {
			kb.InlineKeyboard = append(kb.InlineKeyboard, row)
			row = nil
		}
	}
	if len(row) > 0 {
		kb.InlineKeyboard = append(kb.InlineKeyboard, row)
	}
	kb.InlineKeyboard = append(kb.InlineKeyboard, []botapi.InlineKeyboardButton{{Text: b.Catalog.T(locale, "bot.language.auto", nil), CallbackData: "lg:auto"}})
	return kb
}

func (b *Bot) claim(ctx context.Context, c updates.Command, param, idem, locale string) error {
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	res, err := b.Links.Claim(ctx, c.From.ID, param)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	switch res.Outcome {
	case links.ClaimAlready:
		return b.reply(ctx, c.ChatID, idem, t("bot.link.already", map[string]string{"username": res.Username}), nil)
	case links.ClaimOtherAccount:
		return b.reply(ctx, c.ChatID, idem, t("bot.link.other_account", nil), nil)
	case links.ClaimConfirm:
		b.Metrics.Inc("doxland_tg_links_total", "claim")
		kb := &botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{{
			{Text: t("bot.link.button_ok", nil), CallbackData: "lk:ok:" + res.ClaimID},
			{Text: t("bot.link.button_no", nil), CallbackData: "lk:no:" + res.ClaimID},
		}}}
		return b.reply(ctx, c.ChatID, idem, t("bot.link.confirm", map[string]string{"username": res.Username}), kb)
	}
	b.Metrics.Inc("doxland_tg_links_total", "invalid")
	return b.reply(ctx, c.ChatID, idem, t("bot.link.invalid", nil), nil)
}

func (b *Bot) rankText(rank *string, locale string) string {
	if rank == nil {
		return b.Catalog.T(locale, "bot.rank.none", nil)
	}
	return *rank
}

func (b *Bot) status(ctx context.Context, c updates.Command, idem, locale string) error {
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	l, err := b.Links.ByTelegram(ctx, b.Pool, c.From.ID)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	if l == nil {
		return b.reply(ctx, c.ChatID, idem, t("bot.status.none", nil), nil)
	}
	summary, err := b.Pay.Summary(ctx, l.UserID)
	if err != nil {
		return b.reply(ctx, c.ChatID, idem, t("bot.error", nil), nil)
	}
	visibility := t("bot.status.shown", nil)
	if l.Hidden {
		visibility = t("bot.status.hidden", nil)
	}
	return b.reply(ctx, c.ChatID, idem, t("bot.status.linked", map[string]string{"username": l.Username,
		"rank": b.rankText(summary.Rank, locale), "visibility": visibility}), nil)
}

func (b *Bot) buy(ctx context.Context, c updates.Command, idem, locale string) error {
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	if !b.StarsEnabled {
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.unavailable", nil), nil)
	}
	l, err := b.Links.ByTelegram(ctx, b.Pool, c.From.ID)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	if l == nil {
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.needs_link", map[string]string{"url": b.url("/account/telegram")}), nil)
	}
	summary, err := b.Pay.Summary(ctx, l.UserID)
	if err != nil || !*summary.StarsEnabled || *summary.Frozen {
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.unavailable", nil), nil)
	}
	if len(summary.Offered) == 0 {
		if summary.Rank != nil && *summary.Rank == "elite" {
			return b.reply(ctx, c.ChatID, idem, t("bot.buy.none_available", nil), nil)
		}
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.unavailable", nil), nil)
	}
	kb := &botapi.InlineKeyboardMarkup{}
	for _, o := range summary.Offered {
		starsText := strconv.FormatInt(o.Stars, 10)
		label := t("bot.buy.button", map[string]string{"rank": o.Product, "stars": starsText})
		if o.Product == "upgrade" {
			label = t("bot.buy.button_upgrade", map[string]string{"stars": starsText})
		}
		kb.InlineKeyboard = append(kb.InlineKeyboard, []botapi.InlineKeyboardButton{{Text: label, CallbackData: "by:" + o.Product}})
	}
	return b.reply(ctx, c.ChatID, idem, t("bot.buy.choose", map[string]string{"username": l.Username}), kb)
}

func (b *Bot) answer(ctx context.Context, id, text string) {
	if err := b.Bot.Call(ctx, "answerCallbackQuery", botapi.AnswerCallback{CallbackQueryID: id, Text: text}, nil); err != nil {
		b.Log.Debug("answer_callback_failed", "code", "answer_callback_failed", "kind", string(botapi.KindOf(err)))
	}
}

func (b *Bot) callback(ctx context.Context, updateID int64, c updates.Callback) error {
	locale, err := b.touch(ctx, c.From)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	key := strconv.FormatInt(c.From.ID, 10)
	if ok, _ := b.callbackLimit.Allow(key, b.Now()); !ok {
		b.Metrics.Inc("doxland_tg_rate_limited_total", "user")
		text := ""
		if b.notice.Due(key, b.Now()) {
			text = t("bot.rate_limited", nil)
		}
		b.answer(ctx, c.ID, text)
		return nil
	}
	if c.ChatID != c.From.ID {
		b.answer(ctx, c.ID, "")
		return nil
	}
	idem := "dm:edit:" + itoa(updateID)
	switch {
	case strings.HasPrefix(c.Data, "lk:ok:"), strings.HasPrefix(c.Data, "lk:no:"):
		accept := strings.HasPrefix(c.Data, "lk:ok:")
		res, err := b.Links.Confirm(ctx, c.From.ID, c.Data[6:], accept)
		if err != nil {
			return &updates.Retry{Code: "database"}
		}
		var text string
		switch res.Outcome {
		case links.ConfirmDone:
			b.Metrics.Inc("doxland_tg_links_total", "create")
			text = t("bot.link.done", map[string]string{"username": res.Username})
		case links.ConfirmCancelled:
			b.Metrics.Inc("doxland_tg_links_total", "cancel")
			text = t("bot.link.cancelled", nil)
		case links.ConfirmAccountTaken:
			text = t("bot.link.account_taken", nil)
		case links.ConfirmOtherAccount:
			text = t("bot.link.other_account", nil)
		default:
			b.Metrics.Inc("doxland_tg_links_total", "invalid")
			b.answer(ctx, c.ID, t("bot.link.invalid", nil))
			return nil
		}
		b.answer(ctx, c.ID, "")
		return b.edit(ctx, c.ChatID, c.MessageID, idem, text, nil)
	case c.Data == "ul:ok":
		_, err := b.Links.UnlinkTelegram(ctx, c.From.ID, time.Unix(c.MessageDate, 0))
		if errors.Is(err, links.ErrNotLinked) {
			b.answer(ctx, c.ID, "")
			return b.edit(ctx, c.ChatID, c.MessageID, idem, t("bot.unlink.cancelled", nil), nil)
		}
		if err != nil {
			return &updates.Retry{Code: "database"}
		}
		b.Metrics.Inc("doxland_tg_links_total", "remove")
		b.answer(ctx, c.ID, "")
		return b.edit(ctx, c.ChatID, c.MessageID, idem, t("bot.unlink.done", nil), nil)
	case c.Data == "ul:no":
		b.answer(ctx, c.ID, "")
		return b.edit(ctx, c.ChatID, c.MessageID, idem, t("bot.unlink.cancelled", nil), nil)
	case strings.HasPrefix(c.Data, "lg:"):
		code := c.Data[3:]
		var override *string
		if code != "auto" {
			if !config.IsLocale(code) {
				b.answer(ctx, c.ID, "")
				return nil
			}
			override = &code
		}
		if err := b.Links.SetLocale(ctx, c.From.ID, override); err != nil {
			return &updates.Retry{Code: "database"}
		}
		next := i18n.Source
		if override != nil {
			next = *override
		} else if c.From.LanguageCode != "" {
			next = i18n.Locale("", c.From.LanguageCode)
		}
		b.answer(ctx, c.ID, "")
		return b.edit(ctx, c.ChatID, c.MessageID, idem, b.Catalog.T(next, "bot.language.done", nil), nil)
	case strings.HasPrefix(c.Data, "by:"):
		return b.purchase(ctx, updateID, c, c.Data[3:], locale)
	}
	b.answer(ctx, c.ID, "")
	return nil
}

func (b *Bot) purchase(ctx context.Context, updateID int64, c updates.Callback, product, locale string) error {
	t := func(key string, p map[string]string) string { return b.Catalog.T(locale, key, p) }
	idem := "dm:reply:" + itoa(updateID)
	if product != "rich" && product != "elite" && product != "upgrade" {
		b.answer(ctx, c.ID, "")
		return nil
	}
	if !b.StarsEnabled {
		b.answer(ctx, c.ID, "")
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.unavailable", nil), nil)
	}
	l, err := b.Links.ByTelegram(ctx, b.Pool, c.From.ID)
	if err != nil {
		return &updates.Retry{Code: "database"}
	}
	if l == nil {
		b.answer(ctx, c.ID, "")
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.needs_link", map[string]string{"url": b.url("/account/telegram")}), nil)
	}
	key := strconv.FormatInt(c.From.ID, 10)
	if ok, _ := b.buyLimit.Allow(key, b.Now()); !ok {
		b.Metrics.Inc("doxland_tg_rate_limited_total", "user")
		text := ""
		if b.notice.Due(key, b.Now()) {
			text = t("bot.rate_limited", nil)
		}
		b.answer(ctx, c.ID, text)
		return nil
	}
	_, err = b.Stars.StartPurchase(ctx, l, product, c.ID, locale, c.ChatID)
	b.answer(ctx, c.ID, "")
	if err != nil {
		b.Metrics.Inc("doxland_tg_stars_total", "invoice", "failed")
		return b.reply(ctx, c.ChatID, idem, t("bot.buy.unavailable", nil), nil)
	}
	return nil
}
