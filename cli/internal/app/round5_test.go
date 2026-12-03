package app

import (
	"encoding/json"
	"strings"
	"testing"

	"doxland/cli/internal/api"
)

func tierJSON(tier string) map[string]any {
	limits := map[string][2]any{
		"guest": {524288, []string{"10m", "1h", "1d", "1w", "1M"}},
		"user":  {1048576, []string{"10m", "1h", "1d", "1w", "1M", "1y"}},
		"rich":  {1572864, []string{"10m", "1h", "1d", "1w", "1M", "1y", "never"}},
		"elite": {2097152, []string{"10m", "1h", "1d", "1w", "1M", "1y", "never"}},
	}[tier]
	defaults := map[string]string{"guest": "1M", "user": "1y", "rich": "never", "elite": "never"}
	t := map[string]any{
		"tier": tier, "content_bytes": limits[0], "expiries": limits[1], "default_expiry": defaults[tier],
		"pow": "required", "paste_create": map[string]int{"q": 20, "w": 3600, "b": 5},
		"revisions": 0, "collections": 0, "collection_items": 0, "api": nil, "bio_chars": 0, "pins": 0,
	}
	if tier != "guest" {
		quota := map[string]int{"q": 120, "w": 3600, "b": 20}
		t["api"] = map[string]any{"paste_create": quota, "paste_read": quota, "list": quota, "search": quota, "paste_edit": quota}
		t["revisions"], t["collections"], t["collection_items"] = 20, 20, 100
	}
	if tier == "rich" || tier == "elite" {
		t["pow"] = "none"
	}
	if tier == "elite" {
		t["bio_chars"], t["pins"], t["revisions"] = 500, 5, 100
	}
	return t
}

func allTiers() []map[string]any {
	return []map[string]any{tierJSON("guest"), tierJSON("user"), tierJSON("rich"), tierJSON("elite")}
}

func seedRanked(t *testing.T, f *fake) {
	t.Helper()
	for i, spec := range []struct {
		author any
		rank   any
	}{
		{"zoe_writes", "elite"}, {"mert_codes", "rich"}, {"ayla_dev", nil}, {nil, nil},
		{"odd_one", "gold"}, {"evil", "\x1b[31mrich"}, {"weird", 7},
	} {
		r := run(t, options{stdin: "note " + string(rune('a'+i)) + "\n", env: map[string]string{"DOXLAND_URL": f.server.URL}}, "paste", "--no-pow")
		expectCode(t, r, 0)
		id := strings.TrimPrefix(strings.TrimSpace(r.stdout), f.server.URL+"/p/")
		f.mu.Lock()
		f.pastes[id].author, f.pastes[id].rank = spec.author, spec.rank
		f.mu.Unlock()
	}
}

func TestRankDecodingIsAClosedList(t *testing.T) {
	for raw, want := range map[string]api.Rank{
		`null`: "", `"rich"`: "rich", `"elite"`: "elite", `"none"`: api.RankUnknown, `"RICH"`: api.RankUnknown,
		`"gold"`: api.RankUnknown, `7`: api.RankUnknown, `{"x":1}`: api.RankUnknown, `"\u001b[31mrich"`: api.RankUnknown,
	} {
		var got api.Rank
		if err := json.Unmarshal([]byte(raw), &got); err != nil || got != want {
			t.Errorf("%s: %q %v", raw, got, err)
		}
	}
	badges := map[api.Rank]string{"": "", "rich": "[rich]", "elite": "[elite]", api.RankUnknown: "[?]"}
	for rank, badge := range badges {
		if rank.Badge() != badge {
			t.Errorf("%q badge %q", rank, rank.Badge())
		}
	}
	out, _ := json.Marshal(struct {
		A api.Rank `json:"a"`
		B api.Rank `json:"b"`
		C api.Rank `json:"c"`
	}{"", "elite", api.RankUnknown})
	if string(out) != `{"a":null,"b":"elite","c":"unknown"}` {
		t.Fatalf("json %s", out)
	}
}

func TestListingsCarryRankBadges(t *testing.T) {
	f := newFake(t)
	seedRanked(t, f)
	env := map[string]string{"DOXLAND_URL": f.server.URL}
	list := run(t, options{env: env}, "list")
	expectCode(t, list, 0)
	for _, want := range []string{"AUTHOR", "zoe_writes [elite]", "mert_codes [rich]", "odd_one [?]", "evil [?]", "weird [?]", "anonymous"} {
		if !strings.Contains(list.stdout, want) {
			t.Errorf("list lacks %q:\n%s", want, list.stdout)
		}
	}
	if strings.Contains(list.stdout, "ayla_dev [") || strings.Contains(list.stdout, "\x1b") || strings.Contains(list.stdout, "[none]") {
		t.Fatalf("unexpected badge or escape:\n%s", list.stdout)
	}
	trending := run(t, options{env: env}, "trending")
	expectCode(t, trending, 0)
	if !strings.Contains(trending.stdout, "zoe_writes [elite]") || !strings.HasPrefix(trending.stdout, "#") {
		t.Fatalf("trending:\n%s", trending.stdout)
	}
	f.owner = "rich"
	collection := run(t, options{env: env}, "collection", "Ab3dE5gH9jK1")
	expectCode(t, collection, 0)
	if !strings.Contains(collection.stdout, "by alice [rich])") || !strings.Contains(collection.stdout, "mert_codes [rich]") {
		t.Fatalf("collection:\n%s", collection.stdout)
	}
	jsonList := run(t, options{env: env}, "list", "--json")
	expectCode(t, jsonList, 0)
	var parsed struct {
		Items []map[string]any `json:"items"`
	}
	if err := json.Unmarshal([]byte(jsonList.stdout), &parsed); err != nil {
		t.Fatal(err)
	}
	ranks := map[any]int{}
	for _, item := range parsed.Items {
		ranks[item["author_rank"]]++
	}
	if ranks["elite"] != 1 || ranks["rich"] != 1 || ranks[nil] != 2 || ranks["unknown"] != 3 {
		t.Fatalf("json ranks %v", ranks)
	}
}

func TestInfoAndForksCarryRankBadges(t *testing.T) {
	f := newFake(t)
	seedRanked(t, f)
	env := map[string]string{"DOXLAND_URL": f.server.URL}
	var elite, rich string
	for id, s := range f.pastes {
		switch s.rank {
		case "elite":
			elite = id
		case "rich":
			rich = id
		}
	}
	info := run(t, options{env: env}, "get", elite, "--info")
	expectCode(t, info, 0)
	if !strings.Contains(info.stdout, "zoe_writes [elite]") {
		t.Fatalf("info:\n%s", info.stdout)
	}
	f.forks = []string{rich}
	forks := run(t, options{env: env}, "forks", elite)
	expectCode(t, forks, 0)
	if !strings.Contains(forks.stdout, "AUTHOR") || !strings.Contains(forks.stdout, "mert_codes [rich]") || !strings.Contains(forks.stdout, rich) {
		t.Fatalf("forks:\n%s", forks.stdout)
	}
	f.forks = nil
	empty := run(t, options{env: env}, "forks", elite)
	expectCode(t, empty, 0)
	if !strings.Contains(empty.stderr, "no listable forks") {
		t.Fatalf("empty forks: %q", empty.stderr)
	}
	expectCode(t, run(t, options{env: env}, "forks"), ExitUsage)
	expectCode(t, run(t, options{env: env}, "forks", elite, "--limit", "0"), ExitUsage)
}

func TestWhoamiWithAKey(t *testing.T) {
	f := newFake(t)
	f.me = map[string]any{"username": "zoe_writes", "rank": "elite", "tier": tierJSON("elite")}
	env := map[string]string{"DOXLAND_URL": f.server.URL, "DOXLAND_API_KEY": testKey}
	r := run(t, options{env: env}, "whoami")
	expectCode(t, r, 0)
	for _, want := range []string{"zoe_writes [elite]", "elite", "2.0 MiB (2097152 bytes)", "never (default never)", "never asked", "profile bio", "pinned pastes", "api paste create"} {
		if !strings.Contains(r.stdout, want) {
			t.Errorf("whoami lacks %q:\n%s", want, r.stdout)
		}
	}
	if strings.Contains(r.stderr, "/ranks") {
		t.Fatalf("elite accounts are not pointed at the ranks page: %q", r.stderr)
	}
	js := run(t, options{env: env}, "whoami", "--json")
	expectCode(t, js, 0)
	var out map[string]any
	if err := json.Unmarshal([]byte(js.stdout), &out); err != nil || out["username"] != "zoe_writes" || out["rank"] != "elite" {
		t.Fatalf("json %s", js.stdout)
	}
	req, _ := f.last("/api/v1/me")
	if req == nil || req.Header.Get("Authorization") != "Bearer "+testKey || req.Header.Get("User-Agent") != "doxland-cli/1.7" {
		t.Fatal("whoami did not send the key and the 1.7 user agent")
	}
}

func TestWhoamiPointsARichAccountAtEliteOnly(t *testing.T) {
	f := newFake(t)
	f.me = map[string]any{"username": "mert_codes", "rank": "rich", "tier": tierJSON("rich")}
	r := run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL, "DOXLAND_API_KEY": testKey}}, "whoami")
	expectCode(t, r, 0)
	if !strings.Contains(r.stdout, "mert_codes [rich]") || !strings.Contains(r.stderr, "the elite rank: "+f.server.URL+"/ranks") || strings.Contains(r.stderr, "rich and elite") {
		t.Fatalf("rich whoami:\n%s\n%s", r.stdout, r.stderr)
	}
}

func TestWhoamiWithoutAKeyShowsTheGuestTier(t *testing.T) {
	f := newFake(t)
	f.tiers = allTiers()
	r := run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL}}, "whoami")
	expectCode(t, r, 0)
	for _, want := range []string{"(no API key: guest limits)", "guest", "512.0 KiB (524288 bytes)", "1M (default 1M)", "required on the site", "sign in"} {
		if !strings.Contains(r.stdout, want) {
			t.Errorf("guest whoami lacks %q:\n%s", want, r.stdout)
		}
	}
	if !strings.Contains(r.stderr, f.server.URL+"/ranks") {
		t.Fatalf("no pointer to the ranks page: %q", r.stderr)
	}
	if req, _ := f.last("/api/v1/me"); req != nil || f.count() != 1 {
		t.Fatalf("guest whoami asked for an account or made %d requests", f.count())
	}
}

func TestWhoamiRefusesMalformedLimits(t *testing.T) {
	broken := []func([]map[string]any){
		func(ts []map[string]any) { ts[0]["content_bytes"] = 3 << 20 },
		func(ts []map[string]any) { ts[1]["expiries"] = []string{"1h", "1h"} },
		func(ts []map[string]any) { ts[1]["default_expiry"] = "never" },
		func(ts []map[string]any) { ts[2]["pow"] = "maybe" },
		func(ts []map[string]any) { ts[0]["api"] = map[string]any{} },
		func(ts []map[string]any) { ts[3]["pins"] = 6 },
		func(ts []map[string]any) { ts[1]["tier"] = "rich" },
		func(ts []map[string]any) { ts[1]["paste_create"] = map[string]int{"q": 5, "w": 3600, "b": 9} },
	}
	for i, breakIt := range broken {
		f := newFake(t)
		tiers := allTiers()
		breakIt(tiers)
		f.tiers = tiers
		r := run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL}}, "whoami")
		if r.code == 0 {
			t.Errorf("case %d accepted:\n%s", i, r.stdout)
		}
	}
	f := newFake(t)
	f.tiers = allTiers()[:3]
	expectCode(t, run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL}}, "whoami"), ExitFailure)
	f.me = map[string]any{"username": "Bad Name", "rank": nil, "tier": tierJSON("user")}
	expectCode(t, run(t, options{env: map[string]string{"DOXLAND_URL": f.server.URL, "DOXLAND_API_KEY": testKey}}, "whoami"), ExitFailure)
}

func TestPasteLeavesTheExpiryToTheServer(t *testing.T) {
	f := newFake(t)
	env := map[string]string{"DOXLAND_URL": f.server.URL}
	expectCode(t, run(t, options{stdin: "hello\n", env: env}, "paste", "--no-pow"), 0)
	_, body := f.last("/api/v1/pastes")
	var sent map[string]json.RawMessage
	if err := json.Unmarshal(body, &sent); err != nil {
		t.Fatal(err)
	}
	if _, ok := sent["expiry"]; ok {
		t.Fatalf("a default expiry was sent: %s", body)
	}
	expectCode(t, run(t, options{stdin: "hello\n", env: env}, "paste", "--no-pow", "--expire", "never"), 0)
	_, body = f.last("/api/v1/pastes")
	if !strings.Contains(string(body), `"expiry":"never"`) {
		t.Fatalf("--expire never not sent as given: %s", body)
	}
	expectCode(t, run(t, options{stdin: "hello\n", env: env}, "paste", "--no-pow", "--expire", "2y"), ExitUsage)
}

func TestRankRefusalsPrintHints(t *testing.T) {
	f := newFake(t)
	env := map[string]string{"DOXLAND_URL": f.server.URL}
	f.refusal = map[string]any{
		"code": "validation_failed", "message": "The request is invalid.",
		"fields":      map[string][]string{"expiry": {"rank_required"}},
		"fields_meta": map[string]any{"expiry": map[string]any{"allowed": []string{"10m", "1h", "1d", "1w", "1M"}}},
	}
	r := run(t, options{stdin: "x\n", env: env}, "paste", "--no-pow", "--expire", "never")
	expectCode(t, r, ExitRejected)
	if !strings.Contains(r.stderr, "hint: this account may use --expire 10m, 1h, 1d, 1w, 1M") {
		t.Fatalf("expiry hint: %q", r.stderr)
	}
	f.refusal = map[string]any{
		"code": "validation_failed", "message": "The request is invalid.",
		"fields":      map[string][]string{"content": {"too_long"}},
		"fields_meta": map[string]any{"content": map[string]any{"limit": 1048576}},
	}
	r = run(t, options{stdin: "x\n", env: env}, "paste", "--no-pow")
	if !strings.Contains(r.stderr, "hint: this account may paste up to 1.0 MiB (1048576 bytes)") {
		t.Fatalf("size hint: %q", r.stderr)
	}
	for _, meta := range []any{
		map[string]any{"content": map[string]any{"limit": 99 << 20}},
		map[string]any{"content": map[string]any{"limit": "1048576"}},
		map[string]any{"expiry": map[string]any{"allowed": []string{"forever"}}},
		"\x1b[2J",
	} {
		f.refusal = map[string]any{"code": "validation_failed", "message": "x", "fields": map[string][]string{"content": {"too_long"}, "expiry": {"rank_required"}}, "fields_meta": meta}
		r = run(t, options{stdin: "x\n", env: env}, "paste", "--no-pow")
		if !strings.Contains(r.stderr, "doxland whoami") || strings.Contains(r.stderr, "forever") || strings.Contains(r.stderr, "\x1b") || strings.Contains(r.stderr, "99") {
			t.Errorf("hostile fields_meta %v: %q", meta, r.stderr)
		}
	}
}

func FuzzRankRendering(f *testing.F) {
	for _, seed := range []string{`null`, `"rich"`, `"elite"`, `"gold"`, `"\u202erich"`, `7`, `{"a":1}`, `"`} {
		f.Add(seed, "zoe_writes")
	}
	f.Fuzz(func(t *testing.T, raw, name string) {
		var rank api.Rank
		_ = json.Unmarshal([]byte(raw), &rank)
		if rank != "" && rank != "rich" && rank != "elite" && rank != api.RankUnknown {
			t.Fatalf("rank %q escaped the closed list", rank)
		}
		author := name
		p := api.Paste{Author: &author, AuthorRank: rank}
		for _, out := range []string{authorCell(p), nameWithBadge(name, rank)} {
			for _, r := range out {
				if unsafeRune(r) && r != 0x200C && r != 0x200D && r != 0xFE0E && r != 0xFE0F {
					t.Fatalf("unsafe rune %U in %q", r, out)
				}
			}
		}
		var tier api.Tier
		if json.Unmarshal([]byte(raw), &tier) == nil && tier.Valid() {
			_ = tierRows(tier)
		}
	})
}
