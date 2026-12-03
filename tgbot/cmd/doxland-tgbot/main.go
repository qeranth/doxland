package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/config"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/legacy"
	"doxland/tgbot/internal/migrate"
	"doxland/tgbot/migrations"
)

const usage = "usage: doxland-tgbot [migrate]"

func main() {
	os.Exit(run(os.Args[1:]))
}

func run(args []string) int {
	switch {
	case len(args) == 0:
		return serveMain()
	case len(args) == 1 && args[0] == "migrate":
		return migrateMain()
	}
	fmt.Fprintln(os.Stderr, usage)
	return 2
}

func logger(level slog.Level) *slog.Logger {
	return slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: level})).With("service", "doxland-tgbot")
}

func logLevel(name string) slog.Level {
	switch os.Getenv(name) {
	case "error":
		return slog.LevelError
	case "warn":
		return slog.LevelWarn
	case "debug":
		if os.Getenv("DOXLAND_ENV") != config.EnvProduction {
			return slog.LevelDebug
		}
	}
	return slog.LevelInfo
}

func migrateMain() int {
	log := logger(logLevel("DOXLAND_TG_LOG"))
	mc, err := config.LoadMigrate(os.Getenv)
	if err != nil {
		log.Error("config_invalid", "code", "config_invalid", "error", err.Error())
		return 1
	}
	list, err := migrate.Load(migrations.Files)
	if err != nil {
		log.Error("migrations_invalid", "code", "migrations_invalid")
		return 1
	}
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, syscall.SIGINT)
	defer stop()
	cctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	conn, err := pgx.Connect(cctx, mc.DatabaseURL)
	cancel()
	if err != nil {
		log.Error("database_unavailable", "code", "database_unavailable")
		return 1
	}
	defer conn.Close(context.Background())
	keys := &keyd.Keys{Conn: &keyd.Conn{Path: mc.KeydSocket}, Now: time.Now}
	defer keys.Wipe()
	defer keys.Conn.Close()
	keys.PollOnce(ctx)
	sealer := &legacy.Sealer{Store: &keystore.Store{Keys: keys}, Now: time.Now}
	n, err := migrate.Apply(ctx, conn, list, map[int]migrate.Hook{legacy.SealVersion: sealer.Hook})
	if errors.Is(err, legacy.ErrKeydRequired) {
		log.Error("migrate_needs_keyd", "code", "migrate_needs_keyd")
		return 1
	}
	if err != nil {
		log.Error("migrate_failed", "code", "migrate_failed", "error", err.Error())
		return 1
	}
	log.Info("migrated", "code", "migrated", "applied", n)
	return 0
}
