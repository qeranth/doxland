package httpapi

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/audit"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/jsonx"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/ratelimit"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/widget"
)

const (
	pageMax       = 100
	tokensPerHour = 10
	timeLayout    = "2006-01-02T15:04:05Z"
	auditLayout   = "2006-01-02T15:04:05.000000Z"
)

type StatusFunc func(ctx context.Context) (map[string]any, error)

type Routes struct {
	Links           *links.Service
	Widget          *widget.Service
	Stars           *stars.Service
	Catalog         *i18n.Catalog
	CursorKey       []byte
	ChannelUsername func() string
	Status          StatusFunc
	Wake            func()
	Keys            *keystore.Store

	tokens *ratelimit.GCRA
}

func New(s *Server, r *Routes) *Server {
	s.slots = make(chan struct{}, maxInFlight)
	r.tokens = ratelimit.NewGCRA(tokensPerHour, time.Hour, tokensPerHour)
	uuid := `([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})`
	s.add("POST", "/links/tokens", "links_tokens", accessUser, false, r.issueToken(s))
	s.add("GET", "/links/"+uuid, "links_get", accessUser, false, r.getLink(s))
	s.add("POST", "/links/"+uuid+"/unlink", "links_unlink", accessUser, true, r.unlink(s))
	s.add("POST", "/links/"+uuid+"/visibility", "links_visibility", accessUser, true, r.visibility(s))
	s.add("POST", "/links/widget", "links_widget", accessUser, true, r.widget(s))
	s.add("POST", "/stars/invoice-links", "stars_invoice_links", accessPay, true, r.invoiceLink(s))
	s.add("POST", "/stars/refunds", "stars_refunds", accessPay, true, r.refund(s))
	s.add("POST", "/notify", "notify", accessPay, true, r.notify(s))
	s.add("GET", "/channel/announcements", "channel_announcements", accessStaff, false, r.announcements(s))
	s.add("GET", "/channel/announcements/([0-9A-Za-z]{12})", "channel_announcement", accessStaff, false, r.announcement(s))
	s.add("GET", "/status", "status", accessStaff, false, r.status())
	s.add("POST", "/users/"+uuid+"/erase", "users_erase", accessUser, false, r.erase())
	s.add("GET", "/audit", "audit", accessAdmin, false, r.auditList(s))
	s.add("POST", "/audit/verify", "audit_verify", accessAdmin, false, r.auditVerify(s))
	return s
}

func actorOf(p Principal) audit.Actor {
	t := audit.ActorUser
	if p.Admin() {
		t = audit.ActorAdmin
	}
	return audit.Actor{Type: t, ID: p.UserID, Name: p.Username}
}

func rfc3339(t time.Time) string {
	return t.UTC().Format(timeLayout)
}

func optTime(t *time.Time) any {
	if t == nil {
		return nil
	}
	return rfc3339(*t)
}

func secondsLeft(until, now time.Time) int64 {
	return max(0, int64(until.Sub(now).Seconds()))
}

func (r *Routes) linkObject(ctx context.Context, s *Server, l *links.Link, userID string) (map[string]any, error) {
	if l == nil {
		out := map[string]any{"linked": false, "username": nil, "handle_shown": false, "hidden": false, "method": nil, "linked_at": nil,
			"pending": nil}
		pending, err := r.Links.Pending(ctx, userID)
		if err != nil {
			return nil, err
		}
		if pending != nil {
			out["pending"] = map[string]any{"expires_at": rfc3339(*pending), "seconds_left": secondsLeft(*pending, s.Now())}
		}
		return out, nil
	}
	var username any
	if l.TgUsername != nil {
		username = *l.TgUsername
	}
	return map[string]any{
		"linked":       true,
		"username":     username,
		"handle_shown": !l.Hidden && !l.BlockedBot && l.TgUsername != nil,
		"hidden":       l.Hidden,
		"method":       l.Method,
		"linked_at":    rfc3339(l.LinkedAt),
		"pending":      nil,
	}, nil
}

func (r *Routes) issueToken(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		p := req.Principal
		existing, err := r.Links.ByUser(ctx, s.Pool, p.UserID)
		if err != nil {
			return 0, nil, err
		}
		if existing != nil {
			return 0, nil, fail(409, "already_linked", "The account is already linked.")
		}
		if ok, wait := r.tokens.Allow(p.UserID, s.Now()); !ok {
			return 0, nil, &apiError{Status: 429, Code: "rate_limited", Message: "Too many requests.", RetryAfter: max(1, int(wait.Seconds())+1)}
		}
		tok, err := r.Links.IssueToken(ctx, p.UserID, p.Username, actorOf(p))
		if errors.Is(err, links.ErrAlreadyLinked) {
			return 0, nil, fail(409, "already_linked", "The account is already linked.")
		}
		if err != nil {
			return 0, nil, err
		}
		s.Metrics.Inc("doxland_tg_links_total", "token")
		return 201, map[string]any{"deep_link": tok.DeepLink, "expires_at": rfc3339(tok.ExpiresAt),
			"seconds_left": secondsLeft(tok.ExpiresAt, s.Now())}, nil
	}
}

func (r *Routes) getLink(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		id := req.Params[0]
		if id != req.Principal.UserID && !req.Principal.Staff() {
			return 0, nil, errNotFound
		}
		l, err := r.Links.ByUser(ctx, s.Pool, id)
		if err != nil {
			return 0, nil, err
		}
		obj, err := r.linkObject(ctx, s, l, id)
		return 200, obj, err
	}
}

var bidiControls = []rune{0x061C, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068, 0x2069}

func Reason(raw string) (string, string) {
	if strings.ContainsRune(raw, 0) {
		return "", "contains_nul"
	}
	if !utf8.ValidString(raw) {
		return "", "invalid"
	}
	v := strings.TrimSpace(raw)
	for _, c := range v {
		if c < 0x20 || c >= 0x7f && c <= 0x9f {
			return "", "invalid"
		}
		for _, b := range bidiControls {
			if c == b {
				return "", "invalid"
			}
		}
	}
	n := utf8.RuneCountInString(v)
	if n == 0 {
		return "", "required"
	}
	if n > 500 {
		return "", "too_long"
	}
	return v, ""
}

func (r *Routes) unlink(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		var body struct {
			Reason *string `json:"reason"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, err
		}
		id := req.Params[0]
		p := req.Principal
		self := id == p.UserID
		if !self && !p.Admin() {
			return 0, nil, errNotFound
		}
		reason := ""
		if body.Reason != nil {
			v, code := Reason(*body.Reason)
			if code != "" {
				return 0, nil, validation(map[string][]string{"reason": {code}})
			}
			reason = v
		}
		if !self && reason == "" {
			return 0, nil, validation(map[string][]string{"reason": {"required"}})
		}
		_, err := r.Links.Unlink(ctx, id, actorOf(p), reason)
		if errors.Is(err, links.ErrNotLinked) {
			return 0, nil, fail(404, "not_linked", "The account is not linked.")
		}
		if err != nil {
			return 0, nil, err
		}
		s.Metrics.Inc("doxland_tg_links_total", "remove")
		return 204, nil, nil
	}
}

func (r *Routes) visibility(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		var body struct {
			Hidden bool `json:"hidden"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, err
		}
		id := req.Params[0]
		if id != req.Principal.UserID {
			return 0, nil, errNotFound
		}
		l, err := r.Links.SetHidden(ctx, id, body.Hidden, actorOf(req.Principal))
		if errors.Is(err, links.ErrNotLinked) {
			return 0, nil, fail(404, "not_linked", "The account is not linked.")
		}
		if err != nil {
			return 0, nil, err
		}
		event := "show"
		if body.Hidden {
			event = "hide"
		}
		s.Metrics.Inc("doxland_tg_links_total", event)
		obj, err := r.linkObject(ctx, s, l, id)
		return 200, obj, err
	}
}

func (r *Routes) widget(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		if !r.Widget.Enabled {
			return 0, nil, errNotFound
		}
		var body struct {
			Fields map[string]string `json:"fields"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, fail(422, "widget_invalid", "The login data is invalid.")
		}
		p := req.Principal
		l, err := r.Widget.Link(ctx, p.UserID, p.Username, body.Fields, actorOf(p))
		switch {
		case errors.Is(err, widget.ErrInvalid):
			s.Metrics.Inc("doxland_tg_links_total", "invalid")
			return 0, nil, fail(422, "widget_invalid", "The login data is invalid.")
		case errors.Is(err, widget.ErrAlreadyLinked):
			return 0, nil, fail(409, "already_linked", "The account is already linked.")
		case errors.Is(err, widget.ErrTelegramTaken):
			return 0, nil, fail(409, "telegram_taken", "The Telegram account is linked to another account.")
		case err != nil:
			return 0, nil, err
		}
		s.Metrics.Inc("doxland_tg_links_total", "widget")
		obj, err := r.linkObject(ctx, s, l, p.UserID)
		return 200, obj, err
	}
}

func decode(body []byte, v any) error {
	err := jsonx.DecodeStrict(body, v)
	if err == nil {
		return nil
	}
	var fe *jsonx.FieldError
	switch {
	case errors.As(err, &fe):
		return validation(fe.Fields)
	case errors.Is(err, jsonx.ErrSyntax), errors.Is(err, jsonx.ErrNotObject):
		return errInvalidJSON
	}
	return errBadRequest
}

func (r *Routes) invoiceLink(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		var body struct {
			OrderID   string `json:"order_id"`
			UserID    string `json:"user_id"`
			Username  string `json:"username"`
			Product   string `json:"product"`
			RankTo    string `json:"rank_to"`
			Stars     int64  `json:"stars"`
			ExpiresAt string `json:"expires_at"`
			Locale    string `json:"locale"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, err
		}
		expires, err := time.Parse(time.RFC3339, body.ExpiresAt)
		if err != nil {
			return 0, nil, validation(map[string][]string{"expires_at": {"invalid"}})
		}
		link, err := r.Stars.CreateLink(ctx, stars.LinkRequest{OrderID: body.OrderID, UserID: body.UserID, Username: body.Username,
			Product: body.Product, RankTo: body.RankTo, Stars: body.Stars, ExpiresAt: expires.UTC(), Locale: body.Locale})
		switch {
		case errors.Is(err, stars.ErrInvalid):
			return 0, nil, validation(map[string][]string{"unknown": {"invalid"}})
		case errors.Is(err, stars.ErrDisabled):
			return 0, nil, fail(409, "stars_disabled", "Stars payments are switched off.")
		case errors.Is(err, stars.ErrConflict):
			return 0, nil, fail(409, "duplicate", "Another invoice link exists for this order.")
		case errors.Is(err, stars.ErrUnavailable):
			return 0, nil, errUnavailable
		case err != nil:
			return 0, nil, err
		}
		return 200, map[string]any{"link": link}, nil
	}
}

func (r *Routes) refund(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		var body struct {
			RefundID  string `json:"refund_id"`
			ChargeID  string `json:"charge_id"`
			PayerTgID int64  `json:"payer_tg_id"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, err
		}
		err := r.Stars.QueueRefund(ctx, stars.RefundRequest{RefundID: body.RefundID, ChargeID: body.ChargeID, PayerTgID: body.PayerTgID})
		if errors.Is(err, stars.ErrInvalid) {
			return 0, nil, validation(map[string][]string{"unknown": {"invalid"}})
		}
		if err != nil {
			return 0, nil, err
		}
		return 202, nil, nil
	}
}

func (r *Routes) notify(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		var body struct {
			UserID   string `json:"user_id"`
			Template string `json:"template"`
			Rank     string `json:"rank"`
			Version  int64  `json:"version"`
		}
		if err := decode(req.Body, &body); err != nil {
			return 0, nil, err
		}
		fields := map[string][]string{}
		if !uuidPattern.MatchString(body.UserID) {
			fields["user_id"] = []string{"invalid"}
		}
		if body.Template != "rank_active" && body.Template != "rank_removed" {
			fields["template"] = []string{"invalid"}
		}
		if body.Rank != "rich" && body.Rank != "elite" {
			fields["rank"] = []string{"invalid"}
		}
		if body.Version < 1 || body.Version > 1<<62 {
			fields["version"] = []string{"invalid"}
		}
		if len(fields) > 0 {
			return 0, nil, validation(fields)
		}
		l, err := r.Links.ByUser(ctx, s.Pool, body.UserID)
		if err != nil {
			return 0, nil, err
		}
		if l == nil || l.BlockedBot {
			return 202, nil, nil
		}
		o, c := "", ""
		if l.Locale != nil {
			o = *l.Locale
		}
		if l.LanguageCode != nil {
			c = *l.LanguageCode
		}
		text := r.Catalog.T(i18n.Locale(o, c), "bot.notify."+body.Template, map[string]string{"rank": body.Rank})
		idem := "dm:" + body.Template + ":" + body.UserID + ":" + strconv.FormatInt(body.Version, 10)
		err = db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
			_, err := ops.QueueDM(ctx, tx, r.Keys, l.TgUserID, idem, ops.Message(l.TgUserID, text, nil), s.Now().UTC())
			return err
		})
		if err != nil {
			return 0, nil, err
		}
		r.Wake()
		return 202, nil, nil
	}
}

func (r *Routes) erase() handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		id := req.Params[0]
		p := req.Principal
		if id != p.UserID && !p.Admin() {
			return 0, nil, errNotFound
		}
		if err := r.Links.Erase(ctx, id, actorOf(p)); err != nil {
			return 0, nil, err
		}
		return 204, nil, nil
	}
}

func limitParam(req *Request) (int, error) {
	q := req.URL.Query()
	raw := q.Get("limit")
	if raw == "" {
		return 50, nil
	}
	n, err := strconv.Atoi(raw)
	if err != nil || n < 1 || n > pageMax || strconv.Itoa(n) != raw {
		return 0, validation(map[string][]string{"limit": {"invalid"}})
	}
	return n, nil
}

var announcementStates = []string{"tracking", "queued", "live", "retracting", "retracted", "skipped", "dropped"}

type cursor struct {
	At time.Time
	ID string
}

func (r *Routes) encodeCursor(purpose string, c cursor) string {
	b := []byte{0x01}
	b = binary.BigEndian.AppendUint64(b, uint64(c.At.UnixMicro()))
	b = append(b, byte(len(c.ID)))
	b = append(b, c.ID...)
	m := hmac.New(sha256.New, r.CursorKey)
	m.Write([]byte(purpose))
	m.Write([]byte{0})
	m.Write(b)
	b = append(b, m.Sum(nil)[:16]...)
	return base64.RawURLEncoding.EncodeToString(b)
}

var errCursor = fail(400, "invalid_cursor", "The cursor is invalid.")

func (r *Routes) decodeCursor(purpose, raw string) (cursor, error) {
	if len(raw) < 16 || len(raw) > 200 {
		return cursor{}, errCursor
	}
	b, err := base64.RawURLEncoding.DecodeString(raw)
	if err != nil || len(b) < 1+8+1+16 || base64.RawURLEncoding.EncodeToString(b) != raw {
		return cursor{}, errCursor
	}
	body, tag := b[:len(b)-16], b[len(b)-16:]
	m := hmac.New(sha256.New, r.CursorKey)
	m.Write([]byte(purpose))
	m.Write([]byte{0})
	m.Write(body)
	if !hmac.Equal(tag, m.Sum(nil)[:16]) || body[0] != 0x01 {
		return cursor{}, errCursor
	}
	n := int(body[9])
	if len(body) != 10+n {
		return cursor{}, errCursor
	}
	return cursor{At: time.UnixMicro(int64(binary.BigEndian.Uint64(body[1:9]))).UTC(), ID: string(body[10:])}, nil
}

func (r *Routes) announcements(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		q := req.URL.Query()
		limit, err := limitParam(req)
		if err != nil {
			return 0, nil, err
		}
		state := q.Get("state")
		purpose := "announcements:any"
		if state != "" {
			ok := false
			for _, st := range announcementStates {
				ok = ok || st == state
			}
			if !ok {
				return 0, nil, validation(map[string][]string{"state": {"invalid"}})
			}
			purpose = "announcements:" + state
		}
		after := cursor{At: time.Date(9999, 1, 1, 0, 0, 0, 0, time.UTC), ID: "~"}
		if raw := q.Get("after"); raw != "" {
			if after, err = r.decodeCursor(purpose, raw); err != nil {
				return 0, nil, err
			}
		}
		rows, err := s.Pool.Query(ctx, announcementSelect+`
WHERE ($1 = '' OR a.state = $1) AND (a.updated_at, a.paste_id) < ($2, $3)
ORDER BY a.updated_at DESC, a.paste_id DESC LIMIT $4`, state, after.At, after.ID, limit+1)
		if err != nil {
			return 0, nil, err
		}
		list, err := pgx.CollectRows(rows, scanAnnouncement)
		if err != nil {
			return 0, nil, err
		}
		var next any
		if len(list) > limit {
			list = list[:limit]
			last := list[len(list)-1]
			next = r.encodeCursor(purpose, cursor{At: last.UpdatedAt, ID: last.PasteID})
		}
		channel := r.ChannelUsername()
		items := make([]any, 0, len(list))
		for _, e := range list {
			items = append(items, e.object(channel))
		}
		return 200, map[string]any{"items": items, "next": next}, nil
	}
}

func (r *Routes) announcement(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		rows, err := s.Pool.Query(ctx, announcementSelect+` WHERE a.paste_id = $1`, req.Params[0])
		if err != nil {
			return 0, nil, db.Op("httpapi: read an announcement", err)
		}
		e, err := pgx.CollectExactlyOneRow(rows, scanAnnouncement)
		if errors.Is(err, pgx.ErrNoRows) {
			return 0, nil, errNotFound
		}
		if err != nil {
			return 0, nil, db.Op("httpapi: read an announcement", err)
		}
		return 200, e.object(r.ChannelUsername()), nil
	}
}

const announcementSelect = `SELECT a.paste_id, a.state, a.reason, a.author_user_id::text, a.counted_at, a.posted_at, m.tg_message_id,
a.final_at, a.updated_at FROM announcements a LEFT JOIN channel_messages m ON m.id = a.message_id AND m.state = 'live'`

type announcementRow struct {
	PasteID   string
	State     string
	Reason    *string
	Author    *string
	Counted   *time.Time
	Posted    *time.Time
	TgID      *int64
	Final     *time.Time
	UpdatedAt time.Time
}

func scanAnnouncement(row pgx.CollectableRow) (announcementRow, error) {
	var e announcementRow
	err := row.Scan(&e.PasteID, &e.State, &e.Reason, &e.Author, &e.Counted, &e.Posted, &e.TgID, &e.Final, &e.UpdatedAt)
	return e, err
}

func (e announcementRow) object(channel string) map[string]any {
	var url any
	if e.TgID != nil && channel != "" {
		url = "https://t.me/" + channel + "/" + strconv.FormatInt(*e.TgID, 10)
	}
	return map[string]any{"paste_id": e.PasteID, "state": e.State, "reason": e.Reason, "author_user_id": e.Author,
		"counted_at": optTime(e.Counted), "posted_at": optTime(e.Posted), "message_url": url, "final_at": optTime(e.Final),
		"updated_at": rfc3339(e.UpdatedAt)}
}

func (r *Routes) status() handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		out, err := r.Status(ctx)
		if err != nil {
			return 0, nil, errUnavailable
		}
		return 200, out, nil
	}
}

func (r *Routes) auditList(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		limit, err := limitParam(req)
		if err != nil {
			return 0, nil, err
		}
		before := int64(1) << 62
		if raw := req.URL.Query().Get("before"); raw != "" {
			n, err := strconv.ParseInt(raw, 10, 64)
			if err != nil || n < 1 || strconv.FormatInt(n, 10) != raw {
				return 0, nil, validation(map[string][]string{"before": {"invalid"}})
			}
			before = n
		}
		rows, err := audit.List(ctx, s.Pool, before, limit+1)
		if err != nil {
			return 0, nil, err
		}
		var next any
		if len(rows) > limit {
			rows = rows[:limit]
			next = rows[len(rows)-1].Seq
		}
		items := make([]any, 0, len(rows))
		for _, row := range rows {
			details := row.Details
			if details == nil {
				details = map[string]any{}
			}
			items = append(items, map[string]any{"seq": row.Seq, "at": row.At.UTC().Format(auditLayout), "actor_type": row.ActorType,
				"actor_id": row.ActorID, "actor_name": row.ActorName, "action": row.Action, "target_type": row.TargetType,
				"target_id": row.TargetID, "reason": row.Reason, "details": details, "prev_hash": hex.EncodeToString(row.PrevHash),
				"hash": hex.EncodeToString(row.Hash)})
		}
		return 200, map[string]any{"items": items, "next_before": next}, nil
	}
}

func (r *Routes) auditVerify(s *Server) handler {
	return func(ctx context.Context, req *Request) (int, any, error) {
		v, err := audit.Verify(ctx, s.Pool)
		if err != nil {
			return 0, nil, err
		}
		var bad any
		if v.FirstBadSeq != nil {
			bad = *v.FirstBadSeq
		}
		return 200, map[string]any{"ok": v.OK, "checked": v.Checked, "first_bad_seq": bad}, nil
	}
}
