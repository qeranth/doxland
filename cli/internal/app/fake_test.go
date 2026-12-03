package app

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/pow"
)

type revision struct {
	content string
	title   string
	syntax  string
	display string
	message string
	removed bool
}

type stored struct {
	body      api.CreatePaste
	id        string
	owned     bool
	consumed  bool
	views     int
	revisions []*revision
	kind      any
	lang      any
	stats     any
	pending   bool
	author    any
	rank      any
	photos    map[string]any
}

func (s *stored) current() *revision { return s.revisions[len(s.revisions)-1] }

type fake struct {
	t        *testing.T
	mu       sync.Mutex
	server   *httptest.Server
	pastes   map[string]*stored
	requests []*http.Request
	bodies   map[*http.Request][]byte
	next     int
	status   map[string]int
	powFails int
	expired  bool
	conflict bool
	wrongE2E bool
	me       map[string]any
	tiers    any
	owner    any
	forks    []string
	refusal  map[string]any
	photos   *photoFake
}

var createMembers = map[string]bool{
	"title": true, "content": true, "syntax": true, "expiry": true, "visibility": true, "burn_after_read": true,
	"password": true, "encrypted": true, "comments_enabled": true, "pow": true, "max_views": true, "fork_of": true,
	"display": true, "attachments": true, "manifest": true,
}

func newFake(t *testing.T) *fake {
	f := &fake{t: t, pastes: map[string]*stored{}, bodies: map[*http.Request][]byte{}, status: map[string]int{}}
	f.server = httptest.NewServer(http.HandlerFunc(f.handle))
	t.Cleanup(f.server.Close)
	return f
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, code string) {
	if status == 429 {
		w.Header().Set("Retry-After", "30")
	}
	writeJSON(w, status, map[string]any{"error": map[string]any{"code": code, "message": "The request failed."}})
}

func writeFields(w http.ResponseWriter, field, code string) {
	writeJSON(w, 422, map[string]any{"error": map[string]any{"code": "validation_failed", "message": "The request is invalid.", "fields": map[string][]string{field: {code}}}})
}

func e2eObject(content string) map[string]any {
	raw, err := e2e.Dearmor(content)
	if err != nil {
		return nil
	}
	env, err := e2e.ParsePaste(raw)
	if err != nil {
		return nil
	}
	return map[string]any{"v": 2, "id": e2e.EncodeID(env.ID()), "mode": env.Header.Mode.String()}
}

func (s *stored) intel() (any, any, any) {
	if s.body.Encrypted || s.pending {
		return nil, nil, nil
	}
	if s.kind != nil || s.lang != nil {
		return s.kind, s.lang, "ltr"
	}
	if s.current().display == "code" {
		return "code", "und", "ltr"
	}
	return "text", "en", "ltr"
}

func displayRule(display, syntax string, encrypted bool) (string, string) {
	switch {
	case !slices.Contains([]string{"auto", "text", "code"}, display):
		return "display", "unknown_display"
	case encrypted && display != "auto":
		return "display", "encrypted_requires_auto"
	case display != "code" && syntax != "auto" && syntax != "text":
		return "syntax", "conflicts_display"
	}
	return "", ""
}

func (f *fake) meta(s *stored) map[string]any {
	cur := s.current()
	kind, lang, dir := s.intel()
	m := map[string]any{
		"id": s.id, "title": cur.title, "author": s.author, "author_rank": s.rank, "syntax": cur.syntax, "visibility": s.body.Visibility,
		"display": cur.display, "kind": kind, "lang": lang, "dir": dir,
		"encrypted": s.body.Encrypted, "burn_after_read": s.body.BurnAfterRead, "has_password": false,
		"comments_enabled": s.body.CommentsEnabled, "size_bytes": len(cur.content), "line_count": 1, "views": 0, "comment_count": 0,
		"created_at": "2026-10-31T09:00:00Z", "expires_at": nil, "url": f.server.URL + "/p/" + s.id, "raw_url": f.server.URL + "/raw/" + s.id,
		"revision": len(s.revisions), "max_views": s.body.MaxViews, "consumed": s.consumed, "e2e": nil, "forked_from": nil,
		"reactions": map[string]int64{},
	}
	if !s.body.Encrypted && s.body.Visibility == "public" {
		m["reactions"] = map[string]int64{"heart": 2, "plus": 3, "nonsense": 9, "lol": 0}
	}
	if s.body.Encrypted {
		m["e2e"] = e2eObject(cur.content)
	}
	if s.body.ForkOf != nil {
		m["forked_from"] = map[string]any{"paste_id": s.body.ForkOf.PasteID, "revision": s.body.ForkOf.Revision}
	}
	if s.body.MaxViews != nil {
		m["views_left"] = *s.body.MaxViews - s.views
	}
	return m
}

func (f *fake) revisionJSON(s *stored, n int) map[string]any {
	rev := s.revisions[n-1]
	out := map[string]any{
		"paste_id": s.id, "revision": n, "current": n == len(s.revisions), "title": rev.title, "syntax": rev.syntax, "display": rev.display,
		"visibility": s.body.Visibility, "expires_at": nil, "size_bytes": len(rev.content), "line_count": strings.Count(rev.content, "\n"),
		"changes": []string{"content"}, "message": rev.message, "created_at": "2026-10-31T09:00:00Z", "superseded_at": nil, "removed": nil, "e2e": nil,
	}
	if n == 1 {
		out["changes"] = []string{"created"}
	}
	if rev.removed {
		out["removed"] = map[string]any{"at": "2026-10-31T10:00:00Z", "by": "owner"}
		out["title"], out["message"], out["size_bytes"], out["line_count"] = "", "", 0, 0
		return out
	}
	if s.body.Encrypted {
		object := e2eObject(rev.content)
		if f.wrongE2E && n == 1 {
			object["id"] = e2e.EncodeID(e2e.ID{1})
		}
		out["e2e"] = object
	}
	return out
}

func (f *fake) handle(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	f.mu.Lock()
	defer f.mu.Unlock()
	f.requests = append(f.requests, r)
	f.bodies[r] = body
	if f.photos != nil && f.photos.handle(w, r, body) {
		return
	}
	if status, ok := f.status[r.URL.Path]; ok {
		writeError(w, status, map[int]string{404: "not_found", 410: "gone", 429: "rate_limited", 500: "internal"}[status])
		return
	}
	if auth := r.Header.Get("Authorization"); auth != "" && auth != "Bearer "+testKey {
		writeError(w, 401, "unauthorized")
		return
	}
	path := r.URL.Path
	switch {
	case r.Method == http.MethodGet && path == "/api/v1/health":
		writeJSON(w, 200, map[string]any{"status": "ok"})
	case r.Method == http.MethodGet && path == "/api/v1/pow/challenge":
		if r.URL.Query().Get("scope") != "paste" {
			writeError(w, 422, "validation_failed")
			return
		}
		challenge := testChallenge
		if f.expired {
			challenge = fmt.Sprintf("v1.paste.16.%d.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg", time.Now().Add(-time.Minute).Unix())
		}
		writeJSON(w, 200, map[string]any{"challenge": challenge, "bits": 16, "expires_at": "2026-10-31T09:10:00Z"})
	case r.Method == http.MethodGet && path == "/api/v1/languages":
		writeJSON(w, 200, map[string]any{"languages": []map[string]string{{"id": "text", "name": "Plain text"}, {"id": "go", "name": "Go\x1b[31m"}}})
	case r.Method == http.MethodPost && path == "/api/v1/pastes":
		f.create(w, r, body)
	case r.Method == http.MethodGet && (path == "/api/v1/pastes" || path == "/api/v1/me/pastes"):
		if path == "/api/v1/me/pastes" && r.Header.Get("Authorization") == "" {
			writeError(w, 401, "unauthorized")
			return
		}
		kind := r.URL.Query().Get("kind")
		if r.URL.Query().Has("kind") && (path != "/api/v1/pastes" || !slices.Contains(api.Kinds, kind)) {
			writeError(w, 400, "bad_request")
			return
		}
		items := []map[string]any{}
		for _, s := range f.pastes {
			if pasteKind, _, _ := s.intel(); kind == "" || pasteKind == kind {
				items = append(items, f.meta(s))
			}
		}
		writeJSON(w, 200, map[string]any{"items": items, "next": "Q3Vyc29yQ3Vyc29yQ3Vyc29y"})
	case r.Method == http.MethodGet && path == "/api/v1/trending":
		f.trending(w)
	case r.Method == http.MethodGet && path == "/api/v1/me":
		if r.Header.Get("Authorization") == "" {
			writeError(w, 401, "unauthorized")
			return
		}
		writeJSON(w, 200, f.me)
	case r.Method == http.MethodGet && path == "/api/v1/ranks":
		writeJSON(w, 200, map[string]any{"tiers": f.tiers})
	case r.Method == http.MethodGet && path == "/api/v1/stats":
		writeJSON(w, 200, map[string]any{
			"days":     []map[string]any{{"day": "2026-10-30", "pastes": 4}, {"day": "2026-10-31", "pastes": 2}},
			"syntaxes": []map[string]any{{"id": "go", "name": "Go\x1b[2J", "pastes": 3}},
			"totals":   map[string]any{"active_pastes": 10, "public_pastes": 7, "pastes_last_24h": 2, "pastes_30d": 6, "collections": 1},
			"kinds": []map[string]any{{"kind": "text", "pastes": 5}, {"kind": "code", "pastes": 2}, {"kind": "person\x1b[2J", "pastes": 9},
				{"kind": "log", "pastes": -4}, {"kind": "art", "pastes": 0}},
			"kinds_pending": 3,
			"computed_at":   "2026-10-31T09:00:00Z",
		})
	case r.Method == http.MethodGet && strings.HasPrefix(path, "/api/v1/collections/"):
		f.collection(w, r, strings.TrimPrefix(path, "/api/v1/collections/"))
	case strings.HasPrefix(path, "/api/v1/pastes/"):
		f.paste(w, r, strings.TrimPrefix(path, "/api/v1/pastes/"), body)
	default:
		writeError(w, 404, "not_found")
	}
}

func (f *fake) create(w http.ResponseWriter, r *http.Request, body []byte) {
	if r.Header.Get("Content-Type") != "application/json" {
		writeError(w, 415, "unsupported_media_type")
		return
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(body, &raw); err != nil || len(raw) < 9 {
		writeError(w, 422, "validation_failed")
		return
	}
	for name := range raw {
		if !createMembers[name] {
			writeError(w, 422, "validation_failed")
			return
		}
	}
	var req api.CreatePaste
	if err := json.Unmarshal(body, &req); err != nil {
		writeError(w, 422, "validation_failed")
		return
	}
	if f.refusal != nil {
		writeJSON(w, 422, map[string]any{"error": f.refusal})
		return
	}
	anonymous := r.Header.Get("Authorization") == ""
	if anonymous && req.Pow != nil && !pow.Check(req.Pow.Challenge, req.Pow.Nonce, 16) {
		writeError(w, 422, "pow_invalid")
		return
	}
	if anonymous && req.Pow != nil && f.powFails > 0 {
		f.powFails--
		writeError(w, 422, "pow_invalid")
		return
	}
	if req.MaxViews != nil && (*req.MaxViews < 1 || *req.MaxViews > 1000 || req.BurnAfterRead) {
		writeFields(w, "max_views", "conflicts_burn")
		return
	}
	if password, ok := raw["password"]; ok && string(password) != "null" {
		writeFields(w, "password", "e2e_required")
		return
	}
	protected := req.Visibility != "public" || req.BurnAfterRead || req.MaxViews != nil
	switch {
	case protected && !req.Encrypted:
		writeFields(w, "content", "e2e_required")
		return
	case !protected && req.Encrypted:
		writeFields(w, "visibility", "e2e_not_public")
		return
	}
	if field, code := displayRule(req.Display, req.Syntax, req.Encrypted); code != "" {
		writeFields(w, field, code)
		return
	}
	if req.Encrypted {
		if code := f.checkSealed(req.Content, req.Title, req.Syntax, nil); code != "" {
			writeFields(w, "content", code)
			return
		}
	}
	if req.ForkOf != nil {
		source, ok := f.pastes[req.ForkOf.PasteID]
		if !ok || req.ForkOf.Revision < 1 || req.ForkOf.Revision > len(source.revisions) {
			writeError(w, 404, "not_found")
			return
		}
		if source.body.Encrypted && !req.Encrypted {
			writeFields(w, "encrypted", "fork_requires_encryption")
			return
		}
	}
	var photos map[string]any
	if len(req.Attachments) > 0 || req.Manifest != "" {
		if f.photos == nil || anonymous {
			writeFields(w, "attachments", "upload")
			return
		}
		var field, code string
		if photos, field, code = f.photos.bind(req); code != "" {
			writeFields(w, field, code)
			return
		}
	}
	f.next++
	id := fmt.Sprintf("Ab3dE5gH9j%02d", f.next)
	s := &stored{body: req, id: id, owned: !anonymous, photos: photos, revisions: []*revision{{content: req.Content, title: req.Title, syntax: req.Syntax, display: req.Display}}}
	f.pastes[id] = s
	var token any
	if anonymous {
		token = testToken
	}
	writeJSON(w, 201, map[string]any{"paste": f.meta(s), "delete_token": token})
}

func (f *fake) checkSealed(content, title, syntax string, previous *revision) string {
	if e2e.IsV1(content) {
		return "envelope_version"
	}
	raw, err := e2e.Dearmor(content)
	if err != nil {
		return "invalid_envelope"
	}
	env, err := e2e.ParsePaste(raw)
	if err != nil || title != "" || (syntax != "" && syntax != "text") {
		return "invalid_envelope"
	}
	if previous == nil {
		if env.Header.Revision != 0 {
			return "envelope_chain"
		}
		return ""
	}
	prevRaw, _ := e2e.Dearmor(previous.content)
	prev, err := e2e.ParsePaste(prevRaw)
	if err != nil || !env.Follows(prev) || env.Header.EnvelopeSalt == prev.Header.EnvelopeSalt {
		return "envelope_chain"
	}
	return ""
}

func (f *fake) readable(w http.ResponseWriter, s *stored) bool {
	switch {
	case s.body.BurnAfterRead:
		writeError(w, 409, "burn_confirmation_required")
	case s.body.MaxViews != nil:
		writeError(w, 409, "view_confirmation_required")
	default:
		return true
	}
	return false
}

func (f *fake) paste(w http.ResponseWriter, r *http.Request, rest string, body []byte) {
	parts := strings.Split(rest, "/")
	s, ok := f.pastes[parts[0]]
	if !ok || s.consumed {
		writeError(w, 404, "not_found")
		return
	}
	reply := func() {
		stats := s.stats
		if stats == nil && !s.body.Encrypted {
			content := s.current().content
			stats = map[string]any{"bytes": len(content), "chars": len([]rune(content)), "words": 1, "lines": 1, "cjk_chars": 0, "reading_seconds": 1}
		}
		out := map[string]any{"paste": f.meta(s), "content": s.current().content, "stats": stats}
		if s.photos != nil {
			out["photos"] = s.photos
		}
		writeJSON(w, 200, out)
	}
	action := strings.Join(parts[1:], "/")
	switch {
	case r.Method == http.MethodGet && action == "":
		if f.readable(w, s) {
			reply()
		}
	case r.Method == http.MethodPost && action == "consume":
		if !s.body.BurnAfterRead && s.body.MaxViews == nil {
			writeError(w, 409, "not_burn_after_read")
			return
		}
		s.views++
		reply()
		s.consumed = s.body.BurnAfterRead || s.views >= *s.body.MaxViews
	case r.Method == http.MethodDelete && action == "":
		if r.Header.Get("Authorization") == "" && r.Header.Get("X-Delete-Token") != testToken {
			writeError(w, 403, "delete_token_invalid")
			return
		}
		delete(f.pastes, parts[0])
		w.WriteHeader(204)
	case r.Method == http.MethodGet && action == "forks":
		items := []map[string]any{}
		for _, id := range f.forks {
			items = append(items, f.meta(f.pastes[id]))
		}
		writeJSON(w, 200, map[string]any{"items": items, "next": nil})
	case r.Method == http.MethodGet && action == "revisions":
		items := []map[string]any{}
		for n := len(s.revisions); n >= 1; n-- {
			items = append(items, f.revisionJSON(s, n))
		}
		writeJSON(w, 200, map[string]any{"paste": f.meta(s), "items": items})
	case r.Method == http.MethodPost && action == "revisions":
		f.edit(w, r, s, body)
	case len(parts) == 3 && parts[1] == "revisions" && r.Method == http.MethodGet:
		f.revisionContent(w, s, parts[2])
	case len(parts) == 4 && parts[1] == "revisions" && parts[3] == "remove" && r.Method == http.MethodPost:
		f.remove(w, r, s, parts[2])
	case len(parts) == 3 && parts[1] == "e2e" && r.Method == http.MethodGet:
		f.byEnvelope(w, s, parts[2])
	case len(parts) == 4 && parts[1] == "diff" && r.Method == http.MethodGet:
		f.diff(w, s, parts[2], parts[3])
	default:
		writeError(w, 405, "method_not_allowed")
	}
}

func (f *fake) number(s *stored, text string) (int, bool) {
	n, err := strconv.Atoi(text)
	return n, err == nil && n >= 1 && n <= len(s.revisions)
}

func (f *fake) revisionContent(w http.ResponseWriter, s *stored, text string) {
	n, ok := f.number(s, text)
	if !ok {
		writeError(w, 404, "not_found")
		return
	}
	if s.revisions[n-1].removed {
		writeError(w, 410, "gone")
		return
	}
	if !f.readable(w, s) {
		return
	}
	writeJSON(w, 200, map[string]any{"paste": f.meta(s), "revision": f.revisionJSON(s, n), "content": s.revisions[n-1].content})
}

func (f *fake) byEnvelope(w http.ResponseWriter, s *stored, id string) {
	for n, rev := range s.revisions {
		object := e2eObject(rev.content)
		if object == nil || object["id"] != id {
			continue
		}
		if rev.removed {
			writeError(w, 410, "gone")
			return
		}
		writeJSON(w, 200, map[string]any{"paste": f.meta(s), "revision": n + 1, "content": rev.content})
		return
	}
	writeError(w, 404, "not_found")
}

func (f *fake) edit(w http.ResponseWriter, r *http.Request, s *stored, body []byte) {
	if r.Header.Get("Authorization") == "" || !s.owned {
		writeError(w, 403, "forbidden")
		return
	}
	var req api.EditPaste
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&req); err != nil {
		writeError(w, 422, "validation_failed")
		return
	}
	if f.conflict || req.BaseRevision != len(s.revisions) {
		writeError(w, 409, "revision_conflict")
		return
	}
	cur := s.current()
	next := &revision{content: cur.content, title: cur.title, syntax: cur.syntax, display: cur.display}
	if req.Display != nil {
		next.display = *req.Display
	}
	if req.Syntax != nil {
		next.syntax = *req.Syntax
	}
	if field, code := displayRule(next.display, next.syntax, s.body.Encrypted); code != "" {
		writeFields(w, field, code)
		return
	}
	if s.body.Encrypted {
		if req.Message != nil || (req.Title != nil && *req.Title != "") || (req.Syntax != nil && *req.Syntax != "text") {
			writeFields(w, "message", "encrypted_message_sealed")
			return
		}
		if req.Content == nil {
			writeFields(w, "content", "required")
			return
		}
		if code := f.checkSealed(*req.Content, "", "", cur); code != "" {
			writeFields(w, "content", code)
			return
		}
	} else {
		if req.Title != nil {
			next.title = *req.Title
		}
		if req.Message != nil {
			next.message = *req.Message
		}
	}
	if req.Content != nil {
		next.content = *req.Content
	}
	if req.Visibility != nil {
		s.body.Visibility = *req.Visibility
	}
	if *next == *cur && req.Visibility == nil && req.Expiry == nil {
		writeError(w, 409, "no_change")
		return
	}
	s.revisions = append(s.revisions, next)
	writeJSON(w, 201, map[string]any{"paste": f.meta(s), "revision": f.revisionJSON(s, len(s.revisions)), "detection": nil})
}

func (f *fake) remove(w http.ResponseWriter, r *http.Request, s *stored, text string) {
	n, ok := f.number(s, text)
	if r.Header.Get("Authorization") == "" || !s.owned {
		writeError(w, 403, "forbidden")
		return
	}
	if !ok || n == len(s.revisions) || s.revisions[n-1].removed {
		writeError(w, 409, "invalid_transition")
		return
	}
	s.revisions[n-1].removed = true
	writeJSON(w, 200, map[string]any{"revision": f.revisionJSON(s, n)})
}

func (f *fake) diff(w http.ResponseWriter, s *stored, a, b string) {
	from, okA := f.number(s, a)
	to, okB := f.number(s, b)
	if !okA || !okB || from >= to {
		writeError(w, 404, "not_found")
		return
	}
	if s.body.Encrypted {
		writeError(w, 409, "not_diffable")
		return
	}
	lines := [][]any{}
	old := strings.Split(strings.TrimSuffix(s.revisions[from-1].content, "\n"), "\n")
	updated := strings.Split(strings.TrimSuffix(s.revisions[to-1].content, "\n"), "\n")
	for i, line := range old {
		lines = append(lines, []any{"del", i + 1, nil, [][]string{{"t", line}}, false})
	}
	for i, line := range updated {
		lines = append(lines, []any{"ins", nil, i + 1, [][]string{{"a", line}}, false})
	}
	writeJSON(w, 200, map[string]any{"paste": f.meta(s), "diff": map[string]any{
		"from": from, "to": to, "mode": "lines", "identical": false,
		"stats":     map[string]int{"added": len(updated), "removed": len(old), "unchanged": 0},
		"hunks":     []map[string]any{{"old_start": 1, "old_count": len(old), "new_start": 1, "new_count": len(updated), "lines": lines}},
		"truncated": false,
	}})
}

func (f *fake) trending(w http.ResponseWriter) {
	ids := make([]string, 0, len(f.pastes))
	for id := range f.pastes {
		ids = append(ids, id)
	}
	slices.Sort(ids)
	items := []map[string]any{}
	for rank, id := range ids {
		items = append(items, map[string]any{"rank": rank + 1, "score": 1.5, "uniques": 9 - rank, "paste": f.meta(f.pastes[id])})
	}
	writeJSON(w, 200, map[string]any{"computed_at": "2026-10-31T09:00:00Z", "items": items})
}

func (f *fake) collection(w http.ResponseWriter, r *http.Request, id string) {
	if !api.ValidID(id) {
		writeError(w, 404, "not_found")
		return
	}
	page := 1
	if raw := r.URL.Query().Get("page"); raw != "" {
		page, _ = strconv.Atoi(raw)
	}
	items := []map[string]any{}
	position := 1
	for _, s := range f.pastes {
		items = append(items, map[string]any{"position": position, "note": "see\x1b[31m this", "added_at": "2026-10-31T09:00:00Z", "paste": f.meta(s)})
		position++
	}
	items = append(items, map[string]any{"position": position, "note": "", "added_at": "2026-10-31T09:00:00Z", "paste": nil})
	writeJSON(w, 200, map[string]any{
		"collection": map[string]any{"id": id, "owner_name": "alice", "owner_rank": f.owner, "title": "nginx\x07 notes", "description": "", "visibility": "public",
			"status": "active", "items": len(items), "created_at": "2026-10-31T09:00:00Z", "updated_at": "2026-10-31T09:00:00Z", "status_changed_at": nil},
		"items": items, "page": page, "pages": 2,
	})
}

func (f *fake) last(path string) (*http.Request, []byte) {
	f.mu.Lock()
	defer f.mu.Unlock()
	for i := len(f.requests) - 1; i >= 0; i-- {
		if f.requests[i].URL.Path == path {
			return f.requests[i], f.bodies[f.requests[i]]
		}
	}
	return nil, nil
}

func (f *fake) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.requests)
}
