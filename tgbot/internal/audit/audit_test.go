package audit

import (
	"context"
	"encoding/hex"
	"sync"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/jsonx"
	"doxland/tgbot/internal/testkit"
)

func TestHashMatchesIndependentImplementation(t *testing.T) {
	at := time.Date(2026, 11, 3, 9, 0, 0, 123456000, time.UTC)
	e := Entry{Actor: TelegramUser("0123456789ab"), Action: "link.create", TargetType: "link", TargetID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
		Details: map[string]any{"method": "deep_link", "n": 5, "ok": true, "x": nil}}
	c, err := jsonx.Canonical(object(at, e))
	if err != nil {
		t.Fatal(err)
	}
	want := `{"action":"link.create","actor_id":"tg:0123456789ab","actor_name":"-","actor_type":"tgbot_user","at":"2026-11-03T09:00:00.123456Z",` +
		`"details":{"method":"deep_link","n":5,"ok":true,"x":null},"reason":"","target_id":"0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b","target_type":"link"}`
	if string(c) != want {
		t.Fatalf("canonical\n got %s\nwant %s", c, want)
	}
	first := Chain(make([]byte, 32), c)
	if hex.EncodeToString(first) != "05ac504233ca14fde01d6d164db8aae96fde16cb5c9ded97e7df4b6c126c2eaa" {
		t.Fatalf("first hash %x", first)
	}
	e.Reason = "é \"q\"\n<&>"
	c2, _ := jsonx.Canonical(object(at, e))
	if hex.EncodeToString(Chain(first, c2)) != "200190a290ec569d9bab625b14d101e907cf0bbe7a57d3ad43a89546dceb17c3" {
		t.Fatal("chained hash")
	}
}

func TestAppendAndVerify(t *testing.T) {
	d := testkit.Migrated(t)
	ctx := context.Background()
	var wg sync.WaitGroup
	for i := range 20 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			err := db.Tx(ctx, d.Pool, func(tx pgx.Tx) error {
				return Append(ctx, tx, Entry{Actor: System, Action: "link.username", TargetType: "link", TargetID: "u" + string(rune('a'+i)),
					Details: map[string]any{"i": i, "s": "x y"}})
			})
			if err != nil {
				t.Error(err)
			}
		}()
	}
	wg.Wait()
	v, err := Verify(ctx, d.Pool)
	if err != nil || !v.OK || v.Checked != 20 || v.FirstBadSeq != nil {
		t.Fatalf("%+v %v", v, err)
	}
	rows, err := List(ctx, d.Pool, 1<<62, 5)
	if err != nil || len(rows) != 5 || rows[0].Seq != 20 || rows[0].Details["s"] != "x y" {
		t.Fatalf("%+v %v", rows, err)
	}
	if _, err := d.Owner.Exec(ctx, "ALTER TABLE audit DISABLE TRIGGER audit_no_change"); err != nil {
		t.Fatal(err)
	}
	if _, err := d.Owner.Exec(ctx, "UPDATE audit SET details = '{\"i\": 99}' WHERE seq = 7"); err != nil {
		t.Fatal(err)
	}
	v, err = Verify(ctx, d.Pool)
	if err != nil || v.OK || v.FirstBadSeq == nil || *v.FirstBadSeq != 7 {
		t.Fatalf("tamper: %+v %v", v, err)
	}
	if _, err := d.Owner.Exec(ctx, "UPDATE audit SET details = '{}' WHERE seq = 7"); err != nil {
		t.Fatal(err)
	}
	if _, err := d.Owner.Exec(ctx, "DELETE FROM audit WHERE seq = 3"); err != nil {
		t.Fatal(err)
	}
	v, _ = Verify(ctx, d.Pool)
	if v.OK || *v.FirstBadSeq != 4 {
		t.Fatalf("deletion: %+v", v)
	}
}

func TestAppendRefusesFloats(t *testing.T) {
	d := testkit.Migrated(t)
	ctx := context.Background()
	err := db.Tx(ctx, d.Pool, func(tx pgx.Tx) error {
		return Append(ctx, tx, Entry{Actor: System, Action: "bot.test", TargetType: "bot", TargetID: "x", Details: map[string]any{"f": 1.5}})
	})
	if err == nil {
		t.Fatal("float details accepted")
	}
}
