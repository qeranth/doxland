package testenv

import (
	"bufio"
	"context"
	"encoding/hex"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/chains/evm"
	"doxland/pay/internal/chains/solana"
	"doxland/pay/internal/chains/ton"
	"doxland/pay/internal/chains/tron"
	"doxland/pay/internal/chains/utxo"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/config"
	"doxland/pay/internal/fakes/chain"
	"doxland/pay/internal/fakes/price"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/migrate"
	"doxland/pay/internal/operator"
	"doxland/pay/internal/oracle"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
	"doxland/pay/internal/watcher"
)

const (
	BTCXpub = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs"
	LTCXpub = "Mtub2szeEjnArjr9CZqud3jHmSvj2qm4QH2FxwkxhjodWfx9aGxLJXcPtxYJeX9WGLrFfnLLSWaX38Xhj7YyCLSzzSaTRjQAYBiqSEtyUmdErKR"
	EVMAddr = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"
)

func TronAddr() string {
	v, _ := address.TronFromHex("41" + hex.EncodeToString(chain.Hash("qa-tron")[:20]))
	return v
}

func SolanaAddr() string { return chain.TokenAccount("qa", "solana-owner") }

func TONAddr() string { return "0:" + hex.EncodeToString(chain.Hash("qa-ton")) }

func Addresses() map[string]string {
	out := map[string]string{"tron": TronAddr(), "solana": SolanaAddr(), "ton": TONAddr()}
	for _, n := range []string{"ethereum", "bsc", "polygon", "arbitrum", "base"} {
		out[n] = EVMAddr
	}
	return out
}

func loadEnv() map[string]string {
	out := map[string]string{}
	for _, k := range []string{"DOXLAND_PAY_TEST_OWNER_URL", "DOXLAND_PAY_TEST_RUNTIME_URL"} {
		if v := os.Getenv(k); v != "" {
			out[k] = v
		}
	}
	if path := os.Getenv("DOXLAND_PAY_TEST_ENV"); path != "" && len(out) < 2 {
		f, err := os.Open(path)
		if err == nil {
			defer f.Close()
			s := bufio.NewScanner(f)
			for s.Scan() {
				k, v, ok := strings.Cut(s.Text(), "=")
				if ok && strings.HasPrefix(k, "DOXLAND_PAY_TEST_") {
					out[k] = v
				}
			}
		}
	}
	return out
}

type DB struct {
	Schema  string
	Owner   *pgxpool.Pool
	Runtime *pgxpool.Pool
}

func withSchema(t testing.TB, raw, schema string, max int32) *pgxpool.Pool {
	cfg, err := pgxpool.ParseConfig(raw)
	if err != nil {
		t.Fatal("bad test database url")
	}
	cfg.ConnConfig.RuntimeParams["search_path"] = schema
	cfg.MaxConns = max
	pool, err := pgxpool.NewWithConfig(context.Background(), cfg)
	if err != nil {
		t.Fatal("cannot open test pool")
	}
	return pool
}

func NewDB(t testing.TB) *DB {
	t.Helper()
	env := loadEnv()
	ownerURL, runtimeURL := env["DOXLAND_PAY_TEST_OWNER_URL"], env["DOXLAND_PAY_TEST_RUNTIME_URL"]
	if ownerURL == "" || runtimeURL == "" {
		if os.Getenv("DOXLAND_PAY_TEST_REQUIRED") == "1" {
			t.Fatal("DOXLAND_PAY_TEST_OWNER_URL and DOXLAND_PAY_TEST_RUNTIME_URL are required")
		}
		t.Skip("DOXLAND_PAY_TEST_OWNER_URL and DOXLAND_PAY_TEST_RUNTIME_URL are not set")
	}
	ctx := context.Background()
	schema := "pay_t_" + strings.ToLower(hex.EncodeToString(ids.Random(6)))
	conn, err := pgx.Connect(ctx, ownerURL)
	if err != nil {
		t.Fatal("cannot connect as the owner role")
	}
	defer conn.Close(ctx)
	if _, err := conn.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatalf("create schema: %v", err)
	}
	if _, err := conn.Exec(ctx, `GRANT USAGE ON SCHEMA `+schema+` TO doxland_pay`); err != nil {
		t.Fatalf("grant usage: %v", err)
	}
	if _, err := conn.Exec(ctx, `SET search_path = `+schema); err != nil {
		t.Fatal(err)
	}
	if _, err := migrate.Run(ctx, conn, clock.Real{}.Now); err != nil {
		t.Fatalf("migrate: %v", err)
	}
	d := &DB{Schema: schema, Owner: withSchema(t, ownerURL, schema, 4), Runtime: withSchema(t, runtimeURL, schema, 40)}
	t.Cleanup(func() {
		d.Runtime.Close()
		d.Owner.Close()
		c, err := pgx.Connect(context.Background(), ownerURL)
		if err == nil {
			_, _ = c.Exec(context.Background(), `DROP SCHEMA `+schema+` CASCADE`)
			_ = c.Close(context.Background())
		}
	})
	return d
}

type Env struct {
	T        testing.TB
	DB       *DB
	Cfg      *config.Config
	Clock    *clock.Fake
	Svc      *payments.Service
	Chain    *chain.Fake
	Prices   *price.Fake
	Oracle   *oracle.Oracle
	Watchers map[string]*watcher.Watcher
	Stars    *StarsStub
	Keyd     *Keyd
	Keys     *keystore.Store
	Log      *slog.Logger
	chainSrv *httptest.Server
	priceSrv *httptest.Server
	filterMu sync.Mutex
	filter   ChainFilter
}

type StarsStub struct {
	Fail  bool
	Calls []payments.StarsLinkRequest
}

func (s *StarsStub) InvoiceLink(_ context.Context, req payments.StarsLinkRequest) (string, error) {
	s.Calls = append(s.Calls, req)
	if s.Fail {
		return "", fmt.Errorf("stub failure")
	}
	return "https://t.me/$" + strings.ReplaceAll(req.OrderID, "-", ""), nil
}

func key(n byte) []byte {
	b := make([]byte, 32)
	for i := range b {
		b[i] = n + byte(i)
	}
	return b
}

func NewConfig(chainURL, priceURL string) *config.Config {
	reg, _ := registry.New("")
	cfg := &config.Config{Env: config.QA, Addr: "127.0.0.1:0", MetricsAddr: "127.0.0.1:0",
		VerifyKeys: map[string][]byte{"web-1": key(0x10), "tgbot-1": key(0x30)}, CoreKeyID: "pay-1", CoreKey: key(0x50),
		TgKeyID: "pay-1", TgKey: key(0x70), AddressKey: key(0x90), CursorKey: key(0xb0), CryptoEnabled: true, StarsEnabled: true,
		Pins: map[string]string{}, RPC: map[string][2][]*url.URL{}, PriceURLs: map[string]*url.URL{},
		InvoiceWindow: 30 * time.Minute, LateWindow: 24 * time.Hour, Quarantine: 7 * 24 * time.Hour, LargeCents: 50000,
		StarsMax: 10000, StarsUSDMicros: 13000, UTXOMinBits: map[string]uint32{"bitcoin": config.QAMinBits, "litecoin": config.QAMinBits},
		Registry: reg, LogLevel: slog.LevelError}
	if chainURL != "" {
		for _, nw := range registry.Networks {
			a, _ := url.Parse(chainURL + "/" + nw.Code + "/a")
			b, _ := url.Parse(chainURL + "/" + nw.Code + "/b")
			cfg.RPC[nw.Code] = [2][]*url.URL{{a}, {b}}
		}
	}
	if priceURL != "" {
		for _, s := range config.Sources {
			u, _ := url.Parse(priceURL + "/" + s)
			cfg.PriceURLs[s] = u
		}
	}
	return cfg
}

type ChainFilter func(w http.ResponseWriter, r *http.Request, next http.Handler)

func New(t testing.TB) *Env {
	t.Helper()
	d := NewDB(t)
	start := time.Now().UTC().Truncate(time.Second)
	clk := clock.NewFake(start)
	reg, _ := registry.New("")
	kd := NewKeyd(t)
	e := &Env{T: t, DB: d, Clock: clk, Chain: chain.New(reg, clk.Now), Prices: price.New(clk.Now), Stars: &StarsStub{},
		Keyd: kd, Keys: &keystore.Store{Keys: kd.Keys(time.Now)}, Log: slog.New(slog.NewTextHandler(io.Discard, nil))}
	e.chainSrv = httptest.NewServer(http.HandlerFunc(e.serveChain))
	e.priceSrv = httptest.NewServer(e.Prices.DataHandler())
	t.Cleanup(e.chainSrv.Close)
	t.Cleanup(e.priceSrv.Close)
	e.Cfg = NewConfig(e.chainSrv.URL, e.priceSrv.URL)
	e.Boot()
	return e
}

func (e *Env) FilterChain(f ChainFilter) {
	e.filterMu.Lock()
	e.filter = f
	e.filterMu.Unlock()
}

func (e *Env) serveChain(w http.ResponseWriter, r *http.Request) {
	e.filterMu.Lock()
	f := e.filter
	e.filterMu.Unlock()
	if f == nil {
		e.Chain.DataHandler().ServeHTTP(w, r)
		return
	}
	f(w, r, e.Chain.DataHandler())
}

func (e *Env) Boot() {
	cfg, clk, log := e.Cfg, e.Clock, e.Log
	e.Svc = &payments.Service{Pool: e.DB.Runtime, Clock: clk, Cfg: cfg, Reg: cfg.Registry, Log: log, Stars: e.Stars, Keys: e.Keys}
	client := &http.Client{Timeout: 10 * time.Second}
	e.Oracle = &oracle.Oracle{Pool: e.DB.Runtime, URLs: cfg.PriceURLs, Client: client, Clock: clk, Log: log}
	e.Watchers = map[string]*watcher.Watcher{}
	for _, nw := range registry.Networks {
		urls := cfg.RPC[nw.Code]
		lists := [2]*upstream.List{upstream.NewList(nw.Code+":a", urls[0], 0, client, 4<<20),
			upstream.NewList(nw.Code+":b", urls[1], 0, client, 4<<20)}
		for _, l := range lists {
			l.Now = clk.Now
		}
		var c chains.Chain
		switch nw.Family {
		case registry.EVM:
			c = evm.New(nw, cfg.Registry, lists)
		case registry.Tron:
			c = tron.New(nw, cfg.Registry, lists)
		case registry.Solana:
			c = solana.New(nw, cfg.Registry, lists, clk.Now)
		case registry.TON:
			c = ton.New(nw, cfg.Registry, lists, clk.Now)
		case registry.UTXO:
			c = utxo.New(nw, cfg.Registry, lists, config.QAMinBits)
		}
		e.Watchers[nw.Code] = &watcher.Watcher{Network: nw, Chain: c, Svc: e.Svc, Pool: e.DB.Runtime, Clock: clk, Log: log}
	}
}

func (e *Env) Operator() *operator.Env {
	return &operator.Env{Cfg: e.Cfg, Pool: e.DB.Runtime, Clock: e.Clock, Keys: e.Keys, Out: io.Discard, Actor: audit.Operator("qa"),
		Terminal: func() bool { return false }}
}

func (e *Env) SetupNetworks(networks ...string) {
	e.T.Helper()
	ctx := context.Background()
	op := e.Operator()
	addrs := Addresses()
	for _, n := range networks {
		nw, _ := registry.NetworkByCode(n)
		if nw.Family == registry.UTXO {
			xpub := BTCXpub
			if n == "litecoin" {
				xpub = LTCXpub
			}
			fp := address.Fingerprint("xpub", n, xpub)
			if code := op.XpubSet(ctx, []string{n, xpub, "--gap", "50", "--reason", "qa", "--confirm", fp}); code != 0 {
				e.T.Fatalf("xpub set %s: %d", n, code)
			}
			e.Cfg.Pins["xpub:"+n] = fp
		} else {
			canon, _ := address.Canonical(n, addrs[n])
			fp := address.Fingerprint("address", n, canon)
			if code := op.AddressSet(ctx, []string{n, addrs[n], "--reason", "qa", "--confirm", fp}); code != 0 {
				e.T.Fatalf("address set %s: %d", n, code)
			}
			e.Cfg.Pins["address:"+n] = fp
		}
		if code := op.Switch(ctx, "network", "enable", []string{n, "--reason", "qa"}); code != 0 {
			e.T.Fatalf("enable %s: %d", n, code)
		}
	}
	if err := e.Oracle.Round(ctx); err != nil {
		e.T.Fatalf("oracle: %v", err)
	}
	for _, n := range networks {
		e.Watchers[n].Poll(ctx)
		if st := e.Watchers[n].State(); st != "ok" && st != "degraded" {
			e.T.Fatalf("watcher %s state %s", n, st)
		}
	}
}

func (e *Env) Poll(networks ...string) {
	for _, n := range networks {
		e.Watchers[n].Poll(context.Background())
	}
}

func (e *Env) RefreshPrices() {
	e.T.Helper()
	if err := e.Oracle.Round(context.Background()); err != nil {
		e.T.Fatalf("oracle: %v", err)
	}
}
