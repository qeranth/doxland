package sign

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"doxland/pay/internal/ids"
)

const maxResponse = 256 << 10

var (
	ErrTransport = errors.New("sign: transport")
	ErrResponse  = errors.New("sign: response too large")
)

type Client struct {
	base   string
	prefix string
	keyID  string
	key    []byte
	actor  string
	http   *http.Client
}

func NewClient(base *url.URL, prefix, keyID string, key []byte, actor string) *Client {
	dialer := &net.Dialer{Timeout: 2 * time.Second}
	transport := &http.Transport{
		Proxy:                 nil,
		DialContext:           dialer.DialContext,
		MaxIdleConnsPerHost:   8,
		IdleConnTimeout:       60 * time.Second,
		ResponseHeaderTimeout: 5 * time.Second,
		DisableCompression:    true,
	}
	return &Client{
		base:   strings.TrimRight(base.String(), "/"),
		prefix: prefix,
		keyID:  keyID,
		key:    key,
		actor:  actor,
		http: &http.Client{
			Transport:     transport,
			Timeout:       5 * time.Second,
			CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
		},
	}
}

type Response struct {
	Status     int
	Body       []byte
	RetryAfter time.Duration
}

func (c *Client) Do(ctx context.Context, method, path, rawQuery string, body []byte) (Response, error) {
	resp, err := c.once(ctx, method, path, rawQuery, body)
	if err != nil && method == http.MethodGet && errors.Is(err, ErrTransport) && ctx.Err() == nil {
		select {
		case <-ctx.Done():
			return Response{}, err
		case <-time.After(100 * time.Millisecond):
		}
		return c.once(ctx, method, path, rawQuery, body)
	}
	return resp, err
}

func (c *Client) once(ctx context.Context, method, path, rawQuery string, body []byte) (Response, error) {
	ts := strconv.FormatInt(time.Now().Unix(), 10)
	nonce := ids.Nonce()
	canonical, err := Canonical(Request{
		Prefix: c.prefix, Method: method, Path: path, RawQuery: rawQuery, Timestamp: ts, Nonce: nonce,
		KeyID: c.keyID, Actor: c.actor, ActorName: "-", ClientIP: "-", Body: body,
	})
	if err != nil {
		return Response{}, err
	}
	target := c.base + path
	if rawQuery != "" {
		target += "?" + rawQuery
	}
	var reader io.Reader
	if body != nil {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, target, reader)
	if err != nil {
		return Response{}, ErrTransport
	}
	req.Header.Set("X-Doxland-Key-Id", c.keyID)
	req.Header.Set("X-Doxland-Timestamp", ts)
	req.Header.Set("X-Doxland-Nonce", nonce)
	req.Header.Set("X-Doxland-Actor", c.actor)
	req.Header.Set("X-Doxland-Actor-Name", "-")
	req.Header.Set("X-Doxland-Client-Ip", "-")
	req.Header.Set("X-Doxland-Signature", Sign(c.key, canonical))
	req.Header.Set("Accept", "application/json")
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if dl, ok := ctx.Deadline(); ok {
		req.Header.Set("X-Doxland-Deadline", strconv.FormatInt(dl.Add(-250*time.Millisecond).UnixMilli(), 10))
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return Response{}, ErrTransport
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, maxResponse+1))
	if err != nil {
		return Response{}, ErrTransport
	}
	if len(data) > maxResponse {
		return Response{}, ErrResponse
	}
	out := Response{Status: resp.StatusCode, Body: data}
	if ra, err := strconv.Atoi(resp.Header.Get("Retry-After")); err == nil && ra > 0 && ra <= 3600 {
		out.RetryAfter = time.Duration(ra) * time.Second
	}
	return out, nil
}
