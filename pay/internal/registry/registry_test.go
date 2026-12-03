package registry

import (
	"strings"
	"testing"

	"doxland/pay/internal/address"
)

const pinnedDigest = "18db4838598a0105cc22a9c8baa8250186da9c11a32aa9fadc8dc74e4707da19"

func TestDigestPinned(t *testing.T) {
	if d := Digest(); d != pinnedDigest {
		t.Fatalf("registry digest changed: %s", d)
	}
}

func TestBuiltinContractsCanonical(t *testing.T) {
	r, err := New("")
	if err != nil {
		t.Fatal(err)
	}
	if len(r.Assets()) != 24 || len(PairKeys()) != 24 {
		t.Fatal("pair list")
	}
	for _, a := range r.Assets() {
		if a.Contract == "" {
			if !a.Native && a.Key != "base.USDT" {
				t.Errorf("%s has no contract", a.Key)
			}
			continue
		}
		canon, err := address.Canonical(a.Network, a.Contract)
		if err != nil || canon != a.Canon {
			t.Errorf("%s: %v", a.Key, err)
		}
		got, ok := r.TokenByContract(a.Network, address.Matching(a.Network, a.Canon))
		if !ok || got.Key != a.Key {
			t.Errorf("%s not found by contract", a.Key)
		}
	}
	if r.Usable(mustAsset(t, r, "base.USDT")) {
		t.Error("base.USDT usable without a contract")
	}
	if !strings.Contains(r.Show(), "digest "+Digest()) {
		t.Error("show lacks the digest")
	}
}

func mustAsset(t *testing.T, r *Registry, key string) Asset {
	a, ok := r.Asset(key)
	if !ok {
		t.Fatal(key)
	}
	return a
}

func TestExtraTokens(t *testing.T) {
	r, err := New("base.USDT:0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2:6")
	if err != nil {
		t.Fatal(err)
	}
	a := mustAsset(t, r, "base.USDT")
	if !r.Usable(a) || a.Decimals != 6 || r.ExtraTokens()["base.USDT"] == "" {
		t.Fatal("extra token")
	}
	for _, bad := range []string{
		"ethereum.USDT:0xdAC17F958D2ee523a2206206994597C13D831ec7:6",
		"base.ETH:0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2:18",
		"base.USDT:0xfde4c96c8593536e31f229ea8f37b2ada2699bb2:6",
		"base.USDT:0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2:5",
		"base.USDT:0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2:06",
		"base.USDT:0xfde4C96c8593536E31F229EA8f37b2ADa2699bb2",
	} {
		if _, err := New(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}

func TestSuffixUnits(t *testing.T) {
	r, _ := New("")
	for key, want := range map[string]string{"bsc.USDT": "1000000000000", "ethereum.USDC": "1", "ethereum.ETH": "1000000000",
		"ton.TON": "1000", "tron.TRX": "1", "solana.SOL": "1"} {
		if got := SuffixUnit(mustAsset(t, r, key)).String(); got != want {
			t.Errorf("%s: %s", key, got)
		}
	}
}
