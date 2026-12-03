package metrics

import (
	"strings"
	"testing"
)

func TestTableIsValidAndUnique(t *testing.T) {
	if err := Validate(Table); err != nil {
		t.Fatal(err)
	}
	seen := map[string]bool{}
	for _, s := range Table {
		if seen[s.Name] {
			t.Fatalf("duplicate %s", s.Name)
		}
		seen[s.Name] = true
	}
	for _, name := range []string{"doxland_tg_http_requests_total", "doxland_tg_hmac_failures_total", "doxland_tg_webhook_auth_failures_total",
		"doxland_tg_updates_total", "doxland_tg_updates_pending", "doxland_tg_last_poll_ok_timestamp_seconds", "doxland_tg_api_calls_total",
		"doxland_tg_api_seconds", "doxland_tg_paused", "doxland_tg_rate_limited_total", "doxland_tg_announcements_total",
		"doxland_tg_announcements", "doxland_tg_posts_total", "doxland_tg_ambiguous_total", "doxland_tg_feed_lag_seconds",
		"doxland_tg_ops_pending", "doxland_tg_links_total", "doxland_tg_stars_total", "doxland_tg_precheck_seconds",
		"doxland_tg_channel_rights_ok", "doxland_tg_leader", "doxland_keyd_state", "doxland_keyd_request_seconds", "doxland_keyd_errors_total",
		"doxland_keyd_keyring_revision", "doxland_keys_rewrap_remaining", "doxland_tg_notify_dm_total", "doxland_tg_notify_items_total",
		"doxland_tg_notify_last_run_timestamp_seconds", "doxland_tg_notify_link_reports_total", "doxland_tg_notify_throttled_total",
		"doxland_keyd_transport_errors_total", "doxland_tg_db_tx_total", "doxland_tg_db_tx_seconds", "doxland_tg_notify_total",
		"doxland_tg_notify_dropped_total"} {
		if !seen[name] {
			t.Errorf("SPEC metric %s missing", name)
		}
	}
	if len(seen) != 36 {
		t.Errorf("unexpected metric count %d", len(seen))
	}
	dup := append(Table[:1:1], Table[0])
	if Validate(dup) == nil {
		t.Fatal("duplicate accepted")
	}
	if Validate([]Spec{{Name: "doxland_tg_x", Help: "x", Kind: "counter", Labels: []Label{{Name: "a", Values: []string{"other"}}}}}) == nil {
		t.Fatal("reserved value accepted")
	}
}

func TestEncoding(t *testing.T) {
	r := New(Table)
	r.Inc("doxland_tg_links_total", "create")
	r.Inc("doxland_tg_links_total", "an-attacker\"value")
	r.Add("doxland_tg_http_requests_total", 2, "status", "200")
	r.Set("doxland_tg_leader", 1)
	r.Observe("doxland_tg_precheck_seconds", 0.3)
	r.Observe("doxland_tg_api_seconds", 2.5, "sendMessage")
	var b strings.Builder
	if _, err := r.WriteTo(&b); err != nil {
		t.Fatal(err)
	}
	out := b.String()
	for _, want := range []string{
		`doxland_tg_links_total{event="create"} 1`,
		`doxland_tg_links_total{event="other"} 1`,
		`doxland_tg_http_requests_total{route="status",status="200"} 2`,
		"doxland_tg_leader 1",
		`doxland_tg_precheck_seconds_bucket{le="0.5"} 1`,
		`doxland_tg_precheck_seconds_bucket{le="0.25"} 0`,
		`doxland_tg_precheck_seconds_bucket{le="+Inf"} 1`,
		"doxland_tg_precheck_seconds_count 1",
		`doxland_tg_api_seconds_bucket{method="sendMessage",le="3"} 1`,
		"doxland_tg_webhook_auth_failures_total 0",
		"# TYPE doxland_tg_api_seconds histogram",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q", want)
		}
	}
	if strings.Contains(out, "attacker") {
		t.Fatal("unlisted label value exported")
	}
	if r.Value("doxland_tg_links_total", "create") != 1 || r.Value("doxland_tg_precheck_seconds") != 1 {
		t.Fatal("values")
	}
}

func TestMisuse(t *testing.T) {
	r := New(Table)
	for name, f := range map[string]func(){
		"undeclared":  func() { r.Inc("doxland_tg_nope") },
		"label count": func() { r.Inc("doxland_tg_links_total") },
		"set counter": func() { r.Set("doxland_tg_links_total", 1, "create") },
		"inc gauge":   func() { r.Inc("doxland_tg_leader") },
		"negative":    func() { r.Add("doxland_tg_links_total", -1, "create") },
	} {
		func() {
			defer func() {
				if recover() == nil {
					t.Errorf("%s did not panic", name)
				}
			}()
			f()
		}()
	}
}
