package config

import (
	"context"
	"net/netip"
	"strings"
	"testing"
)

func base() map[string]string {
	k := func(c byte) string { return strings.Repeat(string([]byte{c}), 64) }
	return map[string]string{
		"DOXLAND_ENV": "qa", "DOXLAND_PAY_ADDR": "127.0.0.1:21100", "DOXLAND_PAY_METRICS_ADDR": "127.0.0.1:21101",
		"DOXLAND_KEYD_SOCKET":      "/run/doxland-keyd/keyd.sock",
		"DOXLAND_PAY_DATABASE_URL": "postgres://u:p@127.0.0.1/doxland", "DOXLAND_PAY_DATABASE_MAX_CONNECTIONS": "8",
		"DOXLAND_PAY_HMAC_KEYS": "web-1:" + k('1') + ",tgbot-1:" + k('2'), "DOXLAND_PAY_CORE_URL": "http://127.0.0.1:21091",
		"DOXLAND_PAY_CORE_HMAC_KEY_ID": "pay-1", "DOXLAND_PAY_CORE_HMAC_KEY": k('3'), "DOXLAND_PAY_TG_URL": "http://127.0.0.1:21110",
		"DOXLAND_PAY_TG_HMAC_KEY_ID": "pay-1", "DOXLAND_PAY_TG_HMAC_KEY": k('4'), "DOXLAND_PAY_ADDRESS_KEY": k('5'),
		"DOXLAND_PAY_CURSOR_KEY": k('6'), "DOXLAND_PAY_CRYPTO_ENABLED": "true", "DOXLAND_PAY_STARS_ENABLED": "true",
		"DOXLAND_PAY_LOG": "info", "DOXLAND_PAY_RPC_TRON_A": "http://127.0.0.1:21105/tron/a",
		"DOXLAND_PAY_RPC_TRON_B": "http://127.0.0.1:21105/tron/b", "DOXLAND_PAY_PRICE_COINBASE_URL": "http://127.0.0.1:21107/coinbase",
	}
}

func load(m map[string]string) (*Config, error) { return Load(func(k string) string { return m[k] }) }

func refused(t *testing.T, m map[string]string, want string) {
	t.Helper()
	_, err := load(m)
	ce, ok := err.(*Error)
	if !ok || ce.Var != want {
		t.Fatalf("want refusal of %s, got %v", want, err)
	}
}

func TestLoadQA(t *testing.T) {
	c, err := load(base())
	if err != nil {
		t.Fatal(err)
	}
	if c.UTXOMinBits["bitcoin"] != QAMinBits || len(c.RPC["tron"][0]) != 1 || c.InvoiceWindow.Minutes() != 30 {
		t.Fatal("defaults")
	}
}

func TestCheckURLNeedsOnlyTheEnvironmentAndTheDatabase(t *testing.T) {
	restore := map[string]string{"DOXLAND_ENV": "production", "DOXLAND_PAY_DATABASE_URL": "postgres://restorer@/doxland?host=/run/x&port=5433"}
	if url, err := CheckURL(func(k string) string { return restore[k] }); err != nil || url != restore["DOXLAND_PAY_DATABASE_URL"] {
		t.Fatalf("restore environment: %q %v", url, err)
	}
	for name, m := range map[string]map[string]string{
		"DOXLAND_ENV":              {"DOXLAND_PAY_DATABASE_URL": "postgres://u@/d"},
		"DOXLAND_PAY_DATABASE_URL": {"DOXLAND_ENV": "qa", "DOXLAND_PAY_DATABASE_URL": "mysql://u@/d"},
	} {
		_, err := CheckURL(func(k string) string { return m[k] })
		if ce, ok := err.(*Error); !ok || ce.Var != name {
			t.Fatalf("want refusal of %s, got %v", name, err)
		}
	}
}

func TestGuards(t *testing.T) {
	cases := map[string]func(m map[string]string){
		"DOXLAND_PAY_RPC_TRON_A":         func(m map[string]string) { m["DOXLAND_PAY_RPC_TRON_A"] = "https://tron-rpc.example" },
		"DOXLAND_PAY_RPC_TRON_B":         func(m map[string]string) { delete(m, "DOXLAND_PAY_RPC_TRON_B") },
		"DOXLAND_PAY_PRICE_COINBASE_URL": func(m map[string]string) { m["DOXLAND_PAY_PRICE_COINBASE_URL"] = "http://10.0.0.1/x" },
		"DOXLAND_PAY_HMAC_KEYS": func(m map[string]string) {
			m["DOXLAND_PAY_HMAC_KEYS"] = "web-1:" + m["DOXLAND_PAY_CORE_HMAC_KEY"]
		},
		"DOXLAND_PAY_CORE_URL": func(m map[string]string) { m["DOXLAND_PAY_CORE_URL"] = "http://10.1.1.1:21091" },
		"DOXLAND_PAY_ADDR":     func(m map[string]string) { m["DOXLAND_PAY_ADDR"] = "0.0.0.0:21100" },
		"DOXLAND_PAY_ADDRESS_KEY": func(m map[string]string) {
			m["DOXLAND_PAY_ADDRESS_KEY"] = strings.ToUpper(m["DOXLAND_PAY_ADDRESS_KEY"]) + "A"
		},
		"DOXLAND_PAY_PINS":            func(m map[string]string) { m["DOXLAND_PAY_PINS"] = "address:bitcoin:AAAA-BBBB-CCCC-DDDD" },
		"DOXLAND_PAY_EXTRA_TOKENS":    func(m map[string]string) { m["DOXLAND_PAY_EXTRA_TOKENS"] = "tron.TRX:x:6" },
		"DOXLAND_PAY_INVOICE_MINUTES": func(m map[string]string) { m["DOXLAND_PAY_INVOICE_MINUTES"] = "61" },
		"DOXLAND_PAY_UTXO_MIN_BITS_BITCOIN": func(m map[string]string) {
			m["DOXLAND_ENV"] = "production"
			for k := range m {
				if strings.Contains(k, "_RPC_") || strings.Contains(k, "_PRICE_") {
					delete(m, k)
				}
			}
			m["DOXLAND_PAY_CRYPTO_ENABLED"] = "false"
			m["DOXLAND_PAY_UTXO_MIN_BITS_BITCOIN"] = "0x207fffff"
		},
		"DOXLAND_PAY_LOG": func(m map[string]string) {
			m["DOXLAND_ENV"] = "production"
			m["DOXLAND_PAY_LOG"] = "debug"
		},
	}
	for want, mutate := range cases {
		m := base()
		mutate(m)
		refused(t, m, want)
	}
}

func TestProductionURLs(t *testing.T) {
	m := base()
	m["DOXLAND_ENV"] = "production"
	m["DOXLAND_PAY_CRYPTO_ENABLED"] = "false"
	m["DOXLAND_PAY_RPC_TRON_A"] = "https://a.example.org/v1"
	m["DOXLAND_PAY_RPC_TRON_B"] = "https://A.example.org/v2"
	refused(t, m, "DOXLAND_PAY_RPC_TRON_B")
	m["DOXLAND_PAY_RPC_TRON_B"] = "https://b.example.net"
	m["DOXLAND_PAY_PRICE_COINBASE_URL"] = "https://localhost/x"
	refused(t, m, "DOXLAND_PAY_PRICE_COINBASE_URL")
	m["DOXLAND_PAY_PRICE_COINBASE_URL"] = "https://prices.example.com"
	c, err := load(m)
	if err != nil {
		t.Fatal(err)
	}
	c.ResolveHost = func(_ context.Context, host string) ([]netip.Addr, error) {
		if host == "b.example.net" {
			return []netip.Addr{netip.MustParseAddr("192.168.1.5")}, nil
		}
		return []netip.Addr{netip.MustParseAddr("93.184.216.34")}, nil
	}
	if err := c.CheckResolved(context.Background()); err == nil {
		t.Fatal("private resolution accepted")
	}
	m["DOXLAND_PAY_CRYPTO_ENABLED"] = "true"
	refused(t, m, "DOXLAND_PAY_PRICE_COINBASE_URL")
}

func TestDialControl(t *testing.T) {
	qa := &Config{Env: QA}
	prod := &Config{Env: Production}
	if qa.DialControl()("tcp", "8.8.8.8:443", nil) == nil || qa.DialControl()("tcp", "127.0.0.1:21105", nil) != nil {
		t.Fatal("qa dial control")
	}
	if prod.DialControl()("tcp", "127.0.0.1:443", nil) == nil || prod.DialControl()("tcp", "10.0.0.2:443", nil) == nil ||
		prod.DialControl()("tcp", "8.8.8.8:443", nil) != nil {
		t.Fatal("production dial control")
	}
}

func TestTarget(t *testing.T) {
	if Target(0x1d00ffff).Text(16) != "ffff0000000000000000000000000000000000000000000000000000" {
		t.Fatal("genesis target")
	}
	if Target(0x1d80ffff) != nil || Target(0x1d000000) != nil {
		t.Fatal("negative or zero mantissa accepted")
	}
	if Target(ProductionMinBits["bitcoin"]).Cmp(Target(QAMinBits)) >= 0 {
		t.Fatal("production floor must be harder")
	}
}
