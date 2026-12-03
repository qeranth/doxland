package payments_test

import (
	"encoding/hex"
	"testing"

	"doxland/pay/internal/testenv"
)

func TestAdminViewsCarryWhatThePanelNeeds(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("solana")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "solana", "USDT"))
	inv := o.Invoices[0]
	send(t, e, "solana", inv, add(inv.Amount, 15000000), nil)
	e.Poll("solana")
	if viewRef(t, e, o.Ref).State != "fulfilled" {
		t.Fatal("overpaid order not fulfilled")
	}
	var item string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT r.id FROM review_items r JOIN orders o ON o.id = r.order_id
        WHERE o.ref = $1 AND r.kind = 'overpaid'`, o.Ref).Scan(&item); err != nil {
		t.Fatal(err)
	}
	rv, err := e.Svc.ReviewItem(ctx, item)
	if err != nil || rv.Order == nil || rv.Order.UserID == nil || *rv.Order.UserID != u || rv.Order.Funded != 2500 || rv.Order.RankTo != "rich" {
		t.Fatalf("review item order %+v %v", rv.Order, err)
	}

	ov, err := e.Svc.Overview(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, period := range []string{"today", "7d", "30d"} {
		if got := ov.Revenue[period]; got["crypto"] != 1000 || got["stars"] != 0 || got["credit"] != 0 {
			t.Fatalf("revenue %s %+v", period, got)
		}
	}
	if ov.Outbox.Dead != 0 || ov.Outbox.Pending < 1 {
		t.Fatalf("outbox %+v", ov.Outbox)
	}
	checkInvariants(t, e)
	if ov, err = e.Svc.Overview(ctx); err != nil || ov.Invariants == nil || !ov.Invariants.OK || ov.Invariants.Violations != 0 {
		t.Fatalf("invariants %+v %v", ov.Invariants, err)
	}

	if err := e.Svc.SetRank(ctx, u, "none", "test revoke", adminActor); err != nil {
		t.Fatal(err)
	}
	page, err := e.Svc.RankPage(ctx, nil, nil, 50)
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range page.Items {
		if row.Rank != "rich" && row.Rank != "elite" {
			t.Fatalf("rank list shows %q", row.Rank)
		}
	}
	none := "none"
	if page, err = e.Svc.RankPage(ctx, &none, nil, 50); err != nil || len(page.Items) != 1 || page.Items[0].UserID != u {
		t.Fatalf("explicit none filter %+v %v", page.Items, err)
	}

	items, _, err := e.Svc.AuditPage(ctx, nil, 100)
	if err != nil || len(items) < 3 {
		t.Fatalf("audit %d %v", len(items), err)
	}
	revoked := false
	for _, it := range items {
		revoked = revoked || it.Reason == "test revoke"
	}
	if !revoked {
		t.Fatal("the audit page does not show the sealed reason of the rank revocation")
	}
	for i, it := range items {
		for _, h := range []string{it.PrevHash, it.Hash} {
			if b, err := hex.DecodeString(h); err != nil || len(b) != 32 {
				t.Fatalf("audit %d hash %q", it.Seq, h)
			}
		}
		if i+1 < len(items) && it.PrevHash != items[i+1].Hash {
			t.Fatalf("audit %d does not link to %d", it.Seq, items[i+1].Seq)
		}
		for key, v := range it.Details {
			switch v.(type) {
			case []any, map[string]any:
				t.Fatalf("audit %d detail %s is not flat", it.Seq, key)
			}
		}
	}
}
