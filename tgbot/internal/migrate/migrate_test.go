package migrate_test

import (
	"context"
	"encoding/hex"
	"errors"
	"slices"
	"strconv"
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"doxland/tgbot/internal/migrate"
	"doxland/tgbot/internal/testkit"
	"doxland/tgbot/migrations"
)

var pinned = map[string]string{
	"0001_bot.sql":          "ef8a178594dcf2f6bcee57f65913b9ff6a8ea9b6a791966e5a566678efacc170",
	"0002_channel.sql":      "cd6cad904e082425e02d64f14550bb9322598bcc7f9f6fd9191bffcb8b29ceb4",
	"0003_audit.sql":        "6c61c73519fb92f8b6c8a1311fd24e76a5557c19856ba99b82cc20c9fb0a1b6b",
	"0004_identity.sql":     "149ee7f130cf0ad3c302b8a625cc1316c96e59b14a6dbfeb011f3b57be243a6f",
	"0005_sealed.sql":       "e9121ddc3fa495e7638303dd1afbfdb82c41845ac44c1553551d00b7d5d01828",
	"0006_sealed_final.sql": "589e6ceb2ade4a2acdffa949bc2529c4b3593510106ceaf73d276a8f9ee8dc9d",
	"0007_notify.sql":       "a1df1df2ab8bec522b94f70fddc964acedca448e45f573a5efc97743d8659877",
	"0008_round7.sql":       "b2a033a75c104c172dd5f14274dce858429b4c3c48a86fd4f8040594648cbf67",
	"0009_round8.sql":       "da2554fcc42180aad74bfebf4ce3d75211e3ea61450da4c742d8777e9a84a5ed",
}

func TestChecksumsPinned(t *testing.T) {
	list, err := migrate.Load(migrations.Files)
	if err != nil {
		t.Fatal(err)
	}
	if len(list) != len(pinned) {
		t.Fatalf("%d migrations, %d pinned", len(list), len(pinned))
	}
	for _, m := range list {
		name := m.Name
		file := ""
		for f := range pinned {
			if strings.HasSuffix(f, "_"+name+".sql") {
				file = f
			}
		}
		if file == "" {
			t.Fatalf("unpinned migration %s", name)
		}
		if got := hex.EncodeToString(m.SHA256[:]); got != pinned[file] {
			t.Errorf("%s checksum %s", file, got)
		}
		if strings.Contains(m.SQL, "--") || strings.Contains(m.SQL, "/*") || strings.Contains(m.SQL, "tg.") {
			t.Errorf("%s has comments or qualified names", file)
		}
	}
}

func TestLoadRefusesMalformedNames(t *testing.T) {
	for _, fs := range []fstest.MapFS{
		{"0001_a.sql": {Data: []byte("x")}, "0003_b.sql": {Data: []byte("y")}},
		{"1_a.sql": {Data: []byte("x")}},
		{"0002_a.sql": {Data: []byte("x")}},
	} {
		if _, err := migrate.Load(fs); err == nil {
			t.Errorf("%v accepted", fs)
		}
	}
}

func TestApplyAndGrants(t *testing.T) {
	db := testkit.Migrated(t)
	ctx := context.Background()
	list, _ := migrate.Load(migrations.Files)
	if err := migrate.Check(ctx, db.Pool, list); err != nil {
		t.Fatalf("check: %v", err)
	}
	n, err := migrate.Apply(ctx, db.Owner, list, nil)
	if err != nil || n != 0 {
		t.Fatalf("reapply: %d %v", n, err)
	}
	rows, err := db.Owner.Query(ctx, `SELECT table_name, string_agg(privilege_type, ',' ORDER BY privilege_type)
FROM information_schema.role_table_grants WHERE grantee = 'doxland_tg' AND table_schema = $1 GROUP BY table_name ORDER BY table_name`, db.Schema)
	if err != nil {
		t.Fatal(err)
	}
	got := map[string]string{}
	for rows.Next() {
		var table, privs string
		if err := rows.Scan(&table, &privs); err != nil {
			t.Fatal(err)
		}
		got[table] = privs
	}
	all := "DELETE,INSERT,SELECT,UPDATE"
	want := map[string]string{
		"audit": "INSERT,SELECT", "bot_state": "INSERT,SELECT,UPDATE", "schema_migrations": "SELECT",
		"users": all, "updates": all, "links": all, "link_tokens": all, "widget_replays": all, "invoice_links": all, "ops": all,
		"pay_reports": all, "nonces": all, "channel_messages": all, "announcements": all, "object_keys": all, "notify_links": all,
		"notify_throttle": all,
	}
	for table, privs := range want {
		if got[table] != privs {
			t.Errorf("%s: got %q want %q", table, got[table], privs)
		}
	}
	for table := range got {
		if _, ok := want[table]; !ok {
			t.Errorf("unexpected grant on %s", table)
		}
	}
	var seqs int
	if err := db.Owner.QueryRow(ctx, `SELECT count(*) FROM information_schema.usage_privileges
WHERE grantee = 'doxland_tg' AND object_schema = $1 AND object_type = 'SEQUENCE'`, db.Schema).Scan(&seqs); err != nil || seqs != 3 {
		t.Fatalf("sequence grants %d %v", seqs, err)
	}
}

func TestRuntimeRoleCannotTamper(t *testing.T) {
	db := testkit.Migrated(t)
	ctx := context.Background()
	_, err := db.Pool.Exec(ctx, `INSERT INTO audit (at, actor_type, actor_id, actor_name, action, target_type, target_id, prev_hash, hash)
VALUES (now(), 'system', 'tgbot', '-', 'bot.test', 'bot', 'x', $1, $2)`, make([]byte, 32), []byte(strings.Repeat("h", 32)))
	if err != nil {
		t.Fatal(err)
	}
	for _, stmt := range []string{
		"UPDATE audit SET reason = 'x'",
		"DELETE FROM audit",
		"TRUNCATE audit",
		"DROP TRIGGER audit_no_change ON audit",
		"ALTER TABLE audit DISABLE TRIGGER ALL",
		"UPDATE schema_migrations SET name = 'x'",
		"DELETE FROM schema_migrations",
		"DELETE FROM bot_state",
		"CREATE TABLE evil (x int)",
		"SELECT audit_append_only()",
	} {
		if _, err := db.Pool.Exec(ctx, stmt); err == nil {
			t.Errorf("runtime role ran %q", stmt)
		}
	}
	for _, stmt := range []string{"UPDATE audit SET reason = 'x'", "DELETE FROM audit"} {
		if _, err := db.Owner.Exec(ctx, stmt); err == nil {
			t.Errorf("trigger let the owner run %q", stmt)
		}
	}
}

func TestEditedOrUnknownMigrationsRefused(t *testing.T) {
	db := testkit.Migrated(t)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	list, _ := migrate.Load(migrations.Files)
	edited := slices.Clone(list)
	edited[1].SHA256[0] ^= 1
	if _, err := migrate.Apply(ctx, db.Owner, edited, nil); !errors.Is(err, migrate.ErrEdited) {
		t.Fatalf("edited: %v", err)
	}
	if err := migrate.Check(ctx, db.Pool, edited); !errors.Is(err, migrate.ErrEdited) {
		t.Fatalf("check edited: %v", err)
	}
	if _, err := migrate.Apply(ctx, db.Owner, list[:2], nil); !errors.Is(err, migrate.ErrUnknown) {
		t.Fatalf("unknown: %v", err)
	}
	schema, _ := testkit.NewSchema(t)
	owner := testkit.OwnerConn(t, schema)
	if _, err := migrate.Apply(ctx, owner, list[:1], nil); err != nil {
		t.Fatal(err)
	}
	pool := testkit.RuntimePool(t, schema)
	if err := migrate.Check(ctx, pool, list); !errors.Is(err, migrate.ErrPending) {
		t.Fatalf("pending: %v", err)
	}
}

func TestChecksViolatingRowsRefused(t *testing.T) {
	db := testkit.Migrated(t)
	ctx := context.Background()
	sealed := func(purpose string, n int) string {
		return "decode('4458533101" + purpose + "' || repeat('00', " + strconv.Itoa(n-7) + "), 'hex')"
	}
	tag := "decode(repeat('ab', 32), 'hex')"
	id := sealed("4101", 59)
	wrapped := "decode('445857310100000001' || repeat('01', 72), 'hex')"
	for _, stmt := range []string{
		"INSERT INTO bot_state (id, bot_id, bot_username) VALUES (2, 1, 'doxlandnet_bot')",
		"INSERT INTO users (tag, tg_user_id_sealed, last_seen_at) VALUES ('\\x00', " + id + ", '2026-11-04')",
		"INSERT INTO users (tag, last_seen_at) VALUES (" + tag + ", '2026-11-04')",
		"INSERT INTO users (tag, tg_user_id_sealed, last_seen_at) VALUES (" + tag + ", " + sealed("4102", 59) + ", '2026-11-04')",
		"INSERT INTO users (tag, tg_user_id_sealed, last_seen_at) VALUES (" + tag + ", " + id + ", '2026-11-04 10:00:00+00')",
		"INSERT INTO users (tag, tg_user_id_sealed, username_tag, last_seen_at) VALUES (" + tag + ", " + id + ", " + tag + ", '2026-11-04')",
		"INSERT INTO users (tag, tg_user_id_sealed, username_sealed, username_tag, last_seen_at) VALUES (" + tag + ", " + id + ", " +
			sealed("4102", 111) + ", " + tag + ", '2026-11-04')",
		"INSERT INTO users (tag, tg_user_id_sealed, locale_override, last_seen_at) VALUES (" + tag + ", " + id + ", 'xx', '2026-11-04')",
		"INSERT INTO updates (update_id, kind, lane, key_day, state) VALUES (1, 'command', 'interactive', current_date, 'queued')",
		"INSERT INTO updates (update_id, kind, lane, key_day, payload_sealed, state) VALUES (1, 'command', 'interactive', current_date, " +
			sealed("4002", 111) + ", 'queued')",
		"INSERT INTO updates (update_id, kind, lane, payload_sealed, state) VALUES (1, 'command', 'interactive', " + sealed("4001", 111) +
			", 'queued')",
		"INSERT INTO link_tokens (token_hash, user_id, doxland_username, created_at, expires_at) VALUES ('\\x00', gen_random_uuid(), 'abc', now(), now() + interval '1 minute')",
		"INSERT INTO link_tokens (token_hash, user_id, doxland_username, created_at, expires_at) VALUES (decode(repeat('00', 32), 'hex'), gen_random_uuid(), 'abc', now(), now() + interval '11 minutes')",
		"INSERT INTO link_tokens (token_hash, user_id, doxland_username, created_at, expires_at, claimed_tag) VALUES (decode(repeat('00', 32), 'hex'), gen_random_uuid(), 'abc', now(), now() + interval '1 minute', " + tag + ")",
		"INSERT INTO invoice_links (order_id, user_id, doxland_username, rank_to, stars, payload, origin, expires_at) VALUES (gen_random_uuid(), gen_random_uuid(), 'abc', 'rich', 1, 'bad', 'site', now())",
		"INSERT INTO invoice_links (order_id, user_id, doxland_username, rank_to, stars, payload, origin, expires_at) VALUES (gen_random_uuid(), gen_random_uuid(), 'abc', 'rich', 1, 's1.AAAAAAAAAAAAAAAAAAAAAA.1700000000.AAAAAAAAAAAAAAAAAAAAAA', 'bot', now())",
		"INSERT INTO announcements (paste_id, state, paste_created_at) VALUES ('short', 'tracking', now())",
		"INSERT INTO announcements (paste_id, state, paste_created_at) VALUES ('AAAAAAAAAAA1', 'skipped', now())",
		"INSERT INTO announcements (paste_id, state, paste_created_at) VALUES ('AAAAAAAAAAA1', 'queued', now())",
		"INSERT INTO ops (kind, scope, chat_id, idem_key, payload_sealed, key_day, state) VALUES ('send', 'channel', 1, 'send:abcdef', " +
			sealed("4002", 111) + ", current_date, 'inflight')",
		"INSERT INTO ops (kind, scope, chat_id, idem_key, payload_sealed, key_day) VALUES ('dm', 'private', 1, 'dm:abcdefgh', " +
			sealed("4002", 111) + ", current_date)",
		"INSERT INTO ops (kind, scope, chat_id, chat_tag, idem_key, payload_sealed, key_day) VALUES ('send', 'channel', 1, " + tag +
			", 'send:abcdefgh', " + sealed("4002", 111) + ", current_date)",
		"INSERT INTO ops (kind, scope, chat_tag, idem_key, key_day) VALUES ('dm', 'private', " + tag + ", 'dm:abcdefgh', current_date)",
		"INSERT INTO ops (kind, scope, chat_tag, idem_key, payload_sealed, key_day, resend_of) VALUES ('dm', 'private', " + tag +
			", 'dm:abcdefgh', " + sealed("4002", 111) + ", current_date, ARRAY[gen_random_uuid()])",
		"INSERT INTO pay_reports (kind, idem_key, payload_sealed, key_day, outcome) VALUES ('refunded', 'refunded:abcdef', " +
			sealed("4003", 111) + ", current_date, 'refunded')",
		"INSERT INTO pay_reports (kind, idem_key, payload_sealed, key_day) VALUES ('refunded', 'refunded:abcdef', " +
			sealed("4003", 67632) + ", current_date)",
		"INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (1, 'x', 1, " + wrapped + ")",
		"INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (64, '2026-11-04', 2, " + wrapped + ")",
		"INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (64, 'bad ref', 1, " + wrapped + ")",
		"INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (64, '2026-11-04', 1, decode(repeat('00', 81), 'hex'))",
		"INSERT INTO notify_links (user_id, linked, attempts) VALUES (gen_random_uuid(), true, -1)",
		"INSERT INTO nonces (key_id, nonce, expires_at) VALUES ('core-1', 'AAAAAAAAAAAAAAAAAAAAAA', now())",
	} {
		if _, err := db.Pool.Exec(ctx, stmt); err == nil {
			t.Errorf("accepted: %s", stmt)
		}
	}
	for _, stmt := range []string{
		"INSERT INTO users (tag, tg_user_id_sealed, last_seen_at) VALUES (" + tag + ", " + id + ", '2026-11-04')",
		"INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES (64, '2026-11-04', 1, " + wrapped + ")",
		"INSERT INTO ops (kind, scope, chat_tag, idem_key, payload_sealed, key_day) VALUES ('dm', 'private', " + tag + ", 'dm:abcdefgh', " +
			sealed("4002", 111) + ", current_date)",
	} {
		if _, err := db.Pool.Exec(ctx, stmt); err != nil {
			t.Errorf("refused %s: %v", stmt, err)
		}
	}
}
