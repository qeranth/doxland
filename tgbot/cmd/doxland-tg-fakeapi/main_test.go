package main

import (
	"os"
	"strings"
	"testing"
)

func TestRefusesOutsideQA(t *testing.T) {
	good := map[string]string{
		"DOXLAND_ENV":                  "qa",
		"DOXLAND_FAKEBOT_ADDR":         "127.0.0.1:0",
		"DOXLAND_FAKEBOT_CONTROL_ADDR": "127.0.0.1:1",
		"DOXLAND_FAKEBOT_TOKEN":        "7000000001:" + strings.Repeat("a", 35),
		"DOXLAND_FAKES_CONTROL_TOKEN":  strings.Repeat("ab", 32),
	}
	bad := map[string]string{
		"DOXLAND_ENV":                  "production",
		"DOXLAND_FAKEBOT_ADDR":         "0.0.0.0:21115",
		"DOXLAND_FAKEBOT_CONTROL_ADDR": "10.0.0.1:21116",
		"DOXLAND_FAKEBOT_TOKEN":        "token",
		"DOXLAND_FAKES_CONTROL_TOKEN":  "short",
		"DOXLAND_FAKEBOT_WEBHOOK_URL":  "https://example.com/tg/hook",
	}
	old := os.Args
	os.Args = []string{"doxland-tg-fakeapi"}
	t.Cleanup(func() { os.Args = old })
	for key, value := range bad {
		for k, v := range good {
			t.Setenv(k, v)
		}
		t.Setenv("DOXLAND_FAKEBOT_WEBHOOK_URL", "")
		t.Setenv(key, value)
		if code := run(); code != 1 {
			t.Errorf("%s=%s: exit %d", key, value, code)
		}
	}
}
