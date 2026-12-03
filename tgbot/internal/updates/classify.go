package updates

import (
	"encoding/json"
	"errors"
	"strings"
	"unicode/utf8"

	"doxland/tgbot/internal/botapi"
)

const (
	KindCommand     = "command"
	KindCallback    = "callback"
	KindPreCheckout = "pre_checkout"
	KindPayment     = "payment"
	KindRefunded    = "refunded"
	KindMembership  = "membership"
	KindIgnored     = "ignored"

	LanePayment     = "payment"
	LaneInteractive = "interactive"
	LaneBackground  = "background"

	MaxUpdateBytes = 256 << 10
	maxDepth       = 16
	commandMax     = 256
)

var (
	ErrTooLarge  = errors.New("updates: update too large")
	ErrMalformed = errors.New("updates: malformed update")
)

type From struct {
	ID           int64  `json:"id"`
	Username     string `json:"username,omitempty"`
	LanguageCode string `json:"language_code,omitempty"`
}

type Command struct {
	From   From   `json:"from"`
	ChatID int64  `json:"chat_id"`
	Text   string `json:"text"`
}

type Callback struct {
	ID          string `json:"id"`
	From        From   `json:"from"`
	Data        string `json:"data"`
	MessageID   int64  `json:"message_id"`
	MessageDate int64  `json:"message_date"`
	ChatID      int64  `json:"chat_id"`
}

type PreCheckout struct {
	ID       string `json:"id"`
	From     From   `json:"from"`
	Currency string `json:"currency"`
	Total    int64  `json:"total_amount"`
	Payload  string `json:"invoice_payload"`
}

type Payment struct {
	From             From    `json:"from"`
	Currency         string  `json:"currency"`
	Total            int64   `json:"total_amount"`
	Payload          string  `json:"invoice_payload"`
	ChargeID         string  `json:"telegram_payment_charge_id"`
	ProviderChargeID *string `json:"provider_payment_charge_id"`
}

type Refunded struct {
	From     From   `json:"from"`
	Currency string `json:"currency"`
	Total    int64  `json:"total_amount"`
	Payload  string `json:"invoice_payload"`
	ChargeID string `json:"telegram_payment_charge_id"`
}

type Membership struct {
	ChatID   int64  `json:"chat_id"`
	ChatType string `json:"chat_type"`
	Status   string `json:"status"`
}

type Classified struct {
	UpdateID int64
	Kind     string
	Lane     string
	TgUserID *int64
	Payload  []byte
}

func Depth(data []byte) error {
	depth := 0
	inString := false
	escaped := false
	for _, c := range data {
		if inString {
			switch {
			case escaped:
				escaped = false
			case c == '\\':
				escaped = true
			case c == '"':
				inString = false
			}
			continue
		}
		switch c {
		case '"':
			inString = true
		case '{', '[':
			depth++
			if depth > maxDepth {
				return ErrMalformed
			}
		case '}', ']':
			depth--
		}
	}
	return nil
}

func Decode(data []byte) (botapi.Update, error) {
	if len(data) > MaxUpdateBytes {
		return botapi.Update{}, ErrTooLarge
	}
	if !utf8.Valid(data) || Depth(data) != nil {
		return botapi.Update{}, ErrMalformed
	}
	var probe struct {
		UpdateID *int64 `json:"update_id"`
	}
	if err := json.Unmarshal(data, &probe); err != nil || probe.UpdateID == nil || *probe.UpdateID < 0 {
		return botapi.Update{}, ErrMalformed
	}
	var u botapi.Update
	if err := json.Unmarshal(data, &u); err != nil {
		return botapi.Update{}, ErrMalformed
	}
	return u, nil
}

func from(u *botapi.User) From {
	return From{ID: u.ID, Username: cutRunes(u.Username, 64), LanguageCode: cutRunes(u.LanguageCode, 35)}
}

func cutRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	return string([]rune(s)[:n])
}

func marshal(v any) []byte {
	b, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	return b
}

func ignored(id int64) Classified {
	return Classified{UpdateID: id, Kind: KindIgnored, Lane: LaneBackground, Payload: []byte("{}")}
}

func user(id int64) *int64 {
	return &id
}

func Classify(u botapi.Update) Classified {
	switch {
	case u.Message != nil:
		return classifyMessage(u.UpdateID, u.Message)
	case u.CallbackQuery != nil:
		q := u.CallbackQuery
		if q.From.IsBot || q.From.ID <= 0 || q.Message == nil || q.Message.Chat.Type != "private" || len(q.Data) < 1 || len(q.Data) > 64 ||
			!utf8.ValidString(q.Data) || q.ID == "" || len(q.ID) > 64 {
			return ignored(u.UpdateID)
		}
		return Classified{UpdateID: u.UpdateID, Kind: KindCallback, Lane: LaneInteractive, TgUserID: user(q.From.ID),
			Payload: marshal(Callback{ID: q.ID, From: from(&q.From), Data: q.Data, MessageID: q.Message.MessageID,
				MessageDate: q.Message.Date, ChatID: q.Message.Chat.ID})}
	case u.PreCheckoutQuery != nil:
		q := u.PreCheckoutQuery
		if q.From.IsBot || q.From.ID <= 0 || q.ID == "" || len(q.ID) > 64 || len(q.InvoicePayload) > 128 || len(q.Currency) > 8 {
			return ignored(u.UpdateID)
		}
		return Classified{UpdateID: u.UpdateID, Kind: KindPreCheckout, Lane: LanePayment, TgUserID: user(q.From.ID),
			Payload: marshal(PreCheckout{ID: q.ID, From: from(&q.From), Currency: q.Currency, Total: q.TotalAmount, Payload: q.InvoicePayload})}
	case u.MyChatMember != nil:
		m := u.MyChatMember
		var tg *int64
		if m.Chat.Type == "private" && m.Chat.ID > 0 {
			tg = user(m.Chat.ID)
		}
		return Classified{UpdateID: u.UpdateID, Kind: KindMembership, Lane: LaneBackground, TgUserID: tg,
			Payload: marshal(Membership{ChatID: m.Chat.ID, ChatType: cutRunes(m.Chat.Type, 16), Status: cutRunes(m.NewChatMember.Status, 16)})}
	}
	return ignored(u.UpdateID)
}

func classifyMessage(id int64, m *botapi.Message) Classified {
	if m.From == nil || m.From.IsBot || m.From.ID <= 0 || m.Chat.Type != "private" {
		return ignored(id)
	}
	if p := m.SuccessfulPayment; p != nil {
		if len(p.InvoicePayload) > 128 || len(p.TelegramPaymentChargeID) > 128 || len(p.ProviderPaymentChargeID) > 128 || len(p.Currency) > 8 {
			return ignored(id)
		}
		var provider *string
		if p.ProviderPaymentChargeID != "" {
			v := p.ProviderPaymentChargeID
			provider = &v
		}
		return Classified{UpdateID: id, Kind: KindPayment, Lane: LanePayment, TgUserID: user(m.From.ID),
			Payload: marshal(Payment{From: from(m.From), Currency: p.Currency, Total: p.TotalAmount, Payload: p.InvoicePayload,
				ChargeID: p.TelegramPaymentChargeID, ProviderChargeID: provider})}
	}
	if p := m.RefundedPayment; p != nil {
		if len(p.InvoicePayload) > 128 || len(p.TelegramPaymentChargeID) > 128 || len(p.Currency) > 8 {
			return ignored(id)
		}
		return Classified{UpdateID: id, Kind: KindRefunded, Lane: LanePayment, TgUserID: user(m.From.ID),
			Payload: marshal(Refunded{From: from(m.From), Currency: p.Currency, Total: p.TotalAmount, Payload: p.InvoicePayload,
				ChargeID: p.TelegramPaymentChargeID})}
	}
	text := ""
	if strings.HasPrefix(m.Text, "/") {
		text = cutRunes(m.Text, commandMax)
	}
	return Classified{UpdateID: id, Kind: KindCommand, Lane: LaneInteractive, TgUserID: user(m.From.ID),
		Payload: marshal(Command{From: from(m.From), ChatID: m.Chat.ID, Text: text})}
}
