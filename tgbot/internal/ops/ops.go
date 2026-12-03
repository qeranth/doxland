package ops

import (
	"context"
	"encoding/json"
	"fmt"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/seal"
)

const (
	KindSend         = "send"
	KindEdit         = "edit"
	KindDelete       = "delete"
	KindEditRemoved  = "edit_removed"
	KindProbe        = "probe"
	KindProbeCleanup = "probe_cleanup"
	KindDM           = "dm"
	KindRefund       = "refund"

	ScopeChannel = "channel"
	ScopeProbe   = "probe"
	ScopePrivate = "private"
)

type DM struct {
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
	Notify string          `json:"notify,omitempty"`
}

type Refund struct {
	RefundID  string `json:"refund_id"`
	ChargeID  string `json:"charge_id"`
	PayerTgID int64  `json:"payer_tg_id"`
}

type Op struct {
	Kind      string
	Scope     string
	ChatID    int64
	MessageID *string
	IdemKey   string
	Payload   any
	NotBefore time.Time
	ResendOf  []string
	Retracts  bool
}

func Insert(ctx context.Context, tx pgx.Tx, k *keystore.Store, op Op, now time.Time) (bool, error) {
	payload, err := json.Marshal(op.Payload)
	if err != nil {
		return false, err
	}
	defer clear(payload)
	if op.NotBefore.IsZero() {
		op.NotBefore = now
	}
	var exists bool
	if err := tx.QueryRow(ctx, "SELECT EXISTS (SELECT 1 FROM ops WHERE idem_key = $1)", op.IdemKey).Scan(&exists); err != nil || exists {
		return false, err
	}
	var chatID *int64
	var chatTag []byte
	if op.Scope == ScopePrivate {
		t, err := k.Tagger(ctx)
		if err != nil {
			return false, err
		}
		chatTag = t.User(op.ChatID)
		t.Wipe()
	} else {
		chatID = &op.ChatID
	}
	var id int64
	if err := tx.QueryRow(ctx, "SELECT nextval(pg_get_serial_sequence('ops', 'id'))").Scan(&id); err != nil {
		return false, err
	}
	day := keystore.Day(now)
	sealed, err := k.SealDay(ctx, tx, day, seal.OpPayload, keystore.PayloadBinding("ops", id), payload)
	if err != nil {
		return false, err
	}
	var resend []string
	if len(op.ResendOf) > 0 {
		resend = op.ResendOf
	}
	tag, err := tx.Exec(ctx, `INSERT INTO ops (id, kind, scope, chat_id, chat_tag, message_id, idem_key, payload_sealed, key_day, resend_of, retracts,
not_before, created_at)
OVERRIDING SYSTEM VALUE VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::uuid[], $11, $12, $13) ON CONFLICT (idem_key) DO NOTHING`,
		id, op.Kind, op.Scope, chatID, chatTag, op.MessageID, op.IdemKey, sealed, day, resend, op.Retracts, op.NotBefore, now)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

func Open(ctx context.Context, q keystore.Reader, k *keystore.Store, id int64, day time.Time, sealed []byte) ([]byte, error) {
	return k.OpenDay(ctx, q, day, seal.OpPayload, keystore.PayloadBinding("ops", id), sealed)
}

func Reseal(ctx context.Context, tx pgx.Tx, k *keystore.Store, id int64, payload any) ([]byte, error) {
	b, err := json.Marshal(payload)
	if err != nil {
		return nil, fmt.Errorf("ops: encode a payload to reseal: %w", err)
	}
	defer clear(b)
	var day time.Time
	if err := tx.QueryRow(ctx, "SELECT key_day FROM ops WHERE id = $1", id).Scan(&day); err != nil {
		return nil, db.Op("ops: read the key day of an op", err)
	}
	return k.SealDay(ctx, tx, day, seal.OpPayload, keystore.PayloadBinding("ops", id), b)
}

func Payload(ctx context.Context, tx pgx.Tx, k *keystore.Store, idemKey string, lock bool) (int64, string, []byte, error) {
	q := "SELECT id, state, key_day, payload_sealed FROM ops WHERE idem_key = $1"
	if lock {
		q += " FOR UPDATE"
	}
	var id int64
	var state string
	var day time.Time
	var sealed []byte
	if err := tx.QueryRow(ctx, q, idemKey).Scan(&id, &state, &day, &sealed); err != nil {
		return 0, "", nil, err
	}
	if sealed == nil {
		return id, state, nil, nil
	}
	b, err := Open(ctx, tx, k, id, day, sealed)
	return id, state, b, err
}

func Message(chatID int64, text string, keyboard *botapi.InlineKeyboardMarkup) DM {
	params, err := json.Marshal(botapi.SendMessage{ChatID: chatID, Text: text, LinkPreviewOptions: &botapi.LinkPreviewOptions{IsDisabled: true},
		ReplyMarkup: keyboard})
	if err != nil {
		panic(err)
	}
	return DM{Method: "sendMessage", Params: params}
}

func HTMLMessage(chatID int64, html string, keyboard *botapi.InlineKeyboardMarkup) DM {
	params, err := json.Marshal(botapi.SendMessage{ChatID: chatID, Text: html, ParseMode: "HTML",
		LinkPreviewOptions: &botapi.LinkPreviewOptions{IsDisabled: true}, ReplyMarkup: keyboard})
	if err != nil {
		panic(err)
	}
	return DM{Method: "sendMessage", Params: params}
}

func Edit(chatID, messageID int64, text string, keyboard *botapi.InlineKeyboardMarkup) DM {
	if keyboard == nil {
		keyboard = &botapi.InlineKeyboardMarkup{InlineKeyboard: [][]botapi.InlineKeyboardButton{}}
	}
	params, err := json.Marshal(botapi.EditMessageText{ChatID: chatID, MessageID: messageID, Text: text,
		LinkPreviewOptions: &botapi.LinkPreviewOptions{IsDisabled: true}, ReplyMarkup: keyboard})
	if err != nil {
		panic(err)
	}
	return DM{Method: "editMessageText", Params: params}
}

func Invoice(inv botapi.Invoice) DM {
	params, err := json.Marshal(inv)
	if err != nil {
		panic(err)
	}
	return DM{Method: "sendInvoice", Params: params}
}

func QueueDM(ctx context.Context, tx pgx.Tx, k *keystore.Store, chatID int64, idemKey string, dm DM, now time.Time) (bool, error) {
	return Insert(ctx, tx, k, Op{Kind: KindDM, Scope: ScopePrivate, ChatID: chatID, IdemKey: idemKey, Payload: dm}, now)
}

var Parked = time.Date(9999, 12, 31, 0, 0, 0, 0, time.UTC)

func Activate(ctx context.Context, tx pgx.Tx, idemKey string, now time.Time) (bool, error) {
	tag, err := tx.Exec(ctx, "UPDATE ops SET not_before = $2 WHERE idem_key = $1 AND state = 'queued' AND not_before = $3",
		idemKey, now, Parked)
	if err != nil {
		return false, db.Op("ops: activate a parked op", err)
	}
	return tag.RowsAffected() == 1, nil
}

func Cancel(ctx context.Context, tx pgx.Tx, idemKey string, now time.Time) error {
	_, err := tx.Exec(ctx, "UPDATE ops SET state = 'cancelled', done_at = $2 WHERE idem_key = $1 AND state = 'queued'", idemKey, now)
	return db.Op("ops: cancel a queued op", err)
}
