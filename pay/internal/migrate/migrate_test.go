package migrate_test

import (
	"context"
	"encoding/hex"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/clock"
	"doxland/pay/internal/migrate"
	"doxland/pay/internal/testenv"
)

var pinned = map[int]string{
	1: "8cf13abfeeb5670301b6e0634d42efff4b533f1ddf07ff02b9691737ee2de05a",
	2: "a24eb6b17142fa6247a8da4e938e52f130a07ee3b962a07c4e46844f35e86490",
	3: "5810e0d6e6e13eb927662707669a81e945c4b242b20d4faa6e5a19a1016c6877",
	4: "8e3ba8428961be8788eef5f966018dc21c12626538b0b076008070a32bb84864",
	5: "14589e1a61e8a9481c8d5886a9fe85c56f4b582425b8c204640e0a3da5ea0c78",
	6: "b3bf30b71cd494ad0bf6a425f61e2c98d5a3e3b5a944906e6bcde6129f8ba6f3",
}

func TestChecksumsPinned(t *testing.T) {
	ms, err := migrate.Load()
	if err != nil {
		t.Fatal(err)
	}
	if len(ms) != len(pinned) {
		t.Fatalf("%d migrations, %d pinned", len(ms), len(pinned))
	}
	for _, m := range ms {
		if hex.EncodeToString(m.SHA256) != pinned[m.Version] {
			t.Fatalf("migration %04d_%s changed", m.Version, m.Name)
		}
		if strings.Contains(m.SQL, "--") || strings.Contains(m.SQL, "/*") {
			t.Fatalf("migration %04d carries a comment", m.Version)
		}
	}
}

func TestRefusesEditedAndUnknown(t *testing.T) {
	d := testenv.NewDB(t)
	ctx := context.Background()
	if err := migrate.Check(ctx, d.Runtime); err != nil {
		t.Fatalf("fresh schema: %v", err)
	}
	conn, err := d.Owner.Acquire(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Release()
	if n, err := migrate.Run(ctx, conn.Conn(), clock.Real{}.Now); err != nil || n != 0 {
		t.Fatalf("rerun applied %d: %v", n, err)
	}
	if _, err := conn.Exec(ctx, `UPDATE schema_migrations SET sha256 = '\x00' WHERE version = 2`); err != nil {
		t.Fatal(err)
	}
	if _, err := migrate.Run(ctx, conn.Conn(), clock.Real{}.Now); err != migrate.ErrEdited {
		t.Fatalf("edited: %v", err)
	}
	if err := migrate.Check(ctx, d.Runtime); err != migrate.ErrEdited {
		t.Fatalf("check edited: %v", err)
	}
	if _, err := conn.Exec(ctx, `UPDATE schema_migrations SET sha256 = decode($1, 'hex') WHERE version = 2`, pinned[2]); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.Exec(ctx, `INSERT INTO schema_migrations VALUES (99, 'future', '\x01', $1)`, time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := migrate.Run(ctx, conn.Conn(), clock.Real{}.Now); err != migrate.ErrUnknown {
		t.Fatalf("unknown: %v", err)
	}
}

func TestRuntimeGrants(t *testing.T) {
	d := testenv.NewDB(t)
	ctx := context.Background()
	rows, err := d.Owner.Query(ctx, `SELECT table_name, string_agg(privilege_type, ',' ORDER BY privilege_type)
        FROM information_schema.role_table_grants WHERE grantee = 'doxland_pay' AND table_schema = $1 GROUP BY table_name`, d.Schema)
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
	appendOnly := []string{"ledger_txns", "ledger_entries", "ledger_accounts", "audit", "price_sets", "quotes", "crypto_refunds"}
	deletable := []string{"nonces", "rate_samples", "chain_blocks", "outbox", "claims", "transfer_watch"}
	readOnly := []string{"ledger_balances", "schema_migrations"}
	for table, privs := range got {
		switch {
		case slices.Contains(appendOnly, table):
			if privs != "INSERT,SELECT" {
				t.Errorf("%s: %s", table, privs)
			}
		case slices.Contains(deletable, table):
			if privs != "DELETE,INSERT,SELECT,UPDATE" {
				t.Errorf("%s: %s", table, privs)
			}
		case slices.Contains(readOnly, table):
			if privs != "SELECT" {
				t.Errorf("%s: %s", table, privs)
			}
		default:
			if privs != "INSERT,SELECT,UPDATE" {
				t.Errorf("%s: %s", table, privs)
			}
		}
	}
	var tables int
	if err := d.Owner.QueryRow(ctx, `SELECT count(*) FROM information_schema.tables WHERE table_schema = $1`, d.Schema).Scan(&tables); err != nil {
		t.Fatal(err)
	}
	if len(got) != tables {
		t.Fatalf("grants on %d of %d tables", len(got), tables)
	}
	var executable int
	if err := d.Owner.QueryRow(ctx, `SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
        WHERE n.nspname = $1 AND has_function_privilege('doxland_pay', p.oid, 'EXECUTE')`, d.Schema).Scan(&executable); err != nil {
		t.Fatal(err)
	}
	if executable != 0 {
		t.Fatalf("runtime role may execute %d functions", executable)
	}
}

func TestRuntimeRoleCannotBypass(t *testing.T) {
	d := testenv.NewDB(t)
	ctx := context.Background()
	for _, sql := range []string{
		`UPDATE ledger_balances SET balance = 1`,
		`DELETE FROM audit`,
		`UPDATE audit SET reason = 'x'`,
		`TRUNCATE ledger_entries`,
		`TRUNCATE audit`,
		`DELETE FROM ledger_txns`,
		`UPDATE ledger_accounts SET upper_bound = NULL`,
		`ALTER TABLE ledger_entries DISABLE TRIGGER ledger_entries_no_change`,
		`DROP TRIGGER audit_no_change ON audit`,
		`INSERT INTO ledger_balances (account_id, currency) VALUES (1, 'USD')`,
		`UPDATE price_sets SET rich_usd_cents = 1`,
	} {
		err := pgx.BeginFunc(ctx, d.Runtime, func(tx pgx.Tx) error {
			_, err := tx.Exec(ctx, sql)
			return err
		})
		if err == nil {
			t.Errorf("runtime role ran: %s", sql)
		}
	}
}
