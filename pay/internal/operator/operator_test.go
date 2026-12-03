package operator_test

import (
	"bytes"
	"context"
	"regexp"
	"strings"
	"testing"
	"time"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

var fpRe = regexp.MustCompile(`[0-9A-HJKMNP-TV-Z]{4}(-[0-9A-HJKMNP-TV-Z]{4}){3}`)

func TestAddressNeedsConfirmation(t *testing.T) {
	e := testenv.New(t)
	op := e.Operator()
	var out bytes.Buffer
	op.Out = &out
	if code := op.AddressSet(ctx, []string{"tron", testenv.TronAddr(), "--reason", "first"}); code != 0 {
		t.Fatal(code)
	}
	if got := fpRe.FindAllString(out.String(), -1); len(got) != 1 {
		t.Fatalf("exactly one fingerprint before confirmation, got %v", got)
	}
	fp := fpRe.FindString(out.String())
	if a, ok, _ := payments.ActiveAddress(ctx, e.DB.Runtime, "tron"); ok {
		t.Fatalf("an address became active without confirmation: %s", a.Address)
	}
	if code := op.AddressSet(ctx, []string{"tron", testenv.TronAddr(), "--reason", "x", "--confirm", "AAAA-AAAA-AAAA-AAAA"}); code == 0 {
		t.Fatal("a wrong fingerprint confirmed")
	}
	if code := op.AddressSet(ctx, []string{"tron", testenv.TronAddr(), "--confirm", fp}); code == 0 {
		t.Fatal("no reason")
	}
	if code := op.AddressSet(ctx, []string{"tron", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6u", "--reason", "x"}); code == 0 {
		t.Fatal("bad checksum accepted")
	}
	if code := op.AddressSet(ctx, []string{"tron", testenv.TronAddr(), "--reason", "x", "--confirm", fp}); code != 0 {
		t.Fatal(code)
	}
	out.Reset()
	op.Pins(ctx)
	if !strings.Contains(out.String(), "address:tron:"+fp) {
		t.Fatalf("pins %s", out.String())
	}
	e.Cfg.Env = "production"
	if code := op.AddressSet(ctx, []string{"ethereum", testenv.EVMAddr, "--reason", "x", "--confirm",
		address.Fingerprint("address", "ethereum", testenv.EVMAddr)}); code == 0 {
		t.Fatal("production confirmation without a terminal")
	}
}

func TestPinAndMACFailClosed(t *testing.T) {
	e := testenv.New(t)
	e.SetupNetworks("tron")
	u := ids.UUIDv7(time.Now())
	network, asset := "tron", "USDT"
	req := payments.OrderRequest{UserID: u, Product: "rich", Method: "crypto", Network: &network, Asset: &asset, Origin: "site", Locale: "en"}
	actor := audit.Actor{Type: "user", ID: u, Name: "u"}
	good := e.Cfg.Pins["address:tron"]
	e.Cfg.Pins["address:tron"] = "AAAA-AAAA-AAAA-AAAA"
	req.IdemKey = "pin-" + ids.OrderRef()
	if _, err := e.Svc.CreateOrder(ctx, req, actor); err == nil || err.(*payments.Error).Code != "network_unavailable" {
		t.Fatalf("pin mismatch: %v", err)
	}
	delete(e.Cfg.Pins, "address:tron")
	req.IdemKey = "pin-" + ids.OrderRef()
	if _, err := e.Svc.CreateOrder(ctx, req, actor); err == nil {
		t.Fatal("missing pin accepted")
	}
	e.Cfg.Pins["address:tron"] = good
	if _, err := e.DB.Owner.Exec(ctx, `UPDATE receiving_addresses SET address = $1 WHERE network = 'tron'`,
		"TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"); err != nil {
		t.Fatal(err)
	}
	req.IdemKey = "pin-" + ids.OrderRef()
	if _, err := e.Svc.CreateOrder(ctx, req, actor); err == nil {
		t.Fatal("tampered address accepted")
	}
	nets, _ := e.Svc.Networks(ctx)
	for _, n := range nets {
		if n.Code == "tron" && (n.Address == nil || n.Address.Integrity != payments.IntegrityMAC) {
			t.Fatalf("integrity %+v", n.Address)
		}
	}
	var out bytes.Buffer
	op := e.Operator()
	op.Out = &out
	if code := op.Status(ctx, e.Svc); code != 6 {
		t.Fatalf("status exit %d", code)
	}
}

func TestSwitchesAndXpub(t *testing.T) {
	e := testenv.New(t)
	op := e.Operator()
	var out bytes.Buffer
	op.Out = &out
	if code := op.XpubSet(ctx, []string{"bitcoin", testenv.BTCXpub, "--gap", "20", "--reason", "x"}); code != 0 {
		t.Fatal(code)
	}
	for _, want := range []string{"bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu", "bc1qnjg0jd8228aq7egyzacy8cys3knf9xvrerkf9g",
		"bc1qp59yckz4ae5c4efgw2s5wfyvrz0ala7rgvuz8z"} {
		if !strings.Contains(out.String(), want) {
			t.Fatalf("missing %s in %s", want, out.String())
		}
	}
	if code := op.XpubSet(ctx, []string{"bitcoin", testenv.LTCXpub, "--reason", "x"}); code == 0 {
		t.Fatal("litecoin key accepted for bitcoin")
	}
	if code := op.Switch(ctx, "asset", "disable", []string{"tron.USDT", "--reason", "x"}); code != 0 {
		t.Fatal(code)
	}
	if code := op.Switch(ctx, "asset", "disable", []string{"tron.USDT", "--reason", "x"}); code == 0 {
		t.Fatal("no-op switch accepted")
	}
	if code := op.Switch(ctx, "network", "enable", []string{"dogecoin", "--reason", "x"}); code == 0 {
		t.Fatal("unknown network")
	}
}
