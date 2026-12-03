package config

import (
	"errors"
	"strings"
	"testing"
	"time"
)

func hexOf(b byte) string {
	return strings.Repeat(string("0123456789abcdef"[b>>4])+string("0123456789abcdef"[b&15]), 32)
}

func qaEnv() map[string]string {
	return map[string]string{
		"DOXLAND_ENV":                         "qa",
		"DOXLAND_TG_ADDR":                     "127.0.0.1:21110",
		"DOXLAND_TG_METRICS_ADDR":             "127.0.0.1:21112",
		"DOXLAND_TG_DATABASE_URL":             "postgres://doxland_tg:pw@127.0.0.1:21432/doxland",
		"DOXLAND_TG_DATABASE_MAX_CONNECTIONS": "8",
		"DOXLAND_TG_HMAC_KEYS":                "web-1:" + hexOf(1) + ",pay-1:" + hexOf(2),
		"DOXLAND_TG_CORE_URL":                 "http://127.0.0.1:21091",
		"DOXLAND_TG_CORE_HMAC_KEY_ID":         "tgbot-1",
		"DOXLAND_TG_CORE_HMAC_KEY":            hexOf(3),
		"DOXLAND_TG_PAY_URL":                  "http://127.0.0.1:21100",
		"DOXLAND_TG_PAY_HMAC_KEY_ID":          "tgbot-1",
		"DOXLAND_TG_PAY_HMAC_KEY":             hexOf(4),
		"DOXLAND_TG_BOT_TOKEN":                "123456789:" + strings.Repeat("A", 35),
		"DOXLAND_TG_BOT_USERNAME":             "doxlandnet_bot",
		"DOXLAND_TG_MODE":                     "polling",
		"DOXLAND_TG_CHANNEL":                  "@doxlandnet",
		"DOXLAND_TG_CHANNEL_LOCALE":           "en",
		"DOXLAND_TG_PUBLIC_BASE_URL":          "http://127.0.0.1:21080",
		"DOXLAND_TG_PAYLOAD_KEY":              hexOf(5),
		"DOXLAND_TG_TOKEN_PEPPER":             hexOf(6),
		"DOXLAND_TG_CURSOR_KEY":               hexOf(7),
		"DOXLAND_TG_ANNOUNCE_ENABLED":         "true",
		"DOXLAND_TG_STARS_ENABLED":            "true",
		"DOXLAND_TG_LOG":                      "info",
		"DOXLAND_TG_API_BASE":                 "http://127.0.0.1:21115",
		"DOXLAND_KEYD_SOCKET":                 "/run/doxland-keyd/tgbot.sock",
		"DOXLAND_TG_NOTIFY_ENABLED":           "true",
		"DOXLAND_MESSAGES":                    "on",
	}
}

func prodEnv() map[string]string {
	env := qaEnv()
	env["DOXLAND_ENV"] = "production"
	env["DOXLAND_TG_PUBLIC_BASE_URL"] = "https://doxland.net"
	delete(env, "DOXLAND_TG_API_BASE")
	env["DOXLAND_TG_PROBE_CHAT_ID"] = "-1001000000002"
	return env
}

func load(env map[string]string) (*Config, error) {
	return Load(func(k string) string { return env[k] })
}

func refused(t *testing.T, env map[string]string, variable string) {
	t.Helper()
	_, err := load(env)
	var e *Error
	if !errors.As(err, &e) || e.Variable != variable {
		t.Fatalf("want refusal of %s, got %v", variable, err)
	}
	if strings.Contains(err.Error(), "AAAA") || strings.Contains(err.Error(), hexOf(3)) {
		t.Fatal("secret in error")
	}
}

func TestQA(t *testing.T) {
	c, err := load(qaEnv())
	if err != nil {
		t.Fatal(err)
	}
	if c.Hold != 120*time.Second || c.Window != 6*time.Hour || c.APIBase.String() != "http://127.0.0.1:21115" || c.LoginWidget ||
		len(c.VerifyKeys) != 2 || c.CoreKey.ID != "tgbot-1" || c.PublicBaseURL != "http://127.0.0.1:21080" {
		t.Fatalf("%+v", c)
	}
}

func TestProduction(t *testing.T) {
	c, err := load(prodEnv())
	if err != nil {
		t.Fatal(err)
	}
	if c.APIBase.String() != productionAPIBase || c.ProbeChatID != -1001000000002 {
		t.Fatalf("%+v", c.APIBase)
	}
}

func TestRefusals(t *testing.T) {
	type mod struct {
		env      func() map[string]string
		key, val string
		variable string
	}
	cases := []mod{
		{qaEnv, "DOXLAND_ENV", "dev", "DOXLAND_ENV"},
		{qaEnv, "DOXLAND_TG_ADDR", "0.0.0.0:21110", "DOXLAND_TG_ADDR"},
		{qaEnv, "DOXLAND_TG_METRICS_ADDR", "127.0.0.1:21110", "DOXLAND_TG_METRICS_ADDR"},
		{qaEnv, "DOXLAND_TG_DATABASE_MAX_CONNECTIONS", "1", "DOXLAND_TG_DATABASE_MAX_CONNECTIONS"},
		{qaEnv, "DOXLAND_TG_DATABASE_MAX_CONNECTIONS", "08", "DOXLAND_TG_DATABASE_MAX_CONNECTIONS"},
		{qaEnv, "DOXLAND_TG_HMAC_KEYS", "core-1:" + hexOf(1), "DOXLAND_TG_HMAC_KEYS"},
		{qaEnv, "DOXLAND_TG_HMAC_KEYS", "web-1:" + hexOf(1) + ",web-1:" + hexOf(2), "DOXLAND_TG_HMAC_KEYS"},
		{qaEnv, "DOXLAND_TG_HMAC_KEYS", "web-1:" + strings.ToUpper(hexOf(10)), "DOXLAND_TG_HMAC_KEYS"},
		{qaEnv, "DOXLAND_TG_CORE_URL", "http://10.0.0.1:21091", "DOXLAND_TG_CORE_URL"},
		{qaEnv, "DOXLAND_TG_CORE_URL", "http://127.0.0.1:21091/x", "DOXLAND_TG_CORE_URL"},
		{qaEnv, "DOXLAND_TG_CORE_URL", "http://user:pw@127.0.0.1:21091", "DOXLAND_TG_CORE_URL"},
		{qaEnv, "DOXLAND_TG_CORE_HMAC_KEY_ID", "web-1", "DOXLAND_TG_CORE_HMAC_KEY_ID"},
		{qaEnv, "DOXLAND_TG_PAY_HMAC_KEY", "00", "DOXLAND_TG_PAY_HMAC_KEY"},
		{qaEnv, "DOXLAND_TG_PAY_HMAC_KEY", strings.Repeat("0", 64), "DOXLAND_TG_PAY_HMAC_KEY"},
		{qaEnv, "DOXLAND_TG_BOT_TOKEN", "abc", "DOXLAND_TG_BOT_TOKEN"},
		{qaEnv, "DOXLAND_TG_BOT_USERNAME", "doxlandnet", "DOXLAND_TG_BOT_USERNAME"},
		{qaEnv, "DOXLAND_TG_MODE", "push", "DOXLAND_TG_MODE"},
		{qaEnv, "DOXLAND_TG_CHANNEL", "doxlandnet", "DOXLAND_TG_CHANNEL"},
		{qaEnv, "DOXLAND_TG_CHANNEL_LOCALE", "pt", "DOXLAND_TG_CHANNEL_LOCALE"},
		{qaEnv, "DOXLAND_TG_PUBLIC_BASE_URL", "http://doxland.net", "DOXLAND_TG_PUBLIC_BASE_URL"},
		{qaEnv, "DOXLAND_TG_PUBLIC_BASE_URL", "http://127.0.0.1:21080/path", "DOXLAND_TG_PUBLIC_BASE_URL"},
		{qaEnv, "DOXLAND_TG_PUBLIC_BASE_URL", "http://127.0.0.1:21080?q=1", "DOXLAND_TG_PUBLIC_BASE_URL"},
		{qaEnv, "DOXLAND_TG_ANNOUNCE_ENABLED", "yes", "DOXLAND_TG_ANNOUNCE_ENABLED"},
		{qaEnv, "DOXLAND_TG_LOG", "trace", "DOXLAND_TG_LOG"},
		{qaEnv, "DOXLAND_TG_API_BASE", "", "DOXLAND_TG_API_BASE"},
		{qaEnv, "DOXLAND_TG_API_BASE", productionAPIBase, "DOXLAND_TG_API_BASE"},
		{qaEnv, "DOXLAND_TG_API_BASE", "http://localhost:21115", "DOXLAND_TG_API_BASE"},
		{qaEnv, "DOXLAND_TG_HOLD_SECONDS", "29", "DOXLAND_TG_HOLD_SECONDS"},
		{qaEnv, "DOXLAND_TG_HOLD_SECONDS", "3601", "DOXLAND_TG_HOLD_SECONDS"},
		{qaEnv, "DOXLAND_TG_WINDOW_SECONDS", "3599", "DOXLAND_TG_WINDOW_SECONDS"},
		{qaEnv, "DOXLAND_TG_WINDOW_SECONDS", "172801", "DOXLAND_TG_WINDOW_SECONDS"},
		{qaEnv, "DOXLAND_TG_LOGIN_WIDGET", "on", "DOXLAND_TG_LOGIN_WIDGET"},
		{qaEnv, "DOXLAND_TG_PROBE_CHAT_ID", "abc", "DOXLAND_TG_PROBE_CHAT_ID"},
		{qaEnv, "DOXLAND_TG_PAYLOAD_KEY", hexOf(6), "DOXLAND_TG_TOKEN_PEPPER"},
		{qaEnv, "DOXLAND_TG_CORE_HMAC_KEY", hexOf(1), "DOXLAND_TG_HMAC_KEYS"},
		{prodEnv, "DOXLAND_TG_LOG", "debug", "DOXLAND_TG_LOG"},
		{prodEnv, "DOXLAND_TG_API_BASE", "http://127.0.0.1:21115", "DOXLAND_TG_API_BASE"},
		{prodEnv, "DOXLAND_TG_API_BASE", "https://127.0.0.1", "DOXLAND_TG_API_BASE"},
		{prodEnv, "DOXLAND_TG_API_BASE", "https://10.1.2.3", "DOXLAND_TG_API_BASE"},
		{prodEnv, "DOXLAND_TG_API_BASE", "https://bot.internal", "DOXLAND_TG_API_BASE"},
		{prodEnv, "DOXLAND_TG_PUBLIC_BASE_URL", "http://doxland.net", "DOXLAND_TG_PUBLIC_BASE_URL"},
		{prodEnv, "DOXLAND_TG_PUBLIC_BASE_URL", "https://localhost", "DOXLAND_TG_PUBLIC_BASE_URL"},
		{prodEnv, "DOXLAND_TG_PROBE_CHAT_ID", "", "DOXLAND_TG_PROBE_CHAT_ID"},
	}
	for _, c := range cases {
		env := c.env()
		env[c.key] = c.val
		refused(t, env, c.variable)
	}
}

func TestWebhookMode(t *testing.T) {
	env := prodEnv()
	env["DOXLAND_TG_MODE"] = "webhook"
	refused(t, env, "DOXLAND_TG_WEBHOOK_ADDR")
	env["DOXLAND_TG_WEBHOOK_ADDR"] = "127.0.0.1:21111"
	env["DOXLAND_TG_WEBHOOK_URL"] = "https://doxland.net/tg/other"
	refused(t, env, "DOXLAND_TG_WEBHOOK_URL")
	env["DOXLAND_TG_WEBHOOK_URL"] = "https://doxland.net/tg/hook"
	env["DOXLAND_TG_WEBHOOK_SECRET"] = "short"
	refused(t, env, "DOXLAND_TG_WEBHOOK_SECRET")
	env["DOXLAND_TG_WEBHOOK_SECRET"] = strings.Repeat("s", 40)
	c, err := load(env)
	if err != nil || c.WebhookSecret == "" || c.WebhookAddr != "127.0.0.1:21111" {
		t.Fatalf("%v", err)
	}
	env["DOXLAND_TG_WEBHOOK_ADDR"] = "127.0.0.1:21112"
	refused(t, env, "DOXLAND_TG_WEBHOOK_ADDR")
	q := qaEnv()
	q["DOXLAND_TG_MODE"] = "webhook"
	q["DOXLAND_TG_WEBHOOK_ADDR"] = "127.0.0.1:21111"
	q["DOXLAND_TG_WEBHOOK_URL"] = "https://doxland.net/tg/hook"
	q["DOXLAND_TG_WEBHOOK_SECRET"] = strings.Repeat("s", 40)
	refused(t, q, "DOXLAND_TG_WEBHOOK_URL")
}

func TestMigrateURL(t *testing.T) {
	if _, err := LoadMigrate(func(string) string { return "" }); err == nil {
		t.Fatal("empty migrate url accepted")
	}
	env := map[string]string{"DOXLAND_TG_MIGRATE_DATABASE_URL": "postgres://owner:pw@127.0.0.1/doxland"}
	if _, err := LoadMigrate(func(k string) string { return env[k] }); err == nil {
		t.Fatal("a migrate config without the key service socket accepted")
	}
	env["DOXLAND_KEYD_SOCKET"] = "/run/doxland-keyd/keyd.sock"
	m, err := LoadMigrate(func(k string) string { return env[k] })
	if err != nil || m.DatabaseURL == "" || m.KeydSocket != "/run/doxland-keyd/keyd.sock" {
		t.Fatal(err)
	}
}

func TestKeydSocketAndNotifySwitch(t *testing.T) {
	c, err := load(qaEnv())
	if err != nil || c.KeydSocket != "/run/doxland-keyd/tgbot.sock" || !c.NotifyEnabled {
		t.Fatalf("config %v", err)
	}
	for _, bad := range []string{"", "relative.sock", "/", "/run/../x.sock", "/run//x.sock", "/run/x/", "/" + strings.Repeat("a", 107),
		"/run/x\x00.sock", "/run/x\n.sock"} {
		env := qaEnv()
		env["DOXLAND_KEYD_SOCKET"] = bad
		refused(t, env, "DOXLAND_KEYD_SOCKET")
	}
	for _, bad := range []string{"", "yes", "1", "TRUE"} {
		env := qaEnv()
		env["DOXLAND_TG_NOTIFY_ENABLED"] = bad
		refused(t, env, "DOXLAND_TG_NOTIFY_ENABLED")
	}
}

func TestMessagesSwitch(t *testing.T) {
	for value, want := range map[string]bool{"on": true, "off": false} {
		env := qaEnv()
		env["DOXLAND_MESSAGES"] = value
		c, err := load(env)
		if err != nil || c.Messages != want {
			t.Fatalf("%s: %v %v", value, c, err)
		}
	}
	for _, bad := range []string{"", "true", "ON", "1", "on ", "enabled"} {
		env := qaEnv()
		env["DOXLAND_MESSAGES"] = bad
		refused(t, env, "DOXLAND_MESSAGES")
	}
}

func TestLoopbackAddr(t *testing.T) {
	for _, ok := range []string{"127.0.0.1:1", "[::1]:21110", "127.0.0.2:65535"} {
		if _, err := LoopbackAddr(ok); err != nil {
			t.Errorf("%s refused", ok)
		}
	}
	for _, bad := range []string{"localhost:1", "127.0.0.1:0", "127.0.0.1:65536", "127.0.0.1", "10.0.0.1:1", "127.0.0.1:01"} {
		if _, err := LoopbackAddr(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}
