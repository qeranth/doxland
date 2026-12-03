package testkit

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/tgbot/internal/sign"
)

type Paste struct {
	ID            string
	Exists        bool
	Status        string
	Visibility    string
	Encrypted     bool
	HasPassword   bool
	BurnAfterRead bool
	MaxViews      *int64
	Purpose       *string
	CreatedAt     time.Time
	ExpiresAt     *time.Time
	Revision      int64
	Title         string
	Kind          *string
	Lang          *string
	Lines         int64
	Size          int64
	AuthorID      string
	AuthorName    string
	Rank          *string
	Banned        bool
	Restricted    bool
	NetworkTag    *string
	Verdict       string
	BlockingFlags []string
	OpenReports   int64
	SevereReports int64
	Suppressed    bool
}

type feedRow struct {
	Seq     int64
	PasteID *string
	UserID  *string
	Cause   string
	At      time.Time
}

type Core struct {
	Server *httptest.Server
	Key    []byte
	KeyID  string

	mu       sync.Mutex
	pastes   map[string]*Paste
	feed     []feedRow
	seq      int64
	pruned   int64
	down     bool
	calls    map[string]int
	now      func() time.Time
	badCalls int
	notes    []NoteRow
	noteSeq  int64
	Acked    int64
	Links    map[string]bool
	Unknown  map[string]bool
}

type NoteRow struct {
	Seq    int64
	UserID string
	Note   map[string]any
}

func (c *Core) Notify(userID string, note map[string]any) int64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.noteSeq++
	c.notes = append(c.notes, NoteRow{Seq: c.noteSeq, UserID: userID, Note: note})
	return c.noteSeq
}

func (c *Core) PendingNotes() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.notes)
}

func (c *Core) LinkState(userID string) (bool, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	v, ok := c.Links[userID]
	return v, ok
}

func (c *Core) serveNotify(w http.ResponseWriter, r *http.Request, body []byte) {
	switch {
	case r.Method == http.MethodGet && r.URL.Path == "/internal/v1/notify/telegram":
		c.calls["notify_feed"]++
		after, err1 := strconv.ParseInt(r.URL.Query().Get("after"), 10, 64)
		limit, err2 := strconv.Atoi(r.URL.Query().Get("limit"))
		if err1 != nil || err2 != nil || after < 0 || limit < 1 || limit > 200 {
			jsonReply(w, 400, map[string]any{"error": map[string]any{"code": "bad_request", "message": "bad"}})
			return
		}
		items := []any{}
		tail := after
		for _, n := range c.notes {
			if n.Seq > after && len(items) < limit {
				items = append(items, map[string]any{"seq": n.Seq, "user_id": n.UserID, "notification": n.Note})
			}
			tail = max(tail, n.Seq)
		}
		jsonReply(w, 200, map[string]any{"items": items, "tail": tail})
	case r.Method == http.MethodPost && r.URL.Path == "/internal/v1/notify/telegram/ack":
		c.calls["notify_ack"]++
		var req struct {
			Through int64 `json:"through"`
		}
		if json.Unmarshal(body, &req) != nil || req.Through < 1 {
			jsonReply(w, 422, map[string]any{"error": map[string]any{"code": "validation_failed", "message": "bad"}})
			return
		}
		kept := c.notes[:0]
		for _, n := range c.notes {
			if n.Seq > req.Through {
				kept = append(kept, n)
			}
		}
		c.notes = kept
		c.Acked = max(c.Acked, req.Through)
		w.WriteHeader(http.StatusNoContent)
	case r.Method == http.MethodPost && r.URL.Path == "/internal/v1/notify/links":
		c.calls["notify_links"]++
		var req struct {
			UserID string `json:"user_id"`
			Linked *bool  `json:"linked"`
		}
		if json.Unmarshal(body, &req) != nil || req.Linked == nil || req.UserID == "" {
			jsonReply(w, 422, map[string]any{"error": map[string]any{"code": "validation_failed", "message": "bad"}})
			return
		}
		if c.Unknown[req.UserID] {
			jsonReply(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "none"}})
			return
		}
		if c.Links == nil {
			c.Links = map[string]bool{}
		}
		c.Links[req.UserID] = *req.Linked
		w.WriteHeader(http.StatusNoContent)
	default:
		jsonReply(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "none"}})
	}
}

func NewCore(t testing.TB, now func() time.Time) *Core {
	c := &Core{Key: []byte("core-test-key-0123456789abcdef01"), KeyID: "tgbot-1", pastes: map[string]*Paste{}, calls: map[string]int{}, now: now}
	c.Server = httptest.NewServer(http.HandlerFunc(c.serve))
	t.Cleanup(c.Server.Close)
	return c
}

func (c *Core) URL() *url.URL {
	u, _ := url.Parse(c.Server.URL)
	return u
}

func (c *Core) Put(p *Paste) {
	c.mu.Lock()
	defer c.mu.Unlock()
	cp := *p
	if cp.Status == "" {
		cp.Status = "active"
	}
	if cp.Visibility == "" {
		cp.Visibility = "public"
	}
	if cp.Verdict == "" {
		cp.Verdict = "pending"
	}
	if cp.Revision == 0 {
		cp.Revision = 1
	}
	cp.Exists = true
	c.pastes[p.ID] = &cp
}

func (c *Core) Update(id string, f func(*Paste)) {
	c.mu.Lock()
	defer c.mu.Unlock()
	f(c.pastes[id])
}

func (c *Core) Feed(pasteID, userID, cause string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.seq++
	r := feedRow{Seq: c.seq, Cause: cause, At: c.now()}
	if pasteID != "" {
		r.PasteID = &pasteID
	}
	if userID != "" {
		r.UserID = &userID
	}
	c.feed = append(c.feed, r)
}

func (c *Core) Prune(through int64) {
	c.mu.Lock()
	defer c.mu.Unlock()
	kept := c.feed[:0]
	for _, r := range c.feed {
		if r.Seq > through {
			kept = append(kept, r)
		}
	}
	c.feed = kept
	c.pruned = max(c.pruned, through)
}

func (c *Core) SetDown(down bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.down = down
}

func (c *Core) Calls(route string) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.calls[route]
}

func (c *Core) BadCalls() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.badCalls
}

func VerifySigned(r *http.Request, body []byte, prefix, keyID string, key []byte, actor string) bool {
	q, err := sign.CanonicalQuery(r.URL.RawQuery)
	if err != nil {
		return false
	}
	h := r.Header
	if h.Get(sign.HeaderKeyID) != keyID || h.Get(sign.HeaderActor) != actor || h.Get(sign.HeaderActorName) != "-" ||
		h.Get(sign.HeaderClientIP) != "-" {
		return false
	}
	f := sign.Fields{Prefix: prefix, Method: r.Method, Path: r.URL.EscapedPath(), Query: q, Timestamp: h.Get(sign.HeaderTimestamp),
		Nonce: h.Get(sign.HeaderNonce), KeyID: keyID, Actor: actor, ActorName: "-", ClientIP: "-", BodyHash: sign.BodyHash(body)}
	return sign.Equal(key, f.Canonical(), h.Get(sign.HeaderSignature))
}

func jsonReply(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func ts(t time.Time) string {
	return t.UTC().Format(time.RFC3339)
}

func (c *Core) serve(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	c.mu.Lock()
	defer c.mu.Unlock()
	actor := "service:announcer"
	notify := strings.HasPrefix(r.URL.Path, "/internal/v1/notify/")
	if notify {
		actor = "service:notifier"
	}
	if !VerifySigned(r, body, sign.PrefixCore, c.KeyID, c.Key, actor) {
		c.badCalls++
		jsonReply(w, 401, map[string]any{"error": map[string]any{"code": "unauthorized", "message": "Request signature is invalid."}})
		return
	}
	if c.down {
		jsonReply(w, 503, map[string]any{"error": map[string]any{"code": "service_unavailable", "message": "down", "retry_after": 5}})
		return
	}
	if notify {
		c.serveNotify(w, r, body)
		return
	}
	switch {
	case r.Method == http.MethodGet && r.URL.Path == "/internal/v1/channel/feed":
		c.calls["feed"]++
		after, _ := strconv.ParseInt(r.URL.Query().Get("after"), 10, 64)
		limit, _ := strconv.Atoi(r.URL.Query().Get("limit"))
		items := []any{}
		tail := max(after, c.pruned)
		for _, row := range c.feed {
			if row.Seq > after && len(items) < limit {
				items = append(items, map[string]any{"seq": row.Seq, "paste_id": row.PasteID, "user_id": row.UserID, "cause": row.Cause,
					"at": ts(row.At)})
				tail = row.Seq
			}
		}
		jsonReply(w, 200, map[string]any{"items": items, "tail": tail, "gap": after < c.pruned})
	case r.Method == http.MethodPost && r.URL.Path == "/internal/v1/channel/facts":
		c.calls["facts"]++
		var req struct {
			PasteIDs []string `json:"paste_ids"`
		}
		if json.Unmarshal(body, &req) != nil || len(req.PasteIDs) == 0 || len(req.PasteIDs) > 100 {
			jsonReply(w, 422, map[string]any{"error": map[string]any{"code": "validation_failed", "message": "bad"}})
			return
		}
		items := make([]any, 0, len(req.PasteIDs))
		for _, id := range req.PasteIDs {
			items = append(items, c.facts(id))
		}
		jsonReply(w, 200, map[string]any{"items": items})
	case r.Method == http.MethodGet && r.URL.Path == "/internal/v1/channel/recent":
		c.calls["recent"]++
		since, err := time.Parse(time.RFC3339, r.URL.Query().Get("since"))
		if err != nil {
			jsonReply(w, 400, map[string]any{"error": map[string]any{"code": "bad_request", "message": "bad"}})
			return
		}
		ids := make([]string, 0)
		for id, p := range c.pastes {
			if p.Exists && p.Status == "active" && p.Visibility == "public" && !p.CreatedAt.Before(since) {
				ids = append(ids, id)
			}
		}
		slices.Sort(ids)
		items := []any{}
		for _, id := range ids {
			items = append(items, map[string]any{"paste_id": id, "created_at": ts(c.pastes[id].CreatedAt)})
		}
		jsonReply(w, 200, map[string]any{"items": items, "next": nil})
	default:
		jsonReply(w, 404, map[string]any{"error": map[string]any{"code": "not_found", "message": "none"}})
	}
}

func (c *Core) facts(id string) map[string]any {
	p, ok := c.pastes[id]
	if !ok || !p.Exists {
		return map[string]any{"paste_id": id, "exists": false, "status": nil, "visibility": nil, "encrypted": nil, "has_password": nil,
			"burn_after_read": nil, "max_views": nil, "purpose": nil, "created_at": nil, "expires_at": nil, "revision": nil, "title": nil,
			"kind": nil, "lang": nil, "line_count": nil, "size_bytes": nil, "author": nil, "network_tag": nil, "verdict": nil,
			"blocking_flags": nil, "open_reports": nil, "severe_reports": nil, "suppressed": nil}
	}
	gone := p.Status == "deleted"
	protected := p.Encrypted || p.HasPassword || p.BurnAfterRead || p.MaxViews != nil || p.Purpose != nil
	shown := !gone && p.Visibility == "public" && !protected
	out := map[string]any{"paste_id": id, "exists": true, "status": p.Status, "visibility": p.Visibility, "encrypted": p.Encrypted,
		"has_password": p.HasPassword, "burn_after_read": p.BurnAfterRead, "max_views": p.MaxViews, "purpose": p.Purpose,
		"created_at": ts(p.CreatedAt), "expires_at": nil, "revision": p.Revision, "title": "", "kind": nil, "lang": nil,
		"line_count": nil, "size_bytes": nil, "author": nil, "network_tag": p.NetworkTag, "verdict": p.Verdict,
		"blocking_flags": p.BlockingFlags, "open_reports": p.OpenReports, "severe_reports": p.SevereReports, "suppressed": p.Suppressed}
	if p.BlockingFlags == nil {
		out["blocking_flags"] = []string{}
	}
	if len(p.BlockingFlags) > 0 {
		out["verdict"] = "flagged"
	}
	if p.ExpiresAt != nil {
		out["expires_at"] = ts(*p.ExpiresAt)
	}
	if shown {
		out["title"], out["kind"], out["lang"], out["line_count"], out["size_bytes"] = p.Title, p.Kind, p.Lang, p.Lines, p.Size
	}
	if p.AuthorID != "" && !gone {
		out["author"] = map[string]any{"user_id": p.AuthorID, "username": p.AuthorName, "rank": p.Rank, "banned": p.Banned,
			"restricted": p.Restricted}
	}
	return out
}

func Str(s string) *string {
	return &s
}

func ID(n int) string {
	s := strconv.Itoa(n)
	return strings.Repeat("A", 12-len(s)) + s
}
