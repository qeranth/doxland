package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"slices"
	"sync"
	"time"

	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/httpapi"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/jsonx"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/sender"
	"doxland/tgbot/internal/updates"
)

const (
	rightsEvery       = 5 * time.Minute
	gaugeEvery        = 15 * time.Second
	stateWriteTimeout = 5 * time.Second
	nonceEvery        = 60 * time.Second
	relayEvery        = time.Second
	reconcileTGS      = time.Hour
	refreshPace       = time.Second
	idleDays          = 180
)

var commandNames = []string{"start", "link", "status", "buy", "hide", "show", "unlink", "language", "privacy", "terms", "paysupport", "help"}

func (a *app) lead(parent context.Context) {
	for !a.keys.Ready() {
		select {
		case <-parent.Done():
			return
		case <-time.After(keyd.PollEvery):
		}
	}
	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	go func() {
		t := time.NewTicker(keyd.PollEvery)
		defer t.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-t.C:
				if !a.keys.Ready() {
					a.log.Warn("keyd_sealed_pause", "code", "keyd_sealed_pause")
					cancel()
					return
				}
			}
		}
	}()
	a.log.Info("leader", "code", "leader")
	if err := a.sender.LoadPause(ctx); err != nil {
		a.log.Warn("pause_load_failed", "code", "pause_load_failed")
	}
	a.checkChannel(ctx)
	a.setCommands(ctx)
	var wg sync.WaitGroup
	run := func(f func(context.Context)) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			f(ctx)
		}()
	}
	if a.cfg.Mode == config.ModePolling {
		run(a.intake.Poll)
	} else {
		run(a.ensureWebhook)
	}
	run(a.workers.Run)
	run(a.announcer.FeedLoop)
	run(a.announcer.DecideLoop)
	run(a.sender.ChannelLoop)
	run(a.sender.PrivateLoop)
	run(a.sender.ProbeLoop)
	run(a.sender.Reconcile)
	run(a.sender.Reaper)
	run(a.rightsLoop)
	run(a.relayLoop)
	run(a.maintenance)
	run(a.daily)
	run(a.rewrapLoop)
	run(a.notifier.LinksLoop)
	if a.cfg.NotifyEnabled {
		run(a.notifier.DigestLoop)
	}
	if a.cfg.StarsEnabled {
		run(a.reconcileLoop)
	}
	if resync, err := a.announcer.NeedsResync(ctx); a.cfg.AnnounceEnabled && err == nil && resync {
		if err := a.announcer.Resync(ctx); err != nil && ctx.Err() == nil {
			a.log.Warn("resync_failed", "code", "resync_failed")
		}
	}
	wg.Wait()
}

func (a *app) checkChannel(ctx context.Context) {
	cctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	ok := false
	var chat botapi.Chat
	err := a.bot.Call(cctx, "getChat", botapi.ChatRef{ChatID: a.cfg.Channel}, &chat)
	if err == nil && chat.Type == "channel" && chat.ID != 0 {
		a.st.channelID.Store(chat.ID)
		if chat.Username != "" {
			a.st.channelUser.Store(chat.Username)
		}
		var member botapi.ChatMember
		err = a.bot.Call(cctx, "getChatMember", botapi.ChatMemberRef{ChatID: chat.ID, UserID: a.st.botID.Load()}, &member)
		ok = err == nil && member.Status == "administrator" && member.CanPostMessages && member.CanEditMessages && member.CanDeleteMessages
	}
	if !ok {
		a.log.Warn("channel_rights_missing", "code", "channel_rights_missing", "kind", string(botapi.KindOf(err)))
	}
	a.st.rightsOK.Store(ok)
	v := 0.0
	if ok {
		v = 1
		a.sender.Wake()
	}
	a.metrics.Set("doxland_tg_channel_rights_ok", v)
	var channelID *int64
	if id := a.st.channelID.Load(); id != 0 {
		channelID = &id
	}
	if _, err := a.pool.Exec(ctx, "UPDATE bot_state SET channel_id = COALESCE($1, channel_id), channel_rights_ok = $2, updated_at = $3 WHERE id = 1",
		channelID, ok, time.Now().UTC()); err != nil {
		a.log.Warn("bot_state_write_failed", "code", "bot_state_write_failed")
	}
}

func (a *app) rightsLoop(ctx context.Context) {
	t := time.NewTicker(rightsEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		case <-a.st.recheck:
		}
		a.checkChannel(ctx)
	}
}

type commandSet struct {
	language string
	commands []botapi.BotCommand
}

func (a *app) commandSets() []commandSet {
	sets := []commandSet{{language: "", commands: a.commandsFor(i18n.Source)}}
	for _, l := range config.Locales {
		if l == i18n.Source {
			continue
		}
		sets = append(sets, commandSet{language: i18n.CommandLanguage(l), commands: a.commandsFor(l)})
	}
	return sets
}

func (a *app) commandsFor(locale string) []botapi.BotCommand {
	out := make([]botapi.BotCommand, 0, len(commandNames))
	for _, name := range commandNames {
		desc := a.catalog.T(locale, "bot.commands."+name, nil)
		if r := []rune(desc); len(r) > 256 {
			desc = string(r[:256])
		}
		out = append(out, botapi.BotCommand{Command: name, Description: desc})
	}
	return out
}

func CommandsHash(sets []commandSet) []byte {
	list := make([]any, 0, len(sets))
	for _, s := range sets {
		cmds := make([]any, 0, len(s.commands))
		for _, c := range s.commands {
			cmds = append(cmds, map[string]any{"command": c.Command, "description": c.Description})
		}
		list = append(list, map[string]any{"language_code": s.language, "commands": cmds})
	}
	b, err := jsonx.Canonical(map[string]any{"sets": list})
	if err != nil {
		panic(err)
	}
	sum := sha256.Sum256(b)
	return sum[:]
}

func (a *app) setCommands(ctx context.Context) {
	sets := a.commandSets()
	hash := CommandsHash(sets)
	var stored []byte
	if err := a.pool.QueryRow(ctx, "SELECT commands_hash FROM bot_state WHERE id = 1").Scan(&stored); err != nil {
		return
	}
	if bytes.Equal(stored, hash) {
		return
	}
	for _, s := range sets {
		if err := a.bot.Call(ctx, "setMyCommands", botapi.SetMyCommands{Commands: s.commands, LanguageCode: s.language}, nil); err != nil {
			a.log.Warn("set_commands_failed", "code", "set_commands_failed", "kind", string(botapi.KindOf(err)))
			return
		}
	}
	if _, err := a.pool.Exec(ctx, "UPDATE bot_state SET commands_hash = $1, updated_at = $2 WHERE id = 1", hash, time.Now().UTC()); err != nil {
		a.log.Warn("bot_state_write_failed", "code", "bot_state_write_failed")
	}
}

func (a *app) ensureWebhook(ctx context.Context) {
	for ctx.Err() == nil {
		err := a.bot.Call(ctx, "setWebhook", botapi.SetWebhook{URL: a.cfg.WebhookURL, SecretToken: a.cfg.WebhookSecret,
			AllowedUpdates: botapi.AllowedUpdates, MaxConnections: 10}, nil)
		if err == nil {
			var info botapi.WebhookInfo
			err = a.bot.Call(ctx, "getWebhookInfo", map[string]any{}, &info)
			if err == nil && info.URL == a.cfg.WebhookURL {
				a.log.Info("webhook_set", "code", "webhook_set")
				return
			}
		}
		a.log.Warn("webhook_setup_failed", "code", "webhook_setup_failed", "kind", string(botapi.KindOf(err)))
		select {
		case <-ctx.Done():
		case <-time.After(30 * time.Second):
		}
	}
}

func (a *app) rewrapLoop(ctx context.Context) {
	t := time.NewTicker(keystore.RewrapEvery)
	defer t.Stop()
	for {
		remaining, err := a.store.Rewrap(ctx, a.pool)
		if err != nil && ctx.Err() == nil {
			a.log.Warn("rewrap_failed", "code", "rewrap_failed")
		} else if err == nil {
			a.metrics.Set("doxland_keys_rewrap_remaining", float64(remaining), "tgbot")
		}
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
	}
}

func (a *app) relayLoop(ctx context.Context) {
	t := time.NewTicker(relayEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
		if _, err := a.stars.RelayOnce(ctx); err != nil && ctx.Err() == nil {
			a.log.Warn("relay_failed", "code", "relay_failed")
		}
	}
}

func (a *app) reconcileLoop(ctx context.Context) {
	t := time.NewTicker(reconcileTGS)
	defer t.Stop()
	for {
		if err := a.stars.Reconcile(ctx); err != nil && ctx.Err() == nil {
			a.log.Warn("stars_reconcile_failed", "code", "stars_reconcile_failed", "kind", string(botapi.KindOf(err)))
		}
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
	}
}

func (a *app) maintenance(ctx context.Context) {
	gauges := time.NewTicker(gaugeEvery)
	nonces := time.NewTicker(nonceEvery)
	defer gauges.Stop()
	defer nonces.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-gauges.C:
			a.gauges(ctx)
		case <-nonces.C:
			now := time.Now().UTC()
			if err := httpapi.NonceCleanup(ctx, a.pool, now); err != nil && ctx.Err() == nil {
				a.log.Warn("cleanup_failed", "code", "cleanup_failed", "step", "nonces")
			}
			if _, err := a.pool.Exec(ctx, "DELETE FROM widget_replays WHERE expires_at < $1", now); err != nil && ctx.Err() == nil {
				a.log.Warn("cleanup_failed", "code", "cleanup_failed", "step", "widget_replays")
			}
		}
	}
}

func (a *app) gauges(ctx context.Context) {
	if lanes, err := updates.Pending(ctx, a.pool); err == nil {
		for lane, n := range lanes {
			a.metrics.Set("doxland_tg_updates_pending", float64(n), lane)
		}
	}
	if scopes, err := sender.Pending(ctx, a.pool); err == nil {
		for scope, n := range scopes {
			a.metrics.Set("doxland_tg_ops_pending", float64(n), scope)
		}
	}
	if err := a.announcer.Gauges(ctx); err != nil && ctx.Err() == nil {
		a.log.Warn("gauges_failed", "code", "gauges_failed")
	}
}

func nextAt(now time.Time, hour, minute int) time.Time {
	t := time.Date(now.Year(), now.Month(), now.Day(), hour, minute, 0, 0, time.UTC)
	if !t.After(now) {
		t = t.Add(24 * time.Hour)
	}
	return t
}

type dailyJob struct {
	hour, minute int
	at           time.Time
	run          func(context.Context)
}

func scheduleDaily(jobs []dailyJob, now time.Time) {
	for i := range jobs {
		jobs[i].at = nextAt(now, jobs[i].hour, jobs[i].minute)
	}
}

func earliestDaily(jobs []dailyJob) int {
	return slices.IndexFunc(jobs, func(j dailyJob) bool {
		return !slices.ContainsFunc(jobs, func(o dailyJob) bool { return o.at.Before(j.at) })
	})
}

func (a *app) daily(ctx context.Context) {
	jobs := []dailyJob{
		{hour: 3, minute: 20, run: func(ctx context.Context) {
			if err := a.announcer.RefreshLinked(ctx, refreshPace); err != nil && ctx.Err() == nil {
				a.log.Warn("links_refresh_failed", "code", "links_refresh_failed")
			}
		}},
		{hour: 4, minute: 10, run: func(ctx context.Context) {
			if err := a.announcer.Resync(ctx); err != nil && ctx.Err() == nil {
				a.log.Warn("resync_failed", "code", "resync_failed")
			}
		}},
		{hour: 4, minute: 40, run: a.cleanup},
	}
	scheduleDaily(jobs, time.Now().UTC())
	for {
		i := earliestDaily(jobs)
		select {
		case <-ctx.Done():
			return
		case <-time.After(time.Until(jobs[i].at)):
		}
		jobs[i].run(ctx)
		jobs[i].at = nextAt(time.Now().UTC(), jobs[i].hour, jobs[i].minute)
	}
}

func (a *app) cleanup(ctx context.Context) {
	now := time.Now().UTC()
	steps := []struct {
		name string
		run  func() error
	}{
		{"updates", func() error { return updates.Cleanup(ctx, a.pool, now) }},
		{"ops", func() error { return sender.Cleanup(ctx, a.pool, now) }},
		{"announcements", func() error { return a.announcer.Retention(ctx, now) }},
		{"invoice_links", func() error { return a.stars.Cleanup(ctx) }},
		{"link_tokens", func() error {
			_, err := a.pool.Exec(ctx, "DELETE FROM link_tokens WHERE expires_at < $1", now.Add(-24*time.Hour))
			return err
		}},
		{"pay_reports", func() error {
			_, err := a.pool.Exec(ctx, `DELETE FROM pay_reports WHERE (state = 'done' AND done_at < $1) OR (state = 'dead' AND done_at < $2)`,
				now.Add(-7*24*time.Hour), now.Add(-90*24*time.Hour))
			return err
		}},
		{"keys", func() error { return keystore.Retention(ctx, a.pool, now, idleDays*24*time.Hour) }},
	}
	for _, s := range steps {
		if err := s.run(); err != nil && ctx.Err() == nil {
			a.log.Warn("cleanup_failed", "code", "cleanup_failed", "step", s.name)
		}
	}
}

func (a *app) status(ctx context.Context) (map[string]any, error) {
	lanes, err := updates.Pending(ctx, a.pool)
	if err != nil {
		return nil, err
	}
	scopes, err := sender.Pending(ctx, a.pool)
	if err != nil {
		return nil, err
	}
	var lastUpdate, lastPost, synced, paused *time.Time
	var channelID *int64
	var rights bool
	var after int64
	var queued int64
	err = a.pool.QueryRow(ctx, `SELECT (SELECT max(received_at) FROM updates), (SELECT max(sent_at) FROM channel_messages),
s.feed_synced_at, s.channel_paused_until, s.channel_id, s.channel_rights_ok, s.feed_after,
(SELECT count(*) FROM announcements WHERE state = 'queued')
FROM bot_state s WHERE s.id = 1`).Scan(&lastUpdate, &lastPost, &synced, &paused, &channelID, &rights, &after, &queued)
	if err != nil {
		return nil, err
	}
	now := time.Now().UTC()
	if p := a.sender.ChannelPausedUntil(); p != nil && (paused == nil || p.After(*paused)) {
		paused = p
	}
	if paused != nil && !paused.After(now) {
		paused = nil
	}
	var lag any
	if synced != nil {
		lag = max(0, int64(now.Sub(*synced).Seconds()))
	}
	opt := func(t *time.Time) any {
		if t == nil {
			return nil
		}
		return t.UTC().Format("2006-01-02T15:04:05Z")
	}
	var id any
	if channelID != nil {
		id = *channelID
	}
	return map[string]any{
		"mode":            a.cfg.Mode,
		"last_update_at":  opt(lastUpdate),
		"updates_pending": map[string]any{"payment": lanes[updates.LanePayment], "interactive": lanes[updates.LaneInteractive], "background": lanes[updates.LaneBackground]},
		"ops_pending":     map[string]any{"channel": scopes["channel"], "private": scopes["private"], "probe": scopes["probe"]},
		"channel":         map[string]any{"id": id, "rights_ok": rights && a.st.rightsOK.Load(), "paused_until": opt(paused), "last_post_at": opt(lastPost), "queued": queued},
		"feed":            map[string]any{"after": after, "lag_seconds": lag},
		"stars":           map[string]any{"enabled": a.cfg.StarsEnabled},
		"announce":        map[string]any{"enabled": a.cfg.AnnounceEnabled},
	}, nil
}
