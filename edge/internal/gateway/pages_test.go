package gateway

import (
	"net/http"
	"strings"
	"testing"
)

const (
	sampleRef    = "0123456789abcdef"
	sampleDashed = "0123-4567-89ab-cdef"
	sampleUUID   = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	sampleCursor = "AbCdEfGhIjKlMnOp_-"
	sampleToken  = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-AbCde"
)

var samples = map[string]string{
	"product":         "elite",
	"ref":             sampleRef,
	"dashed":          sampleDashed,
	"uuid":            sampleUUID,
	"cursor":          sampleCursor,
	"seq":             "9223372036854775807",
	"token":           sampleToken,
	"paste":           "Ab3dE5gH9jK1",
	"network":         "litecoin",
	"rank":            "rich",
	"order_state":     "underpaid",
	"transfer_state":  "orphaned",
	"review_state":    "waiting_customer",
	"channel_state":   "retracting",
	"order_action":    "stars-link",
	"suppression":     "unsuppress",
	"chain":           "tg",
	"username":        "zoe_writes",
	"week":            "2026-11-02",
	"badge":           "first_paste",
	"report_target":   "collection",
	"relation":        "unfollow",
	"entry_verdict":   "requalify",
	"votes_action":    "void",
	"people":          "followers",
	"tag":             "ink",
	"peer":            "zoe_writes",
	"day":             "2026-11-08",
	"att":             "0123456789abcdef0123456789abcdef",
	"position":        "31",
	"variant":         "display",
	"crew_action":     "transfer",
	"request_action":  "decline",
	"member_action":   "role",
	"message_action":  "unmute",
	"photo_action":    "approve",
	"crew_moderation": "reset-tag",
	"friend_action":   "decline",
	"gid":             "AbCdEfGhIjKlMnOpQrSt_-",
	"group_action":    "unmute",
	"suspension":      "lift",
	"crew_status":     "reported",
	"tag_prefix":      "n",
}

func samplePath(template string) string {
	parts := strings.Split(template, "/")
	for i, p := range parts {
		if name, ok := variable(p); ok {
			parts[i] = samples[name]
		}
	}
	return strings.Join(parts, "/")
}

func TestEveryPageTemplateMatchesExactlyItself(t *testing.T) {
	seenLabels := map[string]string{}
	for _, tpl := range pageTemplates {
		path := samplePath(tpl.path)
		matches := 0
		for _, other := range pageTemplates {
			if _, ok := other.label(strings.Split(path, "/")[1:]); ok {
				matches++
			}
		}
		if matches != 1 {
			t.Errorf("%s matches %d templates", path, matches)
		}
		rt := classify(path)
		if rt.kind != routeWeb || rt.label == "/*" {
			t.Errorf("%s: kind %d label %q", path, rt.kind, rt.label)
		}
		if strings.ContainsAny(rt.label, "{}") || strings.Contains(rt.label, samples["ref"]) || strings.Contains(rt.label, sampleUUID) {
			t.Errorf("%s: label %q leaks a variable", path, rt.label)
		}
		if prev, dup := seenLabels[rt.label]; dup && prev != tpl.path && !strings.Contains(tpl.path, "{dashed}") && !strings.Contains(prev, "{dashed}") {
			t.Errorf("%s and %s share label %q", prev, tpl.path, rt.label)
		}
		seenLabels[rt.label] = tpl.path
		if want := tpl.access == accessRead; rt.readOnly != want {
			t.Errorf("%s: readOnly %v", path, rt.readOnly)
		}
		if want := tpl.access == accessWrite; rt.writeOnly != want {
			t.Errorf("%s: writeOnly %v", path, rt.writeOnly)
		}
		if rt.upload != 0 || rt.class.Name != "" {
			t.Errorf("%s: pages keep the default body cap and classes", path)
		}
	}
}

func TestPageTemplateLabels(t *testing.T) {
	cases := map[string]string{
		"/ranks":                                                     "/ranks",
		"/ranks/buy/upgrade":                                         "/ranks/buy/*",
		"/ranks/orders/" + sampleRef:                                 "/ranks/orders/*",
		"/ranks/orders/" + sampleDashed:                              "/ranks/orders/*",
		"/ranks/orders/" + sampleRef + "/status":                     "/ranks/orders/*/status",
		"/ranks/orders/" + sampleRef + "/cancel":                     "/ranks/orders/*/cancel",
		"/ranks/orders/" + sampleRef + "/stars-link":                 "/ranks/orders/*/stars-link",
		"/account/rank/credit/after/" + sampleCursor:                 "/account/rank/credit/after/*",
		"/account/telegram/widget":                                   "/account/telegram/widget",
		"/admin/payments/orders/status/review/after/" + sampleCursor: "/admin/payments/orders/status/*/after/*",
		"/admin/payments/review/" + sampleUUID + "/resolve":          "/admin/payments/review/*/resolve",
		"/admin/payments/prices/preview/" + sampleToken + "/apply":   "/admin/payments/prices/preview/*/apply",
		"/admin/payments/watchers/ton/rescan":                        "/admin/payments/watchers/*/rescan",
		"/admin/ranks/elite/after/" + sampleCursor:                   "/admin/ranks/*/after/*",
		"/admin/channel/pastes/Ab3dE5gH9jK1/suppress":                "/admin/channel/pastes/*/suppress",
		"/admin/audit/pay":                                           "/admin/audit/pay",
		"/admin/audit/tg/before/42":                                  "/admin/audit/tg/before/*",
	}
	for path, want := range cases {
		if got := classify(path).label; got != want {
			t.Errorf("%s: %q, want %q", path, got, want)
		}
	}
}

func TestPageSegmentsOutsideTheirPatternStayGeneric(t *testing.T) {
	for _, path := range []string{
		"/ranks/",
		"/ranks/buy/gold",
		"/ranks/buy/Rich",
		"/ranks/orders/0123456789ABCDEF",
		"/ranks/orders/0123456789abcdei",
		"/ranks/orders/0123456789abcdel",
		"/ranks/orders/0123456789abcdeo",
		"/ranks/orders/0123456789abcdeu",
		"/ranks/orders/0123456789abcde",
		"/ranks/orders/0123456789abcdef0",
		"/ranks/orders/0123-4567-89ab-cdeu",
		"/ranks/orders/01234-567-89ab-cdef",
		"/ranks/orders/" + sampleRef + "/delete",
		"/ranks/orders/" + sampleRef + "/status/",
		"/account/rank/orders/after/short",
		"/account/rank/orders/before/" + sampleCursor,
		"/account/telegram/token",
		"/admin/payments/orders/status/paid",
		"/admin/payments/orders/0123456789abcdeu",
		"/admin/payments/transfers/status/final/after/x",
		"/admin/payments/transfers/" + strings.ToUpper(sampleUUID),
		"/admin/payments/transfers/0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5",
		"/admin/payments/transfers/0199a2b41c3d-7e5f-8a9b-0c1d2e3f4a5b-",
		"/admin/payments/review/status/closed",
		"/admin/payments/prices/preview/short",
		"/admin/payments/watchers/dogecoin/rescan",
		"/admin/ranks/none",
		"/admin/channel/state/posted",
		"/admin/channel/pastes/short/suppress",
		"/admin/channel/pastes/Ab3dE5gH9jK1/delete",
		"/admin/audit/core",
		"/admin/audit/pay/before/0",
		"/admin/audit/pay/before/007",
		"/admin/audit/pay/before/99999999999999999999",
		"/admin/audit/pay/before/-1",
	} {
		if rt := classify(path); rt.label != "/*" || rt.readOnly || rt.writeOnly {
			t.Errorf("%s: label %q", path, rt.label)
		}
	}
}

func TestPageMethodsAreRefusedAtTheEdge(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	reads := []string{"/ranks", "/ranks/orders/" + sampleRef + "/status", "/account/telegram/state", "/admin/payments/health", "/admin/audit/tg"}
	writes := []string{"/ranks/orders/" + sampleRef + "/claim", "/account/telegram/link", "/admin/payments/ledger/verify", "/admin/channel/pastes/Ab3dE5gH9jK1/suppress"}
	for _, p := range reads {
		if r := h.do(t, "POST", p, strings.NewReader("x"), nil); r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "GET, HEAD" {
			t.Errorf("POST %s: %d %q", p, r.StatusCode, r.Header.Get("Allow"))
		}
	}
	for _, p := range writes {
		for _, method := range []string{"GET", "HEAD"} {
			if r := h.do(t, method, p, nil, nil); r.StatusCode != http.StatusMethodNotAllowed || r.Header.Get("Allow") != "POST" {
				t.Errorf("%s %s: %d %q", method, p, r.StatusCode, r.Header.Get("Allow"))
			}
		}
	}
	if h.webSeen.count() != 0 {
		t.Fatalf("refused methods reached web: %d", h.webSeen.count())
	}
	for _, p := range reads {
		if r := h.do(t, "GET", p, nil, nil); r.StatusCode != http.StatusOK {
			t.Errorf("GET %s: %d", p, r.StatusCode)
		}
	}
	for _, p := range append(writes, "/ranks/buy/rich", "/account/telegram/widget") {
		if r := h.do(t, "POST", p, strings.NewReader("confirm=1"), nil); r.StatusCode != http.StatusOK {
			t.Errorf("POST %s: %d", p, r.StatusCode)
		}
	}
	if r := h.do(t, "GET", "/ranks/buy/rich", nil, nil); r.StatusCode != http.StatusOK {
		t.Fatalf("checkout form refused: %d", r.StatusCode)
	}
	if h.m.RouteRequests.Value("/ranks/orders/*/claim", "2xx") != 1 || h.m.RouteRequests.Value("/ranks/orders/*/status", "4xx") != 1 {
		t.Fatal("page requests not counted by template")
	}
	if strings.Contains(h.logs.String(), sampleRef) {
		t.Fatal("logs contain an order reference")
	}
}

func TestRoundEightPagesKeepTheirMethodsAndLabels(t *testing.T) {
	gid := samples["gid"]
	cases := []struct {
		path, label, method string
		allowed             bool
	}{
		{"/rules", "/rules", "GET", true},
		{"/rules", "/rules", "POST", false},
		{"/account/keyring/wrap", "/account/keyring/wrap", "GET", true},
		{"/account/keyring/wrap", "/account/keyring/wrap", "POST", false},
		{"/friends/requests/after/" + sampleCursor, "/friends/requests/after/*", "GET", true},
		{"/friends/zoe_writes/request", "/friends/*/request", "POST", true},
		{"/friends/zoe_writes/request", "/friends/*/request", "GET", false},
		{"/u/zoe_writes/friends/after/" + sampleCursor, "/u/*/friends/after/*", "GET", true},
		{"/account/friends", "/account/friends", "POST", true},
		{"/groups/" + gid, "/groups/*", "GET", true},
		{"/groups/" + gid, "/groups/*", "POST", false},
		{"/groups/" + gid + "/mute", "/groups/*/mute", "POST", true},
		{"/groups/" + gid + "/report", "/groups/*/report", "POST", true},
		{"/groups/invites", "/groups/invites", "GET", true},
		{"/crew/ndl/chat", "/crew/*/chat", "GET", true},
		{"/crew/ndl/chat", "/crew/*/chat", "POST", false},
		{"/admin/groups/" + gid + "/close", "/admin/groups/*/close", "POST", true},
		{"/admin/users/zoe_writes/groups/suspend", "/admin/users/*/groups/suspend", "POST", true},
		{"/admin/crews/status/held/after/" + sampleCursor, "/admin/crews/status/held/after/*", "GET", true},
		{"/admin/crews/search/n", "/admin/crews/search/*", "GET", true},
	}
	for _, c := range cases {
		rt := classify(c.path)
		if rt.label != c.label || rt.allows(c.method) != c.allowed {
			t.Errorf("%s %s: label %q allowed %v", c.method, c.path, rt.label, rt.allows(c.method))
		}
	}
	for _, path := range []string{"/groups/short", "/groups/" + gid + "x", "/groups/" + gid + "/kick", "/friends/zoe_writes/poke",
		"/admin/crews/search/9", "/admin/crews/search/toolong", "/admin/crews/status/open"} {
		if rt := classify(path); rt.label != "/*" {
			t.Errorf("%s: %q", path, rt.label)
		}
	}
}
