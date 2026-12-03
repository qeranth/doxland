package money

import (
	"encoding/json"
	"math/big"
	mr "math/rand"
	"math/rand/v2"
	"strings"
	"testing"
)

func ratFloor(r *big.Rat) *big.Int {
	q := new(big.Int).Quo(r.Num(), r.Denom())
	if r.Sign() < 0 && new(big.Int).Mul(q, r.Denom()).Cmp(r.Num()) != 0 {
		q.Sub(q, big.NewInt(1))
	}
	return q
}

func modelValue(a *big.Int, d int, rq *big.Int) *big.Int {
	r := new(big.Rat).SetFrac(new(big.Int).Mul(a, rq), Pow10(d+6))
	return ratFloor(r)
}

type assetCase struct {
	decimals int
	unit     *big.Int
	rateMin  int64
	rateMax  int64
	spread   int
}

var assetCases = []assetCase{
	{6, big.NewInt(1), 100000000, 100000000, 0},
	{18, Pow10(12), 100000000, 100000000, 0},
	{18, Pow10(9), 100000000000, 1000000000000, 150},
	{8, big.NewInt(1), 1000000000000, 20000000000000, 300},
	{9, big.NewInt(1), 1000000000, 50000000000, 100},
	{9, big.NewInt(1000), 100000000, 2000000000, 500},
	{6, big.NewInt(1), 1000000, 100000000, 250},
}

func TestRequestedAmountProperties(t *testing.T) {
	rng := rand.New(rand.NewPCG(1, 2))
	for n := 0; n < 20000; n++ {
		ac := assetCases[n%len(assetCases)]
		rate := ac.rateMin + rng.Int64N(ac.rateMax-ac.rateMin+1)
		rq := QuoteRate(rate, ac.spread)
		due := 1 + rng.Int64N(100000)
		base := BaseAmount(due, ac.decimals, rq, ac.unit)
		if new(big.Int).Mod(base, ac.unit).Sign() != 0 {
			t.Fatalf("base %s not a multiple of %s", base, ac.unit)
		}
		exact := new(big.Rat).SetFrac(new(big.Int).Mul(big.NewInt(due), Pow10(ac.decimals+6)), rq)
		if new(big.Rat).SetInt(base).Cmp(exact) < 0 {
			t.Fatalf("base %s below the exact amount %s", base, exact.FloatString(4))
		}
		slots := Slots(ac.decimals, ac.unit, rq)
		k := 1 + rng.Int64N(max(slots, 1))
		amount := RequestedAmount(base, ac.unit, k)
		if amount.Cmp(new(big.Int).Add(base, ac.unit)) < 0 {
			t.Fatal("amount below base + u")
		}
		if InvoiceValue(amount, amount, due, ac.decimals, rq) != due {
			t.Fatal("value of the requested amount differs from due")
		}
		if modelValue(amount, ac.decimals, rq).Cmp(big.NewInt(due)) < 0 {
			t.Fatal("requested amount is worth less than due at the quote")
		}
		if slots < 9999 {
			suffixValue := modelValue(new(big.Int).Mul(ac.unit, big.NewInt(slots)), ac.decimals, rq)
			if suffixValue.Cmp(big.NewInt(10)) > 0 {
				t.Fatalf("largest suffix worth %s cents", suffixValue)
			}
		}
		extra := new(big.Int).Rand(rngSource(rng), Pow10(ac.decimals+2))
		over := new(big.Int).Add(amount, extra)
		want := new(big.Int).Add(big.NewInt(due), modelValue(extra, ac.decimals, rq))
		if got := InvoiceValue(over, amount, due, ac.decimals, rq); big.NewInt(got).Cmp(want) != 0 {
			t.Fatalf("overpay value %d want %s", got, want)
		}
		under := new(big.Int).Rand(rngSource(rng), amount)
		if got := InvoiceValue(under, amount, due, ac.decimals, rq); big.NewInt(got).Cmp(modelValue(under, ac.decimals, rq)) != 0 || big.NewInt(got).Cmp(modelValue(amount, ac.decimals, rq)) > 0 {
			t.Fatalf("underpay value %d", got)
		}
	}
}

func rngSource(r *rand.Rand) *mr.Rand { return mr.New(mr.NewSource(r.Int64())) }

func TestStablecoinBaseIsExact(t *testing.T) {
	for _, d := range []int{6, 18} {
		for due := int64(1); due < 5000; due += 37 {
			base := BaseAmount(due, d, QuoteRate(100000000, 0), Pow10(d-6))
			if base.Cmp(new(big.Int).Mul(big.NewInt(due), Pow10(d-2))) != 0 {
				t.Fatalf("d=%d due=%d base=%s", d, due, base)
			}
		}
	}
}

func TestEighteenDecimalsAbove64Bits(t *testing.T) {
	rq := QuoteRate(100000000, 0)
	base := BaseAmount(100000, 18, rq, Pow10(12))
	if base.BitLen() <= 64 {
		t.Fatal("expected an amount above 2^64")
	}
	amount := RequestedAmount(base, Pow10(12), 9999)
	if InvoiceValue(amount, amount, 100000, 18, rq) != 100000 {
		t.Fatal("value")
	}
	text := FormatDecimal(amount, 18)
	back, err := ParseDecimal(text, 18)
	if err != nil || back.Cmp(amount) != 0 {
		t.Fatalf("round trip %s %v", text, err)
	}
}

func TestDecimalTextRoundTrip(t *testing.T) {
	rng := rand.New(rand.NewPCG(3, 4))
	cases := map[string][2]any{
		"0":            {big.NewInt(0), 8},
		"1":            {big.NewInt(100000000), 8},
		"0.00000001":   {big.NewInt(1), 8},
		"12.5":         {big.NewInt(12500000), 6},
		"1000000":      {big.NewInt(1000000), 0},
		"0.0001234567": {big.NewInt(123456700), 12},
	}
	for want, c := range cases {
		if got := FormatDecimal(c[0].(*big.Int), c[1].(int)); got != want {
			t.Errorf("format %v = %s want %s", c[0], got, want)
		}
	}
	for range 5000 {
		d := rng.IntN(19)
		v := new(big.Int).Rand(rngSource(rng), Pow10(1+rng.IntN(40)))
		text := FormatDecimal(v, d)
		back, err := ParseDecimal(text, d)
		if err != nil || back.Cmp(v) != 0 {
			t.Fatalf("round trip %s d=%d -> %s %v", v, d, text, err)
		}
	}
	for _, bad := range []string{"", ".5", "1.", "01.5", "1.50", "1.1234567", "-1", "+1", "1e3", "1,5", " 1"} {
		if _, err := ParseDecimal(bad, 6); err == nil {
			t.Errorf("decimal %q accepted", bad)
		}
	}
}

func TestRefusedNumberForms(t *testing.T) {
	for _, bad := range []string{"1.0", "1e3", "1E3", "-1", "+1", "01", " 1", "1 ", "", "0x10", "1_000", strings.Repeat("9", 79)} {
		if _, err := ParseAtomic(bad); err == nil {
			t.Errorf("atomic %q accepted", bad)
		}
	}
	for _, bad := range []string{"9007199254740993", "1.5", "1e2", "-3", "true", "null", `"1.0"`, `"-1"`, `""`, "[1]"} {
		if _, err := ParseJSONInteger(json.RawMessage(bad)); err == nil {
			t.Errorf("json %s accepted", bad)
		}
	}
	for good, want := range map[string]string{"9007199254740992": "9007199254740992", `"123456789012345678901234567890"`: "123456789012345678901234567890", "0": "0"} {
		v, err := ParseJSONInteger(json.RawMessage(good))
		if err != nil || v.String() != want {
			t.Errorf("json %s: %v %v", good, v, err)
		}
	}
	for _, bad := range []string{"0x", "0x01", "1", "0xg", "0x" + strings.Repeat("f", 65), "-0x1"} {
		if _, err := ParseHexQuantity(bad); err == nil {
			t.Errorf("hex %q accepted", bad)
		}
	}
	if v, err := ParseHexQuantity("0x0"); err != nil || v.Sign() != 0 {
		t.Error("0x0 refused")
	}
	if _, err := ParseUint256Word("0x" + strings.Repeat("0", 63)); err == nil {
		t.Error("short word accepted")
	}
	w, err := ParseUint256Word("0x" + strings.Repeat("f", 64))
	if err != nil || !FitsUint256(w) || w.BitLen() != 256 {
		t.Error("max word")
	}
}

func TestPriceParsing(t *testing.T) {
	good := map[string]int64{"67012.34": 6701234000000, "0.1234567899": 12345678, "1": 100000000, "0.00000001": 1, "1.000000000000000001": 100000000}
	for s, want := range good {
		if got, err := ParsePriceE8(s); err != nil || got != want {
			t.Errorf("price %s = %d %v", s, got, err)
		}
	}
	for _, bad := range []string{"0", "0.000000009", "-1", "1e5", "1.0000000000000000001", "abc", "", "1000000000.00000001"} {
		if _, err := ParsePriceE8(bad); err == nil {
			t.Errorf("price %q accepted", bad)
		}
	}
}

func TestStarsPrice(t *testing.T) {
	if StarsPrice(1000, 100) != 1000 || StarsPrice(2500, 100) != 2500 || StarsPrice(1500, 100) != 1500 {
		t.Fatal("defaults")
	}
	if StarsPrice(999, 77) != 770 {
		t.Fatalf("ceil %d", StarsPrice(999, 77))
	}
}
