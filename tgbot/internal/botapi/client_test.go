package botapi

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

const token = "123456789:QA-test-token-not-real-aaaaaaaaaaaaaa"

func server(t *testing.T, h http.HandlerFunc) *Client {
	t.Helper()
	s := httptest.NewServer(h)
	t.Cleanup(s.Close)
	u, _ := url.Parse(s.URL)
	c := New(u, token, nil)
	c.SetChannelMatcher(func(chat any) bool {
		id, ok := chat.(int64)
		return ok && id == -100
	})
	return c
}

func failWith(code int, desc string, retry int) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		body := map[string]any{"ok": false, "error_code": code, "description": desc}
		if retry > 0 {
			body["parameters"] = map[string]any{"retry_after": retry}
		}
		w.WriteHeader(code)
		_ = json.NewEncoder(w).Encode(body)
	}
}

func TestClassification(t *testing.T) {
	cases := []struct {
		h    http.HandlerFunc
		chat int64
		want Kind
	}{
		{failWith(429, "Too Many Requests: retry after 7", 7), 1, KindRateLimited},
		{failWith(400, "Bad Request: message is not modified: specified new message content", 0), -100, KindNotModified},
		{failWith(400, "Bad Request: message to edit not found", 0), -100, KindNotFound},
		{failWith(400, "Bad Request: message to delete not found", 0), -100, KindNotFound},
		{failWith(400, "Bad Request: message can't be deleted", 0), -100, KindCannotDelete},
		{failWith(403, "Forbidden: bot is not a member of the channel chat", 0), -100, KindForbiddenChat},
		{failWith(400, "Bad Request: chat not found", 0), -100, KindForbiddenChat},
		{failWith(400, "Bad Request: chat not found", 0), 5, KindBadRequest},
		{failWith(400, "Bad Request: need administrator rights in the channel chat", 0), -100, KindForbiddenChat},
		{failWith(400, "Bad Request: CHAT_WRITE_FORBIDDEN", 0), -100, KindForbiddenChat},
		{failWith(400, "Bad Request: need administrator rights in the channel chat", 0), 5, KindBadRequest},
		{failWith(403, "Forbidden: bot was blocked by the user", 0), 5, KindBlocked},
		{failWith(403, "Forbidden: user is deactivated", 0), 5, KindBlocked},
		{failWith(403, "Forbidden: bot can't initiate conversation with a user", 0), 5, KindForbidden},
		{failWith(400, "Bad Request: can't parse entities", 0), 5, KindBadRequest},
		{failWith(409, "Conflict: terminated by other getUpdates request", 0), 5, KindConflict},
	}
	for _, c := range cases {
		cl := server(t, c.h)
		err := cl.Call(context.Background(), "sendMessage", SendMessage{ChatID: c.chat, Text: "x"}, nil)
		if KindOf(err) != c.want {
			t.Errorf("%v: got %s want %s", c.chat, KindOf(err), c.want)
		}
		if strings.Contains(err.Error(), token) || strings.Contains(err.Error(), "bot123") {
			t.Fatal("token in error")
		}
	}
	cl := server(t, failWith(429, "Too Many Requests", 7))
	if e := AsError(cl.Call(context.Background(), "sendMessage", SendMessage{ChatID: 1}, nil)); e.RetryAfter != 7 {
		t.Fatalf("retry after %d", e.RetryAfter)
	}
}

func TestUnauthorizedRevokes(t *testing.T) {
	calls := 0
	cl := server(t, func(w http.ResponseWriter, r *http.Request) {
		calls++
		failWith(401, "Unauthorized", 0)(w, r)
	})
	if KindOf(cl.Call(context.Background(), "getMe", map[string]any{}, nil)) != KindUnauthorized || !cl.Revoked() {
		t.Fatal("401 does not revoke")
	}
	if KindOf(cl.Call(context.Background(), "getMe", map[string]any{}, nil)) != KindUnauthorized || calls != 1 {
		t.Fatal("revoked client keeps calling")
	}
}

func TestServerVersusAmbiguous(t *testing.T) {
	cl := server(t, func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(502)
	})
	if KindOf(cl.Call(context.Background(), "sendMessage", SendMessage{ChatID: 1, Text: "x"}, nil)) != KindAmbiguous {
		t.Fatal("5xx after the body was sent must be ambiguous")
	}
	block := make(chan struct{})
	t.Cleanup(func() { close(block) })
	cl = server(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = io.ReadAll(r.Body)
		select {
		case <-block:
		case <-r.Context().Done():
		}
	})
	ctx, cancel := context.WithTimeout(context.Background(), 300*time.Millisecond)
	defer cancel()
	if KindOf(cl.Call(ctx, "sendMessage", SendMessage{ChatID: 1, Text: "x"}, nil)) != KindAmbiguous {
		t.Fatal("timeout after write must be ambiguous")
	}
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := l.Addr().String()
	_ = l.Close()
	u, _ := url.Parse("http://" + addr)
	refused := New(u, token, nil)
	if KindOf(refused.Call(context.Background(), "sendMessage", SendMessage{ChatID: 1, Text: "x"}, nil)) != KindServer {
		t.Fatal("connection refused must be server")
	}
}

func TestResultsAndLimits(t *testing.T) {
	var gotPath, gotType string
	cl := server(t, func(w http.ResponseWriter, r *http.Request) {
		gotPath, gotType = r.URL.Path, r.Header.Get("Content-Type")
		_ = json.NewEncoder(w).Encode(map[string]any{"ok": true, "result": map[string]any{"message_id": 42, "date": 1, "chat": map[string]any{"id": 1, "type": "private"}}})
	})
	var m Message
	if err := cl.Call(context.Background(), "sendMessage", SendMessage{ChatID: 1, Text: "x"}, &m); err != nil || m.MessageID != 42 {
		t.Fatalf("%v %+v", err, m)
	}
	if gotPath != "/bot"+token+"/sendMessage" || gotType != "application/json" {
		t.Fatal(gotPath, gotType)
	}
	cl = server(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{"ok":true,"result":"` + strings.Repeat("x", responseCap) + `"}`))
	})
	if KindOf(cl.Call(context.Background(), "getMe", map[string]any{}, nil)) != KindMalformed {
		t.Fatal("oversized response accepted")
	}
	cl = server(t, func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "https://evil.example/", http.StatusFound)
	})
	if err := cl.Call(context.Background(), "getMe", map[string]any{}, nil); err == nil {
		t.Fatal("redirect followed")
	}
	cl = server(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{"result":1}`))
	})
	if KindOf(cl.Call(context.Background(), "getMe", map[string]any{}, nil)) != KindMalformed {
		t.Fatal("missing ok accepted")
	}
	cl = server(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{"ok":true,"result":{"message_id":"x"}}`))
	})
	if KindOf(cl.Call(context.Background(), "sendMessage", SendMessage{}, &m)) != KindMalformed {
		t.Fatal("wrong result type accepted")
	}
}

func TestCode(t *testing.T) {
	cases := map[string]string{
		"Bad Request: CHARGE_NOT_FOUND":          "tg_charge_not_found",
		"Forbidden: bot was blocked by the user": "tg_bot_was_blocked_by_the_user",
		"":                                       "tg_bad_request",
		"Bad Request: " + strings.Repeat("x", 200): "tg_" + strings.Repeat("x", 61),
		"Bad Request: weird!!chars??":              "tg_weird_chars",
	}
	for in, want := range cases {
		got := Code(in)
		if got != want || len(got) > 64 {
			t.Errorf("%q: %q", in, got)
		}
	}
}

func TestDialGuard(t *testing.T) {
	public, _ := url.Parse("https://bot-api.example")
	loopback, _ := url.Parse("http://127.0.0.1:21115")
	cases := []struct {
		base    *url.URL
		address string
		ok      bool
	}{
		{public, "149.154.167.220:443", true},
		{public, "[2001:67c:4e8:f004::9]:443", true},
		{public, "127.0.0.1:443", false},
		{public, "10.0.0.7:443", false},
		{public, "172.16.3.4:443", false},
		{public, "192.168.1.1:443", false},
		{public, "100.64.0.1:443", false},
		{public, "169.254.169.254:80", false},
		{public, "0.0.0.0:443", false},
		{public, "0.1.2.3:443", false},
		{public, "198.18.0.1:443", false},
		{public, "240.0.0.1:443", false},
		{public, "[64:ff9b::a00:1]:443", false},
		{public, "[2001:db8::1]:443", false},
		{public, "[::1]:443", false},
		{public, "[fd00::1]:443", false},
		{public, "[fe80::1]:443", false},
		{public, "[::ffff:10.0.0.1]:443", false},
		{public, "224.0.0.1:443", false},
		{public, "not-an-address", false},
		{loopback, "127.0.0.1:21115", true},
		{loopback, "149.154.167.220:443", false},
	}
	for _, c := range cases {
		err := DialGuard(c.base)("tcp", c.address, nil)
		if (err == nil) != c.ok {
			t.Errorf("%s via %s: %v", c.address, c.base, err)
		}
	}
}
