package fakeapi

import (
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"strconv"
	"strings"
	"sync"
	"time"

	"doxland/tgbot/internal/botapi"
)

const (
	ChannelID       = int64(-1001000000001)
	ChannelUsername = "doxlandnet"
	ProbeID         = int64(-1001000000002)
	BotUsername     = "doxlandnet_bot"
	callLogSize     = 2000
	updateQueueMax  = 10000
	maxMessages     = 5000
	precheckWait    = 10 * time.Second
	maxPollTimeout  = 50
)

type tgError struct {
	Code        int
	Description string
	RetryAfter  int
}

func bad(desc string) *tgError {
	return &tgError{Code: 400, Description: "Bad Request: " + desc}
}

type message struct {
	ID          int64
	Date        int64
	From        *botapi.User
	Text        string
	Entities    []botapi.MessageEntity
	ReplyMarkup *botapi.InlineKeyboardMarkup
	Deleted     bool
	Forwarded   *forwardOrigin
	Invoice     *invoice
	Payment     *botapi.SuccessfulPayment
	Refunded    *botapi.RefundedPayment
}

type forwardOrigin struct {
	ChatID    int64 `json:"chat_id"`
	MessageID int64 `json:"message_id"`
}

type rights struct {
	Post   bool `json:"can_post_messages"`
	Edit   bool `json:"can_edit_messages"`
	Delete bool `json:"can_delete_messages"`
}

type chat struct {
	ID       int64
	Type     string
	Title    string
	Username string
	Rights   rights
	Admin    bool
	Left     bool
	NextID   int64
	Messages []*message
}

type user struct {
	botapi.User
	Started bool
	Blocked bool
}

type invoice struct {
	Title       string
	Description string
	Payload     string
	Currency    string
	Amount      int64
	ChatID      int64
	Link        string
}

type charge struct {
	ID       string
	UserID   int64
	Amount   int64
	Payload  string
	Refunded bool
}

type fault struct {
	Mode        string
	Description string
	RetryAfter  int
	Count       int
}

type Call struct {
	Seq         int64           `json:"seq"`
	Method      string          `json:"method"`
	Params      json.RawMessage `json:"params"`
	OK          bool            `json:"ok"`
	ErrorCode   int             `json:"error_code,omitempty"`
	Description string          `json:"description,omitempty"`
	At          string          `json:"at"`
}

type webhook struct {
	URL            string
	Secret         string
	AllowedUpdates []string
	MaxConnections int
}

type Fake struct {
	AllowedWebhook string

	token string
	botID int64
	base  int64

	mu         sync.Mutex
	users      map[int64]*user
	chats      map[int64]*chat
	usernames  map[string]int64
	updates    []json.RawMessage
	updateIDs  []int64
	nextUpdate int64
	poll       chan struct{}
	hook       *webhook
	commands   map[string][]botapi.BotCommand
	invoices   map[string]*invoice
	links      map[string]*invoice
	charges    map[string]*charge
	stars      []botapi.StarTransaction
	callbacks  map[string]int64
	prechecks  map[string]chan bool
	answered   map[string]bool
	faults     map[string][]*fault
	calls      []Call
	callSeq    int64
	now        func() time.Time
}

func New(token string) *Fake {
	return NewWithBase(token, 1)
}

func NewWithBase(token string, base int64) *Fake {
	id, _ := strconv.ParseInt(token[:strings.IndexByte(token, ':')], 10, 64)
	f := &Fake{token: token, botID: id, base: max(base, 1), now: time.Now}
	f.reset()
	return f
}

func (f *Fake) BotID() int64 {
	return f.botID
}

func (f *Fake) reset() {
	f.users = map[int64]*user{}
	f.chats = map[int64]*chat{}
	f.usernames = map[string]int64{}
	f.updates = nil
	f.updateIDs = nil
	f.nextUpdate = f.base + 100000
	f.poll = make(chan struct{})
	f.hook = nil
	f.commands = map[string][]botapi.BotCommand{}
	f.invoices = map[string]*invoice{}
	f.links = map[string]*invoice{}
	f.charges = map[string]*charge{}
	f.stars = nil
	f.callbacks = map[string]int64{}
	f.prechecks = map[string]chan bool{}
	f.answered = map[string]bool{}
	f.faults = map[string][]*fault{}
	f.calls = nil
	all := rights{Post: true, Edit: true, Delete: true}
	f.chats[ChannelID] = &chat{ID: ChannelID, Type: "channel", Title: "doxland", Username: ChannelUsername, Rights: all, Admin: true, NextID: f.base}
	f.usernames[strings.ToLower(ChannelUsername)] = ChannelID
	f.chats[ProbeID] = &chat{ID: ProbeID, Type: "channel", Title: "doxland probe", Rights: all, Admin: true, NextID: f.base}
}

func (f *Fake) Reset() {
	f.mu.Lock()
	defer f.mu.Unlock()
	close(f.poll)
	f.reset()
}

func random(n int) string {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return base64.RawURLEncoding.EncodeToString(b)
}

func (f *Fake) record(method string, params json.RawMessage, e *tgError) {
	f.callSeq++
	c := Call{Seq: f.callSeq, Method: method, Params: params, OK: e == nil, At: f.now().UTC().Format(time.RFC3339Nano)}
	if e != nil {
		c.ErrorCode, c.Description = e.Code, e.Description
	}
	f.calls = append(f.calls, c)
	if len(f.calls) > callLogSize {
		f.calls = f.calls[len(f.calls)-callLogSize:]
	}
}

func (f *Fake) Calls(method string) []Call {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := []Call{}
	for _, c := range f.calls {
		if method == "" || c.Method == method {
			out = append(out, c)
		}
	}
	return out
}

func (f *Fake) queue(u map[string]any) int64 {
	id := f.nextUpdate
	f.nextUpdate++
	u["update_id"] = id
	b, err := json.Marshal(u)
	if err != nil {
		panic(err)
	}
	f.updates = append(f.updates, b)
	f.updateIDs = append(f.updateIDs, id)
	if len(f.updates) > updateQueueMax {
		f.updates = f.updates[1:]
		f.updateIDs = f.updateIDs[1:]
	}
	close(f.poll)
	f.poll = make(chan struct{})
	return id
}

func (f *Fake) botUser() botapi.User {
	return botapi.User{ID: f.botID, IsBot: true, FirstName: "doxland", Username: BotUsername}
}

func (f *Fake) privateChat(u *user) *chat {
	c, ok := f.chats[u.ID]
	if !ok {
		c = &chat{ID: u.ID, Type: "private", NextID: f.base}
		f.chats[u.ID] = c
	}
	return c
}

func (c *chat) add(m *message) *message {
	m.ID = c.NextID
	c.NextID++
	c.Messages = append(c.Messages, m)
	if len(c.Messages) > maxMessages {
		c.Messages = c.Messages[len(c.Messages)-maxMessages:]
	}
	return m
}

func (c *chat) find(id int64) *message {
	for _, m := range c.Messages {
		if m.ID == id {
			return m
		}
	}
	return nil
}

func (c *chat) view() botapi.Chat {
	out := botapi.Chat{ID: c.ID, Type: c.Type, Title: c.Title, Username: c.Username}
	return out
}

func (f *Fake) messageView(c *chat, m *message) map[string]any {
	out := map[string]any{"message_id": m.ID, "date": m.Date, "chat": c.view()}
	if m.From != nil {
		out["from"] = m.From
	}
	if m.Text != "" {
		out["text"] = m.Text
	}
	if len(m.Entities) > 0 {
		out["entities"] = m.Entities
	}
	if m.ReplyMarkup != nil {
		out["reply_markup"] = m.ReplyMarkup
	}
	if m.Forwarded != nil {
		out["forward_origin"] = map[string]any{"type": "channel", "chat": f.chats[m.Forwarded.ChatID].view(),
			"message_id": m.Forwarded.MessageID, "date": m.Date}
	}
	if m.Invoice != nil {
		out["invoice"] = map[string]any{"title": m.Invoice.Title, "description": m.Invoice.Description, "start_parameter": "",
			"currency": m.Invoice.Currency, "total_amount": m.Invoice.Amount}
	}
	if m.Payment != nil {
		out["successful_payment"] = m.Payment
	}
	if m.Refunded != nil {
		out["refunded_payment"] = m.Refunded
	}
	return out
}
