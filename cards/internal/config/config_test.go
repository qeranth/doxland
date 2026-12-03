package config

import (
	"errors"
	"strings"
	"testing"
)

func env() map[string]string {
	return map[string]string{
		"DOXLAND_ENV":                     "qa",
		"DOXLAND_CARDS_ADDR":              "127.0.0.1:21120",
		"DOXLAND_CARDS_METRICS_ADDR":      "127.0.0.1:21121",
		"DOXLAND_CARDS_CORE_INTERNAL_URL": "http://127.0.0.1:21091",
		"INTERNAL_HMAC_KEY_ID":            "cards-1",
		"INTERNAL_HMAC_KEY":               strings.Repeat("ab", 32),
	}
}

func TestLoad(t *testing.T) {
	e := env()
	c, err := Load(func(k string) string { return e[k] })
	if err != nil || c.KeyID != "cards-1" || len(c.Key) != 32 || c.CoreURL.String() != "http://127.0.0.1:21091" {
		t.Fatalf("%+v %v", c, err)
	}
}

func TestLoadRefuses(t *testing.T) {
	cases := map[string]map[string]string{
		"DOXLAND_ENV":                     {"DOXLAND_ENV": "dev"},
		"DOXLAND_CARDS_ADDR":              {"DOXLAND_CARDS_ADDR": "0.0.0.0:21120"},
		"DOXLAND_CARDS_METRICS_ADDR":      {"DOXLAND_CARDS_METRICS_ADDR": "127.0.0.1:21120"},
		"DOXLAND_CARDS_CORE_INTERNAL_URL": {"DOXLAND_CARDS_CORE_INTERNAL_URL": "http://10.0.0.1:21091"},
		"INTERNAL_HMAC_KEY_ID":            {"INTERNAL_HMAC_KEY_ID": "web-1"},
		"INTERNAL_HMAC_KEY":               {"INTERNAL_HMAC_KEY": strings.Repeat("00", 32)},
		"DOXLAND_CARDS_LOG":               {"DOXLAND_CARDS_LOG": "verbose"},
	}
	for variable, change := range cases {
		e := env()
		for k, v := range change {
			e[k] = v
		}
		_, err := Load(func(k string) string { return e[k] })
		var ce *Error
		if !errors.As(err, &ce) || ce.Variable != variable {
			t.Errorf("%s: %v", variable, err)
		}
	}
	e := env()
	e["DOXLAND_ENV"] = "production"
	e["DOXLAND_CARDS_LOG"] = "debug"
	if _, err := Load(func(k string) string { return e[k] }); err == nil {
		t.Fatal("debug logging accepted in production")
	}
	for _, bad := range []string{"https://127.0.0.1:1", "http://u:p@127.0.0.1:1", "http://127.0.0.1:1/x", "http://127.0.0.1:1?x=1"} {
		if _, err := internalURL(bad); err == nil {
			t.Errorf("%s accepted", bad)
		}
	}
}
