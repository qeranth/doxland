package gateway

import (
	"bufio"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"slices"
	"strings"
	"testing"
	"time"
)

var testTable = []apiRoute{
	{template: "/api/v1/config", segments: []string{"config"}, owner: apiOwnerWeb, ops: []apiOperation{{method: "GET", id: "getConfig"}}},
	{template: "/api/v1/events", segments: []string{"events"}, owner: apiOwnerCore, ops: []apiOperation{{method: "GET", id: "streamEvents", stream: true}}},
	{template: "/api/v1/me/preferences", segments: []string{"me", "preferences"}, owner: apiOwnerWeb, ops: []apiOperation{{method: "GET", id: "getPreferences"}, {method: "PUT", id: "putPreferences"}}},
	{template: "/api/v1/pastes", segments: []string{"pastes"}, owner: apiOwnerCore, ops: []apiOperation{{method: "GET", id: "listPastes"}, {method: "POST", id: "createPaste", body: 13 << 20}}},
	{template: "/api/v1/pastes/{id}", segments: []string{"pastes", ""}, owner: apiOwnerCore, ops: []apiOperation{{method: "DELETE", id: "deletePaste"}, {method: "GET", id: "getPaste"}}},
	{template: "/api/v1/pastes/random", segments: []string{"pastes", "random"}, owner: apiOwnerCore, ops: []apiOperation{{method: "GET", id: "randomPaste"}}},
	{template: "/api/v1/collections/{id}", segments: []string{"collections", ""}, owner: apiOwnerCore, ops: []apiOperation{{method: "PATCH", id: "patchCollection"}}},
}

func withTable(t *testing.T, table []apiRoute) {
	t.Helper()
	saved := apiRoutes
	apiRoutes = buildAPIIndex(table)
	t.Cleanup(func() { apiRoutes = saved })
}

func v1Harness(t *testing.T, o harnessOpts) *harness {
	t.Helper()
	withTable(t, testTable)
	h := newHarness(t, o)
	h.cfg.APISession, h.cfg.Events = true, true
	return h
}

func TestMatcherPrefersLiteralSegments(t *testing.T) {
	idx := buildAPIIndex(testTable)
	cases := map[string]string{
		"/api/v1/pastes/random":       "/api/v1/pastes/random",
		"/api/v1/pastes/Ab3dE5gH9jK1": "/api/v1/pastes/{id}",
		"/api/v1/pastes":              "/api/v1/pastes",
		"/api/v1/me/preferences":      "/api/v1/me/preferences",
	}
	for path, want := range cases {
		got := idx.match(path)
		if got == nil || got.template != want {
			t.Errorf("%s matched %v, want %s", path, got, want)
		}
	}
	for _, path := range []string{"/api/v1/", "/api/v1/nope", "/api/v1/pastes/a/b", "/api/v1//pastes", "/api/v1/" + strings.Repeat("a/", 13) + "a", "/api/v2/pastes"} {
		if got := idx.match(path); got != nil {
			t.Errorf("%s matched %s", path, got.template)
		}
	}
}

func TestV1RoutingByOwnerAndCredentials(t *testing.T) {
	h := v1Harness(t, harnessOpts{})
	cases := []struct {
		path string
		hdr  map[string]string
		web  bool
	}{
		{"/api/v1/config", nil, true},
		{"/api/v1/pastes", nil, false},
		{"/api/v1/pastes", map[string]string{"Cookie": "doxland_session=x"}, true},
		{"/api/v1/pastes", map[string]string{"Cookie": "a=b; __Host-doxland_session=x"}, true},
		{"/api/v1/pastes", map[string]string{"Cookie": "doxland_session=x", "Authorization": "Bearer doxland_k"}, false},
		{"/api/v1/pastes", map[string]string{"Cookie": "doxland_sessionx=1"}, false},
		{"/api/v1/unknown", map[string]string{"Cookie": "doxland_session=x"}, true},
		{"/api/v1/unknown", nil, false},
	}
	for _, c := range cases {
		web, core := h.webSeen.count(), h.coreSeen.count()
		r := h.do(t, "GET", c.path, nil, c.hdr)
		toWeb := h.webSeen.count() == web+1 && h.coreSeen.count() == core
		toCore := h.coreSeen.count() == core+1 && h.webSeen.count() == web
		if r.StatusCode != http.StatusOK || (c.web && !toWeb) || (!c.web && !toCore) {
			t.Fatalf("%s %v: status %d, web %v core %v", c.path, c.hdr, r.StatusCode, toWeb, toCore)
		}
	}
	req, _ := h.coreSeen.last(t)
	if req.Header.Get("Cookie") != "" {
		t.Fatal("the session cookie reached core")
	}
	h.cfg.APISession = false
	core := h.coreSeen.count()
	h.do(t, "GET", "/api/v1/pastes", nil, map[string]string{"Cookie": "doxland_session=x"})
	if h.coreSeen.count() != core+1 {
		t.Fatal("with the session API off a session call must go to core as in round 8")
	}
}

func decodeError(t *testing.T, r *http.Response) map[string]any {
	t.Helper()
	var env struct {
		Error map[string]any `json:"error"`
	}
	if err := json.Unmarshal([]byte(readAll(t, r)), &env); err != nil {
		t.Fatalf("not an error envelope: %v", err)
	}
	if env.Error["request_id"] != r.Header.Get("X-Request-Id") || r.Header.Get("X-Request-Id") == "" {
		t.Fatalf("request_id %v vs header %q", env.Error["request_id"], r.Header.Get("X-Request-Id"))
	}
	return env.Error
}

func TestV1RefusalsCarryTheEnvelopeAndRateLimitHeaders(t *testing.T) {
	h := v1Harness(t, harnessOpts{})
	r := h.do(t, "PUT", "/api/v1/pastes/Ab3dE5gH9jK1", strings.NewReader("{}"), nil)
	e := decodeError(t, r)
	if r.StatusCode != http.StatusMethodNotAllowed || e["code"] != "method_not_allowed" || r.Header.Get("Allow") != "DELETE, GET, HEAD" ||
		!strings.HasPrefix(r.Header.Get("RateLimit"), `"write";r=`) || r.Header.Get("RateLimit-Policy") != `"write";q=300;w=60` {
		t.Fatalf("405: %d %v %v", r.StatusCode, e, r.Header)
	}
	if r := h.do(t, "PATCH", "/api/v1/collections/Ab3dE5gH9jK1", strings.NewReader("{}"), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("PATCH of a documented operation: %d", r.StatusCode)
	}
	big := strings.NewReader(strings.Repeat("x", (64<<10)+1))
	r = h.do(t, "PUT", "/api/v1/me/preferences", big, map[string]string{"Content-Type": "application/json"})
	if e := decodeError(t, r); r.StatusCode != http.StatusRequestEntityTooLarge || e["code"] != "payload_too_large" {
		t.Fatalf("413: %d %v", r.StatusCode, e)
	}
	if r := h.do(t, "POST", "/api/v1/pastes", strings.NewReader(strings.Repeat("x", 2<<20)), nil); r.StatusCode != http.StatusOK {
		t.Fatalf("a 2 MiB create within the operation's cap: %d", r.StatusCode)
	}
	var last *http.Response
	for range 400 {
		last = h.do(t, "DELETE", "/api/v1/pastes/Ab3dE5gH9jK1", nil, nil)
		if last.StatusCode == http.StatusTooManyRequests {
			break
		}
	}
	e = decodeError(t, last)
	if last.StatusCode != http.StatusTooManyRequests || e["code"] != "rate_limited" || e["retry_after"] == nil ||
		!strings.Contains(last.Header.Get("RateLimit"), ";r=0;t=") || last.Header.Get("Retry-After") == "" {
		t.Fatalf("429: %d %v %v", last.StatusCode, e, last.Header)
	}
}

func TestV1AnswersNeverCacheableForSharedCaches(t *testing.T) {
	h := v1Harness(t, harnessOpts{coreHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Cache-Control", "public, max-age=60, s-maxage=600")
		_, _ = io.WriteString(w, `{}`)
	}})
	r := h.do(t, "GET", "/api/v1/pastes", nil, nil)
	if got := r.Header.Get("Cache-Control"); got != "private, max-age=60" {
		t.Fatalf("cache-control %q", got)
	}
}

func TestEventsSwitchAndToken(t *testing.T) {
	h := v1Harness(t, harnessOpts{})
	r := h.do(t, "GET", "/api/v1/events", nil, map[string]string{"Authorization": "Bearer doxland_x"})
	if e := decodeError(t, r); r.StatusCode != http.StatusUnauthorized || e["code"] != "unauthorized" || r.Header.Get("Www-Authenticate") != "Bearer" {
		t.Fatalf("bad token: %d %v", r.StatusCode, e)
	}
	h.cfg.Events = false
	r = h.do(t, "GET", "/api/v1/events", nil, map[string]string{"Authorization": "Bearer dxe_" + strings.Repeat("A", 43)})
	if e := decodeError(t, r); r.StatusCode != http.StatusNotFound || e["code"] != "not_found" || h.coreSeen.count() != 0 {
		t.Fatalf("events off: %d %v", r.StatusCode, e)
	}
}

func TestEventStreamPassesThroughUnbufferedAndCounted(t *testing.T) {
	release := make(chan struct{})
	h := v1Harness(t, harnessOpts{coreHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		_, _ = io.WriteString(w, "event: ready\ndata: {\"topics\":[\"me\"]}\n\n")
		w.(http.Flusher).Flush()
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}})
	defer close(release)
	token := map[string]string{"Authorization": "Bearer dxe_" + strings.Repeat("A", 43), "Accept-Encoding": "br, gzip"}
	r := h.do(t, "GET", "/api/v1/events", nil, token)
	if r.StatusCode != http.StatusOK || r.Header.Get("Content-Encoding") != "" || r.Header.Get("Cache-Control") != "no-store, no-transform" ||
		r.Header.Get("X-Accel-Buffering") != "no" {
		t.Fatalf("stream answer %d %v", r.StatusCode, r.Header)
	}
	line, err := bufio.NewReader(r.Body).ReadString('\n')
	if err != nil || line != "event: ready\n" {
		t.Fatalf("first frame not flushed: %q %v", line, err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for h.m.EventStreams.Value() != 1 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	if h.m.EventStreams.Value() != 1 {
		t.Fatalf("open event streams %v", h.m.EventStreams.Value())
	}
	for range maxEventStreams - 1 {
		h.do(t, "GET", "/api/v1/events", nil, token)
	}
	r = h.do(t, "GET", "/api/v1/events", nil, token)
	if e := decodeError(t, r); r.StatusCode != http.StatusTooManyRequests || e["code"] != "too_many_streams" || e["retry_after"] != float64(30) {
		t.Fatalf("stream cap: %d %v", r.StatusCode, e)
	}
}

type documentOperation struct {
	Owner string `json:"x-doxland-owner"`
}

func TestGeneratedTableMatchesTheDocument(t *testing.T) {
	raw, err := os.ReadFile("../../../docs/openapi.yaml")
	if err != nil {
		t.Fatal(err)
	}
	var doc struct {
		Info struct {
			Version string `json:"version"`
		} `json:"info"`
		Paths map[string]map[string]json.RawMessage `json:"paths"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatal(err)
	}
	if doc.Info.Version != apiDocumentVersion {
		t.Fatalf("table built for %s, document is %s (make api-codegen)", apiDocumentVersion, doc.Info.Version)
	}
	want := map[string]string{}
	for path, item := range doc.Paths {
		if !strings.HasPrefix(path, apiPrefix+"/") {
			continue
		}
		var methods []string
		owner := ""
		for method, body := range item {
			if !slices.Contains([]string{"get", "put", "post", "delete", "patch", "head"}, method) {
				continue
			}
			var op documentOperation
			if err := json.Unmarshal(body, &op); err != nil {
				t.Fatal(err)
			}
			owner = op.Owner
			methods = append(methods, strings.ToUpper(method))
		}
		slices.Sort(methods)
		want[path] = owner + " " + strings.Join(methods, ",")
	}
	got := map[string]string{}
	for _, r := range apiRouteTable {
		owner := "core"
		if r.owner == apiOwnerWeb {
			owner = "web"
		}
		var methods []string
		for _, op := range r.ops {
			methods = append(methods, op.method)
		}
		slices.Sort(methods)
		got[r.template] = owner + " " + strings.Join(methods, ",")
	}
	for path, w := range want {
		if got[path] != w {
			t.Errorf("%s: table %q, document %q (make api-codegen)", path, got[path], w)
		}
	}
	for path := range got {
		if _, ok := want[path]; !ok {
			t.Errorf("%s is in the table but not in the document (make api-codegen)", path)
		}
	}
}
