package legacy_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"testing"
	"time"

	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/legacy"
	"doxland/tgbot/internal/migrate"
	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/testkit"
	"doxland/tgbot/migrations"
)

const legacyRows = `
INSERT INTO users (tg_user_id, username, username_seen_at, language_code, last_seen_at) VALUES
    (1001, 'Alice_Tg', now(), 'tr', '2026-11-03 17:45:00+00'), (1002, NULL, NULL, NULL, now());
INSERT INTO links (user_id, doxland_username, tg_user_id, method) VALUES ('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'alice', 1001, 'deep_link');
INSERT INTO link_tokens (token_hash, user_id, doxland_username, created_at, expires_at, claim_id, claimed_by, claimed_at)
VALUES (decode(repeat('11', 32), 'hex'), '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c', 'bob', now(), now() + interval '5 minutes',
        'AAAAAAAAAAAAAAAAAAAAAA', 1002, now());
INSERT INTO invoice_links (order_id, user_id, doxland_username, rank_to, stars, payload, origin, tg_user_id, expires_at)
VALUES ('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a60', '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'alice', 'rich', 100,
        's1.AAAAAAAAAAAAAAAAAAAAAA.1700000000.AAAAAAAAAAAAAAAAAAAAAA', 'bot', 1001, now() + interval '1 hour');
INSERT INTO updates (update_id, kind, lane, tg_user_id, payload, received_at, state, done_at) VALUES
    (10, 'command', 'interactive', 1001, '{"from":{"id":1001},"text":"/status"}', now(), 'queued', NULL),
    (11, 'command', 'interactive', 1002, '{"from":{"id":1002},"text":"/help"}', now() - interval '10 days', 'done', now() - interval '9 days');
INSERT INTO channel_messages (id, chat_id, kind, state, items, rendered_hash, created_at)
VALUES ('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a70', -1001000000001, 'single', 'sending', 1, decode(repeat('22', 32), 'hex'), now());
INSERT INTO ops (kind, scope, chat_id, message_id, idem_key, payload, created_at) VALUES
    ('dm', 'private', 1001, NULL, 'dm:status:1', '{"method":"sendMessage","params":{"chat_id":1001,"text":"hi"}}', now()),
    ('send', 'channel', -1001000000001, '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a70', 'send:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a70',
     '{"text":"t","resend_of":["0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a71"]}', now()),
    ('edit', 'channel', -1001000000001, '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a70', 'edit:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a70:x',
     '{"text":"t","retracts":["AAAAAAAAAAA1"]}', now());
INSERT INTO pay_reports (kind, idem_key, payload, created_at) VALUES
    ('refund_result', 'refund_result:r1', '{"refund_id":"r1","outcome":"refunded","code":null}', now());
`

func schemaAt(t *testing.T, version int) (*testkit.DB, []migrate.Migration) {
	t.Helper()
	schema, _ := testkit.NewSchema(t)
	owner := testkit.OwnerConn(t, schema)
	list, err := migrate.Load(migrations.Files)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := migrate.Apply(context.Background(), owner, list[:version], nil); err != nil {
		t.Fatal(err)
	}
	return &testkit.DB{Schema: schema, Pool: testkit.RuntimePool(t, schema), Owner: owner}, list
}

func TestLegacyRowsNeedTheKeyService(t *testing.T) {
	db, list := schemaAt(t, 5)
	ctx := context.Background()
	if _, err := db.Owner.Exec(ctx, legacyRows); err != nil {
		t.Fatal(err)
	}
	hook := (&legacy.Sealer{Now: time.Now}).Hook
	if _, err := migrate.Apply(ctx, db.Owner, list, map[int]migrate.Hook{legacy.SealVersion: hook}); !errors.Is(err, legacy.ErrKeydRequired) {
		t.Fatalf("want ErrKeydRequired, got %v", err)
	}
	fake := testkit.NewKeyd(t)
	fake.SetUnsealed(false)
	keys := fake.Keys(time.Now)
	hook = (&legacy.Sealer{Store: &keystore.Store{Keys: keys}, Now: time.Now}).Hook
	if _, err := migrate.Apply(ctx, db.Owner, list, map[int]migrate.Hook{legacy.SealVersion: hook}); !errors.Is(err, legacy.ErrKeydRequired) {
		t.Fatalf("a sealed key service must stop the migration, got %v", err)
	}
	var plain int64
	if err := db.Owner.QueryRow(ctx, "SELECT count(*) FROM users WHERE tg_user_id IS NOT NULL").Scan(&plain); err != nil || plain != 2 {
		t.Fatalf("the failed migration must leave the schema untouched: %d %v", plain, err)
	}
}

func TestLegacyRowsAreSealed(t *testing.T) {
	db, list := schemaAt(t, 5)
	ctx := context.Background()
	if _, err := db.Owner.Exec(ctx, legacyRows); err != nil {
		t.Fatal(err)
	}
	fake := testkit.NewKeyd(t)
	keys := fake.Keys(time.Now)
	store := &keystore.Store{Keys: keys}
	hook := (&legacy.Sealer{Store: store, Now: time.Now}).Hook
	if _, err := migrate.Apply(ctx, db.Owner, list, map[int]migrate.Hook{legacy.SealVersion: hook}); err != nil {
		t.Fatal(err)
	}
	if err := migrate.Check(ctx, db.Pool, list); err != nil {
		t.Fatal(err)
	}
	tagger, err := seal.NewTagger(fake.TgIDs())
	if err != nil {
		t.Fatal(err)
	}
	alice, bob := tagger.User(1001), tagger.User(1002)
	var sealedID, sealedName, nameTag []byte
	var version int32
	var lastSeen time.Time
	err = db.Pool.QueryRow(ctx, "SELECT tg_user_id_sealed, username_sealed, username_tag, username_v, last_seen_at FROM users WHERE tag = $1",
		alice).Scan(&sealedID, &sealedName, &nameTag, &version, &lastSeen)
	if err != nil {
		t.Fatal(err)
	}
	rec, err := store.OpenUser(ctx, db.Pool, alice, seal.TgUserID, keystore.UserIDBinding(alice), sealedID)
	if id, ok := seal.UserIDFromRecord(rec); err != nil || !ok || id != 1001 {
		t.Fatalf("telegram id: %d %v", id, err)
	}
	name, err := store.OpenUser(ctx, db.Pool, alice, seal.TgUsername, keystore.UsernameBinding(alice, version), sealedName)
	if err != nil || string(name) != "Alice_Tg" || !bytes.Equal(nameTag, tagger.Username("alice_tg")) {
		t.Fatalf("username: %q %v", name, err)
	}
	if !lastSeen.Equal(time.Date(2026, 11, 3, 0, 0, 0, 0, time.UTC)) {
		t.Fatalf("last seen kept at day precision, got %s", lastSeen)
	}
	if _, err := store.OpenUser(ctx, db.Pool, bob, seal.TgUserID, keystore.UserIDBinding(alice), sealedID); err == nil {
		t.Fatal("a sealed id opened under another user's key")
	}
	var linkTag, claimTag, invoiceTag []byte
	if err := db.Pool.QueryRow(ctx, "SELECT tg_tag FROM links").Scan(&linkTag); err != nil || !bytes.Equal(linkTag, alice) {
		t.Fatal("link tag")
	}
	if err := db.Pool.QueryRow(ctx, "SELECT claimed_tag FROM link_tokens").Scan(&claimTag); err != nil || !bytes.Equal(claimTag, bob) {
		t.Fatal("claim tag")
	}
	if err := db.Pool.QueryRow(ctx, "SELECT tg_tag FROM invoice_links").Scan(&invoiceTag); err != nil || !bytes.Equal(invoiceTag, alice) {
		t.Fatal("invoice tag")
	}
	var queued, done []byte
	var day time.Time
	if err := db.Pool.QueryRow(ctx, "SELECT payload_sealed, key_day FROM updates WHERE update_id = 10").Scan(&queued, &day); err != nil {
		t.Fatal(err)
	}
	got, err := store.OpenDay(ctx, db.Pool, day, seal.UpdatePayload, keystore.PayloadBinding("updates", 10), queued)
	if err != nil || !json.Valid(got) || !bytes.Contains(got, []byte("/status")) {
		t.Fatalf("queued update payload: %v", err)
	}
	if err := db.Pool.QueryRow(ctx, "SELECT payload_sealed FROM updates WHERE update_id = 11").Scan(&done); err != nil || done != nil {
		t.Fatal("finished payloads older than the retention window must be dropped, not sealed")
	}
	var chatID *int64
	var chatTag []byte
	if err := db.Pool.QueryRow(ctx, "SELECT chat_id, chat_tag FROM ops WHERE kind = 'dm'").Scan(&chatID, &chatTag); err != nil ||
		chatID != nil || !bytes.Equal(chatTag, alice) {
		t.Fatal("private ops must carry only the tag")
	}
	var resend []string
	var retracts bool
	if err := db.Pool.QueryRow(ctx, "SELECT resend_of::text[] FROM ops WHERE kind = 'send'").Scan(&resend); err != nil ||
		len(resend) != 1 || resend[0] != "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a71" {
		t.Fatalf("resend chain %v %v", resend, err)
	}
	if err := db.Pool.QueryRow(ctx, "SELECT retracts FROM ops WHERE kind = 'edit'").Scan(&retracts); err != nil || !retracts {
		t.Fatal("edits that retract must be marked")
	}
	var outcome *string
	if err := db.Pool.QueryRow(ctx, "SELECT outcome FROM pay_reports").Scan(&outcome); err != nil || outcome == nil || *outcome != "refunded" {
		t.Fatal("refund outcome")
	}
	var columns int
	if err := db.Owner.QueryRow(ctx, `SELECT count(*) FROM information_schema.columns WHERE table_schema = $1
AND column_name IN ('tg_user_id', 'username', 'payload', 'claimed_by') AND NOT (table_name = 'invoice_links' AND column_name = 'payload')`,
		db.Schema).Scan(&columns); err != nil || columns != 0 {
		t.Fatalf("plaintext columns left: %d %v", columns, err)
	}
}
