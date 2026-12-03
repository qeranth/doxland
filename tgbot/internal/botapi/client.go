package botapi

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptrace"
	"net/netip"
	"net/url"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
)

type Kind string

const (
	KindOK            Kind = "ok"
	KindRateLimited   Kind = "rate_limited"
	KindNotModified   Kind = "not_modified"
	KindNotFound      Kind = "not_found"
	KindCannotDelete  Kind = "cannot_delete"
	KindForbiddenChat Kind = "forbidden_chat"
	KindBlocked       Kind = "blocked"
	KindForbidden     Kind = "forbidden"
	KindBadRequest    Kind = "bad_request"
	KindUnauthorized  Kind = "unauthorized"
	KindServer        Kind = "server"
	KindAmbiguous     Kind = "ambiguous"
	KindConflict      Kind = "conflict"
	KindMalformed     Kind = "malformed"
)

const (
	connectTimeout = 5 * time.Second
	callTimeout    = 15 * time.Second
	pollTimeout    = 40 * time.Second
	responseCap    = 1 << 20
)

type Error struct {
	Kind        Kind
	Code        int
	Description string
	RetryAfter  int
}

func (e *Error) Error() string {
	return "botapi: " + string(e.Kind)
}

func KindOf(err error) Kind {
	if err == nil {
		return KindOK
	}
	var e *Error
	if errors.As(err, &e) {
		return e.Kind
	}
	return KindServer
}

func AsError(err error) *Error {
	var e *Error
	if errors.As(err, &e) {
		return e
	}
	return &Error{Kind: KindServer}
}

type Observer func(method string, kind Kind, seconds float64)

type Client struct {
	base     *url.URL
	token    string
	http     *http.Client
	observe  Observer
	revoked  atomic.Bool
	channels func(chatID any) bool
}

var errDialRefused = errors.New("botapi: address refused")

var nonPublic = []netip.Prefix{
	netip.MustParsePrefix("0.0.0.0/8"), netip.MustParsePrefix("100.64.0.0/10"), netip.MustParsePrefix("192.0.0.0/24"),
	netip.MustParsePrefix("198.18.0.0/15"), netip.MustParsePrefix("240.0.0.0/4"), netip.MustParsePrefix("64:ff9b::/96"),
	netip.MustParsePrefix("2001:db8::/32"),
}

func DialGuard(base *url.URL) func(network, address string, conn syscall.RawConn) error {
	host, err := netip.ParseAddr(base.Hostname())
	local := err == nil && host.IsLoopback()
	return func(_, address string, _ syscall.RawConn) error {
		ap, err := netip.ParseAddrPort(address)
		if err != nil {
			return errDialRefused
		}
		ip := ap.Addr().Unmap()
		if local {
			if !ip.IsLoopback() {
				return errDialRefused
			}
			return nil
		}
		if !ip.IsGlobalUnicast() || ip.IsPrivate() || ip.IsLoopback() || ip.IsLinkLocalUnicast() {
			return errDialRefused
		}
		for _, p := range nonPublic {
			if p.Contains(ip) {
				return errDialRefused
			}
		}
		return nil
	}
}

func New(base *url.URL, token string, observe Observer) *Client {
	dialer := &net.Dialer{Timeout: connectTimeout, Control: DialGuard(base)}
	transport := &http.Transport{
		Proxy:               nil,
		DialContext:         dialer.DialContext,
		TLSHandshakeTimeout: connectTimeout,
		MaxIdleConns:        32,
		MaxIdleConnsPerHost: 32,
		IdleConnTimeout:     90 * time.Second,
		DisableCompression:  true,
		ForceAttemptHTTP2:   true,
	}
	if observe == nil {
		observe = func(string, Kind, float64) {}
	}
	return &Client{
		base:  base,
		token: token,
		http: &http.Client{
			Transport: transport,
			CheckRedirect: func(*http.Request, []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
		observe:  observe,
		channels: func(any) bool { return false },
	}
}

func (c *Client) SetChannelMatcher(f func(chatID any) bool) {
	c.channels = f
}

func (c *Client) Revoked() bool {
	return c.revoked.Load()
}

type envelope struct {
	OK          *bool           `json:"ok"`
	Result      json.RawMessage `json:"result"`
	ErrorCode   int             `json:"error_code"`
	Description string          `json:"description"`
	Parameters  *struct {
		RetryAfter      int   `json:"retry_after"`
		MigrateToChatID int64 `json:"migrate_to_chat_id"`
	} `json:"parameters"`
}

func (c *Client) Call(ctx context.Context, method string, params any, result any) error {
	timeout := callTimeout
	if method == "getUpdates" {
		timeout = pollTimeout
	}
	start := time.Now()
	err := c.call(ctx, method, params, result, timeout)
	c.observe(method, KindOf(err), time.Since(start).Seconds())
	return err
}

func (c *Client) call(ctx context.Context, method string, params any, result any, timeout time.Duration) error {
	if c.revoked.Load() {
		return &Error{Kind: KindUnauthorized, Code: 401}
	}
	body, err := json.Marshal(params)
	if err != nil {
		return &Error{Kind: KindMalformed}
	}
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	var wrote atomic.Bool
	trace := &httptrace.ClientTrace{
		WroteRequest: func(info httptrace.WroteRequestInfo) {
			if info.Err == nil {
				wrote.Store(true)
			}
		},
	}
	u := *c.base
	u.Path = "/bot" + c.token + "/" + method
	req, err := http.NewRequestWithContext(httptrace.WithClientTrace(ctx, trace), http.MethodPost, u.String(), bytes.NewReader(body))
	if err != nil {
		return &Error{Kind: KindMalformed}
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		if wrote.Load() {
			return &Error{Kind: KindAmbiguous}
		}
		return &Error{Kind: KindServer}
	}
	defer resp.Body.Close()
	data, rerr := io.ReadAll(io.LimitReader(resp.Body, responseCap+1))
	if rerr != nil {
		return &Error{Kind: KindAmbiguous}
	}
	if len(data) > responseCap {
		return &Error{Kind: KindMalformed, Code: resp.StatusCode}
	}
	if resp.StatusCode >= 500 {
		if wrote.Load() {
			return &Error{Kind: KindAmbiguous, Code: resp.StatusCode}
		}
		return &Error{Kind: KindServer, Code: resp.StatusCode}
	}
	var env envelope
	if err := json.Unmarshal(data, &env); err != nil || env.OK == nil {
		if resp.StatusCode >= 300 {
			return classify(resp.StatusCode, "", 0, c.channels(chatOf(params)))
		}
		return &Error{Kind: KindMalformed, Code: resp.StatusCode}
	}
	if !*env.OK {
		code := env.ErrorCode
		if code == 0 {
			code = resp.StatusCode
		}
		retry := 0
		if env.Parameters != nil {
			retry = env.Parameters.RetryAfter
		}
		e := classify(code, env.Description, retry, c.channels(chatOf(params)))
		if e.Kind == KindUnauthorized {
			c.revoked.Store(true)
		}
		return e
	}
	if result == nil {
		return nil
	}
	if err := json.Unmarshal(env.Result, result); err != nil {
		return &Error{Kind: KindMalformed, Code: resp.StatusCode}
	}
	return nil
}

func chatOf(params any) any {
	switch p := params.(type) {
	case SendMessage:
		return p.ChatID
	case EditMessageText:
		return p.ChatID
	case MessageRef:
		return p.ChatID
	case ForwardMessage:
		return p.FromChatID
	case ChatRef:
		return p.ChatID
	case ChatMemberRef:
		return p.ChatID
	}
	return nil
}

func classify(code int, description string, retryAfter int, channel bool) *Error {
	d := strings.ToLower(description)
	e := &Error{Code: code, Description: sanitizeDescription(description), RetryAfter: retryAfter}
	switch {
	case code == 429:
		e.Kind = KindRateLimited
		if e.RetryAfter <= 0 {
			e.RetryAfter = 1
		}
		if e.RetryAfter > 3600 {
			e.RetryAfter = 3600
		}
	case code == 401:
		e.Kind = KindUnauthorized
	case code == 409:
		e.Kind = KindConflict
	case code == 403 && (strings.Contains(d, "bot was blocked by the user") || strings.Contains(d, "user is deactivated")):
		e.Kind = KindBlocked
	case code == 403 && channel:
		e.Kind = KindForbiddenChat
	case code == 403:
		e.Kind = KindForbidden
	case code == 400 && strings.HasPrefix(d, "bad request: message is not modified"):
		e.Kind = KindNotModified
	case code == 400 && (strings.Contains(d, "message to edit not found") || strings.Contains(d, "message to delete not found")):
		e.Kind = KindNotFound
	case code == 400 && strings.Contains(d, "message can't be deleted"):
		e.Kind = KindCannotDelete
	case code == 400 && channel && (strings.Contains(d, "chat not found") || strings.Contains(d, "need administrator rights") ||
		strings.Contains(d, "not enough rights") || strings.Contains(d, "chat_write_forbidden") || strings.Contains(d, "chat_admin_required")):
		e.Kind = KindForbiddenChat
	case code >= 400 && code < 500:
		e.Kind = KindBadRequest
	default:
		e.Kind = KindServer
	}
	return e
}

func sanitizeDescription(s string) string {
	if len(s) > 200 {
		s = s[:200]
	}
	var b strings.Builder
	for _, r := range s {
		if r >= 0x20 && r < 0x7f {
			b.WriteRune(r)
		}
	}
	return b.String()
}

func Code(description string) string {
	d := strings.ToLower(description)
	if i := strings.LastIndexByte(d, ':'); i >= 0 {
		d = d[i+1:]
	}
	d = strings.TrimSpace(d)
	var b strings.Builder
	b.WriteString("tg_")
	underscore := false
	for i := 0; i < len(d) && b.Len() < 64; i++ {
		c := d[i]
		switch {
		case c >= 'a' && c <= 'z' || c >= '0' && c <= '9':
			b.WriteByte(c)
			underscore = false
		case !underscore && b.Len() > 3:
			b.WriteByte('_')
			underscore = true
		}
	}
	out := strings.TrimRight(b.String(), "_")
	if out == "tg" || out == "tg_" {
		return "tg_bad_request"
	}
	return out
}
