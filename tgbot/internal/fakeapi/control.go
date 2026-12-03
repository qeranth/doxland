package fakeapi

import (
	"bytes"
	"context"
	"crypto/subtle"
	"encoding/json"
	"io"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"

	"doxland/tgbot/internal/botapi"
)

var (
	chatPath       = regexp.MustCompile(`^/chats/(-?[0-9]{1,19})/(rights|age|messages)$`)
	usernameRule   = regexp.MustCompile(`^[A-Za-z0-9_]{4,32}$`)
	startParamRule = regexp.MustCompile(`^[A-Za-z0-9_-]{1,64}$`)
	faultModes     = []string{"429", "400", "403", "500", "timeout_before", "timeout_after", "reset_after"}
)

type Control struct {
	Fake   *Fake
	Token  string
	Client *http.Client
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func (c *Control) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	auth := r.Header.Get("Authorization")
	if !strings.HasPrefix(auth, "Bearer ") || subtle.ConstantTimeCompare([]byte(auth[7:]), []byte(c.Token)) != 1 {
		http.NotFound(w, r)
		return
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, 1<<20))
	if err != nil {
		writeJSON(w, 400, map[string]string{"error": "body"})
		return
	}
	status, out := c.route(r, body)
	writeJSON(w, status, out)
}

func bodyOf[T any](body []byte) (T, bool) {
	var v T
	if len(bytes.TrimSpace(body)) == 0 {
		return v, true
	}
	return v, json.Unmarshal(body, &v) == nil
}

func (c *Control) route(r *http.Request, body []byte) (int, any) {
	f := c.Fake
	path := r.URL.Path
	switch {
	case r.Method == http.MethodPost && path == "/reset":
		f.Reset()
		return 200, map[string]bool{"ok": true}
	case r.Method == http.MethodPost && path == "/users":
		return c.users(body)
	case r.Method == http.MethodPost && path == "/updates":
		return c.updates(body)
	case r.Method == http.MethodPost && path == "/pay":
		return c.pay(r.Context(), body)
	case r.Method == http.MethodPost && path == "/refund-external":
		return c.refundExternal(body)
	case r.Method == http.MethodPost && path == "/faults":
		return c.faults(body)
	case r.Method == http.MethodPost && path == "/webhook/deliver":
		return c.deliver(r.Context())
	case r.Method == http.MethodGet && path == "/calls":
		return 200, f.Calls(r.URL.Query().Get("method"))
	case r.Method == http.MethodGet && path == "/stars/transactions":
		f.mu.Lock()
		defer f.mu.Unlock()
		return 200, f.stars
	case r.Method == http.MethodGet && path == "/commands":
		f.mu.Lock()
		defer f.mu.Unlock()
		return 200, f.commands
	}
	if m := chatPath.FindStringSubmatch(path); m != nil {
		id, _ := strconv.ParseInt(m[1], 10, 64)
		switch {
		case m[2] == "rights" && r.Method == http.MethodPost:
			return c.rights(id, body)
		case m[2] == "age" && r.Method == http.MethodPost:
			return c.age(id, body)
		case m[2] == "messages" && r.Method == http.MethodGet:
			return c.messages(id)
		}
	}
	return 404, map[string]string{"error": "not_found"}
}

type userReq struct {
	ID           int64  `json:"id"`
	Username     string `json:"username"`
	FirstName    string `json:"first_name"`
	LanguageCode string `json:"language_code"`
	Blocked      bool   `json:"blocked"`
}

func (c *Control) users(body []byte) (int, any) {
	req, ok := bodyOf[userReq](body)
	if !ok || req.ID <= 0 || req.Username != "" && !usernameRule.MatchString(req.Username) {
		return 400, map[string]string{"error": "invalid user"}
	}
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	u, exists := f.users[req.ID]
	if !exists {
		u = &user{}
		f.users[req.ID] = u
	}
	if req.Username != "" {
		for _, other := range f.users {
			if other != u && strings.EqualFold(other.Username, req.Username) {
				other.Username = ""
			}
		}
	}
	name := req.FirstName
	if name == "" {
		name = "user"
	}
	u.User = botapi.User{ID: req.ID, FirstName: name, Username: req.Username, LanguageCode: req.LanguageCode}
	u.Blocked = req.Blocked
	return 200, u.User
}

type updateReq struct {
	Type string `json:"type"`
	From int64  `json:"from"`
	Chat *struct {
		ID    int64  `json:"id"`
		Type  string `json:"type"`
		Title string `json:"title"`
	} `json:"chat"`
	Text      string `json:"text"`
	Data      string `json:"data"`
	MessageID int64  `json:"message_id"`
	Status    string `json:"status"`
	FromBot   bool   `json:"from_bot"`
}

func (c *Control) updates(body []byte) (int, any) {
	req, ok := bodyOf[updateReq](body)
	if !ok {
		return 400, map[string]string{"error": "invalid update"}
	}
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	now := f.now().Unix()
	switch req.Type {
	case "message":
		u, ok := f.users[req.From]
		if !ok {
			return 400, map[string]string{"error": "unknown user"}
		}
		if rest, ok := strings.CutPrefix(req.Text, "/start "); ok && !startParamRule.MatchString(rest) {
			return 400, map[string]string{"error": "invalid start parameter"}
		}
		from := u.User
		from.IsBot = req.FromBot
		var view botapi.Chat
		var id int64
		if req.Chat != nil && req.Chat.ID != u.ID {
			ch := f.groupChat(req.Chat.ID, req.Chat.Type, req.Chat.Title)
			m := ch.add(&message{Date: now, From: &from, Text: req.Text})
			view, id = ch.view(), m.ID
		} else {
			u.Started = true
			u.Blocked = false
			ch := f.privateChat(u)
			m := ch.add(&message{Date: now, From: &from, Text: req.Text})
			view, id = botapi.Chat{ID: u.ID, Type: "private", Username: u.Username}, m.ID
		}
		uid := f.queue(map[string]any{"message": map[string]any{"message_id": id, "date": now, "chat": view, "from": from, "text": req.Text}})
		return 200, map[string]int64{"update_id": uid, "message_id": id}
	case "callback_query":
		u, ok := f.users[req.From]
		if !ok || len(req.Data) < 1 || len(req.Data) > 64 {
			return 400, map[string]string{"error": "invalid callback"}
		}
		ch := f.privateChat(u)
		m := ch.find(req.MessageID)
		if m == nil {
			return 400, map[string]string{"error": "unknown message"}
		}
		qid := random(12)
		f.callbacks[qid] = u.ID
		uid := f.queue(map[string]any{"callback_query": map[string]any{"id": qid, "from": u.User, "data": req.Data, "chat_instance": "1",
			"message": f.messageView(ch, m)}})
		return 200, map[string]any{"update_id": uid, "callback_query_id": qid}
	case "my_chat_member":
		if req.Chat == nil {
			return 400, map[string]string{"error": "chat required"}
		}
		from := botapi.User{ID: req.From, FirstName: "user"}
		if u, ok := f.users[req.From]; ok {
			from = u.User
		}
		chatType := req.Chat.Type
		if chatType == "" {
			chatType = "group"
		}
		var view botapi.Chat
		if chatType == "private" {
			if u, ok := f.users[req.Chat.ID]; ok {
				u.Blocked = req.Status == "kicked"
			}
			view = botapi.Chat{ID: req.Chat.ID, Type: "private"}
		} else {
			view = f.groupChat(req.Chat.ID, chatType, req.Chat.Title).view()
		}
		uid := f.queue(map[string]any{"my_chat_member": map[string]any{"chat": view, "from": from, "date": now,
			"old_chat_member": map[string]any{"status": "left", "user": f.botUser()},
			"new_chat_member": map[string]any{"status": req.Status, "user": f.botUser()}}})
		return 200, map[string]int64{"update_id": uid}
	case "channel_post":
		ch := f.chats[ChannelID]
		m := ch.add(&message{Date: now, Text: req.Text})
		uid := f.queue(map[string]any{"channel_post": f.messageView(ch, m)})
		return 200, map[string]int64{"update_id": uid}
	}
	return 400, map[string]string{"error": "unknown update type"}
}

func (f *Fake) groupChat(id int64, kind, title string) *chat {
	ch, ok := f.chats[id]
	if !ok {
		ch = &chat{ID: id, Type: kind, Title: title, NextID: f.base}
		f.chats[id] = ch
	}
	ch.Left = false
	return ch
}

type payReq struct {
	Payload string `json:"payload"`
	Link    string `json:"link"`
	From    int64  `json:"from"`
	Amount  int64  `json:"amount"`
}

func (c *Control) pay(ctx context.Context, body []byte) (int, any) {
	req, ok := bodyOf[payReq](body)
	if !ok {
		return 400, map[string]string{"error": "invalid payment"}
	}
	f := c.Fake
	f.mu.Lock()
	u, ok := f.users[req.From]
	var inv *invoice
	if req.Link != "" {
		inv = f.links[strings.TrimPrefix(req.Link, "https://t.me/$")]
	} else {
		inv = f.invoices[req.Payload]
	}
	if !ok || inv == nil {
		f.mu.Unlock()
		return 400, map[string]string{"error": "unknown user or invoice"}
	}
	amount := inv.Amount
	if req.Amount > 0 {
		amount = req.Amount
	}
	qid := random(12)
	answer := make(chan bool, 1)
	f.prechecks[qid] = answer
	f.queue(map[string]any{"pre_checkout_query": map[string]any{"id": qid, "from": u.User, "currency": inv.Currency,
		"total_amount": amount, "invoice_payload": inv.Payload}})
	f.mu.Unlock()
	var approved bool
	select {
	case approved = <-answer:
	case <-time.After(precheckWait):
	case <-ctx.Done():
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	delete(f.prechecks, qid)
	if !approved {
		return 200, map[string]any{"ok": false, "answered": f.answered[qid]}
	}
	u.Started = true
	charge := &charge{ID: "stxn_" + random(18), UserID: u.ID, Amount: amount, Payload: inv.Payload}
	f.charges[charge.ID] = charge
	user := u.User
	f.stars = append(f.stars, botapi.StarTransaction{ID: charge.ID, Amount: amount, Date: f.now().Unix(),
		Source: &botapi.TransactionPartner{Type: "user", User: &user, InvoicePayload: inv.Payload}})
	paid := &botapi.SuccessfulPayment{Currency: inv.Currency, TotalAmount: amount, InvoicePayload: inv.Payload,
		TelegramPaymentChargeID: charge.ID, ProviderPaymentChargeID: ""}
	ch := f.privateChat(u)
	m := ch.add(&message{Date: f.now().Unix(), From: &user, Payment: paid})
	uid := f.queue(map[string]any{"message": f.messageView(ch, m)})
	return 200, map[string]any{"ok": true, "charge_id": charge.ID, "update_id": uid}
}

func (c *Control) refundExternal(body []byte) (int, any) {
	req, ok := bodyOf[struct {
		ChargeID string `json:"charge_id"`
	}](body)
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	ch, found := f.charges[req.ChargeID]
	if !ok || !found || ch.Refunded {
		return 400, map[string]string{"error": "unknown or refunded charge"}
	}
	ch.Refunded = true
	u := f.users[ch.UserID]
	user := u.User
	f.stars = append(f.stars, botapi.StarTransaction{ID: ch.ID, Amount: ch.Amount, Date: f.now().Unix(),
		Receiver: &botapi.TransactionPartner{Type: "user", User: &user}})
	pc := f.privateChat(u)
	m := pc.add(&message{Date: f.now().Unix(), From: &user, Refunded: &botapi.RefundedPayment{Currency: "XTR", TotalAmount: ch.Amount,
		InvoicePayload: ch.Payload, TelegramPaymentChargeID: ch.ID}})
	uid := f.queue(map[string]any{"message": f.messageView(pc, m)})
	return 200, map[string]int64{"update_id": uid}
}

func (c *Control) faults(body []byte) (int, any) {
	req, ok := bodyOf[struct {
		Method      string `json:"method"`
		Mode        string `json:"mode"`
		Description string `json:"description"`
		RetryAfter  int    `json:"retry_after"`
		Count       int    `json:"count"`
	}](body)
	valid := false
	for _, m := range faultModes {
		valid = valid || m == req.Mode
	}
	if !ok || !valid || req.Method == "" {
		return 400, map[string]string{"error": "invalid fault"}
	}
	if req.Count <= 0 {
		req.Count = 1
	}
	if req.Mode == "429" && req.RetryAfter <= 0 {
		req.RetryAfter = 1
	}
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	f.faults[req.Method] = append(f.faults[req.Method], &fault{Mode: req.Mode, Description: req.Description, RetryAfter: req.RetryAfter,
		Count: req.Count})
	return 200, map[string]bool{"ok": true}
}

func (c *Control) rights(id int64, body []byte) (int, any) {
	req, ok := bodyOf[rights](body)
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	ch, found := f.chats[id]
	if !ok || !found || ch.Type != "channel" {
		return 400, map[string]string{"error": "unknown channel"}
	}
	ch.Rights = req
	ch.Admin = req.Post || req.Edit || req.Delete
	return 200, map[string]bool{"ok": true}
}

func (c *Control) age(id int64, body []byte) (int, any) {
	req, ok := bodyOf[struct {
		MessageID int64 `json:"message_id"`
		Hours     int64 `json:"hours"`
	}](body)
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	ch, found := f.chats[id]
	if !ok || !found {
		return 400, map[string]string{"error": "unknown chat"}
	}
	m := ch.find(req.MessageID)
	if m == nil {
		return 400, map[string]string{"error": "unknown message"}
	}
	m.Date -= req.Hours * 3600
	return 200, map[string]bool{"ok": true}
}

type MessageView struct {
	MessageID     int64                        `json:"message_id"`
	Date          int64                        `json:"date"`
	Text          string                       `json:"text"`
	Entities      []botapi.MessageEntity       `json:"entities"`
	ReplyMarkup   *botapi.InlineKeyboardMarkup `json:"reply_markup"`
	Deleted       bool                         `json:"deleted"`
	FromBot       bool                         `json:"from_bot"`
	ForwardOrigin *forwardOrigin               `json:"forward_origin"`
	Invoice       *string                      `json:"invoice_payload"`
}

func (c *Control) messages(id int64) (int, any) {
	f := c.Fake
	f.mu.Lock()
	defer f.mu.Unlock()
	ch, found := f.chats[id]
	if !found {
		return 404, map[string]string{"error": "unknown chat"}
	}
	out := make([]MessageView, 0, len(ch.Messages))
	for _, m := range ch.Messages {
		v := MessageView{MessageID: m.ID, Date: m.Date, Text: m.Text, Entities: m.Entities, ReplyMarkup: m.ReplyMarkup, Deleted: m.Deleted,
			FromBot: m.From != nil && m.From.ID == f.botID, ForwardOrigin: m.Forwarded}
		if m.Invoice != nil {
			p := m.Invoice.Payload
			v.Invoice = &p
		}
		out = append(out, v)
	}
	return 200, out
}

func (c *Control) deliver(ctx context.Context) (int, any) {
	f := c.Fake
	f.mu.Lock()
	hook := f.hook
	pending := append([]json.RawMessage(nil), f.updates...)
	ids := append([]int64(nil), f.updateIDs...)
	f.mu.Unlock()
	if hook == nil {
		return 409, map[string]string{"error": "no webhook"}
	}
	statuses := []int{}
	delivered := 0
	for i, u := range pending {
		req, err := http.NewRequestWithContext(ctx, http.MethodPost, hook.URL, bytes.NewReader(u))
		if err != nil {
			break
		}
		req.Header.Set("Content-Type", "application/json")
		req.Header.Set("X-Telegram-Bot-Api-Secret-Token", hook.Secret)
		resp, err := c.Client.Do(req)
		if err != nil {
			statuses = append(statuses, 0)
			break
		}
		_ = resp.Body.Close()
		statuses = append(statuses, resp.StatusCode)
		if resp.StatusCode != 200 {
			break
		}
		delivered++
		f.mu.Lock()
		for j, id := range f.updateIDs {
			if id == ids[i] {
				f.updates = append(f.updates[:j], f.updates[j+1:]...)
				f.updateIDs = append(f.updateIDs[:j], f.updateIDs[j+1:]...)
				break
			}
		}
		f.mu.Unlock()
	}
	return 200, map[string]any{"delivered": delivered, "statuses": statuses}
}
