package config

import (
	"bytes"
	"crypto/sha3"
	"encoding/base32"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func baseEnv() map[string]string {
	return map[string]string{
		"DOXLAND_ENV":                  "qa",
		"DOXLAND_EDGE_ADDR":            "127.0.0.1:21080",
		"DOXLAND_EDGE_METRICS_ADDR":    "127.0.0.1:21083",
		"DOXLAND_EDGE_WEB_UPSTREAM":    "http://127.0.0.1:21081",
		"DOXLAND_EDGE_CORE_UPSTREAM":   "http://127.0.0.1:21090",
		"DOXLAND_EDGE_VALKEY_URL":      "redis://edge:secretpw@127.0.0.1:21379/0",
		"DOXLAND_EDGE_TRUSTED_PROXIES": "",
		"DOXLAND_EDGE_PUBLIC_HOST":     "127.0.0.1:21080",
		"DOXLAND_EDGE_PUBLIC_SCHEME":   "http",
		"DOXLAND_EDGE_HSTS":            "false",
		"DOXLAND_EDGE_LOG":             "info",
	}
}

func load(env map[string]string) (*Config, error) {
	return Load(func(k string) string { return env[k] })
}

func TestLoadValid(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil {
		t.Fatal(err)
	}
	if c.Addr != "127.0.0.1:21080" || c.WebUpstream.String() != "http://127.0.0.1:21081" || c.PublicPort != "21080" || c.LogLevel != slog.LevelInfo {
		t.Fatalf("unexpected config %+v", c)
	}
}

func TestLoadProduction(t *testing.T) {
	env := baseEnv()
	env["DOXLAND_ENV"] = "production"
	env["DOXLAND_EDGE_PUBLIC_SCHEME"] = "https"
	env["DOXLAND_EDGE_PUBLIC_HOST"] = "paste.example"
	env["DOXLAND_EDGE_HSTS"] = "true"
	env["DOXLAND_EDGE_TRUSTED_PROXIES"] = "127.0.0.1/32"
	dir := t.TempDir()
	ranges := filepath.Join(dir, "ranges")
	if err := os.WriteFile(ranges, []byte("173.245.48.0/20\n2400:cb00::/32\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	env["DOXLAND_EDGE_TRUSTED_PROXIES_FILE"] = ranges
	c, err := load(env)
	if err != nil {
		t.Fatal(err)
	}
	if c.PublicPort != "443" || len(c.TrustedProxies) != 1 || len(c.OuterProxies) != 2 || !c.HSTS {
		t.Fatalf("unexpected config %+v", c)
	}
}

func TestLoadRejects(t *testing.T) {
	cases := []struct {
		key, value string
	}{
		{"DOXLAND_ENV", ""},
		{"DOXLAND_ENV", "dev"},
		{"DOXLAND_EDGE_ADDR", "0.0.0.0:21080"},
		{"DOXLAND_EDGE_ADDR", ":21080"},
		{"DOXLAND_EDGE_ADDR", "localhost:21080"},
		{"DOXLAND_EDGE_ADDR", "10.0.0.1:80"},
		{"DOXLAND_EDGE_METRICS_ADDR", "127.0.0.1:21080"},
		{"DOXLAND_EDGE_METRICS_ADDR", "[::]:21083"},
		{"DOXLAND_EDGE_WEB_UPSTREAM", "https://127.0.0.1:21081"},
		{"DOXLAND_EDGE_WEB_UPSTREAM", "http://example.com:21081"},
		{"DOXLAND_EDGE_WEB_UPSTREAM", "http://u:p@127.0.0.1:21081"},
		{"DOXLAND_EDGE_WEB_UPSTREAM", "http://127.0.0.1:21081/base"},
		{"DOXLAND_EDGE_CORE_UPSTREAM", "http://127.0.0.1:21090?x=1"},
		{"DOXLAND_EDGE_CORE_UPSTREAM", ""},
		{"DOXLAND_EDGE_VALKEY_URL", "redis://127.0.0.1:21379/0"},
		{"DOXLAND_EDGE_VALKEY_URL", "redis://edge@127.0.0.1:21379/0"},
		{"DOXLAND_EDGE_VALKEY_URL", "redis://edge:pw@10.0.0.2:21379/0"},
		{"DOXLAND_EDGE_VALKEY_URL", "redis://edge:pw@127.0.0.1:21379/16"},
		{"DOXLAND_EDGE_VALKEY_URL", "redis://edge:pw@127.0.0.1:21379/01"},
		{"DOXLAND_EDGE_VALKEY_URL", "http://edge:pw@127.0.0.1:21379/0"},
		{"DOXLAND_EDGE_TRUSTED_PROXIES", "10.0.0.1/8"},
		{"DOXLAND_EDGE_TRUSTED_PROXIES_FILE", "/nonexistent/doxland-ranges"},
		{"DOXLAND_EDGE_PUBLIC_HOST", ""},
		{"DOXLAND_EDGE_PUBLIC_HOST", "Paste.Example"},
		{"DOXLAND_EDGE_PUBLIC_HOST", "paste.example:0"},
		{"DOXLAND_EDGE_PUBLIC_HOST", "paste_example"},
		{"DOXLAND_EDGE_PUBLIC_HOST", "-bad.example"},
		{"DOXLAND_EDGE_PUBLIC_HOST", "a/b"},
		{"DOXLAND_EDGE_PUBLIC_SCHEME", "ftp"},
		{"DOXLAND_EDGE_HSTS", "yes"},
		{"DOXLAND_EDGE_HSTS", "true"},
		{"DOXLAND_EDGE_LOG", "trace"},
		{"IP_PEPPER", strings.Repeat("0f", 32)},
		{"DOXLAND_EDGE_CARDS_UPSTREAM", "https://127.0.0.1:21120"},
		{"DOXLAND_EDGE_CARDS_UPSTREAM", "http://127.0.0.1:21081"},
		{"DOXLAND_EDGE_CARDS_UPSTREAM", "http://10.0.0.1:21120"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "1.5"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "-0.5"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "NaN"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "Inf"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "1e-3"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "0x1p-2"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", " 0.5"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "0.5.1"},
		{"DOXLAND_TRACE_SAMPLE_RATIO", "0.00000000000000001"},
		{"DOXLAND_OTLP_ENDPOINT", "http://otel.example:4318"},
		{"DOXLAND_OTLP_ENDPOINT", "http://localhost:4318"},
		{"DOXLAND_OTLP_ENDPOINT", "https://user:secretpw@otel.example"},
		{"DOXLAND_OTLP_ENDPOINT", "https://otel.example/?key=secretpw"},
		{"DOXLAND_OTLP_ENDPOINT", "grpc://127.0.0.1:4317"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "https://127.0.0.1:21111"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://hook.example"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://10.0.0.5:21111"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://127.0.0.1:21111/tg/hook"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://u:p@127.0.0.1:21111"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://127.0.0.1:21081"},
		{"DOXLAND_EDGE_TG_UPSTREAM", "http://127.0.0.1:21090"},
	}
	for _, c := range cases {
		env := baseEnv()
		env[c.key] = c.value
		_, err := load(env)
		var ce *Error
		if !errors.As(err, &ce) {
			t.Errorf("%s=%q accepted", c.key, c.value)
			continue
		}
		if c.value != "" && strings.Contains(err.Error(), c.value) {
			t.Errorf("%s: error leaks the value", c.key)
		}
	}
}

func TestTraceSettings(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil || c.SampleRatio != 0 || c.OTLPEndpoint != nil {
		t.Fatalf("defaults: %+v %v", c, err)
	}
	for in, want := range map[string]float64{"0": 0, "1": 1, "0.25": 0.25, "1.0": 1, ".5": 0.5} {
		env := baseEnv()
		env["DOXLAND_TRACE_SAMPLE_RATIO"] = in
		c, err := load(env)
		if err != nil || c.SampleRatio != want {
			t.Errorf("ratio %q: %v %v", in, c, err)
		}
	}
	env := baseEnv()
	env["DOXLAND_OTLP_ENDPOINT"] = "https://otel.example:4318/base/"
	c, err = load(env)
	if err != nil || c.OTLPEndpoint.String() != "https://otel.example:4318/base" {
		t.Fatalf("endpoint: %v %v", c, err)
	}
	env["DOXLAND_OTLP_ENDPOINT"] = "http://127.0.0.1:4318"
	if c, err = load(env); err != nil || c.OTLPEndpoint.Host != "127.0.0.1:4318" {
		t.Fatalf("loopback endpoint: %v %v", c, err)
	}
}

func TestProductionRefusesDebugAndHTTP(t *testing.T) {
	env := baseEnv()
	env["DOXLAND_ENV"] = "production"
	env["DOXLAND_EDGE_PUBLIC_SCHEME"] = "https"
	env["DOXLAND_EDGE_LOG"] = "debug"
	if _, err := load(env); err == nil {
		t.Fatal("debug accepted in production")
	}
	env["DOXLAND_EDGE_LOG"] = "info"
	env["DOXLAND_EDGE_PUBLIC_SCHEME"] = "http"
	if _, err := load(env); err == nil {
		t.Fatal("http accepted in production")
	}
}

func TestErrorNeverContainsSecret(t *testing.T) {
	env := baseEnv()
	env["DOXLAND_EDGE_VALKEY_URL"] = "redis://edge:hunter2@10.9.9.9:1/0"
	_, err := load(env)
	if err == nil || strings.Contains(err.Error(), "hunter2") {
		t.Fatalf("error %v", err)
	}
}

func TestTelegramUpstreamIsOptional(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil || c.TgUpstream != nil {
		t.Fatalf("default: %+v %v", c, err)
	}
	env := baseEnv()
	env["DOXLAND_EDGE_TG_UPSTREAM"] = "http://127.0.0.1:21111/"
	c, err = load(env)
	if err != nil || c.TgUpstream.String() != "http://127.0.0.1:21111" {
		t.Fatalf("webhook upstream: %v %v", c, err)
	}
}

func TestCardsUpstreamIsOptional(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil || c.CardsUpstream != nil {
		t.Fatalf("default: %v %v", c, err)
	}
	env := baseEnv()
	env["DOXLAND_EDGE_CARDS_UPSTREAM"] = "http://127.0.0.1:21120"
	c, err = load(env)
	if err != nil || c.CardsUpstream.String() != "http://127.0.0.1:21120" {
		t.Fatalf("cards upstream: %v %v", c, err)
	}
}

func TestNavCacheSettings(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil {
		t.Fatal(err)
	}
	if c.NavCacheBytes != 32<<20 || c.NavCacheEntries != 4096 {
		t.Fatalf("defaults: %d bytes, %d entries", c.NavCacheBytes, c.NavCacheEntries)
	}
	for _, ok := range []struct{ mb, entries string }{{"0", "0"}, {"256", "65536"}, {"1", "1"}} {
		env := baseEnv()
		env["DOXLAND_EDGE_NAV_CACHE_MB"], env["DOXLAND_EDGE_NAV_CACHE_ENTRIES"] = ok.mb, ok.entries
		if _, err := load(env); err != nil {
			t.Errorf("%v refused: %v", ok, err)
		}
	}
	for name, bad := range map[string][]string{
		"DOXLAND_EDGE_NAV_CACHE_MB":      {"257", "-1", "+5", "05", "1.5", "32MB", " 32", "999999"},
		"DOXLAND_EDGE_NAV_CACHE_ENTRIES": {"65537", "-0", "4k", "0x10", "100000"},
	} {
		for _, v := range bad {
			env := baseEnv()
			env[name] = v
			var ce *Error
			if _, err := load(env); !errors.As(err, &ce) || ce.Variable != name {
				t.Errorf("%s=%q: %v", name, v, err)
			}
		}
	}
}

const (
	qaOnion   = "qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion"
	prodOnion = "doxlandyji6sncuairnf7jtasotsv2w7kh77xukacmjm2oit4ac6bbad.onion"
)

func onionOf(key []byte, version byte) string {
	sum := sha3.Sum256(slices.Concat([]byte(".onion checksum"), key, []byte{version}))
	raw := slices.Concat(key, sum[:2], []byte{version})
	return strings.ToLower(base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(raw)) + ".onion"
}

func TestOnionHost(t *testing.T) {
	c, err := load(baseEnv())
	if err != nil || c.OnionHost != "" {
		t.Fatalf("default: %+v %v", c, err)
	}
	for _, host := range []string{qaOnion, prodOnion, onionOf(bytes.Repeat([]byte{7}, 32), 3)} {
		env := baseEnv()
		env["DOXLAND_EDGE_ONION_HOST"] = host
		if c, err := load(env); err != nil || c.OnionHost != host {
			t.Errorf("%s: %+v %v", host, c, err)
		}
	}
	flipped := []byte(qaOnion)
	flipped[20] = 'a'
	if qaOnion[20] == 'a' {
		flipped[20] = 'b'
	}
	bad := []string{
		string(flipped),
		strings.ToUpper(qaOnion),
		strings.ToUpper(qaOnion[:56]) + ".onion",
		qaOnion[:56] + ".ONION",
		qaOnion[1:],
		"a" + qaOnion,
		qaOnion + ".",
		qaOnion + ":80",
		"www." + qaOnion,
		qaOnion[:56],
		qaOnion[:55] + "a.onion",
		qaOnion[:20] + "1" + qaOnion[21:],
		qaOnion[:20] + "-" + qaOnion[21:],
		"expyuzz4wqqyqhjn.onion",
		onionOf(bytes.Repeat([]byte{7}, 32), 4),
		"doxland.example",
		" " + qaOnion,
	}
	for _, host := range bad {
		env := baseEnv()
		env["DOXLAND_EDGE_ONION_HOST"] = host
		var ce *Error
		if _, err := load(env); !errors.As(err, &ce) || ce.Variable != "DOXLAND_EDGE_ONION_HOST" {
			t.Errorf("%q: %v", host, err)
		}
	}
	for _, public := range []string{qaOnion, qaOnion + ":80"} {
		env := baseEnv()
		env["DOXLAND_EDGE_PUBLIC_HOST"], env["DOXLAND_EDGE_ONION_HOST"] = public, qaOnion
		var ce *Error
		if _, err := load(env); !errors.As(err, &ce) || ce.Variable != "DOXLAND_EDGE_ONION_HOST" {
			t.Errorf("public host %q equal to the onion host: %v", public, err)
		}
	}
}
