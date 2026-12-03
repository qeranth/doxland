package payments_test

import (
	"math/big"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

func TestCryptoOrderInvoiceAndIdempotency(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := newUser()
	req := cryptoReq(u, "rich", "tron", "USDT")
	var wg sync.WaitGroup
	results := make([]payments.CreateResult, 5)
	errs := make([]error, 5)
	for i := range 5 {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			results[i], errs[i] = e.Svc.CreateOrder(ctx, req, userActor(u))
		}(i)
	}
	wg.Wait()
	created := 0
	for i := range 5 {
		if errs[i] != nil || results[i].OrderID != results[0].OrderID {
			t.Fatalf("replay %d: %v", i, errs[i])
		}
		if !results[i].Replay {
			created++
		}
	}
	if created != 1 {
		t.Fatalf("%d orders created from one key", created)
	}
	v := view(t, e, results[0].OrderID)
	inv := v.Invoices[0]
	if v.Price != 1000 || v.Due != 1000 || inv.DueCents != 1000 || inv.Decimals != 6 || !strings.HasPrefix(inv.Address, "T") {
		t.Fatalf("order %+v", v)
	}
	amount, _ := new(big.Int).SetString(inv.Amount, 10)
	if amount.Cmp(big.NewInt(10000001)) < 0 || inv.AmountText != strings.TrimRight(strings.TrimRight(inv.AmountText, "0"), ".") {
		t.Fatalf("amount %s", inv.Amount)
	}
	if inv.PaymentURI != nil || v.SecondsLeft != 1800 || !v.Actions.Cancel || !v.Actions.Claim {
		t.Fatalf("view %+v", v)
	}
	mismatch := req
	mismatch.Product = "elite"
	if _, err := e.Svc.CreateOrder(ctx, mismatch, userActor(u)); code(err) != "idempotency_key_mismatch" {
		t.Fatalf("mismatch: %v", err)
	}
	checkInvariants(t, e)
}

func TestEligibilityAndUpgradePrice(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	if _, err := e.Svc.CreateOrder(ctx, starsReq(u, "upgrade", "site"), userActor(u)); code(err) != "rank_not_eligible" {
		t.Fatalf("upgrade without rich: %v", err)
	}
	if err := e.Svc.SetRank(ctx, u, "rich", "qa grant", adminActor); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.CreateOrder(ctx, starsReq(u, "elite", "site"), userActor(u)); code(err) != "rank_not_eligible" {
		t.Fatalf("elite at rich: %v", err)
	}
	v := create(t, e, starsReq(u, "upgrade", "site"))
	if v.Price != 1500 || v.Currency != "XTR" || v.Stars == nil || v.Stars.LinkState != "ready" || v.Stars.Link == nil {
		t.Fatalf("upgrade order %+v", v)
	}
	if len(e.Stars.Calls) != 1 || e.Stars.Calls[0].Locale != "tr" || e.Stars.Calls[0].Stars != 1500 || e.Stars.Calls[0].RankTo != "elite" {
		t.Fatalf("stars link request %+v", e.Stars.Calls)
	}
	if err := e.Svc.SetRank(ctx, u, "rich", "again", adminActor); code(err) != "no_change" {
		t.Fatalf("no change: %v", err)
	}
	checkInvariants(t, e)
}

func TestCreditMethodAndReserve(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := newUser()
	req := starsReq(u, "rich", "site")
	req.Method = "credit"
	if _, err := e.Svc.CreateOrder(ctx, req, userActor(u)); code(err) != "credit_insufficient" {
		t.Fatalf("no credit: %v", err)
	}
	giveCredit(t, e, u, 1200)
	req.IdemKey = idem()
	v := create(t, e, req)
	if v.State != "fulfilled" || rank(t, e, u) != "rich" {
		t.Fatalf("credit order %s", v.State)
	}
	acct, _ := e.Svc.Account(ctx, u)
	if acct.CreditCents != 200 {
		t.Fatalf("credit left %d", acct.CreditCents)
	}
	u2 := newUser()
	giveCredit(t, e, u2, 950)
	cr := cryptoReq(u2, "rich", "tron", "USDT")
	cr.UseCredit = true
	o := create(t, e, cr)
	if o.CreditAppliedCents != 900 || o.Invoices[0].DueCents != 100 {
		t.Fatalf("reserve keeps the network minimum: applied %d due %d", o.CreditAppliedCents, o.Invoices[0].DueCents)
	}
	if _, err := e.Svc.CancelOrder(ctx, u2, o.Ref, userActor(u2)); err != nil {
		t.Fatal(err)
	}
	acct, _ = e.Svc.Account(ctx, u2)
	if acct.CreditCents != 950 || viewRef(t, e, o.Ref).State != "cancelled" {
		t.Fatalf("release on cancel: %d", acct.CreditCents)
	}
	if _, err := e.Svc.CancelOrder(ctx, u2, o.Ref, userActor(u2)); code(err) != "invalid_transition" {
		t.Fatalf("second cancel: %v", err)
	}
	if _, err := e.Svc.CancelOrder(ctx, u, o.Ref, userActor(u)); code(err) != "not_found" {
		t.Fatalf("foreign cancel: %v", err)
	}
	checkInvariants(t, e)
}

func TestOrderLimits(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := newUser()
	a := create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
	create(t, e, cryptoReq(u, "rich", "tron", "TRX"))
	if _, err := e.Svc.CreateOrder(ctx, cryptoReq(u, "rich", "tron", "USDT"), userActor(u)); code(err) != "too_many_open_orders" {
		t.Fatalf("third open order: %v", err)
	}
	if _, err := e.Svc.CancelOrder(ctx, u, a.Ref, userActor(u)); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 4; i++ {
		v := create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
		if _, err := e.Svc.CancelOrder(ctx, u, v.Ref, userActor(u)); err != nil {
			t.Fatal(err)
		}
	}
	_, err := e.Svc.CreateOrder(ctx, cryptoReq(u, "rich", "tron", "USDT"), userActor(u))
	var pe *payments.Error
	if code(err) != "too_many_orders" || !asErr(err, &pe) || pe.Status != 429 || pe.RetryAfter < 3500 {
		t.Fatalf("hourly limit: %v", err)
	}
	u2 := newUser()
	for i := 0; i < 8; i++ {
		v := create(t, e, cryptoReq(u2, "rich", "tron", "USDT"))
		if i%5 == 4 {
			e.Clock.Advance(time.Hour)
		}
		e.Clock.Advance(33 * time.Minute)
		e.RefreshPrices()
		e.Poll("tron")
		if err := e.Svc.Sweep(ctx); err != nil {
			t.Fatal(err)
		}
		if st := viewRef(t, e, v.Ref).State; st != "expired" {
			t.Fatalf("order %d %s", i, st)
		}
		e.RefreshPrices()
		e.Poll("tron")
	}
	if _, err := e.Svc.CreateOrder(ctx, cryptoReq(u2, "rich", "tron", "USDT"), userActor(u2)); code(err) != "too_many_unpaid" {
		t.Fatalf("unpaid cooldown: %v", err)
	}
	if _, err := e.Svc.CreateOrder(ctx, starsReq(u2, "rich", "site"), userActor(u2)); err != nil {
		t.Fatalf("stars allowed during the crypto cooldown: %v", err)
	}
	checkInvariants(t, e)
}

func asErr(err error, target **payments.Error) bool {
	pe, ok := err.(*payments.Error)
	if ok {
		*target = pe
	}
	return ok
}

func TestPriceChangeLeavesOpenOrders(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := newUser()
	c := create(t, e, cryptoReq(u, "elite", "tron", "USDT"))
	s := create(t, e, starsReq(newUser(), "rich", "site"))
	if _, err := e.Svc.PreviewPrices(ctx, payments.PriceInput{RichCents: 1200, EliteCents: 1250, StarsPerUSD: 100, ExpectedVersion: 1}); code(err) != "validation_failed" {
		t.Fatalf("elite not above rich: %v", err)
	}
	if _, err := e.Svc.PreviewPrices(ctx, payments.PriceInput{RichCents: 1000, EliteCents: 2500, StarsPerUSD: 80, ExpectedVersion: 1}); code(err) != "validation_failed" {
		t.Fatalf("margin: %v", err)
	}
	p, err := e.Svc.PreviewPrices(ctx, payments.PriceInput{RichCents: 1500, EliteCents: 3000, StarsPerUSD: 120, ExpectedVersion: 1})
	if err != nil || p.OpenOrders != 2 {
		t.Fatalf("preview %v %d", err, p.OpenOrders)
	}
	if _, err := e.Svc.ApplyPrices(ctx, payments.PriceInput{RichCents: 1500, EliteCents: 3000, StarsPerUSD: 120, ExpectedVersion: 1,
		Reason: "raise"}, adminActor); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Svc.ApplyPrices(ctx, payments.PriceInput{RichCents: 1600, EliteCents: 3000, StarsPerUSD: 120, ExpectedVersion: 1,
		Reason: "stale"}, adminActor); code(err) != "stale_price_version" {
		t.Fatalf("stale: %v", err)
	}
	if v := viewRef(t, e, c.Ref); v.Price != 2500 || v.Invoices[0].Amount != c.Invoices[0].Amount {
		t.Fatal("an open crypto order changed with the price")
	}
	if v := viewRef(t, e, s.Ref); v.Price != 1000 {
		t.Fatal("an open Stars order changed with the price")
	}
	n := create(t, e, starsReq(newUser(), "rich", "site"))
	if n.Price != 1800 {
		t.Fatalf("new price %d", n.Price)
	}
	ok, _, err := e.Svc.Precheck(ctx, payments.PrecheckRequest{OrderID: orderID(t, e, s.Ref), Stars: 1000, Payer: 5, Origin: "site"})
	if err != nil || !ok {
		t.Fatalf("precheck against the order price: %v %v", ok, err)
	}
	checkInvariants(t, e)
}

func orderID(t *testing.T, e *testenv.Env, ref string) string {
	t.Helper()
	var id string
	if err := e.DB.Runtime.QueryRow(ctx, `SELECT id FROM orders WHERE ref = $1`, ref).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

func TestFrozenAndErased(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := newUser()
	open := create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
	if _, err := e.Svc.Freeze(ctx, u, "ban", adminActor); err != nil {
		t.Fatal(err)
	}
	if viewRef(t, e, open.Ref).State != "cancelled" {
		t.Fatal("freeze keeps an unpaid open order")
	}
	if _, err := e.Svc.CreateOrder(ctx, cryptoReq(u, "rich", "tron", "USDT"), userActor(u)); code(err) != "account_frozen" {
		t.Fatalf("frozen: %v", err)
	}
	if _, err := e.Svc.Unfreeze(ctx, u, "appeal", adminActor); err != nil {
		t.Fatal(err)
	}
	create(t, e, cryptoReq(u, "rich", "tron", "USDT"))
	if err := e.Svc.SetRank(ctx, u, "elite", "gift", adminActor); err != nil {
		t.Fatal(err)
	}
	giveCredit(t, e, u, 300)
	if err := e.Svc.Erase(ctx, u, userActor(u)); err != nil {
		t.Fatal(err)
	}
	acct, _ := e.Svc.Account(ctx, u)
	if acct.Rank != nil || acct.CreditCents != 0 || !acct.Frozen || acct.OpenOrders != 0 {
		t.Fatalf("erase %+v", acct)
	}
	if err := e.Svc.Erase(ctx, u, userActor(u)); err != nil {
		t.Fatal("erase is idempotent")
	}
	if _, err := e.Svc.CreateOrder(ctx, starsReq(u, "rich", "site"), userActor(u)); code(err) != "account_frozen" {
		t.Fatalf("erased: %v", err)
	}
	checkInvariants(t, e)
}

func TestSetRankDowngradeAndPushes(t *testing.T) {
	e := testenv.New(t)
	u := newUser()
	steps := []struct{ to, want string }{{"elite", "elite"}, {"rich", "rich"}, {"none", "none"}, {"rich", "rich"}}
	for _, s := range steps {
		if err := e.Svc.SetRank(ctx, u, s.to, "qa", adminActor); err != nil {
			t.Fatal(err)
		}
		if got := rank(t, e, u); got != s.want {
			t.Fatalf("set %s: %s", s.to, got)
		}
	}
	a, _ := e.Svc.Account(ctx, u)
	if a.Version != 4 {
		t.Fatalf("version %d", a.Version)
	}
	kinds := outboxKinds(t, e)
	if kinds["rank.push"] != 4 || kinds["notify"] != 4 {
		t.Fatalf("outbox %v", kinds)
	}
	checkInvariants(t, e)
}
