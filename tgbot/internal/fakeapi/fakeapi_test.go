package fakeapi

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"doxland/tgbot/internal/botapi"
)

const (
	token   = "7000000001:QA-fake-token-for-tests-only-aaaaaaaa"
	control = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
)

type answer struct {
	OK          bool            `json:"ok"`
	Result      json.RawMessage `json:"result"`
	ErrorCode   int             `json:"error_code"`
	Description string          `json:"description"`
	Parameters  struct {
		RetryAfter int `json:"retry_after"`
	} `json:"parameters"`
}

func call(t *testing.T, f *Fake, tok, method string, params any) answer {
	t.Helper()
	b, _ := json.Marshal(params)
	req := httptest.NewRequest("POST", "/bot"+tok+"/"+method, bytes.NewReader(b))
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	f.ServeHTTP(rec, req)
	var r answer
	if err := json.Unmarshal(rec.Body.Bytes(), &r); err != nil {
		t.Fatalf("%s: %q", method, rec.Body.String())
	}
	return r
}

func ctl(t *testing.T, c *Control, method, path string, body any, auth string) (int, []byte) {
	t.Helper()
	b, _ := json.Marshal(body)
	req := httptest.NewRequest(method, path, bytes.NewReader(b))
	if auth != "" {
		req.Header.Set("Authorization", auth)
	}
	rec := httptest.NewRecorder()
	c.ServeHTTP(rec, req)
	return rec.Code, rec.Body.Bytes()
}

func TestParseHTML(t *testing.T) {
	text, entities, err := ParseHTML(`<a href="https://x.example/p/1?a=1&amp;b=2"><b>t&lt;1&gt; &quot;q&quot;</b></a> 😀 <i>it</i>`)
	if err != nil || text != `t<1> "q" 😀 it` {
		t.Fatalf("%q %v", text, err)
	}
	if len(entities) != 3 || entities[1].Type != "text_link" || entities[1].URL != "https://x.example/p/1?a=1&b=2" || entities[1].Length != 8 ||
		entities[2].Offset != 12 {
		t.Fatalf("%+v", entities)
	}
	for _, bad := range []string{"<b>x", "x</b>", "<script>x</script>", "a > b", "&nbsp;", "<a>x</a>", "<b class=\"x\">y</b>", "<b><i>x</b></i>", "&amp"} {
		if _, _, err := ParseHTML(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestTokenAndLimits(t *testing.T) {
	f := New(token)
	if r := call(t, f, "123:other", "getMe", map[string]any{}); r.OK || r.ErrorCode != 401 || r.Description != "Unauthorized" {
		t.Fatalf("%+v", r)
	}
	if r := call(t, f, token, "getMe", map[string]any{}); !r.OK || !strings.Contains(string(r.Result), `"username":"doxlandnet_bot"`) {
		t.Fatalf("%+v", r)
	}
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": strings.Repeat("x", 4097)}); r.ErrorCode != 400 ||
		r.Description != "Bad Request: message is too long" {
		t.Fatalf("%+v", r)
	}
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": " "}); r.ErrorCode != 400 {
		t.Fatal("empty text accepted")
	}
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": "@doxlandnet", "text": "<b>x</b>", "parse_mode": "HTML"}); !r.OK {
		t.Fatalf("%+v", r)
	}
	kb := map[string]any{"inline_keyboard": [][]map[string]any{{{"text": "x", "callback_data": strings.Repeat("d", 65)}}}}
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": "x", "reply_markup": kb}); r.ErrorCode != 400 {
		t.Fatal("65-byte callback data accepted")
	}
	inv := map[string]any{"title": "t", "description": "d", "payload": strings.Repeat("p", 129), "provider_token": "", "currency": "XTR",
		"prices": []map[string]any{{"label": "l", "amount": 10}}}
	if r := call(t, f, token, "createInvoiceLink", inv); r.Description != "Bad Request: INVOICE_PAYLOAD_INVALID" {
		t.Fatalf("%+v", r)
	}
	inv["payload"] = "p"
	inv["currency"] = "USD"
	if r := call(t, f, token, "createInvoiceLink", inv); r.Description != "Bad Request: CURRENCY_INVALID" {
		t.Fatal("non-stars currency accepted")
	}
	inv["currency"], inv["provider_token"] = "XTR", "tok"
	if r := call(t, f, token, "createInvoiceLink", inv); r.ErrorCode != 400 {
		t.Fatal("provider token accepted")
	}
	inv["provider_token"] = ""
	inv["prices"] = []map[string]any{{"label": "a", "amount": 1}, {"label": "b", "amount": 1}}
	if r := call(t, f, token, "createInvoiceLink", inv); r.ErrorCode != 400 {
		t.Fatal("two prices accepted")
	}
	inv["prices"] = []map[string]any{{"label": "a", "amount": 10}}
	if r := call(t, f, token, "createInvoiceLink", inv); !r.OK || !strings.HasPrefix(string(r.Result), `"https://t.me/$`) {
		t.Fatalf("%+v", r)
	}
}

func TestMessagesAndRights(t *testing.T) {
	f := New(token)
	c := &Control{Fake: f, Token: control, Client: http.DefaultClient}
	r := call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": "one"})
	var m botapi.Message
	_ = json.Unmarshal(r.Result, &m)
	if m.MessageID != 1 {
		t.Fatalf("%+v", r)
	}
	if r := call(t, f, token, "editMessageText", map[string]any{"chat_id": ChannelID, "message_id": 1, "text": "one"}); !strings.HasPrefix(r.Description,
		"Bad Request: message is not modified") {
		t.Fatalf("%+v", r)
	}
	if r := call(t, f, token, "editMessageText", map[string]any{"chat_id": ChannelID, "message_id": 9, "text": "x"}); r.Description != "Bad Request: message to edit not found" {
		t.Fatalf("%+v", r)
	}
	if code, _ := ctl(t, c, "POST", "/chats/-1001000000001/age", map[string]any{"message_id": 1, "hours": 49}, "Bearer "+control); code != 200 {
		t.Fatal("age")
	}
	if r := call(t, f, token, "deleteMessage", map[string]any{"chat_id": ChannelID, "message_id": 1}); r.Description != "Bad Request: message can't be deleted" {
		t.Fatalf("%+v", r)
	}
	call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": "two"})
	if r := call(t, f, token, "deleteMessage", map[string]any{"chat_id": ChannelID, "message_id": 2}); !r.OK {
		t.Fatal("delete")
	}
	if r := call(t, f, token, "deleteMessage", map[string]any{"chat_id": ChannelID, "message_id": 2}); r.Description != "Bad Request: message to delete not found" {
		t.Fatal("second delete")
	}
	if r := call(t, f, token, "forwardMessage", map[string]any{"chat_id": ProbeID, "from_chat_id": ChannelID, "message_id": 2}); r.Description !=
		"Bad Request: message to forward not found" {
		t.Fatal("forward deleted")
	}
	if r := call(t, f, token, "forwardMessage", map[string]any{"chat_id": ProbeID, "from_chat_id": ChannelID, "message_id": 1}); !r.OK {
		t.Fatal("forward")
	}
	ctl(t, c, "POST", "/chats/-1001000000001/rights", map[string]any{"can_post_messages": false}, "Bearer "+control)
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": ChannelID, "text": "x"}); r.ErrorCode != 400 ||
		!strings.Contains(r.Description, "need administrator rights") {
		t.Fatal("posted without rights")
	}
	r = call(t, f, token, "getChatMember", map[string]any{"chat_id": ChannelID, "user_id": f.BotID()})
	if !strings.Contains(string(r.Result), `"status":"member"`) {
		t.Fatalf("%s", r.Result)
	}
	if r := call(t, f, token, "sendMessage", map[string]any{"chat_id": 42, "text": "x"}); r.Description != "Bad Request: chat not found" {
		t.Fatal("message to an unknown user")
	}
}

func TestControlAuthFaultsAndCalls(t *testing.T) {
	f := New(token)
	c := &Control{Fake: f, Token: control, Client: http.DefaultClient}
	for _, auth := range []string{"", "Bearer wrong", "Basic " + control} {
		if code, _ := ctl(t, c, "GET", "/calls", nil, auth); code != 404 {
			t.Fatalf("control without token: %d", code)
		}
	}
	if code, _ := ctl(t, c, "POST", "/faults", map[string]any{"method": "getMe", "mode": "429", "retry_after": 7, "count": 2}, "Bearer "+control); code != 200 {
		t.Fatal("fault")
	}
	for range 2 {
		if r := call(t, f, token, "getMe", map[string]any{}); r.ErrorCode != 429 || r.Parameters.RetryAfter != 7 {
			t.Fatalf("%+v", r)
		}
	}
	if r := call(t, f, token, "getMe", map[string]any{}); !r.OK {
		t.Fatal("fault not consumed")
	}
	_, body := ctl(t, c, "GET", "/calls?method=getMe", nil, "Bearer "+control)
	if strings.Contains(string(body), token) || strings.Count(string(body), `"method":"getMe"`) != 3 {
		t.Fatalf("calls %s", body)
	}
	if code, _ := ctl(t, c, "POST", "/faults", map[string]any{"method": "getMe", "mode": "explode"}, "Bearer "+control); code != 400 {
		t.Fatal("unknown fault mode")
	}
	ctl(t, c, "POST", "/users", map[string]any{"id": 5, "username": "user_5"}, "Bearer "+control)
	if code, _ := ctl(t, c, "POST", "/updates", map[string]any{"type": "message", "from": 5, "text": "/start bad param!"}, "Bearer "+control); code != 400 {
		t.Fatal("invalid start parameter accepted")
	}
	ctl(t, c, "POST", "/updates", map[string]any{"type": "message", "from": 5, "text": "/start"}, "Bearer "+control)
	r := call(t, f, token, "getUpdates", map[string]any{"offset": 0, "timeout": 0})
	var ups []map[string]any
	_ = json.Unmarshal(r.Result, &ups)
	if len(ups) != 1 {
		t.Fatalf("%s", r.Result)
	}
	id := int64(ups[0]["update_id"].(float64))
	r = call(t, f, token, "getUpdates", map[string]any{"offset": id + 1, "timeout": 0})
	if string(r.Result) != "[]" {
		t.Fatalf("confirmed update returned again: %s", r.Result)
	}
	call(t, f, token, "setWebhook", map[string]any{"url": "http://127.0.0.1:1/tg/hook", "secret_token": "abc", "allowed_updates": []string{"message"}})
	if r := call(t, f, token, "getUpdates", map[string]any{"timeout": 0}); r.ErrorCode != 409 {
		t.Fatal("getUpdates while a webhook is set")
	}
	f.AllowedWebhook = "http://127.0.0.1:2/tg/hook"
	if r := call(t, f, token, "setWebhook", map[string]any{"url": "http://127.0.0.1:1/tg/hook", "secret_token": "abc"}); r.OK {
		t.Fatal("webhook outside the allowed url")
	}
	if code, _ := ctl(t, c, "POST", "/reset", nil, "Bearer "+control); code != 200 {
		t.Fatal("reset")
	}
	if r := call(t, f, token, "getUpdates", map[string]any{"timeout": 0}); !r.OK {
		t.Fatal("reset keeps the webhook")
	}
}

func TestCallLogIsBounded(t *testing.T) {
	f := New(token)
	for range callLogSize + 50 {
		call(t, f, token, "getMe", map[string]any{})
	}
	if n := len(f.Calls("")); n != callLogSize {
		t.Fatalf("%d calls kept", n)
	}
}
