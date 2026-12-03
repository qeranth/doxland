package tgclient

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"

	"doxland/pay/internal/jsonx"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/sign"
)

var (
	linkRe        = regexp.MustCompile(`^https://t\.me/(\$|invoice/)[A-Za-z0-9_-]{1,128}$`)
	ErrDisabled   = errors.New("tgclient: stars disabled at tgbot")
	ErrUnexpected = errors.New("tgclient: unexpected response")
)

type Client struct {
	C *sign.Client
}

func (c Client) InvoiceLink(ctx context.Context, req payments.StarsLinkRequest) (string, error) {
	body, err := json.Marshal(req)
	if err != nil {
		return "", err
	}
	resp, err := c.C.Do(ctx, http.MethodPost, "/internal/v1/stars/invoice-links", "", body)
	if err != nil {
		return "", err
	}
	switch resp.Status {
	case http.StatusOK:
	case http.StatusConflict:
		return "", ErrDisabled
	default:
		return "", ErrUnexpected
	}
	var out struct {
		Link string `json:"link"`
	}
	if err := jsonx.Decode(resp.Body, jsonx.Request, &out); err != nil || !linkRe.MatchString(out.Link) {
		return "", ErrUnexpected
	}
	return out.Link, nil
}
