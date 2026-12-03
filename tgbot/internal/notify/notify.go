package notify

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"errors"
	"fmt"
	"log/slog"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/render"
	"doxland/tgbot/internal/rpc"
)

const (
	Every        = 60 * time.Second
	MaxJitter    = 30 * time.Second
	PageLimit    = 200
	MaxPages     = 5
	DigestItems  = 10
	TitleRunes   = 64
	ThemeRunes   = 48
	MessageEvery = 30 * time.Minute
	MaxPhotos    = 32
	LinksEvery   = 5 * time.Second
	linkBatch    = 50
	linkAttempts = 1000
	pathFeed     = "/internal/v1/notify/telegram"
	pathAck      = "/internal/v1/notify/telegram/ack"
	pathLinks    = "/internal/v1/notify/links"
)

var (
	uuidPattern     = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
	usernamePattern = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	codePattern     = regexp.MustCompile(`^[a-z][a-z0-9_]{0,31}$`)
	crewTagPattern  = regexp.MustCompile(`^[a-z][a-z0-9]{1,4}$`)

	Types = []string{"comment", "reply", "mention", "reaction", "follow", "milestone", "following_paste", "following_more", "badge",
		"contest", "moderation", "legacy", "message", "crew_invite", "crew_request", "today", "message_waiting", "group", "group_invite",
		"group_added", "friend_request", "friend_accepted"}
	Kinds         = []string{KindMessage, KindGroup, KindFriend}
	contestEvents = []string{"accepted", "refused", "disqualified", "voting", "place"}

	ErrFeed = errors.New("notify: malformed feed page")
)

type Actor struct {
	UserID   string  `json:"user_id"`
	Username string  `json:"username"`
	Rank     *string `json:"rank"`
}

type Paste struct {
	ID        string  `json:"id"`
	Title     *string `json:"title"`
	Protected bool    `json:"protected"`
	Photos    *int64  `json:"photos"`
}

type Crew struct {
	Tag string `json:"tag"`
}

type Contest struct {
	Week  string `json:"week"`
	Theme string `json:"theme"`
	Place *int64 `json:"place"`
}

type Notification struct {
	ID        string   `json:"id"`
	Type      string   `json:"type"`
	Count     int64    `json:"count"`
	Actor     *Actor   `json:"actor"`
	Paste     *Paste   `json:"paste"`
	Codes     []string `json:"codes"`
	Threshold *int64   `json:"threshold"`
	Badge     *string  `json:"badge"`
	Contest   *Contest `json:"contest"`
	Event     *string  `json:"event"`
	Crew      *Crew    `json:"crew"`
}

const (
	KindMessage = "message"
	KindGroup   = "group"
	KindFriend  = "friend"
)

type social struct {
	key   string
	kind  string
	path  string
	first bool
}

var socials = map[string]social{
	"message":         {key: "message", kind: KindMessage, path: "/messages"},
	"message_waiting": {key: "message", kind: KindMessage, path: "/messages"},
	"group":           {key: "group", kind: KindGroup, path: "/groups"},
	"group_invite":    {key: "group_invite", kind: KindGroup, path: "/groups/invites", first: true},
	"group_added":     {key: "group_added", kind: KindGroup, path: "/groups"},
	"friend_request":  {key: "friend_request", kind: KindFriend, path: "/friends/requests", first: true},
	"friend_accepted": {key: "friend_accepted", kind: KindFriend, path: "/friends"},
}

var buttonKeys = map[string]string{
	KindMessage: "bot.notify.open_messages",
	KindGroup:   "bot.buttons.open_groups",
	KindFriend:  "bot.buttons.open_friends",
}

const buttonsPerRow = 2

type Rendered struct {
	Text  string
	Inbox bool
	Kinds []string
	Paths map[string]string
}

type Item struct {
	Seq          int64        `json:"seq"`
	UserID       string       `json:"user_id"`
	Notification Notification `json:"notification"`
}

type Page struct {
	Items []Item `json:"items"`
	Tail  int64  `json:"tail"`
}

type Service struct {
	Pool     *db.Pool
	Core     *rpc.Client
	Links    *links.Service
	Keys     *keystore.Store
	Catalog  *i18n.Catalog
	Metrics  *metrics.Registry
	Log      *slog.Logger
	Now      func() time.Time
	Base     string
	Wake     func()
	Ready    func() bool
	Messages bool
}

func jitter() time.Duration {
	var b [8]byte
	if _, err := rand.Read(b[:]); err != nil {
		return MaxJitter / 2
	}
	return time.Duration(binary.BigEndian.Uint64(b[:]) % uint64(MaxJitter+1))
}

func (s *Service) DigestLoop(ctx context.Context) {
	for {
		t := time.NewTimer(Every + jitter())
		select {
		case <-ctx.Done():
			t.Stop()
			return
		case <-t.C:
		}
		if !s.Ready() {
			continue
		}
		if err := s.RunOnce(ctx); err != nil && ctx.Err() == nil {
			s.Log.Warn("notify_failed", "code", "notify_failed", "error", rpc.CodeOf(err))
		}
	}
}

func (s *Service) RunOnce(ctx context.Context) error {
	var after int64
	if err := s.Pool.QueryRow(ctx, "SELECT notify_after FROM bot_state WHERE id = 1").Scan(&after); err != nil {
		return err
	}
	for range MaxPages {
		var page Page
		if err := s.Core.Get(ctx, pathFeed, rpc.Query{{"after", strconv.FormatInt(after, 10)}, {"limit", strconv.Itoa(PageLimit)}},
			&page); err != nil {
			return err
		}
		through, err := s.check(page, after)
		if err != nil {
			return err
		}
		if len(page.Items) == 0 {
			break
		}
		s.Metrics.Add("doxland_tg_notify_items_total", float64(len(page.Items)))
		if err := s.deliver(ctx, page.Items, through); err != nil {
			return err
		}
		if err := s.Core.Post(ctx, pathAck, map[string]int64{"through": through}, nil); err != nil {
			return err
		}
		after = through
		if len(page.Items) < PageLimit {
			break
		}
	}
	now := s.Now().UTC()
	s.Metrics.Set("doxland_tg_notify_last_run_timestamp_seconds", float64(now.Unix()))
	if _, err := s.Pool.Exec(ctx, "DELETE FROM notify_throttle WHERE sent_at < $1", now.Add(-MessageEvery)); err != nil {
		return fmt.Errorf("notify: prune message notice times: %w", err)
	}
	if _, err := s.Pool.Exec(ctx, "UPDATE bot_state SET notify_run_at = $1 WHERE id = 1", now); err != nil {
		return fmt.Errorf("notify: record the run: %w", err)
	}
	return nil
}

func (s *Service) check(page Page, after int64) (int64, error) {
	if len(page.Items) > PageLimit {
		return 0, ErrFeed
	}
	through := after
	for _, it := range page.Items {
		if it.Seq <= through || !uuidPattern.MatchString(it.UserID) {
			return 0, ErrFeed
		}
		through = it.Seq
	}
	if len(page.Items) > 0 && page.Tail < through {
		return 0, ErrFeed
	}
	return through, nil
}

type digest struct {
	userID string
	seq    int64
	items  []Notification
}

func group(items []Item) []digest {
	var out []digest
	index := map[string]int{}
	for _, it := range items {
		i, ok := index[it.UserID]
		if !ok {
			i = len(out)
			index[it.UserID] = i
			out = append(out, digest{userID: it.UserID})
		}
		out[i].seq = it.Seq
		out[i].items = append(out[i].items, it.Notification)
	}
	return out
}

func (s *Service) deliver(ctx context.Context, items []Item, through int64) error {
	digests := group(items)
	results := map[string]int{}
	err := db.Tx(ctx, s.Pool, func(tx pgx.Tx) error {
		clear(results)
		now := s.Now().UTC()
		for _, d := range digests {
			result, err := s.queue(ctx, tx, d, now)
			if err != nil {
				return err
			}
			results[result]++
		}
		_, err := tx.Exec(ctx, "UPDATE bot_state SET notify_after = $1, updated_at = $2 WHERE id = 1 AND notify_after < $1", through, now)
		return err
	})
	if err != nil {
		return err
	}
	for result, n := range results {
		s.Metrics.Add("doxland_tg_notify_dm_total", float64(n), result)
	}
	if results["sent"] > 0 {
		s.Wake()
	}
	return nil
}

func (s *Service) queue(ctx context.Context, tx pgx.Tx, d digest, now time.Time) (string, error) {
	l, err := s.Links.ByUser(ctx, tx, d.userID)
	if err != nil {
		return "", fmt.Errorf("notify: link of a recipient: %w", err)
	}
	if l == nil {
		return "unlinked", nil
	}
	if l.BlockedBot {
		return "blocked", nil
	}
	o, c := "", ""
	if l.Locale != nil {
		o = *l.Locale
	}
	if l.LanguageCode != nil {
		c = *l.LanguageCode
	}
	locale := i18n.Locale(o, c)
	due, err := s.due(ctx, tx, d, now)
	if err != nil {
		return "", err
	}
	out, ok := s.Render(locale, d.items, due)
	if !ok {
		return "skipped", nil
	}
	for _, kind := range out.Kinds {
		if _, err := tx.Exec(ctx, `INSERT INTO notify_throttle (user_id, kind, sent_at) VALUES ($1, $2, $3)
ON CONFLICT (user_id, kind) DO UPDATE SET sent_at = EXCLUDED.sent_at`, d.userID, kind, now); err != nil {
			return "", fmt.Errorf("notify: record the %s notice time: %w", kind, err)
		}
	}
	idem := "dm:notify:" + d.userID + ":" + strconv.FormatInt(d.seq, 10)
	if _, err := ops.QueueDM(ctx, tx, s.Keys, l.TgUserID, idem, ops.HTMLMessage(l.TgUserID, out.Text, s.keyboard(locale, out)), now); err != nil {
		return "", fmt.Errorf("notify: queue a notice: %w", err)
	}
	if out.Inbox {
		s.Metrics.Inc("doxland_tg_notify_total", "inbox")
	}
	for _, kind := range out.Kinds {
		s.Metrics.Inc("doxland_tg_notify_total", kind)
	}
	return "sent", nil
}

func (s *Service) keyboard(locale string, out Rendered) *botapi.InlineKeyboardMarkup {
	var buttons []botapi.InlineKeyboardButton
	if out.Inbox {
		buttons = append(buttons, botapi.InlineKeyboardButton{Text: s.Catalog.T(locale, "bot.notify.open", nil), URL: s.Base + "/inbox"})
	}
	for _, kind := range out.Kinds {
		buttons = append(buttons, botapi.InlineKeyboardButton{Text: s.Catalog.T(locale, buttonKeys[kind], nil), URL: s.Base + out.Paths[kind]})
	}
	rows := make([][]botapi.InlineKeyboardButton, 0, (len(buttons)+buttonsPerRow-1)/buttonsPerRow)
	for start := 0; start < len(buttons); start += buttonsPerRow {
		rows = append(rows, buttons[start:min(start+buttonsPerRow, len(buttons))])
	}
	return &botapi.InlineKeyboardMarkup{InlineKeyboard: rows}
}

func (s *Service) due(ctx context.Context, tx pgx.Tx, d digest, now time.Time) (map[string]bool, error) {
	wanted := map[string]bool{}
	for _, n := range d.items {
		sc, ok := socials[n.Type]
		switch {
		case !ok:
		case !bare(n):
			s.Metrics.Inc("doxland_tg_notify_dropped_total", sc.kind, "named")
		case !s.Messages && sc.kind != KindFriend:
			s.Metrics.Inc("doxland_tg_notify_dropped_total", sc.kind, "off")
		default:
			wanted[sc.kind] = true
		}
	}
	due := map[string]bool{}
	for _, kind := range Kinds {
		if !wanted[kind] {
			continue
		}
		var last time.Time
		err := tx.QueryRow(ctx, "SELECT sent_at FROM notify_throttle WHERE user_id = $1 AND kind = $2", d.userID, kind).Scan(&last)
		switch {
		case errors.Is(err, pgx.ErrNoRows):
			due[kind] = true
		case err != nil:
			return nil, fmt.Errorf("notify: read the %s notice time: %w", kind, err)
		case now.Sub(last) < MessageEvery:
			s.Metrics.Inc("doxland_tg_notify_throttled_total", kind)
		default:
			due[kind] = true
		}
	}
	return due, nil
}

func (s *Service) Render(locale string, items []Notification, due map[string]bool) (Rendered, bool) {
	lines := make([]string, 0, DigestItems)
	extra := 0
	out := Rendered{Paths: map[string]string{}}
	said := map[string]bool{}
	for _, n := range items {
		if sc, ok := socials[n.Type]; ok {
			if !due[sc.kind] || !bare(n) || said[sc.key] {
				continue
			}
			said[sc.key] = true
			if _, set := out.Paths[sc.kind]; !set || sc.first {
				out.Paths[sc.kind] = sc.path
			}
			lines = append(lines, "· "+s.html(locale, sc.key, nil))
			continue
		}
		line, ok := s.line(locale, n)
		if !ok {
			continue
		}
		if len(lines) == DigestItems {
			extra++
			continue
		}
		out.Inbox = true
		lines = append(lines, "· "+line)
	}
	if len(lines) == 0 {
		return Rendered{}, false
	}
	for _, kind := range Kinds {
		if _, ok := out.Paths[kind]; ok {
			out.Kinds = append(out.Kinds, kind)
		}
	}
	var b strings.Builder
	b.WriteString(s.html(locale, "digest", nil))
	for _, l := range lines {
		b.WriteString("\n")
		b.WriteString(l)
	}
	if extra > 0 {
		b.WriteString("\n\n")
		b.WriteString(s.html(locale, "more", map[string]string{"count": strconv.Itoa(extra)}))
	}
	out.Text = b.String()
	return out, true
}

func bare(n Notification) bool {
	return n.Actor == nil && n.Paste == nil && n.Badge == nil && n.Contest == nil && n.Event == nil && n.Threshold == nil &&
		n.Crew == nil && len(n.Codes) == 0
}

func (s *Service) html(locale, key string, params map[string]string) string {
	return i18n.Substitute(render.EscapeHTML(s.Catalog.Raw(locale, "bot.notify."+key)), params)
}

func (s *Service) photos(locale, line string, p *Paste) string {
	if p == nil || p.Protected || p.Photos == nil || *p.Photos < 1 || *p.Photos > MaxPhotos {
		return line
	}
	return line + " · " + render.EscapeHTML(s.Catalog.T(locale, "bot.channel.photos", map[string]string{"count": strconv.FormatInt(*p.Photos, 10)}))
}

func (s *Service) line(locale string, n Notification) (string, bool) {
	if !slices.Contains(Types, n.Type) {
		return "", false
	}
	t := func(key string, p map[string]string) string { return s.html(locale, key, p) }
	if n.Paste != nil && n.Paste.Protected {
		return t("protected", nil), true
	}
	actor := render.EscapeHTML(s.Catalog.Raw(locale, "bot.notify.someone"))
	if n.Actor != nil && usernamePattern.MatchString(n.Actor.Username) {
		actor = render.EscapeHTML(n.Actor.Username)
	}
	paste := ""
	if n.Paste != nil {
		paste = render.Code(s.Catalog.Raw(locale, "bot.notify.untitled"))
		if n.Paste.Title != nil {
			if v := Clean(*n.Paste.Title, TitleRunes); v != "" {
				paste = render.Code(v)
			}
		}
	}
	count := strconv.FormatInt(max(n.Count, 1), 10)
	switch n.Type {
	case "comment", "reply", "mention", "following_paste":
		if n.Paste == nil {
			return "", false
		}
		return s.photos(locale, t(n.Type, map[string]string{"actor": actor, "paste": paste}), n.Paste), true
	case "reaction":
		if n.Paste == nil {
			return "", false
		}
		return s.photos(locale, t("reaction", map[string]string{"paste": paste, "count": count}), n.Paste), true
	case "milestone":
		if n.Paste == nil || n.Threshold == nil || *n.Threshold < 1 {
			return "", false
		}
		return t("milestone", map[string]string{"paste": paste, "count": strconv.FormatInt(*n.Threshold, 10)}), true
	case "today":
		if n.Paste == nil {
			return "", false
		}
		return s.photos(locale, t("today", map[string]string{"title": paste}), n.Paste), true
	case "crew_invite", "crew_request":
		if n.Crew == nil || !crewTagPattern.MatchString(n.Crew.Tag) {
			return "", false
		}
		return t(n.Type, map[string]string{"tag": render.Code("<" + strings.ToUpper(n.Crew.Tag) + ">")}), true
	case "follow":
		return t("follow", map[string]string{"actor": actor}), true
	case "following_more":
		return t("following_more", map[string]string{"count": count}), true
	case "badge":
		if n.Badge == nil || !codePattern.MatchString(*n.Badge) {
			return "", false
		}
		name := *n.Badge
		if v, ok := s.Catalog.Lookup(locale, "community.badges."+name+".name"); ok {
			name = v
		}
		return t("badge", map[string]string{"badge": render.EscapeHTML(name)}), true
	case "contest":
		if n.Contest == nil || n.Event == nil || !slices.Contains(contestEvents, *n.Event) {
			return "", false
		}
		theme := Clean(n.Contest.Theme, ThemeRunes)
		if theme == "" {
			return "", false
		}
		event := *n.Event
		params := map[string]string{}
		if event == "place" {
			if n.Contest.Place == nil || *n.Contest.Place < 1 {
				return "", false
			}
			params["place"] = strconv.FormatInt(*n.Contest.Place, 10)
		}
		return t("contest", map[string]string{"theme": render.Code(theme), "event": t("contest_events."+event, params)}), true
	case "moderation", "legacy":
		return t(n.Type, nil), true
	}
	return "", false
}

func Clean(s string, limit int) string {
	if !utf8.ValidString(s) {
		return ""
	}
	var b strings.Builder
	space := false
	n := 0
	for _, r := range s {
		switch {
		case unicode.IsSpace(r):
			space = b.Len() > 0
			continue
		case unicode.IsControl(r), unicode.Is(unicode.Cf, r), r == utf8.RuneError:
			continue
		}
		if n == limit {
			b.WriteString("…")
			break
		}
		if space {
			b.WriteByte(' ')
			n++
			space = false
			if n == limit {
				b.WriteString("…")
				break
			}
		}
		b.WriteRune(r)
		n++
	}
	return b.String()
}

func (s *Service) LinksLoop(ctx context.Context) {
	t := time.NewTicker(LinksEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
		if !s.Ready() {
			continue
		}
		if err := s.ReportLinks(ctx); err != nil && ctx.Err() == nil {
			s.Log.Warn("notify_links_failed", "code", "notify_links_failed")
		}
	}
}

type report struct {
	userID   string
	linked   bool
	queuedAt time.Time
	attempts int
}

func (s *Service) ReportLinks(ctx context.Context) error {
	now := s.Now().UTC()
	rows, err := s.Pool.Query(ctx, `SELECT user_id::text, linked, queued_at, attempts FROM notify_links WHERE next_at <= $1
ORDER BY next_at, user_id LIMIT $2`, now, linkBatch)
	if err != nil {
		return err
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (report, error) {
		var x report
		return x, r.Scan(&x.userID, &x.linked, &x.queuedAt, &x.attempts)
	})
	if err != nil {
		return err
	}
	for _, x := range list {
		err := s.Core.Post(ctx, pathLinks, map[string]any{"user_id": x.userID, "linked": x.linked}, nil)
		status := rpc.StatusOf(err)
		switch {
		case err == nil, status == 404:
			result := "ok"
			if status == 404 {
				result = "gone"
			}
			s.Metrics.Inc("doxland_tg_notify_link_reports_total", result)
			if _, err := s.Pool.Exec(ctx, "DELETE FROM notify_links WHERE user_id = $1 AND queued_at = $2", x.userID, x.queuedAt); err != nil {
				return err
			}
		default:
			s.Metrics.Inc("doxland_tg_notify_link_reports_total", "retry")
			code := rpc.CodeOf(err)
			if !codePattern.MatchString(code) {
				code = "transport"
			}
			wait := min(time.Hour, time.Duration(1<<min(x.attempts, 12))*time.Second)
			if _, err := s.Pool.Exec(ctx, `UPDATE notify_links SET attempts = LEAST(attempts + 1, $5), next_at = $3, last_error = $4
WHERE user_id = $1 AND queued_at = $2`, x.userID, x.queuedAt, now.Add(wait), code, linkAttempts); err != nil {
				return err
			}
		}
	}
	return nil
}
