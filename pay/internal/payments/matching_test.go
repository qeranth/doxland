package payments_test

import (
	"testing"
	"time"

	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

func reviewOf(t *testing.T, e *testenv.Env, txid string) (string, string) {
	t.Helper()
	var kind, id string
	err := e.DB.Runtime.QueryRow(ctx, `SELECT r.kind, r.id FROM review_items r JOIN transfers t ON t.id = r.transfer_id
        WHERE t.txid = $1 ORDER BY r.created_at DESC LIMIT 1`, txid).Scan(&kind, &id)
	if err != nil {
		return "", ""
	}
	return kind, id
}

func transferState(t *testing.T, e *testenv.Env, txid string) (string, string) {
	t.Helper()
	var state, match string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT state, match FROM transfers WHERE txid = $1`, txid).Scan(&state, &match); err != nil {
		t.Fatal(err)
	}
	return state, match
}

func TestOverpayUnderpayRemainderAndReview(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("solana")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "solana", "USDT"))
	inv := o.Invoices[0]
	send(t, e, "solana", inv, add(inv.Amount, 2000000), nil)
	e.Poll("solana")
	v := viewRef(t, e, o.Ref)
	acct, _ := e.Svc.Account(ctx, u)
	if v.State != "fulfilled" || acct.CreditCents != 200 || rank(t, e, u) != "rich" {
		t.Fatalf("overpay: %s credit %d", v.State, acct.CreditCents)
	}
	u2 := newUser()
	o2 := create(t, e, cryptoReq(u2, "rich", "solana", "USDT"))
	send(t, e, "solana", o2.Invoices[0], "6000000", nil)
	e.Poll("solana")
	e.Clock.Advance(33 * time.Minute)
	e.RefreshPrices()
	e.Poll("solana")
	if err := e.Svc.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	v2 := viewRef(t, e, o2.Ref)
	if v2.State != "underpaid" || v2.Funded != 600 || !v2.Actions.Remainder || v2.Review == nil || v2.Review.State != "waiting_customer" {
		t.Fatalf("underpaid %+v", v2)
	}
	if _, err := e.Svc.Remainder(ctx, u2, o2.Ref, "solana", "USDT", userActor(u2)); err != nil {
		t.Fatal(err)
	}
	v2 = viewRef(t, e, o2.Ref)
	rem := v2.Invoices[1]
	if rem.DueCents != 400 || rem.Seq != 2 {
		t.Fatalf("remainder %+v", rem)
	}
	e.Poll("solana")
	send(t, e, "solana", rem, rem.Amount, nil)
	e.Poll("solana")
	v2 = viewRef(t, e, o2.Ref)
	if v2.State != "fulfilled" || rank(t, e, u2) != "rich" || v2.Review == nil || v2.Review.State != "resolved" {
		t.Fatalf("remainder paid: %s %+v", v2.State, v2.Review)
	}
	u3 := newUser()
	o3 := create(t, e, cryptoReq(u3, "rich", "solana", "USDT"))
	send(t, e, "solana", o3.Invoices[0], "9000000", nil)
	e.Poll("solana")
	e.Clock.Advance(33 * time.Minute)
	e.RefreshPrices()
	e.Poll("solana")
	_ = e.Svc.Sweep(ctx)
	e.Clock.Advance(25 * time.Hour)
	e.RefreshPrices()
	_ = e.Svc.Sweep(ctx)
	v3 := viewRef(t, e, o3.Ref)
	if v3.State != "review" || v3.Review.State != "open" {
		t.Fatalf("after 24 h: %s %+v", v3.State, v3.Review)
	}
	var item string
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT id FROM review_items WHERE order_id = $1 AND kind = 'underpaid'`, orderID(t, e, o3.Ref)).Scan(&item)
	if err := e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "dismissed", Reason: "x"}, adminActor); code(err) != "not_allowed" {
		t.Fatalf("not allowed: %v", err)
	}
	if err := e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "accept_shortfall", Reason: "goodwill"}, adminActor); err != nil {
		t.Fatal(err)
	}
	if err := e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "accept_shortfall", Reason: "again"}, adminActor); code(err) != "stale" {
		t.Fatalf("stale: %v", err)
	}
	if viewRef(t, e, o3.Ref).State != "fulfilled" || rank(t, e, u3) != "rich" {
		t.Fatal("shortfall accepted")
	}
	checkInvariants(t, e)
}

func TestUnmatchedLateAndPredating(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	stray := send(t, e, "tron", payments.InvoiceView{Address: testenv.TronAddr(), Asset: "USDT"}, "10000007", nil)
	e.Poll("tron")
	e.Clock.Advance(5 * time.Minute)
	e.RefreshPrices()
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
	e.Poll("tron")
	if st, m := transferState(t, e, stray); st != "final" || m != "review" {
		t.Fatalf("stray %s %s", st, m)
	}
	if k, _ := reviewOf(t, e, stray); k != "wrong_amount" && k != "unmatched" {
		t.Fatalf("stray review %s", k)
	}
	if viewRef(t, e, o.Ref).State != "open" {
		t.Fatal("an older transfer matched a newer invoice")
	}
	close := send(t, e, "tron", o.Invoices[0], add(o.Invoices[0].Amount, 300000), nil)
	e.Poll("tron")
	if st, m := transferState(t, e, close); st != "final" || m != "review" {
		t.Fatalf("near amount %s %s", st, m)
	}
	k, item := reviewOf(t, e, close)
	if k != "wrong_amount" {
		t.Fatalf("near amount review %s", k)
	}
	rv, err := e.Svc.ReviewItem(ctx, item)
	if err != nil || len(rv.Suggestions) == 0 || rv.Suggestions[0].OrderRef != o.Ref {
		t.Fatalf("suggestions %+v %v", rv.Suggestions, err)
	}
	if _, listed := rv.Details["suggestions"]; listed {
		t.Fatal("the internal suggestion list leaked into the details")
	}
	if err := e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "credit_order", OrderRef: &o.Ref, Reason: "customer mail"}, adminActor); err != nil {
		t.Fatal(err)
	}
	if viewRef(t, e, o.Ref).State != "fulfilled" {
		t.Fatal("credit_order")
	}
	u2 := newUser()
	o2 := create(t, e, cryptoReq(u2, "rich", "tron", "USDT"))
	e.Clock.Advance(40 * time.Minute)
	e.RefreshPrices()
	_ = e.Svc.Sweep(ctx)
	late := send(t, e, "tron", o2.Invoices[0], o2.Invoices[0].Amount, nil)
	e.Poll("tron")
	k, item = reviewOf(t, e, late)
	if k != "late" {
		t.Fatalf("late review %s", k)
	}
	if err := e.Svc.Resolve(ctx, payments.ResolveRequest{ItemID: item, Action: "to_credit", UserID: &u2, Reason: "late"}, adminActor); err != nil {
		t.Fatal(err)
	}
	acct, _ := e.Svc.Account(ctx, u2)
	if acct.CreditCents != 1000 {
		t.Fatalf("late credit %d", acct.CreditCents)
	}
	dust := send(t, e, "tron", payments.InvoiceView{Address: testenv.TronAddr(), Asset: "TRX"}, "1000", nil)
	e.Poll("tron")
	if st, m := transferState(t, e, dust); st != "dust" || m != "ignored" {
		t.Fatalf("dust %s %s", st, m)
	}
	checkInvariants(t, e)
}

func TestLargeAndClosedAccounts(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("solana")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "solana", "USDT"))
	big := send(t, e, "solana", o.Invoices[0], "250000000", nil)
	e.Poll("solana")
	if k, _ := reviewOf(t, e, big); k != "large" || viewRef(t, e, o.Ref).State != "open" {
		t.Fatalf("more than 20 times the due: %s", k)
	}
	u2 := newUser()
	o2 := create(t, e, cryptoReq(u2, "rich", "solana", "USDT"))
	if _, err := e.Svc.Freeze(ctx, u2, "ban", adminActor); err != nil {
		t.Fatal(err)
	}
	paid := send(t, e, "solana", o2.Invoices[0], o2.Invoices[0].Amount, nil)
	e.Poll("solana")
	if k, _ := reviewOf(t, e, paid); k != "account_closed" {
		t.Fatalf("payment by reference to a frozen account: %s", k)
	}
	checkInvariants(t, e)
}

func TestTONCommentAndWrongAsset(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("ton")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "ton", "TON"))
	inv := o.Invoices[0]
	if inv.TonComment == nil || inv.PaymentURI == nil {
		t.Fatal("ton invoice")
	}
	memo := " DX-" + (*inv.TonComment)[2:] + " "
	tx := send(t, e, "ton", inv, inv.Amount, &memo)
	e.Poll("ton")
	e.Chain.Mine("ton", 2)
	e.Poll("ton")
	if viewRef(t, e, o.Ref).State != "fulfilled" {
		st, m := transferState(t, e, tx)
		t.Fatalf("comment match: %s %s", st, m)
	}
	u2 := newUser()
	o2 := create(t, e, cryptoReq(u2, "rich", "ton", "TON"))
	comment := *o2.Invoices[0].TonComment
	wrong := send(t, e, "ton", payments.InvoiceView{Address: o2.Invoices[0].Address, Asset: "USDT"}, "10000000", &comment)
	e.Poll("ton")
	e.Chain.Mine("ton", 2)
	e.Poll("ton")
	if k, _ := reviewOf(t, e, wrong); k != "wrong_asset" {
		t.Fatalf("jetton paid with a TON invoice comment: %s", k)
	}
	checkInvariants(t, e)
}

func TestSolanaReference(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("solana")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "solana", "USDC"))
	inv := o.Invoices[0]
	if inv.SolReference == nil {
		t.Fatal("reference")
	}
	send(t, e, "solana", inv, add(inv.Amount, 1), nil)
	e.Poll("solana")
	if v := viewRef(t, e, o.Ref); v.State != "fulfilled" {
		t.Fatalf("reference match with an amount off by one unit: %s", v.State)
	}
	checkInvariants(t, e)
}

func TestReservationsDistinctUnderConcurrency(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	type res struct {
		amount string
		err    error
	}
	out := make(chan res, 200)
	for i := 0; i < 200; i++ {
		go func() {
			u := newUser()
			r, err := e.Svc.CreateOrder(ctx, cryptoReq(u, "rich", "tron", "USDT"), userActor(u))
			if err != nil {
				out <- res{err: err}
				return
			}
			v, err := e.Svc.OrderByID(ctx, r.OrderID, false)
			if err != nil {
				out <- res{err: err}
				return
			}
			out <- res{amount: v.Invoices[0].Amount}
		}()
	}
	seen := map[string]bool{}
	for i := 0; i < 200; i++ {
		r := <-out
		if r.err != nil {
			t.Fatal(r.err)
		}
		if seen[r.amount] || r.amount == "10000000" {
			t.Fatalf("amount %s reused or equal to the base", r.amount)
		}
		seen[r.amount] = true
	}
	e.Clock.Advance(33*time.Minute + 24*time.Hour + 7*24*time.Hour + time.Minute)
	e.RefreshPrices()
	if err := e.Svc.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	var live int
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT count(*) FROM amount_reservations WHERE released_at IS NULL`).Scan(&live)
	if live != 0 {
		t.Fatalf("live reservations after quarantine %d", live)
	}
}

func TestUTXODerivedAddresses(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("bitcoin")
	u := newUser()
	o := create(t, e, cryptoReq(u, "elite", "bitcoin", "BTC"))
	inv := o.Invoices[0]
	if inv.Address != "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu" {
		t.Fatalf("first derived address %s", inv.Address)
	}
	if _, err := e.Svc.CancelOrder(ctx, u, o.Ref, userActor(u)); err != nil {
		t.Fatal(err)
	}
	o2 := create(t, e, cryptoReq(u, "elite", "bitcoin", "BTC"))
	if o2.Invoices[0].Address != "bc1qnjg0jd8228aq7egyzacy8cys3knf9xvrerkf9g" {
		t.Fatal("addresses are never reused")
	}
	if _, err := e.Chain.AddTransfer("bitcoin", chain.TransferRequest{To: o2.Invoices[0].Address, Asset: "BTC",
		Amount: o2.Invoices[0].Amount, Mempool: true}); err != nil {
		t.Fatal(err)
	}
	e.Poll("bitcoin")
	if v := viewRef(t, e, o2.Ref); v.Invoices[0].State != "confirming" || len(v.Invoices[0].Transfers) != 1 {
		t.Fatalf("mempool: %+v", v.Invoices[0])
	}
	e.Chain.Mine("bitcoin", 1)
	e.Poll("bitcoin")
	if viewRef(t, e, o2.Ref).State == "fulfilled" {
		t.Fatal("one confirmation is not final on bitcoin")
	}
	e.Chain.Mine("bitcoin", 1)
	e.Poll("bitcoin")
	if v := viewRef(t, e, o2.Ref); v.State != "fulfilled" || rank(t, e, u) != "elite" {
		t.Fatalf("two confirmations with proofs: %s", v.State)
	}
	checkInvariants(t, e)
}

func TestASmallShortfallIsInvoicedAtTheNetworkMinimumAndTheExcessCredited(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("solana")
	u := newUser()
	o := create(t, e, cryptoReq(u, "rich", "solana", "USDT"))
	send(t, e, "solana", o.Invoices[0], "9600000", nil)
	e.Poll("solana")
	e.Clock.Advance(33 * time.Minute)
	e.RefreshPrices()
	e.Poll("solana")
	if err := e.Svc.Sweep(ctx); err != nil {
		t.Fatal(err)
	}
	if v := viewRef(t, e, o.Ref); v.State != "underpaid" || v.Due != 40 {
		t.Fatalf("underpaid %s due %d", v.State, v.Due)
	}
	if _, err := e.Svc.Remainder(ctx, u, o.Ref, "solana", "USDT", userActor(u)); err != nil {
		t.Fatal(err)
	}
	rem := viewRef(t, e, o.Ref).Invoices[1]
	if rem.DueCents != 100 {
		t.Fatalf("the remainder invoice asks for %d cents, below the network minimum", rem.DueCents)
	}
	send(t, e, "solana", rem, rem.Amount, nil)
	e.Poll("solana")
	acct, _ := e.Svc.Account(ctx, u)
	if v := viewRef(t, e, o.Ref); v.State != "fulfilled" || acct.CreditCents != 60 || rank(t, e, u) != "rich" {
		t.Fatalf("remainder at the minimum: %s credit %d", v.State, acct.CreditCents)
	}
	checkInvariants(t, e)
}
