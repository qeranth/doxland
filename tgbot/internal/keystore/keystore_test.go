package keystore_test

import (
	"bytes"
	"context"
	"errors"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/testkit"
)

func setup(t *testing.T) (*testkit.DB, *testkit.Keyd, *keystore.Store) {
	t.Helper()
	db := testkit.Migrated(t)
	fake := testkit.NewKeyd(t)
	return db, fake, &keystore.Store{Keys: fake.Keys(time.Now)}
}

func TestDayKeysAreSharedAndBound(t *testing.T) {
	db, _, store := setup(t)
	ctx := context.Background()
	day := keystore.Day(time.Date(2026, 11, 4, 23, 59, 0, 0, time.UTC))
	b := keystore.PayloadBinding("ops", 7)
	var first, second []byte
	if err := pgx.BeginFunc(ctx, db.Pool, func(tx pgx.Tx) error {
		var err error
		if first, err = store.SealDay(ctx, tx, day, seal.OpPayload, b, []byte(`{"a":1}`)); err != nil {
			return err
		}
		second, err = store.SealDay(ctx, tx, day.AddDate(0, 0, 1), seal.OpPayload, b, []byte(`{"a":2}`))
		return err
	}); err != nil {
		t.Fatal(err)
	}
	var keys int
	if err := db.Pool.QueryRow(ctx, "SELECT count(*) FROM object_keys WHERE domain = 64").Scan(&keys); err != nil || keys != 2 {
		t.Fatalf("one key per UTC day: %d %v", keys, err)
	}
	if got, err := store.OpenDay(ctx, db.Pool, day, seal.OpPayload, b, first); err != nil || string(got) != `{"a":1}` {
		t.Fatal("open")
	}
	if _, err := store.OpenDay(ctx, db.Pool, day, seal.OpPayload, b, second); err == nil {
		t.Fatal("a value sealed under another day's key opened")
	}
	if _, err := store.OpenDay(ctx, db.Pool, day, seal.OpPayload, keystore.PayloadBinding("ops", 8), first); err == nil {
		t.Fatal("a value moved to another row opened")
	}
	if _, err := store.OpenDay(ctx, db.Pool, day.AddDate(0, 0, -3), seal.OpPayload, b, first); !errors.Is(err, keystore.ErrNoKey) {
		t.Fatalf("a missing day key must be reported: %v", err)
	}
	var wrapped []byte
	if err := db.Pool.QueryRow(ctx, "SELECT wrapped FROM object_keys WHERE ref = $1", keystore.DayRef(day)).Scan(&wrapped); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Pool.Exec(ctx, "UPDATE object_keys SET wrapped = $1 WHERE ref = $2", wrapped, keystore.DayRef(day.AddDate(0, 0, 1))); err != nil {
		t.Fatal(err)
	}
	store.Keys.Wipe()
	if _, err := store.OpenDay(ctx, db.Pool, day.AddDate(0, 0, 1), seal.OpPayload, b, second); err == nil {
		t.Fatal("a wrapped key copied to another day unwrapped")
	}
}

func TestRewrapMovesEveryKeyToTheCurrentGeneration(t *testing.T) {
	db, fake, store := setup(t)
	ctx := context.Background()
	b := keystore.PayloadBinding("updates", 1)
	sealed := map[string][]byte{}
	for i := range 300 {
		day := time.Date(2025, 1, 1, 0, 0, 0, 0, time.UTC).AddDate(0, 0, i)
		if err := pgx.BeginFunc(ctx, db.Pool, func(tx pgx.Tx) error {
			v, err := store.SealDay(ctx, tx, day, seal.UpdatePayload, b, []byte("x"))
			sealed[keystore.DayRef(day)] = v
			return err
		}); err != nil {
			t.Fatal(err)
		}
	}
	gen := fake.Rotate()
	store.Keys.PollOnce(ctx)
	remaining, err := store.Rewrap(ctx, db.Pool)
	if err != nil || remaining != 0 {
		t.Fatalf("remaining %d %v", remaining, err)
	}
	var old int
	if err := db.Pool.QueryRow(ctx, "SELECT count(*) FROM object_keys WHERE gen <> $1", int32(gen)).Scan(&old); err != nil || old != 0 {
		t.Fatalf("%d keys left on the old generation", old)
	}
	if n, ok := fake.Usage(1, seal.DomainTgDay); !ok || n != 0 {
		t.Fatalf("usage of generation 1 must be reported as zero: %d %v", n, ok)
	}
	fake.Retire(1)
	store.Keys.Wipe()
	for ref, v := range sealed {
		day, _ := time.Parse(time.DateOnly, ref)
		if got, err := store.OpenDay(ctx, db.Pool, day, seal.UpdatePayload, b, v); err != nil || !bytes.Equal(got, []byte("x")) {
			t.Fatalf("%s does not open after rewrap: %v", ref, err)
		}
	}
	if _, err := store.Rewrap(ctx, db.Pool); err != nil {
		t.Fatal("a retired generation must not stop the usage report")
	}
}

func TestRetentionShredsPayloadsUsersAndDayKeys(t *testing.T) {
	db, _, store := setup(t)
	ctx := context.Background()
	now := time.Date(2026, 11, 20, 4, 40, 0, 0, time.UTC)
	tagger, err := store.Tagger(ctx)
	if err != nil {
		t.Fatal(err)
	}
	idle, active := tagger.User(1), tagger.User(2)
	old := now.AddDate(0, 0, -10)
	recent := now.AddDate(0, 0, -1)
	if err := pgx.BeginFunc(ctx, db.Pool, func(tx pgx.Tx) error {
		for i, tag := range [][]byte{idle, active} {
			id, err := store.SealUser(ctx, tx, tag, seal.TgUserID, keystore.UserIDBinding(tag), seal.UserIDRecord(int64(i+1)))
			if err != nil {
				return err
			}
			seen := keystore.Day(now)
			if i == 0 {
				seen = keystore.Day(now.AddDate(0, 0, -200))
			}
			if _, err := tx.Exec(ctx, "INSERT INTO users (tag, tg_user_id_sealed, last_seen_at) VALUES ($1, $2, $3)", tag, id, seen); err != nil {
				return err
			}
		}
		for i, at := range []time.Time{old, recent} {
			v, err := store.SealDay(ctx, tx, keystore.Day(at), seal.UpdatePayload, keystore.PayloadBinding("updates", int64(i+1)), []byte("{}"))
			if err != nil {
				return err
			}
			if _, err := tx.Exec(ctx, `INSERT INTO updates (update_id, kind, lane, payload_sealed, key_day, received_at, state, done_at)
VALUES ($1, 'command', 'interactive', $2, $3, $4, 'done', $4)`, i+1, v, keystore.Day(at), at); err != nil {
				return err
			}
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if err := keystore.Retention(ctx, db.Pool, now, 180*24*time.Hour); err != nil {
		t.Fatal(err)
	}
	count := func(q string, args ...any) int {
		var n int
		if err := db.Pool.QueryRow(ctx, q, args...).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	if count("SELECT count(*) FROM updates WHERE payload_sealed IS NULL") != 1 || count("SELECT count(*) FROM updates WHERE update_id = 2 AND payload_sealed IS NOT NULL") != 1 {
		t.Fatal("payloads of finished work older than 7 days must be dropped, newer ones kept")
	}
	if count("SELECT count(*) FROM object_keys WHERE domain = 64 AND ref = $1", keystore.DayRef(old)) != 0 {
		t.Fatal("a day key with no sealed payload left, older than 8 days, must be shredded")
	}
	if count("SELECT count(*) FROM object_keys WHERE domain = 64 AND ref = $1", keystore.DayRef(recent)) != 1 {
		t.Fatal("a day key still in use was shredded")
	}
	if count("SELECT count(*) FROM users WHERE tag = $1", idle) != 0 || count("SELECT count(*) FROM object_keys WHERE domain = 65 AND ref = $1", keystore.UserRef(idle)) != 0 {
		t.Fatal("an idle unlinked user and its key must be deleted together")
	}
	if count("SELECT count(*) FROM object_keys WHERE domain = 65 AND ref = $1", keystore.UserRef(active)) != 1 {
		t.Fatal("an active user's key was shredded")
	}
}
