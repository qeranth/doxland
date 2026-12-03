package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"sync"
	"syscall"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/chains/evm"
	"doxland/pay/internal/chains/solana"
	"doxland/pay/internal/chains/ton"
	"doxland/pay/internal/chains/tron"
	"doxland/pay/internal/chains/utxo"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/config"
	"doxland/pay/internal/db"
	"doxland/pay/internal/httpapi"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/keyd"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/metrics"
	"doxland/pay/internal/migrate"
	"doxland/pay/internal/operator"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/outbox"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/sign"
	"doxland/pay/internal/tgclient"
	"doxland/pay/internal/upstream"
	"doxland/pay/internal/watcher"
)

func main() { os.Exit(run(os.Args[1:])) }

func newLogger(level slog.Level) *slog.Logger {
	return slog.New(slog.NewJSONHandler(os.Stderr, &slog.HandlerOptions{Level: level, ReplaceAttr: func(groups []string, a slog.Attr) slog.Attr {
		if len(groups) == 0 && a.Key == slog.TimeKey {
			return slog.String("ts", a.Value.Time().UTC().Format("2006-01-02T15:04:05.000Z"))
		}
		if len(groups) == 0 && a.Key == slog.LevelKey {
			return slog.String("level", map[slog.Level]string{slog.LevelDebug: "debug", slog.LevelInfo: "info",
				slog.LevelWarn: "warn", slog.LevelError: "error"}[a.Value.Any().(slog.Level)])
		}
		return a
	}})).With("service", "pay")
}

func fail(log *slog.Logger, msg string, err error) int {
	var ce *config.Error
	if errors.As(err, &ce) {
		log.Error(msg, "var", ce.Var)
		return 1
	}
	log.Error(msg)
	return 1
}

func run(args []string) int {
	boot := newLogger(slog.LevelInfo)
	if len(args) == 0 {
		return serve(boot)
	}
	switch args[0] {
	case "migrate":
		return runMigrate(boot)
	case "vectors":
		out, err := sign.Vectors()
		if err != nil {
			return fail(boot, "vectors_failed", err)
		}
		if len(args) == 2 {
			if err := os.WriteFile(args[1], out, 0o644); err != nil {
				return fail(boot, "vectors_write_failed", err)
			}
			return 0
		}
		_, _ = os.Stdout.Write(out)
		return 0
	case "registry":
		if len(args) != 2 || args[1] != "show" {
			fmt.Fprintln(os.Stderr, "usage: doxland-pay registry show")
			return operator.ExitUsage
		}
		reg, err := registry.New(os.Getenv("DOXLAND_PAY_EXTRA_TOKENS"))
		if err != nil {
			return fail(boot, "registry_invalid", &config.Error{Var: "DOXLAND_PAY_EXTRA_TOKENS"})
		}
		fmt.Print(reg.Show())
		return 0
	case "invariants":
		if len(args) == 2 && args[1] == "check" {
			return checkInvariants(boot)
		}
	}
	return operate(boot, args)
}

func operatorName() string {
	if name := os.Getenv("SUDO_USER"); name != "" {
		return name
	}
	return os.Getenv("USER")
}

func checkInvariants(log *slog.Logger) int {
	url, err := config.CheckURL(os.Getenv)
	if err != nil {
		return fail(log, "config_invalid", err)
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	pool, err := db.Open(ctx, url, 2)
	if err != nil {
		return fail(log, "db_unavailable", err)
	}
	defer pool.Close()
	env := &operator.Env{Pool: pool, Clock: clock.Real{}, Out: os.Stdout, Actor: audit.Operator(operatorName())}
	return env.Invariants(ctx, []string{"check"})
}

func runMigrate(log *slog.Logger) int {
	url, err := config.MigrateURL(os.Getenv)
	if err != nil {
		return fail(log, "config_invalid", err)
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	conn, err := pgx.Connect(ctx, url)
	if err != nil {
		log.Error("migrate_connect_failed")
		return 1
	}
	defer conn.Close(context.WithoutCancel(ctx))
	n, err := migrate.Run(ctx, conn, clock.Real{}.Now)
	if err != nil {
		log.Error("migrate_failed", "kind", db.Code(err))
		return 1
	}
	log.Info("migrated", "applied", n)
	return 0
}

func operate(log *slog.Logger, args []string) int {
	cfg, err := config.Load(os.Getenv)
	if err != nil {
		return fail(log, "config_invalid", err)
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	pool, err := db.Open(ctx, cfg.DatabaseURL, 2)
	if err != nil {
		return fail(log, "db_unavailable", err)
	}
	defer pool.Close()
	keys := newKeys(cfg, metrics.New())
	keys.Keys.PollOnce(ctx)
	defer keys.Keys.Conn.Close()
	env := &operator.Env{Cfg: cfg, Pool: pool, Clock: clock.Real{}, Keys: keys, Out: os.Stdout, Actor: audit.Operator(operatorName()),
		Terminal: operator.StdinTerminal}
	svc := &payments.Service{Pool: pool, Clock: clock.Real{}, Cfg: cfg, Reg: cfg.Registry, Log: log, Keys: keys}
	env.Rescan = func(ctx context.Context, network string, from int64, reason string, actor audit.Actor) error {
		w := buildWatchers(cfg, svc, pool, log, nil)[network]
		if w == nil {
			return errors.New("network not configured")
		}
		return w.Rescan(ctx, from, reason, actor)
	}
	switch {
	case len(args) >= 2 && args[0] == "address" && args[1] == "set":
		return env.AddressSet(ctx, args[2:])
	case len(args) >= 2 && args[0] == "xpub" && args[1] == "set":
		return env.XpubSet(ctx, args[2:])
	case len(args) >= 2 && args[0] == "token" && args[1] == "add":
		return env.TokenAdd(ctx, args[2:])
	case len(args) == 1 && args[0] == "pins":
		return env.Pins(ctx)
	case len(args) == 1 && args[0] == "status":
		return env.Status(ctx, svc)
	case len(args) >= 2 && (args[0] == "network" || args[0] == "asset"):
		return env.Switch(ctx, args[0], args[1], args[2:])
	case args[0] == "rescan":
		return env.RescanCmd(ctx, args[1:])
	case args[0] == "invariants":
		return env.Invariants(ctx, args[1:])
	case len(args) == 2 && args[0] == "audit" && args[1] == "verify":
		return env.AuditVerify(ctx)
	}
	fmt.Fprintln(os.Stderr, "usage: doxland-pay [migrate|vectors|registry show|address set|xpub set|token add|pins|status|network|asset|rescan|invariants|audit verify]")
	return operator.ExitUsage
}

func buildWatchers(cfg *config.Config, svc *payments.Service, pool *pgxpool.Pool, log *slog.Logger, m *metrics.Registry) map[string]*watcher.Watcher {
	client := upstream.NewHTTPClient(cfg.DialControl(), 15*time.Second)
	out := map[string]*watcher.Watcher{}
	for _, nw := range registry.Networks {
		urls, ok := cfg.RPC[nw.Code]
		if !ok {
			continue
		}
		lists := [2]*upstream.List{
			upstream.NewList(nw.Code+":a", urls[0], cfg.RPCSpacing, client, 4<<20),
			upstream.NewList(nw.Code+":b", urls[1], cfg.RPCSpacing, client, 4<<20),
		}
		var chain chains.Chain
		switch nw.Family {
		case registry.EVM:
			chain = evm.New(nw, cfg.Registry, lists)
		case registry.Tron:
			chain = tron.New(nw, cfg.Registry, lists)
		case registry.Solana:
			chain = solana.New(nw, cfg.Registry, lists, time.Now)
		case registry.TON:
			chain = ton.New(nw, cfg.Registry, lists, time.Now)
		case registry.UTXO:
			chain = utxo.New(nw, cfg.Registry, lists, cfg.UTXOMinBits[nw.Code])
		}
		w := &watcher.Watcher{Network: nw, Chain: chain, Svc: svc, Pool: pool, Clock: clock.Real{}, Log: log}
		if m != nil {
			w.Hooks = watcherHooks(m)
		}
		out[nw.Code] = w
	}
	return out
}

func watcherHooks(m *metrics.Registry) watcher.Hooks {
	states := []string{"ok", "degraded", "lagging", "down", "disabled"}
	return watcher.Hooks{
		State: func(network, state string, head, lag int64, lastOK time.Time) {
			for _, s := range states {
				v := 0.0
				if s == state {
					v = 1
				}
				m.Set("doxland_pay_watcher_state", v, network, s)
			}
			m.Set("doxland_pay_watcher_lag_blocks", float64(lag), network)
			if !lastOK.IsZero() {
				m.Set("doxland_pay_watcher_last_ok_timestamp_seconds", float64(lastOK.Unix()), network)
			}
		},
		Error: func(network, endpoint, kind string) {
			m.Inc("doxland_pay_watcher_errors_total", network, endpoint, kind)
		},
		Reorg:    func(network string) { m.Inc("doxland_pay_reorgs_total", network) },
		Disputed: func(network string, n int64) { m.Set("doxland_pay_disputed", float64(n), network) },
	}
}

func serviceHooks(m *metrics.Registry) payments.Hooks {
	return payments.Hooks{
		Order: func(product, method, result string) { m.Inc("doxland_pay_orders_total", product, method, result) },
		Credited: func(method string, cents, stars int64) {
			if cents > 0 {
				m.Add("doxland_pay_credited_cents_total", float64(cents), method)
			}
			if stars > 0 {
				m.Add("doxland_pay_credited_stars_total", float64(stars))
			}
		},
		Refund:   func(method, result string) { m.Inc("doxland_pay_refunds_total", method, result) },
		Transfer: func(network, asset, state string) { m.Inc("doxland_pay_transfers_total", network, asset, state) },
		Reorg: func(network string, postFinal bool) {
			if postFinal {
				m.Inc("doxland_pay_post_final_reorgs_total", network)
			}
		},
	}
}

func cryptoReady(ctx context.Context, cfg *config.Config, pool *pgxpool.Pool) (bool, error) {
	rows, err := pool.Query(ctx, `SELECT network FROM network_switches WHERE enabled`)
	if err != nil {
		return false, err
	}
	enabled, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return false, err
	}
	for _, network := range enabled {
		nw, _ := registry.NetworkByCode(network)
		if nw.Family == registry.UTXO {
			x, ok, err := payments.ActiveXpub(ctx, pool, network, false)
			if err != nil {
				return false, err
			}
			if ok && payments.CheckXpub(cfg, x) == payments.IntegrityOK {
				return true, nil
			}
			continue
		}
		a, ok, err := payments.ActiveAddress(ctx, pool, network)
		if err != nil {
			return false, err
		}
		if ok && payments.CheckAddress(cfg, a) == payments.IntegrityOK {
			return true, nil
		}
	}
	return false, nil
}

func serve(boot *slog.Logger) int {
	cfg, err := config.Load(os.Getenv)
	if err != nil {
		return fail(boot, "config_invalid", err)
	}
	log := newLogger(cfg.LogLevel)
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	if err := cfg.CheckResolved(ctx); err != nil {
		return fail(log, "config_invalid", err)
	}
	pool, err := db.Open(ctx, cfg.DatabaseURL, cfg.MaxConns)
	if err != nil {
		return fail(log, "db_unavailable", err)
	}
	defer pool.Close()
	startCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
	err = migrate.Check(startCtx, pool)
	cancel()
	if errors.Is(err, migrate.ErrUnknown) || errors.Is(err, migrate.ErrEdited) {
		log.Error("migrations_refused")
		return 1
	}
	if err != nil {
		log.Warn("migrations_not_current")
	}
	if cfg.CryptoEnabled {
		readyCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
		ok, err := cryptoReady(readyCtx, cfg, pool)
		cancel()
		if err != nil || !ok {
			return fail(log, "config_invalid", &config.Error{Var: "DOXLAND_PAY_CRYPTO_ENABLED"})
		}
	}
	m := metrics.New()
	db.SetObserver(func(mode string, outcome db.Outcome, elapsed time.Duration) {
		m.Add("doxland_pay_db_tx_total", 1, mode, string(outcome))
		m.Observe("doxland_pay_db_tx_seconds", elapsed.Seconds(), mode)
	})
	clk := clock.Real{}
	keys := newKeys(cfg, m)
	coreClient := sign.NewClient(cfg.CoreURL, sign.PrefixCore, cfg.CoreKeyID, cfg.CoreKey, "service:pay")
	tgClient := sign.NewClient(cfg.TgURL, sign.PrefixTg, cfg.TgKeyID, cfg.TgKey, "service:pay")
	svc := &payments.Service{Pool: pool, Clock: clk, Cfg: cfg, Reg: cfg.Registry, Log: log, Stars: tgclient.Client{C: tgClient},
		Keys: keys, Metrics: serviceHooks(m)}
	watchers := buildWatchers(cfg, svc, pool, log, m)
	runner := &invariants.Runner{Pool: pool, Clock: clk, Keys: keys, Observe: func(res invariants.Result, at time.Time) {
		m.Set("doxland_pay_invariant_violations", float64(len(res.Violations)))
		m.Set("doxland_pay_invariant_last_run_timestamp_seconds", float64(at.Unix()))
	}}
	relay := &outbox.Relay{Pool: pool, Core: coreClient, Tg: tgClient, Clock: clk, Log: log,
		Pushed: func(result string) { m.Inc("doxland_pay_outbox_pushed_total", result) },
		Pruned: func(rows int64) { m.Add("doxland_pay_outbox_pruned_total", float64(rows)) }}
	priceClient := upstream.NewHTTPClient(cfg.DialControl(), 5*time.Second)
	orc := &oracle.Oracle{Pool: pool, URLs: cfg.PriceURLs, Client: priceClient, Clock: clk, Log: log,
		Observe: func(s oracle.Snapshot) {
			for _, st := range []string{"live", "stale", "disagree", "depeg"} {
				v := 0.0
				if st == s.State {
					v = 1
				}
				m.Set("doxland_pay_oracle_state", v, s.Asset, st)
			}
		}}
	leader := &db.Leader{URL: cfg.DatabaseURL, Key: 0, Log: log}
	api := &httpapi.Server{Cfg: cfg, Svc: svc, Pool: pool, Clock: clk, Log: log, Metrics: m, Invariants: runner, Watchers: watchers}
	ready := func(ctx context.Context) error {
		var writable bool
		if err := pool.QueryRow(ctx, `SELECT NOT pg_is_in_recovery()`).Scan(&writable); err != nil || !writable {
			m.Set("doxland_pay_db_up", 0)
			return errors.New("database")
		}
		m.Set("doxland_pay_db_up", 1)
		if !leader.Known() {
			return errors.New("leader")
		}
		return migrate.Check(ctx, pool)
	}
	apiServer := &http.Server{Addr: cfg.Addr, Handler: api.Handler(), ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 10 * time.Second,
		WriteTimeout: 15 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 64 << 10,
		ErrorLog: slog.NewLogLogger(slog.DiscardHandler, slog.LevelError)}
	metricsServer := &http.Server{Addr: cfg.MetricsAddr, Handler: httpapi.MetricsHandler(m, ready), ReadHeaderTimeout: 5 * time.Second,
		ErrorLog: slog.NewLogLogger(slog.DiscardHandler, slog.LevelError)}
	listeners := map[*http.Server]net.Listener{}
	for _, s := range []*http.Server{apiServer, metricsServer} {
		ln, err := net.Listen("tcp", s.Addr)
		if err != nil {
			log.Error("listen_failed", "addr", s.Addr)
			return 1
		}
		listeners[s] = ln
	}
	for s, ln := range listeners {
		go func(s *http.Server, ln net.Listener) { _ = s.Serve(ln) }(s, ln)
	}
	log.Info("started", "addr", cfg.Addr, "metrics", cfg.MetricsAddr)
	loopsCtx, stopLoops := context.WithCancel(context.Background())
	var loops sync.WaitGroup
	loops.Add(3)
	go func() {
		defer loops.Done()
		keys.Keys.Poll(loopsCtx)
	}()
	go func() {
		defer loops.Done()
		leader.Run(loopsCtx, func(lctx context.Context) {
			m.Set("doxland_pay_leader", 1)
			defer m.Set("doxland_pay_leader", 0)
			var jobs sync.WaitGroup
			jobs.Go(func() { keyJobs(lctx, log, keys, pool, m) })
			lead(lctx, log, svc, watchers, orc, relay, runner, pool, cfg, m)
			jobs.Wait()
		})
	}()
	go func() {
		defer loops.Done()
		every(loopsCtx, 15*time.Second, func(ctx context.Context) error { return stats(ctx, pool, m) })
	}()
	<-ctx.Done()
	log.Info("stopping")
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	for name, srv := range map[string]*http.Server{"api": apiServer, "metrics": metricsServer} {
		if err := srv.Shutdown(shutdownCtx); err != nil {
			log.Warn("shutdown_incomplete", "listener", name)
		}
	}
	cancel()
	stopLoops()
	done := make(chan struct{})
	go func() { loops.Wait(); close(done) }()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		log.Warn("loops_did_not_stop")
	}
	return 0
}

func every(ctx context.Context, d time.Duration, fn func(context.Context) error) {
	timer := time.NewTimer(0)
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-timer.C:
		}
		runCtx, cancel := context.WithTimeout(ctx, max(d, 30*time.Second))
		_ = fn(runCtx)
		cancel()
		timer.Reset(d)
	}
}

func lead(ctx context.Context, log *slog.Logger, svc *payments.Service, watchers map[string]*watcher.Watcher, orc *oracle.Oracle,
	relay *outbox.Relay, runner *invariants.Runner, pool *pgxpool.Pool, cfg *config.Config, m *metrics.Registry) {
	var wg sync.WaitGroup
	start := func(name string, d time.Duration, fn func(context.Context) error) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			every(ctx, d, func(c context.Context) error {
				err := fn(c)
				if err != nil && ctx.Err() == nil {
					log.Warn("loop_failed", "loop", name, "kind", errKind(err))
				}
				return err
			})
		}()
	}
	for _, w := range watchers {
		wg.Add(1)
		go func(w *watcher.Watcher) {
			defer wg.Done()
			w.Run(ctx)
		}(w)
		start("claims", 10*time.Second, w.CheckClaims)
	}
	start("oracle", time.Minute, orc.Round)
	start("oracle_prune", time.Hour, orc.Prune)
	start("relay", time.Second, relay.Tick)
	start("relay_prune", time.Hour, relay.Prune)
	start("sweeper", 10*time.Second, svc.Sweep)
	start("invariants", time.Hour, func(c context.Context) error {
		_, err := runner.Run(c, audit.System)
		return err
	})
	start("anti_entropy", 15*time.Minute, func(c context.Context) error {
		_, err := relay.AntiEntropy(c, false)
		return err
	})
	start("anti_entropy_daily", time.Minute, func(c context.Context) error {
		now := time.Now().UTC()
		if now.Hour() != 3 || now.Minute() != 40 {
			return nil
		}
		_, err := relay.AntiEntropy(c, true)
		return err
	})
	start("retention", time.Minute, func(c context.Context) error {
		now := time.Now().UTC()
		if _, err := pool.Exec(c, `DELETE FROM nonces WHERE expires_at < $1`, now); err != nil {
			return err
		}
		_, err := pool.Exec(c, `DELETE FROM claims WHERE created_at < $1 AND checked_at IS NOT NULL`, now.AddDate(-1, 0, 0))
		return err
	})
	start("integrity", 10*time.Minute, func(c context.Context) error {
		for _, nw := range registry.Networks {
			ok := 1.0
			if nw.Family == registry.UTXO {
				x, has, err := payments.ActiveXpub(c, pool, nw.Code, false)
				if err != nil {
					return err
				}
				if !has {
					continue
				}
				if payments.CheckXpub(cfg, x) != payments.IntegrityOK {
					ok = 0
					log.Error("address_integrity_failed", "network", nw.Code)
				}
			} else {
				a, has, err := payments.ActiveAddress(c, pool, nw.Code)
				if err != nil {
					return err
				}
				if !has {
					continue
				}
				if payments.CheckAddress(cfg, a) != payments.IntegrityOK {
					ok = 0
					log.Error("address_integrity_failed", "network", nw.Code)
				}
			}
			m.Set("doxland_pay_address_integrity", ok, nw.Code)
		}
		return nil
	})
	wg.Wait()
}

func errKind(err error) string {
	if c := db.Code(err); c != "" {
		return "db_" + c
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return "timeout"
	}
	return string(upstream.KindOf(err))
}

func stats(ctx context.Context, pool *pgxpool.Pool, m *metrics.Registry) error {
	type gauge struct {
		name string
		sql  string
	}
	for _, g := range []gauge{
		{"doxland_pay_orders_open", `SELECT method, count(*) FROM orders WHERE state IN ('open', 'underpaid') GROUP BY method`},
		{"doxland_pay_review_open", `SELECT kind, count(*) FROM review_items WHERE state = 'open' GROUP BY kind`},
		{"doxland_pay_outbox_pending", `SELECT target, count(*) FROM outbox WHERE state = 'queued' GROUP BY target`},
		{"doxland_pay_outbox_dead", `SELECT target, count(*) FROM outbox WHERE state = 'dead' GROUP BY target`},
	} {
		rows, err := pool.Query(ctx, g.sql)
		if err != nil {
			return err
		}
		m.Reset(g.name)
		for rows.Next() {
			var label string
			var n int64
			if err := rows.Scan(&label, &n); err != nil {
				rows.Close()
				return err
			}
			m.Set(g.name, float64(n), label)
		}
		rows.Close()
	}
	for _, g := range []gauge{
		{"doxland_pay_invoices_open", `SELECT network, asset, count(*) FROM invoices WHERE state IN ('open', 'confirming') GROUP BY network, asset`},
		{"doxland_pay_reservations_live", `SELECT network, asset, count(*) FROM amount_reservations WHERE released_at IS NULL GROUP BY network, asset`},
	} {
		rows, err := pool.Query(ctx, g.sql)
		if err != nil {
			return err
		}
		m.Reset(g.name)
		for rows.Next() {
			var a, b string
			var n int64
			if err := rows.Scan(&a, &b, &n); err != nil {
				rows.Close()
				return err
			}
			m.Set(g.name, float64(n), a, b)
		}
		rows.Close()
	}
	var oldest *time.Time
	if err := pool.QueryRow(ctx, `SELECT min(created_at) FROM review_items WHERE state = 'open'`).Scan(&oldest); err != nil {
		return err
	}
	age := 0.0
	if oldest != nil {
		age = time.Since(*oldest).Seconds()
	}
	m.Set("doxland_pay_review_oldest_seconds", age)
	rows, err := pool.Query(ctx, `SELECT x.network, x.gap_limit, x.next_index, COALESCE(max(d.idx) FILTER (WHERE d.state = 'used'), -1)
        FROM xpubs x LEFT JOIN derived_addresses d ON d.xpub_id = x.id WHERE x.state = 'active' GROUP BY x.id`)
	if err != nil {
		return err
	}
	for rows.Next() {
		var network string
		var gap, next, used int64
		if err := rows.Scan(&network, &gap, &next, &used); err != nil {
			rows.Close()
			return err
		}
		m.Set("doxland_pay_gap_used_ratio", float64(next-1-used)/float64(gap), network)
	}
	rows.Close()
	rows, err = pool.Query(ctx, `SELECT asset, computed_at FROM rate_snapshots`)
	if err != nil {
		return err
	}
	for rows.Next() {
		var asset string
		var at time.Time
		if err := rows.Scan(&asset, &at); err != nil {
			rows.Close()
			return err
		}
		m.Set("doxland_pay_oracle_age_seconds", time.Since(at).Seconds(), asset)
	}
	rows.Close()
	return nil
}

func newKeys(cfg *config.Config, m *metrics.Registry) *keystore.Store {
	return &keystore.Store{Keys: &keyd.Keys{Conn: &keyd.Conn{Path: cfg.KeydSocket}, Now: time.Now,
		OnHello: func(state keyd.State, revision uint64, seconds float64) {
			m.Set("doxland_keyd_state", float64(state), "pay")
			m.Set("doxland_keyd_keyring_revision", float64(revision))
			if state != keyd.StateUnreachable {
				m.Observe("doxland_keyd_request_seconds", seconds)
			}
		},
		OnError:     func(status string) { m.Add("doxland_keyd_errors_total", 1, status) },
		OnTransport: func(stage, kind string) { m.Add("doxland_keyd_transport_errors_total", 1, stage, kind) },
	}}
}

func keyJobs(ctx context.Context, log *slog.Logger, keys *keystore.Store, pool *pgxpool.Pool, m *metrics.Registry) {
	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		failures := 0
		timer := time.NewTimer(time.Minute)
		defer timer.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-timer.C:
			}
			wait := keystore.RewrapEvery
			if keys.Ready() {
				runCtx, cancel := context.WithTimeout(ctx, 2*time.Minute)
				report, err := keys.Rewrap(runCtx, pool)
				cancel()
				m.Add("doxland_keys_rewrap_total", float64(report.Moved), "pay", "moved")
				m.Add("doxland_keys_rewrap_total", float64(report.Skipped), "pay", "skipped")
				m.Add("doxland_keys_rewrap_total", float64(report.Failed), "pay", "failed")
				var remaining int64
				for _, n := range report.Remaining {
					remaining += n
				}
				m.Set("doxland_keys_rewrap_remaining", float64(remaining), "pay")
				if err != nil && ctx.Err() == nil {
					failures++
					wait = keystore.RewrapDelay(err, failures)
					log.Warn("loop_failed", "loop", "keys_rewrap", "kind", errKind(err))
				} else {
					failures = 0
				}
			}
			timer.Reset(wait)
		}
	}()
	go func() {
		defer wg.Done()
		every(ctx, keystore.ResealEvery, func(c context.Context) error {
			if !keys.Ready() {
				return nil
			}
			report, err := keys.Reseal(c, pool)
			m.Add("doxland_pay_reseal_total", float64(report.Sealed), "sealed")
			m.Add("doxland_pay_reseal_total", float64(report.Skipped), "skipped")
			if err == nil {
				m.Set("doxland_pay_reseal_remaining", float64(report.Remaining))
			} else if ctx.Err() == nil {
				log.Warn("loop_failed", "loop", "reseal", "kind", errKind(err))
			}
			return err
		})
	}()
	wg.Wait()
}
