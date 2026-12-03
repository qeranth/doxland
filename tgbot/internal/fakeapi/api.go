package fakeapi

import (
	"bytes"
	"context"
	"crypto/subtle"
	"encoding/json"
	"io"
	"mime"
	"net/http"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"doxland/tgbot/internal/botapi"
)

const bodyLimit = 1 << 20

var (
	commandPattern = regexp.MustCompile(`^[a-z0-9_]{1,32}$`)
	languagePat    = regexp.MustCompile(`^[a-z]{2}$`)
	secretPattern  = regexp.MustCompile(`^[A-Za-z0-9_-]{1,256}$`)
)

type chatID struct {
	ID       int64
	Username string
}

func (c *chatID) UnmarshalJSON(b []byte) error {
	var n int64
	if err := json.Unmarshal(b, &n); err == nil {
		c.ID = n
		return nil
	}
	var s string
	if err := json.Unmarshal(b, &s); err != nil {
		return err
	}
	if n, err := strconv.ParseInt(s, 10, 64); err == nil {
		c.ID = n
		return nil
	}
	c.Username = strings.TrimPrefix(s, "@")
	return nil
}

func (f *Fake) resolve(c chatID) (*chat, *tgError) {
	if c.Username != "" {
		id, ok := f.usernames[strings.ToLower(c.Username)]
		if !ok {
			return nil, bad("chat not found")
		}
		return f.chats[id], nil
	}
	ch, ok := f.chats[c.ID]
	if !ok {
		return nil, bad("chat not found")
	}
	return ch, nil
}

func params(r *http.Request, body []byte) (json.RawMessage, bool) {
	if len(bytes.TrimSpace(body)) == 0 {
		if r.URL.RawQuery == "" {
			return json.RawMessage("{}"), true
		}
		return formJSON(r.URL.Query())
	}
	mt, _, _ := mime.ParseMediaType(r.Header.Get("Content-Type"))
	switch mt {
	case "application/json":
		var probe map[string]json.RawMessage
		if json.Unmarshal(body, &probe) != nil {
			return nil, false
		}
		return body, true
	case "application/x-www-form-urlencoded":
		v, err := url.ParseQuery(string(body))
		if err != nil {
			return nil, false
		}
		return formJSON(v)
	}
	return nil, false
}

func formJSON(v url.Values) (json.RawMessage, bool) {
	out := map[string]json.RawMessage{}
	for k, vals := range v {
		if len(vals) != 1 {
			return nil, false
		}
		raw := vals[0]
		var probe any
		if json.Unmarshal([]byte(raw), &probe) == nil {
			if _, isString := probe.(string); !isString {
				out[k] = json.RawMessage(raw)
				continue
			}
		}
		b, _ := json.Marshal(raw)
		out[k] = b
	}
	b, err := json.Marshal(out)
	return b, err == nil
}

func reply(w http.ResponseWriter, result any, e *tgError) {
	w.Header().Set("Content-Type", "application/json")
	if e != nil {
		body := map[string]any{"ok": false, "error_code": e.Code, "description": e.Description}
		if e.RetryAfter > 0 {
			body["parameters"] = map[string]any{"retry_after": e.RetryAfter}
		}
		w.WriteHeader(e.Code)
		_ = json.NewEncoder(w).Encode(body)
		return
	}
	_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": result})
}

func (f *Fake) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.Path
	rest, ok := strings.CutPrefix(path, "/bot")
	if !ok {
		http.NotFound(w, r)
		return
	}
	token, method, ok := strings.Cut(rest, "/")
	if !ok || subtle.ConstantTimeCompare([]byte(token), []byte(f.token)) != 1 {
		reply(w, nil, &tgError{Code: 401, Description: "Unauthorized"})
		return
	}
	if r.Method != http.MethodPost && r.Method != http.MethodGet {
		reply(w, nil, &tgError{Code: 405, Description: "Method Not Allowed"})
		return
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, bodyLimit+1))
	if err != nil || len(body) > bodyLimit {
		reply(w, nil, bad("request too large"))
		return
	}
	p, ok := params(r, body)
	if !ok {
		reply(w, nil, bad("invalid request parameters"))
		return
	}
	if fl := f.takeFault(method); fl != nil {
		f.applyFault(w, r, method, p, fl)
		return
	}
	if method == "getUpdates" {
		result, e := f.getUpdates(r.Context(), p)
		reply(w, result, e)
		return
	}
	result, e := f.call(method, p)
	reply(w, result, e)
}

func (f *Fake) takeFault(method string) *fault {
	f.mu.Lock()
	defer f.mu.Unlock()
	list := f.faults[method]
	if len(list) == 0 {
		return nil
	}
	fl := list[0]
	fl.Count--
	if fl.Count <= 0 {
		f.faults[method] = list[1:]
	}
	return fl
}

func (f *Fake) applyFault(w http.ResponseWriter, r *http.Request, method string, p json.RawMessage, fl *fault) {
	switch fl.Mode {
	case "429":
		e := &tgError{Code: 429, Description: "Too Many Requests: retry after " + strconv.Itoa(fl.RetryAfter), RetryAfter: fl.RetryAfter}
		f.mu.Lock()
		f.record(method, p, e)
		f.mu.Unlock()
		reply(w, nil, e)
	case "400", "403", "500":
		code, _ := strconv.Atoi(fl.Mode)
		desc := fl.Description
		if desc == "" {
			desc = map[int]string{400: "Bad Request: injected", 403: "Forbidden: injected", 500: "Internal Server Error"}[code]
		}
		e := &tgError{Code: code, Description: desc}
		f.mu.Lock()
		f.record(method, p, e)
		f.mu.Unlock()
		reply(w, nil, e)
	case "timeout_before":
		f.mu.Lock()
		f.record(method, p, &tgError{Code: 504, Description: "timeout_before"})
		f.mu.Unlock()
		hang(r.Context())
	case "timeout_after":
		_, _ = f.call(method, p)
		hang(r.Context())
	case "reset_after":
		_, _ = f.call(method, p)
		if hj, ok := w.(http.Hijacker); ok {
			if conn, _, err := hj.Hijack(); err == nil {
				_ = conn.Close()
				return
			}
		}
		panic(http.ErrAbortHandler)
	}
}

func hang(ctx context.Context) {
	select {
	case <-ctx.Done():
	case <-time.After(60 * time.Second):
	}
}

func decode[T any](p json.RawMessage) (T, *tgError) {
	var v T
	if err := json.Unmarshal(p, &v); err != nil {
		return v, bad("invalid parameters")
	}
	return v, nil
}

func (f *Fake) call(method string, p json.RawMessage) (any, *tgError) {
	f.mu.Lock()
	defer f.mu.Unlock()
	result, e := f.dispatch(method, p)
	f.record(method, p, e)
	return result, e
}

func (f *Fake) dispatch(method string, p json.RawMessage) (any, *tgError) {
	switch method {
	case "getMe":
		return f.botUser(), nil
	case "setWebhook":
		return f.setWebhook(p)
	case "deleteWebhook":
		f.hook = nil
		return true, nil
	case "getWebhookInfo":
		if f.hook == nil {
			return map[string]any{"url": "", "has_custom_certificate": false, "pending_update_count": len(f.updates)}, nil
		}
		return map[string]any{"url": f.hook.URL, "has_custom_certificate": false, "pending_update_count": len(f.updates),
			"allowed_updates": f.hook.AllowedUpdates, "max_connections": f.hook.MaxConnections}, nil
	case "setMyCommands":
		return f.setMyCommands(p)
	case "getChat":
		return f.getChat(p)
	case "getChatMember":
		return f.getChatMember(p)
	case "sendMessage":
		return f.sendMessage(p)
	case "editMessageText":
		return f.editMessageText(p)
	case "editMessageReplyMarkup":
		return f.editMessageReplyMarkup(p)
	case "deleteMessage":
		return f.deleteMessage(p)
	case "forwardMessage":
		return f.forwardMessage(p)
	case "answerCallbackQuery":
		return f.answerCallback(p)
	case "sendInvoice":
		return f.sendInvoice(p)
	case "createInvoiceLink":
		return f.createInvoiceLink(p)
	case "answerPreCheckoutQuery":
		return f.answerPreCheckout(p)
	case "refundStarPayment":
		return f.refund(p)
	case "getStarTransactions":
		return f.getStarTransactions(p)
	case "leaveChat":
		return f.leaveChat(p)
	}
	return nil, &tgError{Code: 404, Description: "Not Found"}
}

func (f *Fake) setWebhook(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		URL            string   `json:"url"`
		SecretToken    string   `json:"secret_token"`
		AllowedUpdates []string `json:"allowed_updates"`
		MaxConnections int      `json:"max_connections"`
	}](p)
	if e != nil {
		return nil, e
	}
	if req.URL == "" {
		f.hook = nil
		return true, nil
	}
	u, err := url.Parse(req.URL)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || !strings.HasPrefix(u.Host, "127.0.0.1:") ||
		f.AllowedWebhook != "" && req.URL != f.AllowedWebhook {
		return nil, bad("bad webhook: an HTTPS URL must be provided for webhook")
	}
	if !secretPattern.MatchString(req.SecretToken) {
		return nil, bad("secret token contains unallowed characters")
	}
	f.hook = &webhook{URL: req.URL, Secret: req.SecretToken, AllowedUpdates: req.AllowedUpdates, MaxConnections: req.MaxConnections}
	return true, nil
}

func (f *Fake) setMyCommands(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		Commands     []botapi.BotCommand `json:"commands"`
		LanguageCode string              `json:"language_code"`
	}](p)
	if e != nil {
		return nil, e
	}
	if len(req.Commands) > 100 || req.LanguageCode != "" && !languagePat.MatchString(req.LanguageCode) {
		return nil, bad("invalid commands")
	}
	for _, c := range req.Commands {
		if !commandPattern.MatchString(c.Command) || utf8.RuneCountInString(c.Description) < 1 || utf8.RuneCountInString(c.Description) > 256 {
			return nil, bad("BOT_COMMAND_INVALID")
		}
	}
	f.commands[req.LanguageCode] = req.Commands
	return true, nil
}

func (f *Fake) getChat(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		ChatID chatID `json:"chat_id"`
	}](p)
	if e != nil {
		return nil, e
	}
	if u, ok := f.users[req.ChatID.ID]; ok && req.ChatID.ID > 0 {
		if !u.Started {
			return nil, bad("chat not found")
		}
		if u.Blocked {
			return nil, &tgError{Code: 403, Description: "Forbidden: bot was blocked by the user"}
		}
		return botapi.Chat{ID: u.ID, Type: "private", Username: u.Username}, nil
	}
	c, e := f.resolve(req.ChatID)
	if e != nil {
		return nil, e
	}
	return c.view(), nil
}

func (f *Fake) getChatMember(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		ChatID chatID `json:"chat_id"`
		UserID int64  `json:"user_id"`
	}](p)
	if e != nil {
		return nil, e
	}
	c, e := f.resolve(req.ChatID)
	if e != nil {
		return nil, e
	}
	if req.UserID == f.botID {
		if c.Left {
			return botapi.ChatMember{Status: "left", User: f.botUser()}, nil
		}
		if c.Admin {
			return botapi.ChatMember{Status: "administrator", User: f.botUser(), CanPostMessages: c.Rights.Post, CanEditMessages: c.Rights.Edit,
				CanDeleteMessages: c.Rights.Delete}, nil
		}
		return botapi.ChatMember{Status: "member", User: f.botUser()}, nil
	}
	if u, ok := f.users[req.UserID]; ok {
		return botapi.ChatMember{Status: "member", User: u.User}, nil
	}
	return nil, bad("user not found")
}

type sendReq struct {
	ChatID             chatID                       `json:"chat_id"`
	MessageID          int64                        `json:"message_id"`
	Text               string                       `json:"text"`
	ParseMode          string                       `json:"parse_mode"`
	ReplyMarkup        *botapi.InlineKeyboardMarkup `json:"reply_markup"`
	LinkPreviewOptions *botapi.LinkPreviewOptions   `json:"link_preview_options"`
}

func (f *Fake) target(c chatID, post bool) (*chat, *tgError) {
	if u, ok := f.users[c.ID]; ok && c.ID > 0 {
		if !u.Started {
			return nil, bad("chat not found")
		}
		if u.Blocked {
			return nil, &tgError{Code: 403, Description: "Forbidden: bot was blocked by the user"}
		}
		return f.privateChat(u), nil
	}
	ch, e := f.resolve(c)
	if e != nil {
		return nil, e
	}
	if ch.Left {
		return nil, &tgError{Code: 403, Description: "Forbidden: bot is not a member of the channel chat"}
	}
	if post && ch.Type == "channel" && !ch.Rights.Post {
		return nil, bad("need administrator rights in the channel chat")
	}
	return ch, nil
}

func validMarkup(m *botapi.InlineKeyboardMarkup) *tgError {
	if m == nil {
		return nil
	}
	for _, row := range m.InlineKeyboard {
		for _, b := range row {
			if b.Text == "" {
				return bad("text buttons are unallowed in the inline keyboard")
			}
			if b.CallbackData != "" && len(b.CallbackData) > 64 {
				return bad("BUTTON_DATA_INVALID")
			}
			if b.URL != "" {
				u, err := url.Parse(b.URL)
				if err != nil || u.Scheme == "" || u.Host == "" {
					return bad("BUTTON_URL_INVALID")
				}
			}
			if b.URL == "" && b.CallbackData == "" {
				return bad("BUTTON_TYPE_INVALID")
			}
		}
	}
	return nil
}

func content(req sendReq) (string, []botapi.MessageEntity, *tgError) {
	text, entities := req.Text, []botapi.MessageEntity(nil)
	switch req.ParseMode {
	case "":
	case "HTML":
		var err error
		text, entities, err = ParseHTML(req.Text)
		if err != nil {
			return "", nil, bad("can't parse entities: unsupported start tag or unclosed entity")
		}
	default:
		return "", nil, bad("unsupported parse_mode")
	}
	if strings.TrimSpace(text) == "" {
		return "", nil, bad("message text is empty")
	}
	if utf16Len(text) > 4096 {
		return "", nil, bad("message is too long")
	}
	entities = append(entities, Detect(text, entities)...)
	slices.SortStableFunc(entities, func(a, b botapi.MessageEntity) int { return a.Offset - b.Offset })
	return text, entities, nil
}

func (f *Fake) sendMessage(p json.RawMessage) (any, *tgError) {
	req, e := decode[sendReq](p)
	if e != nil {
		return nil, e
	}
	c, e := f.target(req.ChatID, true)
	if e != nil {
		return nil, e
	}
	text, entities, e := content(req)
	if e != nil {
		return nil, e
	}
	if e := validMarkup(req.ReplyMarkup); e != nil {
		return nil, e
	}
	bot := f.botUser()
	m := c.add(&message{Date: f.now().Unix(), From: &bot, Text: text, Entities: entities, ReplyMarkup: req.ReplyMarkup})
	return f.messageView(c, m), nil
}

func sameMarkup(a, b *botapi.InlineKeyboardMarkup) bool {
	ja, _ := json.Marshal(a)
	jb, _ := json.Marshal(b)
	empty := func(m *botapi.InlineKeyboardMarkup) bool { return m == nil || len(m.InlineKeyboard) == 0 }
	return bytes.Equal(ja, jb) || empty(a) && empty(b)
}

func (f *Fake) editable(req sendReq) (*chat, *message, *tgError) {
	c, e := f.target(req.ChatID, false)
	if e != nil {
		return nil, nil, e
	}
	if c.Type == "channel" && !c.Rights.Edit {
		return nil, nil, bad("message can't be edited")
	}
	m := c.find(req.MessageID)
	if m == nil || m.Deleted {
		return nil, nil, bad("message to edit not found")
	}
	if m.From == nil || m.From.ID != f.botID {
		return nil, nil, bad("message can't be edited")
	}
	return c, m, nil
}

func (f *Fake) editMessageText(p json.RawMessage) (any, *tgError) {
	req, e := decode[sendReq](p)
	if e != nil {
		return nil, e
	}
	c, m, e := f.editable(req)
	if e != nil {
		return nil, e
	}
	text, entities, e := content(req)
	if e != nil {
		return nil, e
	}
	if e := validMarkup(req.ReplyMarkup); e != nil {
		return nil, e
	}
	ej, _ := json.Marshal(entities)
	mj, _ := json.Marshal(m.Entities)
	if text == m.Text && bytes.Equal(ej, mj) && sameMarkup(req.ReplyMarkup, m.ReplyMarkup) {
		return nil, bad("message is not modified: specified new message content and reply markup are exactly the same as a current content and reply markup of the message")
	}
	m.Text, m.Entities, m.ReplyMarkup = text, entities, req.ReplyMarkup
	return f.messageView(c, m), nil
}

func (f *Fake) editMessageReplyMarkup(p json.RawMessage) (any, *tgError) {
	req, e := decode[sendReq](p)
	if e != nil {
		return nil, e
	}
	c, m, e := f.editable(req)
	if e != nil {
		return nil, e
	}
	if e := validMarkup(req.ReplyMarkup); e != nil {
		return nil, e
	}
	if sameMarkup(req.ReplyMarkup, m.ReplyMarkup) {
		return nil, bad("message is not modified: specified new message content and reply markup are exactly the same as a current content and reply markup of the message")
	}
	m.ReplyMarkup = req.ReplyMarkup
	return f.messageView(c, m), nil
}

func (f *Fake) deleteMessage(p json.RawMessage) (any, *tgError) {
	req, e := decode[sendReq](p)
	if e != nil {
		return nil, e
	}
	c, e := f.target(req.ChatID, false)
	if e != nil {
		return nil, e
	}
	m := c.find(req.MessageID)
	if m == nil || m.Deleted {
		return nil, bad("message to delete not found")
	}
	if c.Type == "channel" && !c.Rights.Delete || f.now().Unix()-m.Date > 48*3600 {
		return nil, bad("message can't be deleted")
	}
	m.Deleted = true
	return true, nil
}

func (f *Fake) forwardMessage(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		ChatID              chatID `json:"chat_id"`
		FromChatID          chatID `json:"from_chat_id"`
		MessageID           int64  `json:"message_id"`
		DisableNotification bool   `json:"disable_notification"`
	}](p)
	if e != nil {
		return nil, e
	}
	from, e := f.resolve(req.FromChatID)
	if e != nil {
		return nil, e
	}
	to, e := f.target(req.ChatID, true)
	if e != nil {
		return nil, e
	}
	m := from.find(req.MessageID)
	if m == nil || m.Deleted {
		return nil, bad("message to forward not found")
	}
	bot := f.botUser()
	copied := to.add(&message{Date: f.now().Unix(), From: &bot, Text: m.Text, Entities: slices.Clone(m.Entities), ReplyMarkup: m.ReplyMarkup,
		Forwarded: &forwardOrigin{ChatID: from.ID, MessageID: m.ID}})
	return f.messageView(to, copied), nil
}

func (f *Fake) answerCallback(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		CallbackQueryID string `json:"callback_query_id"`
		Text            string `json:"text"`
	}](p)
	if e != nil {
		return nil, e
	}
	if _, ok := f.callbacks[req.CallbackQueryID]; !ok {
		return nil, bad("query is too old and response timeout expired or query ID is invalid")
	}
	if utf8.RuneCountInString(req.Text) > 200 {
		return nil, bad("MESSAGE_TOO_LONG")
	}
	delete(f.callbacks, req.CallbackQueryID)
	return true, nil
}

type invoiceReq struct {
	ChatID        chatID                `json:"chat_id"`
	Title         string                `json:"title"`
	Description   string                `json:"description"`
	Payload       string                `json:"payload"`
	ProviderToken *string               `json:"provider_token"`
	Currency      string                `json:"currency"`
	Prices        []botapi.LabeledPrice `json:"prices"`
}

func checkInvoice(req invoiceReq) *tgError {
	switch {
	case utf8.RuneCountInString(req.Title) < 1 || utf8.RuneCountInString(req.Title) > 32:
		return bad("INVOICE_TITLE_INVALID")
	case utf8.RuneCountInString(req.Description) < 1 || utf8.RuneCountInString(req.Description) > 255:
		return bad("INVOICE_DESCRIPTION_INVALID")
	case len(req.Payload) < 1 || len(req.Payload) > 128:
		return bad("INVOICE_PAYLOAD_INVALID")
	case req.Currency != "XTR":
		return bad("CURRENCY_INVALID")
	case req.ProviderToken != nil && *req.ProviderToken != "":
		return bad("PROVIDER_TOKEN_INVALID")
	case len(req.Prices) != 1 || req.Prices[0].Amount < 1 || req.Prices[0].Amount > 100000 || req.Prices[0].Label == "":
		return bad("CURRENCY_TOTAL_AMOUNT_INVALID")
	}
	return nil
}

func (f *Fake) sendInvoice(p json.RawMessage) (any, *tgError) {
	req, e := decode[invoiceReq](p)
	if e != nil {
		return nil, e
	}
	if e := checkInvoice(req); e != nil {
		return nil, e
	}
	c, e := f.target(req.ChatID, true)
	if e != nil {
		return nil, e
	}
	inv := &invoice{Title: req.Title, Description: req.Description, Payload: req.Payload, Currency: req.Currency, Amount: req.Prices[0].Amount,
		ChatID: c.ID}
	f.invoices[req.Payload] = inv
	bot := f.botUser()
	m := c.add(&message{Date: f.now().Unix(), From: &bot, Invoice: inv})
	return f.messageView(c, m), nil
}

func (f *Fake) createInvoiceLink(p json.RawMessage) (any, *tgError) {
	req, e := decode[invoiceReq](p)
	if e != nil {
		return nil, e
	}
	if e := checkInvoice(req); e != nil {
		return nil, e
	}
	slug := random(16)
	inv := &invoice{Title: req.Title, Description: req.Description, Payload: req.Payload, Currency: req.Currency, Amount: req.Prices[0].Amount,
		Link: "https://t.me/$" + slug}
	f.links[slug] = inv
	f.invoices[req.Payload] = inv
	return inv.Link, nil
}

func (f *Fake) answerPreCheckout(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		ID           string `json:"pre_checkout_query_id"`
		OK           *bool  `json:"ok"`
		ErrorMessage string `json:"error_message"`
	}](p)
	if e != nil || req.OK == nil {
		return nil, bad("invalid parameters")
	}
	ch, ok := f.prechecks[req.ID]
	if !ok || f.answered[req.ID] {
		return nil, bad("QUERY_ID_INVALID")
	}
	if !*req.OK && req.ErrorMessage == "" {
		return nil, bad("ERROR_MESSAGE_EMPTY")
	}
	f.answered[req.ID] = true
	ch <- *req.OK
	return true, nil
}

func (f *Fake) refund(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		UserID   int64  `json:"user_id"`
		ChargeID string `json:"telegram_payment_charge_id"`
	}](p)
	if e != nil {
		return nil, e
	}
	c, ok := f.charges[req.ChargeID]
	if !ok || c.UserID != req.UserID {
		return nil, bad("CHARGE_NOT_FOUND")
	}
	if c.Refunded {
		return nil, bad("CHARGE_ALREADY_REFUNDED")
	}
	c.Refunded = true
	u := f.users[c.UserID]
	f.stars = append(f.stars, botapi.StarTransaction{ID: c.ID, Amount: c.Amount, Date: f.now().Unix(),
		Receiver: &botapi.TransactionPartner{Type: "user", User: &u.User}})
	return true, nil
}

func (f *Fake) getStarTransactions(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		Offset int `json:"offset"`
		Limit  int `json:"limit"`
	}](p)
	if e != nil {
		return nil, e
	}
	if req.Limit <= 0 || req.Limit > 100 {
		req.Limit = 100
	}
	if req.Offset < 0 || req.Offset > len(f.stars) {
		req.Offset = len(f.stars)
	}
	end := min(len(f.stars), req.Offset+req.Limit)
	return botapi.StarTransactions{Transactions: slices.Clone(f.stars[req.Offset:end])}, nil
}

func (f *Fake) leaveChat(p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		ChatID chatID `json:"chat_id"`
	}](p)
	if e != nil {
		return nil, e
	}
	c, e := f.resolve(req.ChatID)
	if e != nil {
		return nil, e
	}
	c.Left = true
	return true, nil
}

func (f *Fake) getUpdates(ctx context.Context, p json.RawMessage) (any, *tgError) {
	req, e := decode[struct {
		Offset         int64    `json:"offset"`
		Limit          int      `json:"limit"`
		Timeout        int      `json:"timeout"`
		AllowedUpdates []string `json:"allowed_updates"`
	}](p)
	if e != nil {
		return nil, e
	}
	if req.Limit <= 0 || req.Limit > 100 {
		req.Limit = 100
	}
	deadline := time.Now().Add(time.Duration(min(max(req.Timeout, 0), maxPollTimeout)) * time.Second)
	for {
		f.mu.Lock()
		if f.hook != nil {
			e := &tgError{Code: 409, Description: "Conflict: can't use getUpdates method while webhook is active; use deleteWebhook to delete the webhook first"}
			f.record("getUpdates", p, e)
			f.mu.Unlock()
			return nil, e
		}
		if req.Offset > 0 {
			keep := 0
			for keep < len(f.updateIDs) && f.updateIDs[keep] < req.Offset {
				keep++
			}
			f.updates, f.updateIDs = f.updates[keep:], f.updateIDs[keep:]
		}
		var out []json.RawMessage
		for _, u := range f.updates {
			if len(out) == req.Limit {
				break
			}
			if allowed(u, req.AllowedUpdates) {
				out = append(out, u)
			}
		}
		wait := f.poll
		if len(out) > 0 || !time.Now().Before(deadline) {
			f.record("getUpdates", p, nil)
			f.mu.Unlock()
			if out == nil {
				out = []json.RawMessage{}
			}
			return out, nil
		}
		f.mu.Unlock()
		select {
		case <-ctx.Done():
			return []json.RawMessage{}, nil
		case <-wait:
		case <-time.After(time.Until(deadline)):
		}
	}
}

func allowed(u json.RawMessage, list []string) bool {
	if len(list) == 0 {
		return true
	}
	var m map[string]json.RawMessage
	if json.Unmarshal(u, &m) != nil {
		return false
	}
	for k := range m {
		if k != "update_id" && slices.Contains(list, k) {
			return true
		}
	}
	return false
}
