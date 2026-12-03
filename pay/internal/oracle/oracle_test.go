package oracle

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"
	"time"

	"doxland/pay/internal/clock"
	"doxland/pay/internal/fakes/price"
	"doxland/pay/internal/money"
)

func s(src string, rate int64, age time.Duration, now time.Time) Sample {
	return Sample{Asset: "BTC", Source: src, RateE8: rate, ObservedAt: now.Add(-age)}
}

func TestCompute(t *testing.T) {
	now := time.Now()
	snap := Compute("BTC", []Sample{s("coinbase", 100_00000000, 0, now), s("kraken", 101_00000000, 0, now),
		s("binance", 100_50000000, 0, now), s("coingecko", 200_00000000, 0, now)}, now)
	if snap.State != "live" || len(snap.Sources) != 3 || snap.MedianE8 != 100_50000000 {
		t.Fatalf("outlier rejection: %+v", snap)
	}
	if snap.DispersionBps != 99 || Spread(snap) != 198 {
		t.Fatalf("dispersion %d spread %d", snap.DispersionBps, Spread(snap))
	}
	if Compute("BTC", []Sample{s("coinbase", 100, 121*time.Second, now)}, now).State != "stale" {
		t.Fatal("stale sample accepted")
	}
	if Compute("BTC", []Sample{s("coinbase", 100_00000000, 0, now)}, now).State != "disagree" {
		t.Fatal("one source is not enough")
	}
	if Compute("BTC", []Sample{s("coinbase", 100_00000000, 0, now), s("kraken", 150_00000000, 0, now)}, now).State != "disagree" {
		t.Fatal("two far apart sources are not live")
	}
	newest := Compute("BTC", []Sample{s("coinbase", 50_00000000, 60*time.Second, now), s("coinbase", 100_00000000, 0, now),
		s("kraken", 100_00000000, 0, now)}, now)
	if newest.MedianE8 != 100_00000000 {
		t.Fatal("the newest sample per source must win")
	}
	tight := Compute("BTC", []Sample{s("coinbase", 100_00000000, 0, now), s("kraken", 100_00000000, 0, now)}, now)
	if Spread(tight) != 100 {
		t.Fatal("spread floor")
	}
	wide := Compute("BTC", []Sample{s("coinbase", 100_00000000, 0, now), s("kraken", 101_90000000, 0, now), s("binance", 101_00000000, 0, now)}, now)
	if Spread(wide) != 376 {
		t.Fatalf("spread %d", Spread(wide))
	}
	peg := func(r int64) string {
		return Compute("USDT", []Sample{{"USDT", "coinbase", r, now}, {"USDT", "kraken", r, now}}, now).State
	}
	if peg(99_000000) != "live" || peg(101_000000) != "live" || peg(98_900000) != "depeg" || peg(101_100000) != "depeg" {
		t.Fatal("peg band")
	}
	stable := Compute("USDC", []Sample{{"USDC", "coinbase", 100000000, now}, {"USDC", "kraken", 100100000, now}}, now)
	if Spread(stable) != 0 {
		t.Fatal("stablecoins carry no spread")
	}
}

func TestUsable(t *testing.T) {
	now := time.Now()
	if Usable(Snapshot{State: "live", ComputedAt: now.Add(-121 * time.Second)}, now) == nil {
		t.Fatal("old snapshot usable")
	}
	if Usable(Snapshot{State: "depeg", ComputedAt: now}, now) != ErrDepeg {
		t.Fatal("depeg")
	}
	if Usable(Snapshot{State: "live", ComputedAt: now}, now) != nil {
		t.Fatal("live snapshot refused")
	}
}

func fetcher(t *testing.T) (*Oracle, *price.Fake, *clock.Fake) {
	clk := clock.NewFake(time.Now())
	f := price.New(clk.Now)
	srv := httptest.NewServer(f.DataHandler())
	t.Cleanup(srv.Close)
	urls := map[string]*url.URL{}
	for _, src := range price.Sources {
		u, _ := url.Parse(srv.URL + "/" + src)
		urls[src] = u
	}
	return &Oracle{URLs: urls, Client: &http.Client{Timeout: 5 * time.Second}, Clock: clk,
		Log: slog.New(slog.NewTextHandler(io.Discard, nil))}, f, clk
}

func TestSourceParsersAgainstFake(t *testing.T) {
	o, _, clk := fetcher(t)
	now := clk.Now()
	for _, src := range price.Sources {
		got, err := o.fetch(context.Background(), src, o.URLs[src], now)
		if err != nil {
			t.Fatalf("%s: %v", src, err)
		}
		if len(got) != len(Coverage(src)) {
			t.Fatalf("%s: %d samples for %d assets", src, len(got), len(Coverage(src)))
		}
		for _, smp := range got {
			want, _ := money.ParsePriceE8(price.Defaults[smp.Asset])
			if smp.RateE8 != want || now.Sub(smp.ObservedAt) >= time.Second {
				t.Fatalf("%s %s: %d", src, smp.Asset, smp.RateE8)
			}
		}
	}
}

func TestFaultsAndPause(t *testing.T) {
	o, f, clk := fetcher(t)
	now := clk.Now()
	f.Set("kraken", "BTC", "67000", "rate_limit")
	if _, err := o.fetch(context.Background(), "kraken", o.URLs["kraken"], now); err == nil {
		t.Fatal("429 not reported")
	}
	f.Set("coingecko", "BTC", "67000", "stale")
	got, err := o.fetch(context.Background(), "coingecko", o.URLs["coingecko"], now)
	if err != nil {
		t.Fatal(err)
	}
	for _, smp := range got {
		if smp.Asset == "BTC" && now.Sub(smp.ObservedAt) < time.Hour-time.Second {
			t.Fatal("stale coingecko sample looks fresh")
		}
	}
	f.Set("binance", "ETH", "3000", "down")
	if _, err := o.fetch(context.Background(), "binance", o.URLs["binance"], now); err == nil {
		t.Fatal("down source")
	}
	if _, err := ParseCoinbase([]byte(`{"data":{"amount":"1e5","base":"BTC","currency":"USD"}}`), "BTC"); err == nil {
		t.Fatal("exponent accepted")
	}
	if _, err := ParseCoinbase([]byte(`{"data":{"amount":"100","base":"ETH","currency":"USD"}}`), "BTC"); err == nil {
		t.Fatal("wrong base accepted")
	}
	if _, err := ParseBinance([]byte(`{"symbol":"BTCUSDT","price":"1","price":"2"}`), "BTCUSDT"); err == nil {
		t.Fatal("duplicate keys accepted")
	}
	if _, err := ParseKraken([]byte(`{"error":["EQuery:Unknown asset pair"],"result":{}}`)); err == nil {
		t.Fatal("kraken error accepted")
	}
}
