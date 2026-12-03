package testkit

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"os"
	"sync/atomic"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/tgbot/internal/migrate"
	"doxland/tgbot/migrations"
)

type DB struct {
	Schema string
	Pool   *pgxpool.Pool
	Owner  *pgx.Conn
}

func urls(t testing.TB) (string, string) {
	owner, runtime := os.Getenv("DOXLAND_TG_TEST_OWNER_URL"), os.Getenv("DOXLAND_TG_TEST_RUNTIME_URL")
	if owner == "" || runtime == "" {
		t.Skip("DOXLAND_TG_TEST_OWNER_URL and DOXLAND_TG_TEST_RUNTIME_URL are not set (source $QA/secrets/tgbot-test.env)")
	}
	return owner, runtime
}

func connectOwner(t testing.TB, ctx context.Context, owner, schema string) *pgx.Conn {
	cfg, err := pgx.ParseConfig(owner)
	if err != nil {
		t.Fatal("owner url invalid")
	}
	if schema != "" {
		cfg.RuntimeParams["search_path"] = schema
	}
	conn, err := pgx.ConnectConfig(ctx, cfg)
	if err != nil {
		t.Fatal("owner connection failed")
	}
	return conn
}

func NewSchema(t testing.TB) (string, string) {
	owner, _ := urls(t)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	b := make([]byte, 6)
	if _, err := rand.Read(b); err != nil {
		t.Fatal(err)
	}
	schema := "tgt_" + hex.EncodeToString(b)
	conn := connectOwner(t, ctx, owner, "")
	defer conn.Close(ctx)
	if _, err := conn.Exec(ctx, "CREATE SCHEMA "+schema); err != nil {
		t.Fatalf("create schema: %v", err)
	}
	if _, err := conn.Exec(ctx, "GRANT USAGE ON SCHEMA "+schema+" TO doxland_tg"); err != nil {
		t.Fatalf("grant usage: %v", err)
	}
	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		c := connectOwner(t, ctx, owner, "")
		defer c.Close(ctx)
		_, _ = c.Exec(ctx, "DROP SCHEMA "+schema+" CASCADE")
	})
	return schema, owner
}

func OwnerConn(t testing.TB, schema string) *pgx.Conn {
	owner, _ := urls(t)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	conn := connectOwner(t, ctx, owner, schema)
	t.Cleanup(func() { _ = conn.Close(context.Background()) })
	return conn
}

func RuntimePool(t testing.TB, schema string) *pgxpool.Pool {
	_, runtime := urls(t)
	cfg, err := pgxpool.ParseConfig(runtime)
	if err != nil {
		t.Fatal("runtime url invalid")
	}
	cfg.MaxConns = 6
	cfg.ConnConfig.RuntimeParams["search_path"] = schema
	pool, err := pgxpool.NewWithConfig(context.Background(), cfg)
	if err != nil {
		t.Fatal("runtime pool failed")
	}
	t.Cleanup(pool.Close)
	return pool
}

func Migrated(t testing.TB) *DB {
	schema, _ := NewSchema(t)
	conn := OwnerConn(t, schema)
	list, err := migrate.Load(migrations.Files)
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	if _, err := migrate.Apply(ctx, conn, list, nil); err != nil {
		t.Fatalf("migrate: %v", err)
	}
	return &DB{Schema: schema, Pool: RuntimePool(t, schema), Owner: conn}
}

func (d *DB) BotState(t testing.TB, botID int64, username string, channelID int64) {
	_, err := d.Pool.Exec(context.Background(), `INSERT INTO bot_state (id, bot_id, bot_username, channel_id, channel_rights_ok)
VALUES (1, $1, $2, $3, true)`, botID, username, channelID)
	if err != nil {
		t.Fatal(err)
	}
}

type Clock struct {
	ns atomic.Int64
}

func NewClock(t time.Time) *Clock {
	c := &Clock{}
	c.ns.Store(t.UnixNano())
	return c
}

func (c *Clock) Now() time.Time {
	return time.Unix(0, c.ns.Load()).UTC()
}

func (c *Clock) Advance(d time.Duration) {
	c.ns.Add(int64(d))
}
