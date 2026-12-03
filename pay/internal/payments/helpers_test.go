package payments_test

import (
	"context"
	"errors"
	"math/big"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/db"
	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/ledger"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

func newUser() string { return ids.UUIDv7(time.Now()) }

func userActor(u string) audit.Actor {
	return audit.Actor{Type: "user", ID: u, Name: "user_" + u[len(u)-6:]}
}

var adminActor = audit.Actor{Type: "admin", ID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c", Name: "qa_admin"}

func idem() string { return "idem-" + ids.OrderRef() + ids.OrderRef() }

func strp(s string) *string { return &s }

func cryptoReq(u, product, network, asset string) payments.OrderRequest {
	return payments.OrderRequest{UserID: u, Username: "user", Product: product, Method: "crypto", Network: strp(network),
		Asset: strp(asset), IdemKey: idem(), Origin: "site", Locale: "en"}
}

func starsReq(u, product, origin string) payments.OrderRequest {
	return payments.OrderRequest{UserID: u, Username: "user", Product: product, Method: "stars", IdemKey: idem(), Origin: origin,
		Locale: "tr"}
}

func create(t *testing.T, e *testenv.Env, req payments.OrderRequest) payments.OrderView {
	t.Helper()
	res, err := e.Svc.CreateOrder(ctx, req, userActor(req.UserID))
	if err != nil {
		t.Fatalf("create order: %v", err)
	}
	return view(t, e, res.OrderID)
}

func view(t *testing.T, e *testenv.Env, id string) payments.OrderView {
	t.Helper()
	v, err := e.Svc.OrderByID(ctx, id, false)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func viewRef(t *testing.T, e *testenv.Env, ref string) payments.OrderView {
	t.Helper()
	v, err := e.Svc.OrderByRef(ctx, ref, nil, true)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func code(err error) string {
	var pe *payments.Error
	if errors.As(err, &pe) {
		return pe.Code
	}
	if err == nil {
		return ""
	}
	return "error:" + err.Error()
}

func send(t *testing.T, e *testenv.Env, network string, inv payments.InvoiceView, amount string, memo *string) string {
	t.Helper()
	req := chain.TransferRequest{To: rawAddress(network, inv.Address), Asset: inv.Asset, Amount: amount, Memo: memo}
	if inv.SolReference != nil {
		req.Reference = inv.SolReference
	}
	tr, err := e.Chain.AddTransfer(network, req)
	if err != nil {
		t.Fatal(err)
	}
	return tr.TxID
}

func rawAddress(network, display string) string {
	if network == "ton" {
		return testenv.TONAddr()
	}
	return display
}

func add(a string, delta int64) string {
	v, _ := new(big.Int).SetString(a, 10)
	return v.Add(v, big.NewInt(delta)).String()
}

func giveCredit(t *testing.T, e *testenv.Env, u string, cents int64) {
	t.Helper()
	err := db.Tx(ctx, e.DB.Runtime, func(tx pgx.Tx) error {
		key := "payment.crypto:test-" + ids.OrderRef()
		id, _, err := ledger.Post(ctx, tx, e.Clock.Now(), ledger.Posting{Kind: "payment.crypto", IdemKey: key, Currency: "USD",
			Lines: []ledger.Line{ledger.L(ledger.Receipts("tron", "USDT"), cents), ledger.L(ledger.CreditCode(u), -cents)}})
		if err != nil {
			return err
		}
		return audit.Append(ctx, tx, e.Clock.Now(), audit.System, audit.Entry{Action: "review.resolve", TargetType: "account",
			TargetID: u, Details: map[string]any{"ledger": []any{id}}}, e.Keys.AuditSealer())
	})
	if err != nil {
		t.Fatal(err)
	}
}

func checkInvariants(t *testing.T, e *testenv.Env) {
	t.Helper()
	r := &invariants.Runner{Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys}
	res, err := r.Run(ctx, audit.System)
	if err != nil {
		t.Fatal(err)
	}
	if !res.OK {
		t.Fatalf("invariant violations: %+v", res.Violations)
	}
}

func rank(t *testing.T, e *testenv.Env, u string) string {
	t.Helper()
	a, err := e.Svc.Account(ctx, u)
	if err != nil {
		t.Fatal(err)
	}
	if a.Rank == nil {
		return "none"
	}
	return *a.Rank
}

func outboxKinds(t *testing.T, e *testenv.Env) map[string]int {
	t.Helper()
	rows, err := e.DB.Runtime.Query(ctx, `SELECT kind, count(*) FROM outbox GROUP BY kind`)
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]int{}
	for rows.Next() {
		var k string
		var n int
		_ = rows.Scan(&k, &n)
		out[k] = n
	}
	return out
}
