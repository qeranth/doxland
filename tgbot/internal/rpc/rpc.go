package rpc

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"doxland/tgbot/internal/sign"
)

const (
	connectTimeout = 2 * time.Second
	totalTimeout   = 5 * time.Second
	responseCap    = 256 << 10
	retryPause     = 100 * time.Millisecond
)

type Error struct {
	Status     int
	Code       string
	Reason     string
	RetryAfter int
	Transport  bool
}

func (e *Error) Error() string {
	if e.Transport {
		return "rpc: transport failure"
	}
	return fmt.Sprintf("rpc: status %d code %s", e.Status, e.Code)
}

func StatusOf(err error) int {
	var e *Error
	if errors.As(err, &e) && !e.Transport {
		return e.Status
	}
	return 0
}

func CodeOf(err error) string {
	var e *Error
	if errors.As(err, &e) {
		if e.Transport {
			return "transport"
		}
		return e.Code
	}
	return ""
}

type Client struct {
	base   *url.URL
	signer sign.Signer
	http   *http.Client
	now    func() time.Time
}

func New(base *url.URL, signer sign.Signer) *Client {
	dialer := &net.Dialer{Timeout: connectTimeout}
	transport := &http.Transport{
		Proxy:                 nil,
		DialContext:           dialer.DialContext,
		MaxIdleConns:          16,
		MaxIdleConnsPerHost:   16,
		IdleConnTimeout:       60 * time.Second,
		ResponseHeaderTimeout: totalTimeout,
		DisableCompression:    true,
		ForceAttemptHTTP2:     false,
	}
	return &Client{
		base:   base,
		signer: signer,
		http: &http.Client{
			Transport: transport,
			Timeout:   totalTimeout,
			CheckRedirect: func(*http.Request, []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
		now: time.Now,
	}
}

type Query [][2]string

func (q Query) Encode() string {
	parts := make([]string, 0, len(q))
	for _, p := range q {
		parts = append(parts, sign.Encode(p[0])+"="+sign.Encode(p[1]))
	}
	return strings.Join(parts, "&")
}

func (c *Client) Get(ctx context.Context, path string, q Query, out any) error {
	raw := q.Encode()
	start := c.now()
	err := c.do(ctx, http.MethodGet, path, raw, nil, out)
	var e *Error
	if errors.As(err, &e) && e.Transport && c.now().Sub(start) < time.Second && ctx.Err() == nil {
		select {
		case <-ctx.Done():
			return err
		case <-time.After(retryPause):
		}
		return c.do(ctx, http.MethodGet, path, raw, nil, out)
	}
	return err
}

func (c *Client) Post(ctx context.Context, path string, body any, out any) error {
	b, err := json.Marshal(body)
	if err != nil {
		return err
	}
	return c.do(ctx, http.MethodPost, path, "", b, out)
}

func (c *Client) Put(ctx context.Context, path string, body any, out any) error {
	b, err := json.Marshal(body)
	if err != nil {
		return err
	}
	return c.do(ctx, http.MethodPut, path, "", b, out)
}

func (c *Client) do(ctx context.Context, method, path, rawQuery string, body []byte, out any) error {
	ctx, cancel := context.WithTimeout(ctx, totalTimeout)
	defer cancel()
	u := *c.base
	u.Path = path
	u.RawQuery = rawQuery
	var reader io.Reader
	if body != nil {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, u.String(), reader)
	if err != nil {
		return &Error{Transport: true}
	}
	deadline, _ := ctx.Deadline()
	if err := c.signer.Apply(req.Header, method, path, rawQuery, body, c.now(), deadline); err != nil {
		return &Error{Transport: true}
	}
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Accept", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return &Error{Transport: true}
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, responseCap+1))
	if err != nil || len(data) > responseCap {
		return &Error{Transport: true}
	}
	if resp.StatusCode >= 300 {
		return decodeError(resp, data)
	}
	if out == nil || resp.StatusCode == http.StatusNoContent || resp.StatusCode == http.StatusAccepted && len(data) == 0 {
		return nil
	}
	if !strings.HasPrefix(resp.Header.Get("Content-Type"), "application/json") {
		return &Error{Status: resp.StatusCode, Code: "malformed"}
	}
	if err := json.Unmarshal(data, out); err != nil {
		return &Error{Status: resp.StatusCode, Code: "malformed"}
	}
	return nil
}

func decodeError(resp *http.Response, data []byte) error {
	e := &Error{Status: resp.StatusCode, Code: "http_" + strconv.Itoa(resp.StatusCode)}
	var env struct {
		Error struct {
			Code       string `json:"code"`
			Reason     string `json:"reason"`
			RetryAfter int    `json:"retry_after"`
		} `json:"error"`
	}
	if json.Unmarshal(data, &env) == nil && codePattern(env.Error.Code) {
		e.Code = env.Error.Code
		if codePattern(env.Error.Reason) {
			e.Reason = env.Error.Reason
		}
		if env.Error.RetryAfter > 0 && env.Error.RetryAfter <= 3600 {
			e.RetryAfter = env.Error.RetryAfter
		}
	}
	if v := resp.Header.Get("Retry-After"); v != "" && e.RetryAfter == 0 {
		if n, err := strconv.Atoi(v); err == nil && n > 0 && n <= 3600 {
			e.RetryAfter = n
		}
	}
	return e
}

func codePattern(s string) bool {
	if s == "" || len(s) > 64 || s[0] < 'a' || s[0] > 'z' {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '_') {
			return false
		}
	}
	return true
}
