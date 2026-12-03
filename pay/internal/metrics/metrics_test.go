package metrics

import (
	"bytes"
	"strings"
	"testing"
)

func TestFamiliesUniqueAndPrefixed(t *testing.T) {
	seen := map[string]bool{}
	for _, f := range Families {
		shared := strings.HasPrefix(f.Name, "doxland_keyd_") || strings.HasPrefix(f.Name, "doxland_keys_rewrap_")
		if seen[f.Name] || !strings.HasPrefix(f.Name, "doxland_pay_") && !shared {
			t.Fatalf("family %s", f.Name)
		}
		seen[f.Name] = true
	}
	New()
}

func TestExposition(t *testing.T) {
	r := New()
	r.Inc("doxland_pay_http_requests_total", "/orders", "201")
	r.Observe("doxland_pay_http_request_duration_seconds", 0.02, "/orders")
	r.Set("doxland_pay_leader", 1)
	r.Set("doxland_pay_watcher_lag_blocks", 3, "bad value with spaces")
	var buf bytes.Buffer
	if _, err := r.WriteTo(&buf); err != nil {
		t.Fatal(err)
	}
	out := buf.String()
	for _, want := range []string{`doxland_pay_http_requests_total{route="/orders",status="201"} 1`,
		`doxland_pay_http_request_duration_seconds_bucket{route="/orders",le="0.025"} 1`, "doxland_pay_leader 1",
		`doxland_pay_watcher_lag_blocks{network="invalid"} 3`} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %s", want)
		}
	}
	defer func() {
		if recover() == nil {
			t.Error("unknown family accepted")
		}
	}()
	r.Inc("doxland_pay_unknown_total")
}
