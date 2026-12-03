package payments_test

import (
	"context"
	"testing"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

func TestSmokeTronUSDT(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	ctx := context.Background()
	user := "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	net, asset := "tron", "USDT"
	res, err := e.Svc.CreateOrder(ctx, payments.OrderRequest{UserID: user, Username: "alice", Product: "rich", Method: "crypto",
		Network: &net, Asset: &asset, IdemKey: "Zm9ybS10b2tlbi0wMDAwMDAwMQ", Origin: "site", Locale: "en"},
		audit.Actor{Type: "user", ID: user, Name: "alice"})
	if err != nil {
		t.Fatal(err)
	}
	v, err := e.Svc.OrderByID(ctx, res.OrderID, false)
	if err != nil {
		t.Fatal(err)
	}
	inv := v.Invoices[0]
	t.Logf("invoice %s %s %s", inv.Address, inv.Amount, inv.AmountText)
	if _, err := e.Chain.AddTransfer("tron", chain.TransferRequest{To: inv.Address, Asset: "USDT", Amount: inv.Amount}); err != nil {
		t.Fatal(err)
	}
	e.Poll("tron")
	v, _ = e.Svc.OrderByID(ctx, res.OrderID, false)
	t.Logf("after seen: %s / %s", v.State, v.Invoices[0].State)
	if err := e.Chain.SetFinality("tron", 0); err != nil {
		t.Fatal(err)
	}
	e.Chain.Mine("tron", 2)
	e.Poll("tron")
	v, _ = e.Svc.OrderByID(ctx, res.OrderID, false)
	if v.State != "fulfilled" {
		t.Fatalf("order state %s invoice %s", v.State, v.Invoices[0].State)
	}
}
