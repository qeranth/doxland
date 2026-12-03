package sender

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"strconv"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/channel"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/ops"
	"doxland/tgbot/internal/ratelimit"
	"doxland/tgbot/internal/render"
	"doxland/tgbot/internal/stars"
)

const (
	lease           = 30 * time.Second
	maxServerTries  = 30
	maxRefundTries  = 50
	maxBackoff      = 300 * time.Second
	settleTimeout   = 5 * time.Second
	forbiddenPause  = 5 * time.Minute
	globalWindow    = 10 * time.Second
	globalStrikes   = 3
	reconcileEvery  = 30 * time.Second
	reaperEvery     = 10 * time.Second
	privateWorkers  = 4
	channelIdle     = time.Second
	privateIdle     = time.Second
	probeIdle       = 2 * time.Second
	cleanupKeepDays = 7
)

type Sender struct {
	Pool        *db.Pool
	Bot         *botapi.Client
	Announcer   *channel.Announcer
	Stars       *stars.Service
	Links       *links.Service
	Metrics     *metrics.Registry
	Log         *slog.Logger
	Now         func() time.Time
	ChatID      func() int64
	ProbeChat   int64
	Enabled     bool
	RightsOK    func() bool
	OnForbidden func()
	OnRevoked   func()
	Keys        *keystore.Store
	Ready       func() bool

	channelBucket *ratelimit.Bucket
	probeBucket   *ratelimit.Bucket
	global        *ratelimit.Bucket

	mu           sync.Mutex
	private      map[string]*ratelimit.Bucket
	pauses       map[string]time.Time
	chatPauses   map[string]time.Time
	strikes      []strike
	notices      *ratelimit.Notice
	channelWake  chan struct{}
	privateWake  chan struct{}
	probeWake    chan struct{}
	channelPause time.Time
}

type strike struct {
	chat  string
	at    time.Time
	retry int
}

func (s *Sender) Init() {
	s.channelBucket = ratelimit.NewBucket(3, 3200*time.Millisecond)
	s.probeBucket = ratelimit.NewBucket(1, 2*time.Second)
	s.global = ratelimit.NewBucket(25, 40*time.Millisecond)
	s.private = map[string]*ratelimit.Bucket{}
	s.pauses = map[string]time.Time{}
	s.chatPauses = map[string]time.Time{}
	s.notices = ratelimit.NewNotice(time.Minute)
	s.channelWake = make(chan struct{}, 1)
	s.privateWake = make(chan struct{}, 1)
	s.probeWake = make(chan struct{}, 1)
}

func notify(c chan struct{}) {
	select {
	case c <- struct{}{}:
	default:
	}
}

func (s *Sender) Wake() {
	notify(s.channelWake)
	notify(s.privateWake)
	notify(s.probeWake)
}

func (s *Sender) LoadPause(ctx context.Context) error {
	var until *time.Time
	if err := s.Pool.QueryRow(ctx, "SELECT channel_paused_until FROM bot_state WHERE id = 1").Scan(&until); err != nil {
		return db.Op("sender: read the channel pause", err)
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if until != nil {
		s.channelPause = *until
	}
	return nil
}

func (s *Sender) pausedUntil(scope string, chat string, now time.Time) time.Time {
	s.mu.Lock()
	defer s.mu.Unlock()
	until := s.pauses["global"]
	switch scope {
	case ops.ScopeChannel:
		if s.channelPause.After(until) {
			until = s.channelPause
		}
	case ops.ScopeProbe:
		if p := s.pauses[ops.ScopeProbe]; p.After(until) {
			until = p
		}
	case ops.ScopePrivate:
		if p := s.chatPauses[chat]; p.After(until) {
			until = p
		}
	}
	if until.After(now) {
		return until
	}
	return time.Time{}
}

func (s *Sender) rateLimited(ctx context.Context, scope string, chat string, retry int, now time.Time) {
	until := now.Add(time.Duration(retry)*time.Second + time.Second)
	s.Metrics.Inc("doxland_tg_rate_limited_total", scope)
	s.mu.Lock()
	switch scope {
	case ops.ScopeChannel:
		if until.After(s.channelPause) {
			s.channelPause = until
		}
	case ops.ScopeProbe:
		s.pauses[ops.ScopeProbe] = until
	default:
		s.chatPauses[chat] = until
	}
	s.strikes = append(s.strikes, strike{chat: chat, at: now, retry: retry})
	kept := s.strikes[:0]
	chats := map[string]bool{}
	longest := 0
	for _, st := range s.strikes {
		if now.Sub(st.at) <= globalWindow {
			kept = append(kept, st)
			chats[st.chat] = true
			longest = max(longest, st.retry)
		}
	}
	s.strikes = kept
	if len(chats) >= globalStrikes {
		s.pauses["global"] = now.Add(time.Duration(longest)*time.Second + time.Second)
		s.Metrics.Inc("doxland_tg_rate_limited_total", "global")
	}
	channelPause := s.channelPause
	s.mu.Unlock()
	if scope == ops.ScopeChannel {
		if _, err := s.Pool.Exec(ctx, "UPDATE bot_state SET channel_paused_until = $1, updated_at = $2 WHERE id = 1", channelPause, now); err != nil {
			s.Log.Warn("pause_store_failed", "code", "pause_store_failed")
		}
	}
}

func (s *Sender) PauseGauges(now time.Time) {
	for _, scope := range []string{ops.ScopeChannel, ops.ScopeProbe, "global"} {
		v := 0.0
		if !s.pausedUntil(scope, "", now).IsZero() {
			v = 1
		}
		s.Metrics.Set("doxland_tg_paused", v, scope)
	}
	s.mu.Lock()
	paused := 0.0
	for _, until := range s.chatPauses {
		if until.After(now) {
			paused = 1
		}
	}
	s.mu.Unlock()
	s.Metrics.Set("doxland_tg_paused", paused, ops.ScopePrivate)
}

func (s *Sender) ChannelPausedUntil() *time.Time {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.channelPause.IsZero() {
		return nil
	}
	t := s.channelPause
	return &t
}

type op struct {
	ID        int64
	Kind      string
	ChatID    int64
	ChatTag   []byte
	Chat      string
	MessageID *string
	IdemKey   string
	Payload   []byte
	Attempts  int
	CreatedAt time.Time
}

const claimChannel = `UPDATE ops SET state = 'inflight', lease_until = $2, attempts = LEAST(attempts + 1, 50)
WHERE id = (
    SELECT id FROM ops WHERE state = 'queued' AND scope = 'channel' AND not_before <= $1
    ORDER BY CASE WHEN kind IN ('delete', 'edit_removed') OR (kind = 'edit' AND retracts) THEN 0
                  WHEN kind = 'send' THEN 1 ELSE 2 END, not_before, id
    LIMIT 1 FOR UPDATE SKIP LOCKED)
RETURNING id, kind, chat_id, chat_tag, message_id::text, idem_key, payload_sealed, key_day, attempts, created_at`

const claimProbe = `UPDATE ops SET state = 'inflight', lease_until = $2, attempts = LEAST(attempts + 1, 50)
WHERE id = (
    SELECT id FROM ops WHERE state = 'queued' AND scope = 'probe' AND not_before <= $1
    ORDER BY CASE WHEN kind = 'probe' THEN 0 ELSE 1 END, not_before, id
    LIMIT 1 FOR UPDATE SKIP LOCKED)
RETURNING id, kind, chat_id, chat_tag, message_id::text, idem_key, payload_sealed, key_day, attempts, created_at`

const claimPrivate = `UPDATE ops SET state = 'inflight', lease_until = $2, attempts = LEAST(attempts + 1, 50)
WHERE id = (
    SELECT o.id FROM ops o WHERE o.state = 'queued' AND o.scope = 'private' AND o.not_before <= $1
      AND NOT EXISTS (SELECT 1 FROM ops p WHERE p.scope = 'private' AND p.chat_tag = o.chat_tag AND p.id < o.id
                      AND (p.state = 'inflight' OR (p.state = 'queued' AND p.not_before <= $1)))
      AND NOT (o.chat_tag = ANY($3::bytea[]))
    ORDER BY o.not_before, o.id
    LIMIT 1 FOR UPDATE SKIP LOCKED)
RETURNING id, kind, chat_id, chat_tag, message_id::text, idem_key, payload_sealed, key_day, attempts, created_at`

func (s *Sender) claim(ctx context.Context, query string, args ...any) (*op, error) {
	if !s.Ready() {
		return nil, nil
	}
	var o op
	var chatID *int64
	var sealed []byte
	var day time.Time
	err := s.Pool.QueryRow(ctx, query, args...).Scan(&o.ID, &o.Kind, &chatID, &o.ChatTag, &o.MessageID, &o.IdemKey, &sealed, &day, &o.Attempts,
		&o.CreatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if chatID != nil {
		o.ChatID = *chatID
		o.Chat = strconv.FormatInt(*chatID, 10)
	} else {
		o.Chat = string(o.ChatTag)
	}
	o.Payload, err = ops.Open(ctx, s.Pool, s.Keys, o.ID, day, sealed)
	if err != nil {
		if rerr := s.requeue(ctx, &o, s.Now().UTC().Add(time.Minute), true, "sealed_payload"); rerr != nil {
			return nil, rerr
		}
		return nil, err
	}
	return &o, nil
}

var errLeaseLost = errors.New("sender: lease lost")

func (s *Sender) renew(ctx context.Context, o *op) error {
	now := s.Now().UTC()
	tag, err := s.Pool.Exec(ctx, "UPDATE ops SET lease_until = $2 WHERE id = $1 AND state = 'inflight'", o.ID, now.Add(lease))
	if err != nil {
		return db.Op("sender: renew a lease", err)
	}
	if tag.RowsAffected() != 1 {
		return errLeaseLost
	}
	return nil
}

func (s *Sender) done(ctx context.Context, tx pgx.Tx, o *op, state string, code string, now time.Time) error {
	var last *string
	if code != "" {
		last = &code
	}
	_, err := tx.Exec(ctx, "UPDATE ops SET state = $2, lease_until = NULL, done_at = $3, last_error = $4 WHERE id = $1 AND state = 'inflight'",
		o.ID, state, now, last)
	if err != nil {
		return fmt.Errorf("sender: record the outcome of an op: %w", err)
	}
	return nil
}

func (s *Sender) finish(ctx context.Context, o *op, state, code string, then func(pgx.Tx, time.Time) error) error {
	now := s.Now().UTC()
	bounded, cancel := context.WithTimeout(context.WithoutCancel(ctx), settleTimeout)
	defer cancel()
	return db.Tx(bounded, s.Pool, func(tx pgx.Tx) error {
		if err := s.done(bounded, tx, o, state, code, now); err != nil {
			return err
		}
		if then == nil {
			return nil
		}
		return then(tx, now)
	})
}

func (s *Sender) requeue(ctx context.Context, o *op, at time.Time, counted bool, code string) error {
	attempts := "attempts"
	if !counted {
		attempts = "GREATEST(attempts - 1, 0)"
	}
	var last *string
	if code != "" {
		last = &code
	}
	bounded, cancel := context.WithTimeout(context.WithoutCancel(ctx), settleTimeout)
	defer cancel()
	_, err := s.Pool.Exec(bounded, "UPDATE ops SET state = 'queued', lease_until = NULL, not_before = $2, attempts = "+attempts+
		", last_error = COALESCE($3, last_error) WHERE id = $1 AND state = 'inflight'", o.ID, at, last)
	if err != nil {
		return fmt.Errorf("sender: requeue an op: %w", err)
	}
	return nil
}

func Backoff(attempts int) time.Duration {
	return stars.Backoff(attempts, maxBackoff)
}

func (s *Sender) retry(ctx context.Context, o *op, kind botapi.Kind, limit int, onGiveUp func(pgx.Tx, time.Time) error) error {
	code := string(kind)
	if o.Attempts >= limit {
		s.Log.Error("op_failed", "code", "op_failed", "kind", o.Kind, "error", code)
		return s.finish(ctx, o, "failed", code, onGiveUp)
	}
	return s.requeue(ctx, o, s.Now().Add(Backoff(o.Attempts)), true, code)
}

func (s *Sender) ChannelLoop(ctx context.Context) {
	t := time.NewTimer(0)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-s.channelWake:
		case <-t.C:
		}
		next := s.ChannelStep(ctx)
		if !t.Stop() {
			select {
			case <-t.C:
			default:
			}
		}
		t.Reset(next)
	}
}

func (s *Sender) ChannelStep(ctx context.Context) time.Duration {
	for ctx.Err() == nil {
		now := s.Now()
		if s.Bot.Revoked() {
			s.OnRevoked()
			return time.Minute
		}
		if until := s.pausedUntil(ops.ScopeChannel, "", now); !until.IsZero() {
			return until.Sub(now)
		}
		if !s.RightsOK() || s.ChatID() == 0 {
			return 5 * time.Second
		}
		if !s.channelBucket.Available(now) || !s.global.Available(now) {
			return 200 * time.Millisecond
		}
		o, err := s.claim(ctx, claimChannel, now.UTC(), now.UTC().Add(lease))
		if err != nil {
			s.Log.Warn("op_claim_failed", "code", "op_claim_failed", "scope", ops.ScopeChannel)
			return channelIdle
		}
		if o != nil {
			s.channelBucket.Take(now)
			s.global.Take(now)
			if err := s.executeChannel(ctx, o); err != nil && ctx.Err() == nil {
				s.Log.Warn("op_record_failed", "code", "op_record_failed", "kind", o.Kind)
			}
			continue
		}
		if !s.Enabled {
			return channelIdle
		}
		res, err := s.Announcer.Build(ctx)
		if err != nil {
			if ctx.Err() == nil && s.notices.Due("build_failed", now) {
				s.Log.Warn("build_failed", "code", "build_failed")
			}
			return 5 * time.Second
		}
		if res.Built {
			continue
		}
		if res.Wait > 0 {
			return min(res.Wait, 10*time.Second)
		}
		return channelIdle
	}
	return channelIdle
}

func (s *Sender) messageInfo(ctx context.Context, msgID string) (int64, string, error) {
	var tg *int64
	var kind string
	if err := s.Pool.QueryRow(ctx, "SELECT tg_message_id, kind FROM channel_messages WHERE id = $1", msgID).Scan(&tg, &kind); err != nil {
		return 0, "", db.Op("sender: read a channel message", err)
	}
	if tg == nil {
		return 0, kind, nil
	}
	return *tg, kind, nil
}

func (s *Sender) channelFailure(ctx context.Context, o *op, err error, onGiveUp func(pgx.Tx, time.Time) error) error {
	e := botapi.AsError(err)
	now := s.Now()
	switch e.Kind {
	case botapi.KindRateLimited:
		s.rateLimited(ctx, ops.ScopeChannel, o.Chat, e.RetryAfter, now)
		return s.requeue(ctx, o, now.Add(time.Duration(e.RetryAfter)*time.Second+time.Second), false, "")
	case botapi.KindForbiddenChat, botapi.KindForbidden:
		s.OnForbidden()
		return s.requeue(ctx, o, now.Add(forbiddenPause), false, "forbidden_chat")
	case botapi.KindUnauthorized:
		s.OnRevoked()
		return s.requeue(ctx, o, now.Add(time.Minute), false, "unauthorized")
	case botapi.KindBadRequest, botapi.KindMalformed:
		s.Log.Error("op_bad_request", "code", "op_bad_request", "kind", o.Kind)
		return s.finish(ctx, o, "failed", "tg_bad_request", onGiveUp)
	}
	return s.retry(ctx, o, e.Kind, maxServerTries, onGiveUp)
}

func (s *Sender) executeChannel(ctx context.Context, o *op) error {
	if o.MessageID == nil {
		return s.finish(ctx, o, "failed", "no_message", nil)
	}
	msgID := *o.MessageID
	var pl channel.PostPayload
	if err := json.Unmarshal(o.Payload, &pl); err != nil {
		return s.finish(ctx, o, "failed", "malformed", nil)
	}
	tgID, kind, err := s.messageInfo(ctx, msgID)
	if err != nil {
		return s.requeue(ctx, o, s.Now().Add(time.Second), false, "database")
	}
	switch o.Kind {
	case ops.KindSend:
		return s.send(ctx, o, msgID, pl)
	case ops.KindEdit, ops.KindEditRemoved:
		if tgID == 0 {
			return s.finish(ctx, o, "failed", "no_message", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		err := s.Bot.Call(ctx, "editMessageText", botapi.EditMessageText{ChatID: o.ChatID, MessageID: tgID, Text: pl.Text, ParseMode: "HTML",
			LinkPreviewOptions: &botapi.LinkPreviewOptions{IsDisabled: true}, ReplyMarkup: &pl.Keyboard}, nil)
		switch botapi.KindOf(err) {
		case botapi.KindOK, botapi.KindNotModified:
			return s.finish(ctx, o, "done", "", func(tx pgx.Tx, now time.Time) error {
				if o.Kind == ops.KindEditRemoved {
					return s.Announcer.RemovedDone(ctx, tx, msgID, kind, now)
				}
				return s.Announcer.Edited(ctx, tx, msgID, kind, pl.Retracts, now)
			})
		case botapi.KindNotFound:
			return s.finish(ctx, o, "done", "not_found", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.Vanished(ctx, tx, msgID, kind, now)
			})
		}
		return s.channelFailure(ctx, o, err, nil)
	case ops.KindDelete:
		if tgID == 0 {
			return s.finish(ctx, o, "failed", "no_message", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		err := s.Bot.Call(ctx, "deleteMessage", botapi.MessageRef{ChatID: o.ChatID, MessageID: tgID}, nil)
		switch botapi.KindOf(err) {
		case botapi.KindOK:
			return s.finish(ctx, o, "done", "", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.Deleted(ctx, tx, msgID, kind, now)
			})
		case botapi.KindNotFound:
			return s.finish(ctx, o, "done", "not_found", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.Vanished(ctx, tx, msgID, kind, now)
			})
		case botapi.KindCannotDelete:
			return s.finish(ctx, o, "done", "cannot_delete", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.CannotDelete(ctx, tx, msgID, now)
			})
		}
		return s.channelFailure(ctx, o, err, nil)
	}
	return s.finish(ctx, o, "failed", "unknown_kind", nil)
}

func (s *Sender) send(ctx context.Context, o *op, msgID string, pl channel.PostPayload) error {
	pl, err := s.Announcer.Revalidate(ctx, o.ID, msgID, pl)
	if errors.Is(err, channel.ErrVanished) {
		return nil
	}
	if err != nil {
		return s.requeue(ctx, o, s.Now().Add(5*time.Second), false, "core_unavailable")
	}
	kind := "single"
	if len(pl.PasteIDs) > 1 {
		kind = "digest"
	}
	if err := s.renew(ctx, o); err != nil {
		return err
	}
	var msg botapi.Message
	err = s.Bot.Call(ctx, "sendMessage", botapi.SendMessage{ChatID: o.ChatID, Text: pl.Text, ParseMode: "HTML",
		LinkPreviewOptions: &botapi.LinkPreviewOptions{IsDisabled: true}, ReplyMarkup: &pl.Keyboard}, &msg)
	switch botapi.KindOf(err) {
	case botapi.KindOK:
		if msg.MessageID <= 0 {
			return s.finish(ctx, o, "done", "ambiguous", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.Ambiguous(ctx, tx, msgID, kind, now)
			})
		}
		return s.finish(ctx, o, "done", "", func(tx pgx.Tx, now time.Time) error {
			if err := s.Announcer.Sent(ctx, tx, msgID, msg.MessageID, kind, now); err != nil {
				return err
			}
			if len(pl.ResendOf) > 0 {
				return s.Announcer.PlanProbes(ctx, tx, pl.ResendOf, msg.MessageID, s.ProbeChat, now)
			}
			return nil
		})
	case botapi.KindAmbiguous:
		return s.finish(ctx, o, "done", "ambiguous", func(tx pgx.Tx, now time.Time) error {
			return s.Announcer.Ambiguous(ctx, tx, msgID, kind, now)
		})
	}
	return s.channelFailure(ctx, o, err, func(tx pgx.Tx, now time.Time) error {
		return s.Announcer.SendFailed(ctx, tx, msgID, kind, now)
	})
}

func (s *Sender) ProbeLoop(ctx context.Context) {
	t := time.NewTimer(0)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-s.probeWake:
		case <-t.C:
		}
		next := s.ProbeStep(ctx)
		if !t.Stop() {
			select {
			case <-t.C:
			default:
			}
		}
		t.Reset(next)
	}
}

func (s *Sender) ProbeStep(ctx context.Context) time.Duration {
	for ctx.Err() == nil {
		now := s.Now()
		if until := s.pausedUntil(ops.ScopeProbe, "", now); !until.IsZero() {
			return until.Sub(now)
		}
		if !s.probeBucket.Available(now) || !s.global.Available(now) {
			return 250 * time.Millisecond
		}
		o, err := s.claim(ctx, claimProbe, now.UTC(), now.UTC().Add(lease))
		if err != nil || o == nil {
			return probeIdle
		}
		s.probeBucket.Take(now)
		s.global.Take(now)
		if err := s.executeProbe(ctx, o); err != nil && ctx.Err() == nil {
			s.Log.Warn("op_record_failed", "code", "op_record_failed", "kind", o.Kind)
		}
	}
	return probeIdle
}

func (s *Sender) executeProbe(ctx context.Context, o *op) error {
	switch o.Kind {
	case ops.KindProbeCleanup:
		var p channel.CleanupPayload
		if err := json.Unmarshal(o.Payload, &p); err != nil {
			return s.finish(ctx, o, "failed", "malformed", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		err := s.Bot.Call(ctx, "deleteMessage", botapi.MessageRef{ChatID: p.ChatID, MessageID: p.MessageID}, nil)
		switch botapi.KindOf(err) {
		case botapi.KindOK, botapi.KindNotFound, botapi.KindCannotDelete, botapi.KindBadRequest:
			return s.finish(ctx, o, "done", "", nil)
		case botapi.KindRateLimited:
			e := botapi.AsError(err)
			s.rateLimited(ctx, ops.ScopeProbe, o.Chat, e.RetryAfter, s.Now())
			return s.requeue(ctx, o, s.Now().Add(time.Duration(e.RetryAfter+1)*time.Second), false, "")
		}
		return s.retry(ctx, o, botapi.KindOf(err), maxServerTries, nil)
	case ops.KindProbe:
		var p channel.ProbePayload
		if err := json.Unmarshal(o.Payload, &p); err != nil {
			return s.finish(ctx, o, "failed", "malformed", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		var msg botapi.Message
		err := s.Bot.Call(ctx, "forwardMessage", botapi.ForwardMessage{ChatID: o.ChatID, FromChatID: s.ChatID(), MessageID: p.Candidate,
			DisableNotification: true}, &msg)
		switch botapi.KindOf(err) {
		case botapi.KindOK:
			dup := Duplicate(msg, p.PasteIDs, s.Announcer.Base)
			return s.finish(ctx, o, "done", "", func(tx pgx.Tx, now time.Time) error {
				if msg.MessageID > 0 {
					if _, err := ops.Insert(ctx, tx, s.Keys, ops.Op{Kind: ops.KindProbeCleanup, Scope: ops.ScopeProbe, ChatID: o.ChatID,
						IdemKey: "probe_cleanup:" + itoa(msg.MessageID), Payload: channel.CleanupPayload{ChatID: o.ChatID, MessageID: msg.MessageID}},
						now); err != nil {
						return err
					}
				}
				if dup {
					if err := s.Announcer.ProbeFound(ctx, tx, p, now); err != nil {
						return err
					}
				}
				return s.Announcer.ProbesSettled(ctx, tx, p.Ambiguous, now)
			})
		case botapi.KindBadRequest, botapi.KindNotFound:
			return s.finish(ctx, o, "done", "not_found", func(tx pgx.Tx, now time.Time) error {
				return s.Announcer.ProbesSettled(ctx, tx, p.Ambiguous, now)
			})
		case botapi.KindForbidden, botapi.KindForbiddenChat:
			return s.finish(ctx, o, "failed", "probe_forbidden", func(tx pgx.Tx, now time.Time) error {
				s.Metrics.Inc("doxland_tg_ambiguous_total", "orphaned")
				s.Log.Error("ambiguous_orphaned", "code", "ambiguous_orphaned", "message", p.Ambiguous, "candidate", p.Candidate)
				_, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'orphaned', ended_at = $2 WHERE id = $1 AND state = 'ambiguous'",
					p.Ambiguous, now)
				return err
			})
		case botapi.KindRateLimited:
			e := botapi.AsError(err)
			s.rateLimited(ctx, ops.ScopeProbe, o.Chat, e.RetryAfter, s.Now())
			return s.requeue(ctx, o, s.Now().Add(time.Duration(e.RetryAfter+1)*time.Second), false, "")
		case botapi.KindUnauthorized:
			s.OnRevoked()
			return s.requeue(ctx, o, s.Now().Add(time.Minute), false, "unauthorized")
		}
		return s.retry(ctx, o, botapi.KindOf(err), maxServerTries, func(tx pgx.Tx, now time.Time) error {
			_, err := tx.Exec(ctx, "UPDATE channel_messages SET state = 'orphaned', ended_at = $2 WHERE id = $1 AND state = 'ambiguous'",
				p.Ambiguous, now)
			return err
		})
	}
	return s.finish(ctx, o, "failed", "unknown_kind", nil)
}

func Duplicate(m botapi.Message, want []string, base string) bool {
	if len(want) == 0 {
		return false
	}
	var urls []string
	for _, e := range m.Entities {
		if e.Type == "text_link" {
			urls = append(urls, e.URL)
		}
	}
	got := render.PasteIDs(urls, base)
	return slices.Equal(got, want)
}

func itoa(n int64) string {
	return strconv.FormatInt(n, 10)
}

func (s *Sender) PrivateLoop(ctx context.Context) {
	var wg sync.WaitGroup
	for range privateWorkers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			t := time.NewTimer(0)
			defer t.Stop()
			for {
				select {
				case <-ctx.Done():
					return
				case <-s.privateWake:
				case <-t.C:
				}
				next := s.PrivateStep(ctx)
				if !t.Stop() {
					select {
					case <-t.C:
					default:
					}
				}
				t.Reset(next)
			}
		}()
	}
	wg.Wait()
}

func (s *Sender) pausedChats(now time.Time) [][]byte {
	s.mu.Lock()
	defer s.mu.Unlock()
	out := [][]byte{}
	for chat, until := range s.chatPauses {
		if until.After(now) {
			out = append(out, []byte(chat))
		} else {
			delete(s.chatPauses, chat)
		}
	}
	return out
}

func (s *Sender) chatBucket(chat string) *ratelimit.Bucket {
	s.mu.Lock()
	defer s.mu.Unlock()
	b, ok := s.private[chat]
	if !ok {
		if len(s.private) > 10000 {
			s.private = map[string]*ratelimit.Bucket{}
		}
		b = ratelimit.NewBucket(1, time.Second)
		s.private[chat] = b
	}
	return b
}

func (s *Sender) PrivateStep(ctx context.Context) time.Duration {
	for ctx.Err() == nil {
		now := s.Now()
		if until := s.pausedUntil("global", "", now); !until.IsZero() {
			return until.Sub(now)
		}
		if !s.global.Available(now) {
			return 100 * time.Millisecond
		}
		o, err := s.claim(ctx, claimPrivate, now.UTC(), now.UTC().Add(lease), s.pausedChats(now))
		if err != nil || o == nil {
			return privateIdle
		}
		notify(s.privateWake)
		if ok, wait := s.chatBucket(o.Chat).Take(now); !ok {
			if err := s.requeue(ctx, o, now.Add(wait), false, ""); err != nil {
				return privateIdle
			}
			continue
		}
		s.global.Take(now)
		if err := s.executePrivate(ctx, o); err != nil && ctx.Err() == nil {
			s.Log.Warn("op_record_failed", "code", "op_record_failed", "kind", o.Kind)
		}
	}
	return privateIdle
}

func (s *Sender) executePrivate(ctx context.Context, o *op) error {
	switch o.Kind {
	case ops.KindDM:
		var dm ops.DM
		if err := json.Unmarshal(o.Payload, &dm); err != nil {
			return s.finish(ctx, o, "failed", "malformed", nil)
		}
		switch dm.Method {
		case "sendMessage", "editMessageText", "sendInvoice":
		default:
			return s.finish(ctx, o, "failed", "malformed", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		err := s.Bot.Call(ctx, dm.Method, dm.Params, nil)
		kind := botapi.KindOf(err)
		switch kind {
		case botapi.KindOK, botapi.KindNotModified:
			return s.finish(ctx, o, "done", "", nil)
		case botapi.KindBlocked, botapi.KindForbidden:
			return s.finish(ctx, o, "cancelled", "blocked", func(tx pgx.Tx, now time.Time) error {
				if err := s.Links.SetBlockedTx(ctx, tx, o.ChatTag); err != nil {
					return err
				}
				_, err := tx.Exec(ctx, `UPDATE ops SET state = 'cancelled', done_at = $2, last_error = 'blocked'
WHERE scope = 'private' AND kind = 'dm' AND chat_tag = $1 AND state = 'queued' AND not_before <= $2`, o.ChatTag, now)
				return err
			})
		case botapi.KindNotFound, botapi.KindBadRequest, botapi.KindMalformed, botapi.KindCannotDelete:
			return s.finish(ctx, o, "failed", "tg_bad_request", nil)
		case botapi.KindRateLimited:
			e := botapi.AsError(err)
			s.rateLimited(ctx, ops.ScopePrivate, o.Chat, e.RetryAfter, s.Now())
			return s.requeue(ctx, o, s.Now().Add(time.Duration(e.RetryAfter+1)*time.Second), false, "")
		case botapi.KindUnauthorized:
			s.OnRevoked()
			return s.requeue(ctx, o, s.Now().Add(time.Minute), false, "unauthorized")
		}
		return s.retry(ctx, o, kind, maxServerTries, nil)
	case ops.KindRefund:
		var r ops.Refund
		if err := json.Unmarshal(o.Payload, &r); err != nil {
			return s.finish(ctx, o, "failed", "malformed", nil)
		}
		if err := s.renew(ctx, o); err != nil {
			return err
		}
		err := s.Bot.Call(ctx, "refundStarPayment", botapi.RefundStarPayment{UserID: r.PayerTgID, TelegramPaymentChargeID: r.ChargeID}, nil)
		out := stars.RefundResult(err)
		if out.Done {
			return s.finish(ctx, o, "done", out.Code, func(tx pgx.Tx, now time.Time) error {
				return s.Stars.CompleteRefund(ctx, tx, r, out, now)
			})
		}
		e := botapi.AsError(err)
		switch e.Kind {
		case botapi.KindRateLimited:
			s.rateLimited(ctx, ops.ScopePrivate, o.Chat, e.RetryAfter, s.Now())
			return s.requeue(ctx, o, s.Now().Add(time.Duration(e.RetryAfter+1)*time.Second), false, "")
		case botapi.KindUnauthorized:
			s.OnRevoked()
			return s.requeue(ctx, o, s.Now().Add(time.Minute), false, "unauthorized")
		}
		return s.retry(ctx, o, e.Kind, maxRefundTries, func(tx pgx.Tx, now time.Time) error {
			return s.Stars.CompleteRefund(ctx, tx, r, stars.RefundOutcome{Done: true, Outcome: "failed", Code: "tg_unavailable"}, now)
		})
	}
	return s.finish(ctx, o, "failed", "unknown_kind", nil)
}

func (s *Sender) ReconcileOnce(ctx context.Context) error {
	ids, err := s.Announcer.AmbiguousMessages(ctx)
	if err != nil {
		return err
	}
	for _, id := range ids {
		if err := s.Announcer.Resend(ctx, id); err != nil {
			return err
		}
	}
	if len(ids) > 0 {
		s.Wake()
	}
	return nil
}

func (s *Sender) Reconcile(ctx context.Context) {
	t := time.NewTicker(reconcileEvery)
	defer t.Stop()
	for {
		if err := s.ReconcileOnce(ctx); err != nil && ctx.Err() == nil {
			s.Log.Warn("resend_failed", "code", "resend_failed")
		}
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
	}
}

func (s *Sender) Reaper(ctx context.Context) {
	t := time.NewTicker(reaperEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
		now := s.Now().UTC()
		tag, err := s.Pool.Exec(ctx, "UPDATE ops SET state = 'queued', lease_until = NULL WHERE state = 'inflight' AND lease_until < $1", now)
		if err == nil && tag.RowsAffected() > 0 {
			s.Wake()
		}
		s.PauseGauges(now)
	}
}

func Cleanup(ctx context.Context, pool *db.Pool, now time.Time) error {
	_, err := pool.Exec(ctx, "DELETE FROM ops WHERE done_at < $1 AND state IN ('done', 'failed', 'cancelled')",
		now.Add(-cleanupKeepDays*24*time.Hour))
	return db.Op("sender: prune finished ops", err)
}

func Pending(ctx context.Context, pool *db.Pool) (map[string]int64, error) {
	rows, err := pool.Query(ctx, "SELECT scope, count(*) FROM ops WHERE state IN ('queued', 'inflight') AND not_before < $1 GROUP BY scope", ops.Parked)
	if err != nil {
		return nil, err
	}
	out := map[string]int64{ops.ScopeChannel: 0, ops.ScopePrivate: 0, ops.ScopeProbe: 0}
	for rows.Next() {
		var scope string
		var n int64
		if err := rows.Scan(&scope, &n); err != nil {
			rows.Close()
			return nil, err
		}
		out[scope] = n
	}
	return out, rows.Err()
}
