package payments_test

import (
	"bytes"
	"errors"
	"strings"
	"testing"
	"time"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"

	"github.com/jackc/pgx/v5"
)

func canary(name string) string {
	return "canary " + name + " " + newUser()
}

func schemaContains(t *testing.T, e *testenv.Env, needle string) []string {
	t.Helper()
	rows, err := e.DB.Owner.Query(ctx, `SELECT table_name, column_name FROM information_schema.columns
        WHERE table_schema = $1 AND data_type IN ('text', 'jsonb', 'bytea', 'ARRAY')`, e.DB.Schema)
	if err != nil {
		t.Fatal(err)
	}
	type col struct{ table, column string }
	cols, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (col, error) {
		var c col
		return c, r.Scan(&c.table, &c.column)
	})
	if err != nil {
		t.Fatal(err)
	}
	var found []string
	for _, c := range cols {
		var n int64
		q := `SELECT count(*) FROM ` + pgx.Identifier{c.table}.Sanitize() + ` WHERE position($1::bytea IN convert_to(` +
			pgx.Identifier{c.column}.Sanitize() + `::text, 'UTF8')) > 0`
		if err := e.DB.Owner.QueryRow(ctx, q, []byte(needle)).Scan(&n); err != nil {
			t.Fatalf("%s.%s: %v", c.table, c.column, err)
		}
		if n > 0 {
			found = append(found, c.table+"."+c.column)
		}
	}
	return found
}

func TestAdminTextsAreSealedAndStillReadable(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	freeze, grant, price := canary("freeze"), canary("grant"), canary("price")
	if _, err := e.Svc.Freeze(ctx, u, freeze, adminActor); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.Unfreeze(ctx, u, canary("unfreeze"), adminActor); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.Freeze(ctx, u, freeze, adminActor); err != nil {
		t.Fatal(err)
	}
	if err := e.Svc.SetRank(ctx, u, "elite", grant, adminActor); err != nil {
		t.Fatal(err)
	}
	prices, err := e.Svc.Prices(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.ApplyPrices(ctx, payments.PriceInput{RichCents: prices.Current.RichUSDCents + 100,
		EliteCents: prices.Current.EliteUSDCents + 100, StarsPerUSD: prices.Current.StarsPerUSD, ExpectedVersion: prices.Current.Version,
		Reason: price}, adminActor); err != nil {
		t.Fatal(err)
	}
	for _, text := range []string{freeze, grant, price} {
		if found := schemaContains(t, e, text); len(found) != 0 {
			t.Fatalf("%q stored readable in %v", text, found)
		}
	}
	acct, err := e.Svc.AdminAccount(ctx, u)
	if err != nil {
		t.Fatal(err)
	}
	if !acct.Frozen || acct.FrozenReason == nil || *acct.FrozenReason != freeze {
		t.Fatalf("frozen reason %v", acct.FrozenReason)
	}
	if len(acct.Grants) == 0 || acct.Grants[0].GrantReason == nil || *acct.Grants[0].GrantReason != grant {
		t.Fatalf("grant reason %+v", acct.Grants)
	}
	user, err := e.Svc.Account(ctx, u)
	if err != nil || len(user.Grants) == 0 {
		t.Fatalf("user view %+v %v", user, err)
	}
	after, err := e.Svc.Prices(ctx)
	if err != nil || after.Current.Reason != price || after.History[1].Reason != prices.Current.Reason {
		t.Fatalf("price reasons %+v %v", after.Current, err)
	}
	var verify audit.VerifyResult
	if err := db.ReadOnly(ctx, e.DB.Runtime, func(tx pgx.Tx) error {
		verify, err = audit.Verify(ctx, tx)
		return err
	}); err != nil || !verify.OK || verify.Checked < 5 {
		t.Fatalf("audit chain %+v %v", verify, err)
	}
	var plain, sealedRows int64
	if err := e.DB.Owner.QueryRow(ctx, `SELECT count(*) FILTER (WHERE reason <> ''), count(*) FILTER (WHERE reason_sealed IS NOT NULL)
        FROM audit`).Scan(&plain, &sealedRows); err != nil || plain != 0 || sealedRows < 4 {
		t.Fatalf("audit reasons: %d clear, %d sealed, %v", plain, sealedRows, err)
	}
}

func TestAuditReasonsBindTheChain(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	if _, err := e.Svc.Freeze(ctx, u, canary("bound"), adminActor); err != nil {
		t.Fatal(err)
	}
	var at time.Time
	var prev, sealed []byte
	var seq int64
	if err := e.DB.Owner.QueryRow(ctx, `SELECT seq, prev_hash, reason_sealed, at FROM audit
        WHERE reason_sealed IS NOT NULL ORDER BY seq DESC LIMIT 1`).Scan(&seq, &prev, &sealed, &at); err != nil {
		t.Fatal(err)
	}
	text, err := e.Keys.OpenAudit(ctx, e.DB.Runtime, at, prev, sealed)
	if err != nil || !strings.HasPrefix(text, "canary bound ") {
		t.Fatalf("open %q %v", text, err)
	}
	other := bytes.Clone(prev)
	other[0] ^= 1
	if _, err := e.Keys.OpenAudit(ctx, e.DB.Runtime, at, other, sealed); err == nil {
		t.Fatal("a reason opened under another chain position")
	}
	tampered := bytes.Clone(sealed)
	tampered[len(tampered)-1] ^= 1
	if _, err := e.DB.Owner.Exec(ctx, `ALTER TABLE audit DISABLE TRIGGER USER`); err != nil {
		t.Fatal(err)
	}
	if _, err := e.DB.Owner.Exec(ctx, `UPDATE audit SET reason_sealed = $2 WHERE seq = $1`, seq, tampered); err != nil {
		t.Fatal(err)
	}
	var verify audit.VerifyResult
	if err := db.ReadOnly(ctx, e.DB.Runtime, func(tx pgx.Tx) error {
		verify, err = audit.Verify(ctx, tx)
		return err
	}); err != nil || verify.OK || verify.FirstBad == nil || *verify.FirstBad != seq {
		t.Fatalf("a changed sealed reason must break the chain at %d: %+v %v", seq, verify, err)
	}
}

func TestAdminActionsRefuseWhileTheKeyServiceIsSealed(t *testing.T) {
	e := testenv.New(t)
	e.Keyd.SetUnsealed(false)
	e.Keys.Keys.PollOnce(ctx)
	u := newUser()
	_, err := e.Svc.Freeze(ctx, u, canary("sealed"), adminActor)
	var pe *payments.Error
	if !errors.As(err, &pe) || pe.Code != "keys_unavailable" || pe.Status != 503 || pe.RetryAfter == 0 {
		t.Fatalf("freeze with keyd sealed: %v", err)
	}
	var n int64
	if err := e.DB.Owner.QueryRow(ctx, `SELECT count(*) FROM account_state WHERE user_id = $1`, u).Scan(&n); err != nil || n != 0 {
		t.Fatalf("a refused freeze left a row: %d %v", n, err)
	}
	e.Keyd.SetUnsealed(true)
	e.Keys.Keys.PollOnce(ctx)
	if _, err := e.Svc.Freeze(ctx, u, canary("unsealed"), adminActor); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.Freeze(ctx, newUser(), strings.Repeat("x", keystore.MaxReasonRunes+1), adminActor); !errors.As(err, &pe) ||
		pe.Code != "validation_failed" {
		t.Fatalf("oversized reason: %v", err)
	}
}

func TestLegacyClearReasonsAreResealed(t *testing.T) {
	e := testenv.New(t)
	u, legacy := newUser(), canary("legacy")
	if _, err := e.DB.Owner.Exec(ctx, `INSERT INTO account_state (user_id, frozen_at, frozen_reason, updated_at) VALUES ($1, now(), $2, now())`,
		u, legacy); err != nil {
		t.Fatal(err)
	}
	if _, err := e.DB.Owner.Exec(ctx, `UPDATE network_switches SET reason = $1 WHERE network = 'ton'`, legacy); err != nil {
		t.Fatal(err)
	}
	report, err := e.Keys.Reseal(ctx, e.DB.Runtime)
	if err != nil || report.Sealed < 2 || report.Remaining != 0 {
		t.Fatalf("reseal %+v %v", report, err)
	}
	if found := schemaContains(t, e, legacy); len(found) != 0 {
		t.Fatalf("legacy text still readable in %v", found)
	}
	acct, err := e.Svc.AdminAccount(ctx, u)
	if err != nil || acct.FrozenReason == nil || *acct.FrozenReason != legacy {
		t.Fatalf("resealed reason %v %v", acct.FrozenReason, err)
	}
	again, err := e.Keys.Reseal(ctx, e.DB.Runtime)
	if err != nil || again.Sealed != 0 || again.Remaining != 0 {
		t.Fatalf("second reseal %+v %v", again, err)
	}
}

func TestMonthKeysAreRewrappedAfterRotation(t *testing.T) {
	e := testenv.New(t)
	if _, err := e.Svc.Freeze(ctx, newUser(), canary("rotate"), adminActor); err != nil {
		t.Fatal(err)
	}
	old := e.Keyd.Rotate() - 1
	report, err := e.Keys.Rewrap(ctx, e.DB.Runtime)
	if err != nil || report.Moved != 1 || report.Remaining[old] != 0 {
		t.Fatalf("rewrap %+v %v", report, err)
	}
	if n, ok := e.Keyd.Usage(old, 0x60); !ok || n != 0 {
		t.Fatalf("generation usage %d %v", n, ok)
	}
	e.Keyd.Retire(old)
	e.Keys.Keys.Wipe()
	u := newUser()
	text := canary("after")
	if _, err := e.Svc.Freeze(ctx, u, text, adminActor); err != nil {
		t.Fatal(err)
	}
	acct, err := e.Svc.AdminAccount(ctx, u)
	if err != nil || acct.FrozenReason == nil || *acct.FrozenReason != text {
		t.Fatalf("reason after retiring the old generation %v %v", acct.FrozenReason, err)
	}
}
