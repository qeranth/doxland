package main

import (
	"context"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"golang.org/x/sys/unix"

	"doxland/tgbot/internal/announce"
	"doxland/tgbot/internal/botapi"
	"doxland/tgbot/internal/channel"
	"doxland/tgbot/internal/commands"
	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/coreclient"
	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/httpapi"
	"doxland/tgbot/internal/i18n"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/links"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/migrate"
	"doxland/tgbot/internal/notify"
	"doxland/tgbot/internal/payclient"
	"doxland/tgbot/internal/rpc"
	"doxland/tgbot/internal/sender"
	"doxland/tgbot/internal/sign"
	"doxland/tgbot/internal/stars"
	"doxland/tgbot/internal/updates"
	"doxland/tgbot/internal/widget"
	"doxland/tgbot/migrations"
)

type state struct {
	botID       atomic.Int64
	botUsername atomic.Value
	channelID   atomic.Int64
	channelUser atomic.Value
	rightsOK    atomic.Bool
	revoked     atomic.Bool
	leader      atomic.Bool
	recheck     chan struct{}
}

func (s *state) username() string {
	v, _ := s.botUsername.Load().(string)
	return v
}

func (s *state) channelUsername() string {
	v, _ := s.channelUser.Load().(string)
	return v
}

type app struct {
	cfg       *config.Config
	log       *slog.Logger
	metrics   *metrics.Registry
	pool      *db.Pool
	bot       *botapi.Client
	catalog   *i18n.Catalog
	st        *state
	links     *links.Service
	stars     *stars.Service
	announcer *channel.Announcer
	sender    *sender.Sender
	workers   *updates.Workers
	intake    *updates.Intake
	commands  *commands.Bot
	core      *coreclient.Client
	pay       *payclient.Client
	list      []migrate.Migration
	keys      *keyd.Keys
	store     *keystore.Store
	notifier  *notify.Service
}

func serveMain() int {
	if err := unix.Prctl(unix.PR_SET_DUMPABLE, 0, 0, 0, 0); err != nil {
		logger(slog.LevelInfo).Error("dumpable_not_cleared", "code", "dumpable_not_cleared")
		return 1
	}
	cfg, err := config.Load(os.Getenv)
	if err != nil {
		logger(slog.LevelInfo).Error("config_invalid", "code", "config_invalid", "error", err.Error())
		return 1
	}
	log := logger(cfg.LogLevel)
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	a, err := build(ctx, cfg, log)
	if err != nil {
		log.Error("startup_failed", "code", "startup_failed", "error", err.Error())
		return 1
	}
	defer a.pool.Close()
	return a.serve(ctx)
}

var errIdentity = errors.New("the bot token belongs to another bot")

func build(ctx context.Context, cfg *config.Config, log *slog.Logger) (*app, error) {
	catalog, err := i18n.Embedded()
	if err != nil {
		return nil, err
	}
	if fb := catalog.Fallback(); len(fb) > 0 {
		log.Info("catalog_fallback", "code", "catalog_fallback", "locales", len(fb))
	}
	list, err := migrate.Load(migrations.Files)
	if err != nil {
		return nil, err
	}
	reg := metrics.New(metrics.Table)
	db.SetObserver(func(mode string, outcome db.Outcome, elapsed time.Duration) {
		reg.Inc("doxland_tg_db_tx_total", mode, string(outcome))
		reg.Observe("doxland_tg_db_tx_seconds", elapsed.Seconds(), mode)
	})
	pool, err := db.Open(ctx, cfg.DatabaseURL, cfg.MaxConnections)
	if err != nil {
		return nil, errors.New("database unavailable")
	}
	cctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	err = migrate.Check(cctx, pool, list)
	cancel()
	if err != nil {
		pool.Close()
		return nil, errors.New("database migrations are not current")
	}
	st := &state{recheck: make(chan struct{}, 1)}
	bot := botapi.New(cfg.APIBase, cfg.BotToken, func(method string, kind botapi.Kind, seconds float64) {
		reg.Inc("doxland_tg_api_calls_total", method, string(kind))
		reg.Observe("doxland_tg_api_seconds", seconds, method)
	})
	bot.SetChannelMatcher(func(chat any) bool {
		switch c := chat.(type) {
		case int64:
			return c != 0 && c == st.channelID.Load()
		case string:
			return strings.EqualFold(c, cfg.Channel)
		}
		return false
	})
	a := &app{cfg: cfg, log: log, metrics: reg, pool: pool, bot: bot, catalog: catalog, st: st, list: list}
	a.keys = &keyd.Keys{Conn: &keyd.Conn{Path: cfg.KeydSocket}, Now: time.Now,
		OnHello: func(state keyd.State, revision uint64, seconds float64) {
			reg.Set("doxland_keyd_state", float64(state), "tgbot")
			reg.Set("doxland_keyd_keyring_revision", float64(revision))
			if state != keyd.StateUnreachable {
				reg.Observe("doxland_keyd_request_seconds", seconds)
			}
		},
		OnError:     func(status string) { reg.Inc("doxland_keyd_errors_total", status) },
		OnTransport: func(stage, kind string) { reg.Inc("doxland_keyd_transport_errors_total", stage, kind) }}
	a.store = &keystore.Store{Keys: a.keys}
	a.keys.PollOnce(ctx)
	if err := a.identify(ctx); err != nil {
		pool.Close()
		return nil, err
	}
	a.wire()
	return a, nil
}

func (a *app) identify(ctx context.Context) error {
	var me botapi.User
	cctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	if err := a.bot.Call(cctx, "getMe", map[string]any{}, &me); err != nil {
		return errors.New("getMe failed: " + string(botapi.KindOf(err)))
	}
	if !strings.EqualFold(me.Username, a.cfg.BotUsername) || me.ID <= 0 || !me.IsBot {
		return errIdentity
	}
	a.st.botID.Store(me.ID)
	a.st.botUsername.Store(me.Username)
	_, err := a.pool.Exec(ctx, `INSERT INTO bot_state (id, bot_id, bot_username, updated_at) VALUES (1, $1, $2, $3)
ON CONFLICT (id) DO UPDATE SET bot_id = EXCLUDED.bot_id, bot_username = EXCLUDED.bot_username, updated_at = EXCLUDED.updated_at`,
		me.ID, me.Username, time.Now().UTC())
	if err != nil {
		return errors.New("bot state not writable")
	}
	var channelID *int64
	var rights bool
	if err := a.pool.QueryRow(ctx, "SELECT channel_id, channel_rights_ok FROM bot_state WHERE id = 1").Scan(&channelID, &rights); err != nil {
		return err
	}
	if channelID != nil {
		a.st.channelID.Store(*channelID)
		a.st.rightsOK.Store(rights)
	}
	a.st.channelUser.Store(strings.TrimPrefix(a.cfg.Channel, "@"))
	return nil
}

func (a *app) wire() {
	cfg := a.cfg
	now := time.Now
	a.core = coreclient.New(rpc.New(cfg.CoreURL, sign.Signer{Prefix: sign.PrefixCore, KeyID: cfg.CoreKey.ID, Key: cfg.CoreKey.Secret,
		Actor: "service:announcer", ActorName: "-"}))
	a.pay = payclient.New(rpc.New(cfg.PayURL, sign.Signer{Prefix: sign.PrefixPay, KeyID: cfg.PayKey.ID, Key: cfg.PayKey.Secret,
		Actor: "service:tgbot", ActorName: "-"}))
	a.links = &links.Service{Pool: a.pool, Store: a.store, Pepper: cfg.TokenPepper, BotUsername: a.st.username, Now: now,
		OnUsername: func() { a.metrics.Inc("doxland_tg_links_total", "username") }}
	a.sender = &sender.Sender{Pool: a.pool, Bot: a.bot, Links: a.links, Metrics: a.metrics, Log: a.log, Now: now,
		ChatID: a.st.channelID.Load, ProbeChat: cfg.ProbeChatID, Enabled: cfg.AnnounceEnabled, RightsOK: a.st.rightsOK.Load,
		OnForbidden: a.forbidden, OnRevoked: a.revoked, Keys: a.store, Ready: a.keys.Ready}
	a.sender.Init()
	a.stars = &stars.Service{Pool: a.pool, Key: cfg.PayloadKey, BotID: a.st.botID.Load, Bot: a.bot, Pay: a.pay, Catalog: a.catalog,
		Links: a.links, Enabled: cfg.StarsEnabled, Now: now, Metrics: a.metrics, Log: a.log, Wake: a.sender.Wake, Keys: a.store}
	a.sender.Stars = a.stars
	a.announcer = &channel.Announcer{Pool: a.pool, Core: a.core, Links: a.links, Bot: a.bot, Catalog: a.catalog,
		Config: announce.DefaultConfig(cfg.Hold, cfg.Window), Base: cfg.PublicBaseURL, Locale: cfg.ChannelLocale, ChatID: a.st.channelID.Load,
		Metrics: a.metrics, Log: a.log, Now: now, WakeSender: a.sender.Wake, Enabled: cfg.AnnounceEnabled, Keys: a.store}
	a.announcer.Init()
	a.sender.Announcer = a.announcer
	a.commands = &commands.Bot{Pool: a.pool, Bot: a.bot, Catalog: a.catalog, Links: a.links, Stars: a.stars, Pay: a.pay,
		Metrics: a.metrics, Log: a.log, Now: now, Wake: a.sender.Wake, Base: cfg.PublicBaseURL, BotUsername: a.st.username,
		StarsEnabled: cfg.StarsEnabled, ChannelID: a.st.channelID.Load, ProbeChatID: cfg.ProbeChatID, OnChannel: a.requestRecheck, Keys: a.store}
	a.commands.Init()
	a.workers = &updates.Workers{Pool: a.pool, Handle: a.commands.Handle, Metrics: a.metrics, Log: a.log, Now: now, Keys: a.store,
		Ready: a.keys.Ready}
	a.intake = &updates.Intake{PollTimeout: updates.PollTimeout, Pool: a.pool, Bot: a.bot, Metrics: a.metrics, Log: a.log, Now: now,
		Wake: a.workers.Wake, Keys: a.store, Ready: a.keys.Ready}
	a.notifier = &notify.Service{Pool: a.pool, Links: a.links, Keys: a.store, Catalog: a.catalog, Metrics: a.metrics, Log: a.log, Now: now,
		Base: cfg.PublicBaseURL, Wake: a.sender.Wake, Ready: a.keys.Ready, Messages: cfg.Messages,
		Core: rpc.New(cfg.CoreURL, sign.Signer{Prefix: sign.PrefixCore, KeyID: cfg.CoreKey.ID, Key: cfg.CoreKey.Secret,
			Actor: "service:notifier", ActorName: "-"})}
}

func (a *app) forbidden() {
	if a.st.rightsOK.Swap(false) {
		a.metrics.Set("doxland_tg_channel_rights_ok", 0)
		a.log.Error("channel_rights_lost", "code", "channel_rights_lost")
		ctx, cancel := context.WithTimeout(context.Background(), stateWriteTimeout)
		defer cancel()
		if _, err := a.pool.Exec(ctx, "UPDATE bot_state SET channel_rights_ok = false, updated_at = $1 WHERE id = 1",
			time.Now().UTC()); err != nil {
			a.log.Warn("bot_state_write_failed", "code", "bot_state_write_failed")
		}
	}
	a.requestRecheck()
}

func (a *app) revoked() {
	if !a.st.revoked.Swap(true) {
		a.log.Error("bot_token_revoked", "code", "bot_token_revoked")
	}
}

func (a *app) requestRecheck() {
	select {
	case a.st.recheck <- struct{}{}:
	default:
	}
}

func (a *app) ready(ctx context.Context) bool {
	if a.st.revoked.Load() || a.bot.Revoked() {
		return false
	}
	if !a.keys.Ready() {
		return false
	}
	cctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	return migrate.Check(cctx, a.pool, a.list) == nil
}

func listen(addr string) (net.Listener, error) {
	var lc net.ListenConfig
	return lc.Listen(context.Background(), "tcp", addr)
}

func (a *app) serve(ctx context.Context) int {
	routes := &httpapi.Routes{Links: a.links, Stars: a.stars, Catalog: a.catalog, CursorKey: a.cfg.CursorKey,
		ChannelUsername: a.st.channelUsername, Status: a.status, Wake: a.sender.Wake, Keys: a.store,
		Widget: &widget.Service{Pool: a.pool, Links: a.links, BotToken: a.cfg.BotToken, Enabled: a.cfg.LoginWidget, Now: time.Now}}
	internal := httpapi.New(&httpapi.Server{Pool: a.pool, Keys: a.cfg.VerifyKeys, Metrics: a.metrics, Log: a.log, Now: time.Now,
		Ready: a.keys.Ready}, routes)
	servers := []*http.Server{
		httpapi.NewHTTPServer(a.cfg.Addr, internal),
		httpapi.NewHTTPServer(a.cfg.MetricsAddr, &httpapi.Health{Metrics: a.metrics, Ready: a.ready}),
	}
	if a.cfg.Mode == config.ModeWebhook {
		servers = append(servers, httpapi.NewHTTPServer(a.cfg.WebhookAddr, httpapi.NewWebhook(a.cfg.WebhookSecret, a.intake.Webhook, a.metrics,
			a.log)))
	}
	listeners := make([]net.Listener, 0, len(servers))
	for _, s := range servers {
		l, err := listen(s.Addr)
		if err != nil {
			a.log.Error("listen_failed", "code", "listen_failed", "addr", s.Addr)
			for _, open := range listeners {
				_ = open.Close()
			}
			return 1
		}
		listeners = append(listeners, l)
	}
	var wg sync.WaitGroup
	for i, s := range servers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := s.Serve(listeners[i]); err != nil && !errors.Is(err, http.ErrServerClosed) {
				a.log.Error("server_failed", "code", "server_failed", "addr", s.Addr)
			}
		}()
	}
	a.log.Info("started", "code", "started", "mode", a.cfg.Mode)
	loops, stopLoops := context.WithCancel(context.Background())
	pollDone := make(chan struct{})
	go func() {
		defer close(pollDone)
		a.keys.Poll(loops)
	}()
	leaderDone := make(chan struct{})
	go func() {
		defer close(leaderDone)
		db.NewLeader(a.pool, func(on bool) {
			a.st.leader.Store(on)
			v := 0.0
			if on {
				v = 1
			}
			a.metrics.Set("doxland_tg_leader", v)
		}).Run(loops, a.lead)
	}()
	<-ctx.Done()
	a.log.Info("stopping", "code", "stopping")
	shutdown, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	for _, s := range servers {
		_ = s.Shutdown(shutdown)
	}
	stopLoops()
	select {
	case <-leaderDone:
	case <-time.After(5 * time.Second):
		a.log.Warn("loops_slow_to_stop", "code", "loops_slow_to_stop")
	}
	<-pollDone
	wg.Wait()
	return 0
}
