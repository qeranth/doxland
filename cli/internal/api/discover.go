package api

import (
	"context"
	"errors"
	"net/http"
	"net/url"
	"strconv"
)

const (
	MaxCollectionPage = 10
	MaxTrending       = 100
)

var ErrInvalidPage = errors.New("a page number is 1 to 10")

type Collection struct {
	ID              string  `json:"id"`
	OwnerName       string  `json:"owner_name"`
	OwnerRank       Rank    `json:"owner_rank"`
	Title           string  `json:"title"`
	Description     string  `json:"description"`
	Visibility      string  `json:"visibility"`
	Status          string  `json:"status"`
	Items           int     `json:"items"`
	CreatedAt       string  `json:"created_at"`
	UpdatedAt       string  `json:"updated_at"`
	StatusChangedAt *string `json:"status_changed_at"`
}

type CollectionItem struct {
	Position int    `json:"position"`
	Note     string `json:"note"`
	AddedAt  string `json:"added_at"`
	Paste    *Paste `json:"paste"`
}

type CollectionPage struct {
	Collection Collection       `json:"collection"`
	Items      []CollectionItem `json:"items"`
	Page       int              `json:"page"`
	Pages      int              `json:"pages"`
}

type TrendingItem struct {
	Rank    int     `json:"rank"`
	Score   float64 `json:"score"`
	Uniques int     `json:"uniques"`
	Paste   Paste   `json:"paste"`
}

type Trending struct {
	ComputedAt *string        `json:"computed_at"`
	Items      []TrendingItem `json:"items"`
}

type DayCount struct {
	Day    string `json:"day"`
	Pastes int64  `json:"pastes"`
}

type SyntaxCount struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Pastes int64  `json:"pastes"`
}

type PublicStats struct {
	Days     []DayCount    `json:"days"`
	Syntaxes []SyntaxCount `json:"syntaxes"`
	Totals   struct {
		ActivePastes  int64 `json:"active_pastes"`
		PublicPastes  int64 `json:"public_pastes"`
		PastesLast24h int64 `json:"pastes_last_24h"`
		Pastes30d     int64 `json:"pastes_30d"`
		Collections   int64 `json:"collections"`
	} `json:"totals"`
	Kinds        []KindCount `json:"kinds"`
	KindsPending int64       `json:"kinds_pending"`
	ComputedAt   string      `json:"computed_at"`
}

func (c *Client) Collection(ctx context.Context, id string, page int) (CollectionPage, error) {
	if !ValidID(id) {
		return CollectionPage{}, ErrInvalidID
	}
	if page < 1 || page > MaxCollectionPage {
		return CollectionPage{}, ErrInvalidPage
	}
	q := url.Values{}
	if page > 1 {
		q.Set("page", strconv.Itoa(page))
	}
	var out CollectionPage
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/collections/" + id, query: q, retry: retrySafe}, &out)
	if err == nil && (out.Page != page || out.Pages < 1 || out.Pages > MaxCollectionPage) {
		return out, errors.New("the server answered with another collection page")
	}
	return out, err
}

func (c *Client) Trending(ctx context.Context, limit int) (Trending, error) {
	if limit < 1 || limit > MaxTrending {
		return Trending{}, errors.New("the trending limit is 1 to 100")
	}
	var out Trending
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/trending", query: url.Values{"limit": {strconv.Itoa(limit)}}, retry: retrySafe}, &out)
	if err == nil && len(out.Items) > limit {
		out.Items = out.Items[:limit]
	}
	return out, err
}

func (c *Client) Stats(ctx context.Context) (PublicStats, error) {
	var out PublicStats
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/stats", retry: retrySafe}, &out)
	out.Kinds = kindCounts(out.Kinds)
	out.KindsPending = max(out.KindsPending, 0)
	return out, err
}

func kindCounts(in []KindCount) []KindCount {
	out := make([]KindCount, 0, len(Kinds))
	for _, kind := range Kinds {
		for _, count := range in {
			if string(count.Kind) == kind && count.Pastes >= 0 {
				out = append(out, count)
				break
			}
		}
	}
	return out
}
