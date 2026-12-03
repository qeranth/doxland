package front

import (
	"bufio"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

type parsed struct {
	rules Rules
	other []string
}

var directive = regexp.MustCompile(`^\s*(\S+)\s*(.*?)\s*$`)

func unquote(s string) string {
	return strings.Trim(s, `"`)
}

func parseApache(t *testing.T) parsed {
	t.Helper()
	f, err := os.Open("../../../infra/prod/apache/doxland-public.conf")
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	var out parsed
	out.rules.SetRequestHeaders = map[string]string{}
	var vhost []string
	inside, inMain := false, false
	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		switch {
		case strings.HasPrefix(line, "<VirtualHost "):
			vhost, inside, inMain = nil, line == "<VirtualHost *:443>", false
		case line == "</VirtualHost>":
			if inMain {
				return interpret(t, vhost)
			}
			inside = false
		case !inside || line == "":
		case line == "ServerName ${DOXLAND_DOMAIN}":
			inMain = true
		default:
			vhost = append(vhost, line)
		}
	}
	t.Fatal("the main doxland vhost was not found")
	return out
}

func interpret(t *testing.T, lines []string) parsed {
	t.Helper()
	var out parsed
	out.rules.SetRequestHeaders = map[string]string{}
	pending := ""
	for _, line := range lines {
		m := directive.FindStringSubmatch(line)
		name, args := m[1], strings.Fields(m[2])
		switch {
		case name == "<Location":
			pending = "location " + unquote(strings.TrimSuffix(m[2], ">"))
		case name == "<LocationMatch":
			pending = "match " + unquote(strings.TrimSuffix(m[2], ">"))
		case name == "Require" && m[2] == "all denied" && strings.HasPrefix(pending, "location "):
			out.rules.DeniedLocations = append(out.rules.DeniedLocations, strings.TrimPrefix(pending, "location "))
		case name == "Require" && m[2] == "all denied" && strings.HasPrefix(pending, "match "):
			out.rules.DeniedPatterns = append(out.rules.DeniedPatterns, strings.TrimPrefix(pending, "match "))
		case name == "</Location>" || name == "</LocationMatch>":
			pending = ""
		case name == "RequestHeader" && len(args) == 3 && args[0] == "unset" && args[2] == "early":
			out.rules.UnsetRequestHeaders = append(out.rules.UnsetRequestHeaders, args[1])
		case name == "RequestHeader" && len(args) == 3 && args[0] == "set":
			out.rules.SetRequestHeaders[args[1]] = unquote(args[2])
		case name == "Header" && len(args) == 3 && args[0] == "always" && args[1] == "unset":
			out.rules.UnsetResponseHeaders = append(out.rules.UnsetResponseHeaders, args[2])
		case name == "LimitRequestBody":
			n, err := strconv.ParseInt(args[0], 10, 64)
			if err != nil {
				t.Fatal(err)
			}
			out.rules.MaxBody = n
		case name == "ProxyTimeout":
			n, _ := strconv.Atoi(args[0])
			out.rules.ProxyTimeout = time.Duration(n) * time.Second
		case name == "ProxyPreserveHost":
			out.rules.PreserveHost = args[0] == "On"
		case name == "ProxyAddHeaders":
			out.rules.AddForwardedHeaders = args[0] == "On"
		case name == "AllowEncodedSlashes":
			out.rules.AllowEncodedSlashes = args[0]
		case name == "ProxyPass":
			out.rules.Target = unquote(args[1])
			for _, opt := range args[2:] {
				switch {
				case opt == "nocanon":
					out.rules.NoCanon = true
				case strings.HasPrefix(opt, "connectiontimeout="):
					n, _ := strconv.Atoi(strings.TrimPrefix(opt, "connectiontimeout="))
					out.rules.ConnectTimeout = time.Duration(n) * time.Second
				case strings.HasPrefix(opt, "timeout="):
					n, _ := strconv.Atoi(strings.TrimPrefix(opt, "timeout="))
					if time.Duration(n)*time.Second != out.rules.ProxyTimeout {
						out.other = append(out.other, "ProxyPass timeout differs from ProxyTimeout")
					}
				case opt == "keepalive=On", opt == "retry=0":
				default:
					out.other = append(out.other, "ProxyPass "+opt)
				}
			}
		case name == "ServerName", name == "Protocols", name == "ErrorLog", name == "SSLEngine", name == "ProxyRequests",
			name == "ProxyIOBufferSize":
		default:
			out.other = append(out.other, line)
		}
	}
	return out
}

func TestRulesFollowTheProductionVhost(t *testing.T) {
	got := parseApache(t)
	if len(got.other) > 0 {
		t.Fatalf("directives the QA front does not mirror (add them to front.Apache): %q", got.other)
	}
	want := Apache
	if !slices.Equal(got.rules.UnsetRequestHeaders, want.UnsetRequestHeaders) ||
		!slices.Equal(got.rules.DeniedLocations, want.DeniedLocations) ||
		!slices.Equal(got.rules.DeniedPatterns, want.DeniedPatterns) ||
		!slices.Equal(got.rules.UnsetResponseHeaders, want.UnsetResponseHeaders) ||
		len(got.rules.SetRequestHeaders) != len(want.SetRequestHeaders) ||
		got.rules.SetRequestHeaders["X-Forwarded-Proto"] != want.SetRequestHeaders["X-Forwarded-Proto"] ||
		got.rules.MaxBody != want.MaxBody || got.rules.ProxyTimeout != want.ProxyTimeout ||
		got.rules.ConnectTimeout != want.ConnectTimeout || got.rules.PreserveHost != want.PreserveHost ||
		got.rules.AddForwardedHeaders != want.AddForwardedHeaders || got.rules.NoCanon != want.NoCanon ||
		got.rules.AllowEncodedSlashes != want.AllowEncodedSlashes || got.rules.Target != want.Target {
		t.Fatalf("front rules differ from infra/prod/apache/doxland-public.conf:\n got %+v\nwant %+v", got.rules, want)
	}
}

type seen struct {
	host    string
	uri     string
	headers http.Header
	body    string
}

func newFront(t *testing.T) (*Front, chan seen, *httptest.Server) {
	t.Helper()
	got := make(chan seen, 4)
	up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b, _ := io.ReadAll(r.Body)
		got <- seen{host: r.Host, uri: r.RequestURI, headers: r.Header.Clone(), body: string(b)}
		w.Header().Set("X-Powered-By", "php")
		w.Header().Set("X-Upstream", "edge")
		_, _ = io.WriteString(w, "ok")
	}))
	t.Cleanup(up.Close)
	u, _ := url.Parse(up.URL)
	f, err := New(Options{Rules: Apache, Domain: "localhost", PublicPort: "21443", Upstream: u, Logger: slog.New(slog.DiscardHandler)})
	if err != nil {
		t.Fatal(err)
	}
	return f, got, up
}

func TestProxiesWithTheApacheHeaderRules(t *testing.T) {
	f, got, up := newFront(t)
	req := httptest.NewRequest(http.MethodGet, "https://localhost:21443/search/a%20b?x=1", nil)
	req.RemoteAddr = "192.0.2.7:5555"
	req.Header.Set("X-Request-Id", "client-chosen")
	req.Header.Set("Traceparent", "00-x")
	req.Header.Set("X-Forwarded-Proto", "http")
	req.Header.Set("X-Forwarded-For", "198.51.100.1")
	req.Header.Set("Proxy", "evil")
	rec := httptest.NewRecorder()
	f.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK || rec.Header().Get("X-Powered-By") != "" || rec.Header().Get("X-Upstream") != "edge" {
		t.Fatalf("answer %d %v", rec.Code, rec.Header())
	}
	s := <-got
	upHost := strings.TrimPrefix(up.URL, "http://")
	if s.host != upHost || s.uri != "/search/a%20b?x=1" {
		t.Fatalf("host %q uri %q", s.host, s.uri)
	}
	h := s.headers
	if h.Get("X-Request-Id") != "" || h.Get("Traceparent") != "" || h.Get("Proxy") != "" {
		t.Fatalf("unset headers reached the edge: %v", h)
	}
	if h.Get("X-Forwarded-Proto") != "https" || h.Get("X-Forwarded-For") != "198.51.100.1, 192.0.2.7" ||
		h.Get("X-Forwarded-Host") != "localhost:21443" || h.Get("X-Forwarded-Server") != "localhost" {
		t.Fatalf("forwarding headers %v", h)
	}
}

func TestRefusesLikeApache(t *testing.T) {
	f, _, _ := newFront(t)
	cases := []struct {
		host, path string
		status     int
		location   string
	}{
		{"evil.example", "/", http.StatusForbidden, ""},
		{"127.0.0.1:21443", "/", http.StatusForbidden, ""},
		{"www.localhost:21443", "/p/abc?x=1", http.StatusMovedPermanently, "https://localhost:21443/p/abc?x=1"},
		{"localhost", "/readyz", http.StatusForbidden, ""},
		{"localhost", "/readyz/x", http.StatusForbidden, ""},
		{"localhost", "/up", http.StatusForbidden, ""},
		{"localhost", "/_internal/metrics", http.StatusForbidden, ""},
		{"localhost", "/a/INDEX.PHP", http.StatusForbidden, ""},
		{"localhost", "/readyzz", http.StatusOK, ""},
		{"localhost", "/upload", http.StatusOK, ""},
	}
	for _, c := range cases {
		req := httptest.NewRequest(http.MethodGet, "https://"+c.host+c.path, nil)
		req.Host = c.host
		rec := httptest.NewRecorder()
		f.ServeHTTP(rec, req)
		if rec.Code != c.status || rec.Header().Get("Location") != c.location {
			t.Errorf("%s%s: %d %q, want %d %q", c.host, c.path, rec.Code, rec.Header().Get("Location"), c.status, c.location)
		}
	}
}

func TestLimitsTheBody(t *testing.T) {
	rules := Apache
	rules.MaxBody = 8
	got := make(chan string, 1)
	up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if _, err := io.ReadAll(r.Body); err != nil {
			got <- "read error"
			return
		}
		got <- "read"
	}))
	defer up.Close()
	u, _ := url.Parse(up.URL)
	f, err := New(Options{Rules: rules, Domain: "localhost", Upstream: u, Logger: slog.New(slog.DiscardHandler)})
	if err != nil {
		t.Fatal(err)
	}
	req := httptest.NewRequest(http.MethodPost, "https://localhost/new", strings.NewReader("0123456789"))
	rec := httptest.NewRecorder()
	f.ServeHTTP(rec, req)
	if rec.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("declared oversized body: %d", rec.Code)
	}
}

func TestUpstreamFailures(t *testing.T) {
	u, _ := url.Parse("http://127.0.0.1:1")
	f, err := New(Options{Rules: Apache, Domain: "localhost", Upstream: u, Logger: slog.New(slog.DiscardHandler)})
	if err != nil {
		t.Fatal(err)
	}
	rec := httptest.NewRecorder()
	f.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "https://localhost/", nil))
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("refused upstream: %d", rec.Code)
	}
	if _, err := New(Options{Rules: Apache, Domain: "local:host", Upstream: u}); err == nil {
		t.Fatal("a domain with a port was accepted")
	}
	if _, err := New(Options{Rules: Apache, Domain: "localhost", Upstream: &url.URL{Scheme: "https", Host: "x"}}); err == nil {
		t.Fatal("an https upstream was accepted")
	}
}

func TestIdleUpstreamIsCut(t *testing.T) {
	rules := Apache
	rules.ProxyTimeout = 150 * time.Millisecond
	release := make(chan struct{})
	up := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		_, _ = io.WriteString(w, ": ka\n\n")
		w.(http.Flusher).Flush()
		select {
		case <-release:
		case <-r.Context().Done():
		}
	}))
	defer up.Close()
	defer close(release)
	u, _ := url.Parse(up.URL)
	f, _ := New(Options{Rules: rules, Domain: "localhost", Upstream: u, Logger: slog.New(slog.DiscardHandler)})
	srv := httptest.NewServer(f)
	defer srv.Close()
	req, _ := http.NewRequest(http.MethodGet, srv.URL+"/api/v1/events", nil)
	req.Host = "localhost"
	start := time.Now()
	resp, err := srv.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	body, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if !strings.HasPrefix(string(body), ": ka") || time.Since(start) > 5*time.Second {
		t.Fatalf("stream %q after %v", body, time.Since(start))
	}
}

func TestReencodesWhatApacheWouldNotPassUnchanged(t *testing.T) {
	cases := map[string]string{
		"/search/a%7Cb":       "/search/a%7Cb",
		"/search/a|b^c":       "/search/a%7Cb%5Ec",
		"/u/caf\xc3\xa9":      "/u/caf%C3%A9",
		"/search/a{b}\"c<d>`": "/search/a%7Bb%7D%22c%3Cd%3E%60",
		"/p/Ab3dE5gH9jK1":     "/p/Ab3dE5gH9jK1",
		"/a/b;c=d@e:f,g'h":    "/a/b;c=d@e:f,g'h",
	}
	for in, want := range cases {
		if got := canonical(in); got != want {
			t.Errorf("%q became %q, want %q", in, got, want)
		}
	}
	f, got, _ := newFront(t)
	srv := httptest.NewServer(f)
	defer srv.Close()
	c, err := net.Dial("tcp", strings.TrimPrefix(srv.URL, "http://"))
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_, _ = io.WriteString(c, "GET /search/a|b HTTP/1.1\r\nHost: localhost\r\n\r\n")
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil || resp.StatusCode != http.StatusOK {
		t.Fatalf("raw | through the front: %v %v", err, resp)
	}
	if s := <-got; s.uri != "/search/a%7Cb" {
		t.Fatalf("the edge saw %q", s.uri)
	}
}
