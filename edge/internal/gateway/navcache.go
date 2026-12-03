package gateway

import (
	"bytes"
	"container/list"
	"mime"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	navType            = "application/vnd.doxland.nav+json"
	maxNavEntryBytes   = 256 << 10
	maxNavTTL          = 60
	maxPrefCookieBytes = 64
	maxNavLanguage     = 64
	navEntryOverhead   = 256
	navResultHit       = "hit"
	navResultMiss      = "miss"
	navResultBypass    = "bypass"
	navResultStore     = "store"
	navResultEvict     = "evict"
)

var navTokenField = []byte(`name=\"_token\"`)

var navStoredHeaders = []string{"Content-Type", "Content-Encoding", "Etag", "Vary", "Content-Security-Policy",
	"X-Content-Type-Options", "X-Doxland-Nav", "Referrer-Policy", "Cross-Origin-Opener-Policy", "Permissions-Policy",
	"X-Frame-Options", "Cross-Origin-Resource-Policy", "Strict-Transport-Security", "X-Robots-Tag"}

type navEntry struct {
	key     string
	header  http.Header
	body    []byte
	etag    string
	expires time.Time
	size    int64
}

type navCache struct {
	mu         sync.Mutex
	maxBytes   int64
	maxEntries int
	bytes      int64
	order      *list.List
	items      map[string]*list.Element
	now        func() time.Time
	count      func(result string)
	gauge      func(bytes int64)
}

func newNavCache(maxBytes int64, maxEntries int, now func() time.Time, count func(string), gauge func(int64)) *navCache {
	if maxBytes <= 0 || maxEntries <= 0 {
		return nil
	}
	return &navCache{maxBytes: maxBytes, maxEntries: maxEntries, order: list.New(), items: map[string]*list.Element{}, now: now,
		count: count, gauge: gauge}
}

func (c *navCache) get(key string) *navEntry {
	c.mu.Lock()
	defer c.mu.Unlock()
	el, ok := c.items[key]
	if !ok {
		return nil
	}
	e, _ := el.Value.(*navEntry)
	if !c.now().Before(e.expires) {
		c.remove(el)
		c.gauge(c.bytes)
		return nil
	}
	c.order.MoveToFront(el)
	return e
}

func (c *navCache) put(e *navEntry) bool {
	if e.size > c.maxBytes {
		return false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if el, ok := c.items[e.key]; ok {
		c.remove(el)
	}
	for c.order.Len() >= c.maxEntries || c.bytes+e.size > c.maxBytes {
		c.remove(c.order.Back())
		c.count(navResultEvict)
	}
	c.items[e.key] = c.order.PushFront(e)
	c.bytes += e.size
	c.gauge(c.bytes)
	return true
}

func (c *navCache) remove(el *list.Element) {
	e, _ := c.order.Remove(el).(*navEntry)
	delete(c.items, e.key)
	c.bytes -= e.size
}

func (c *navCache) len() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.order.Len()
}

func headerBytes(h http.Header) int64 {
	var n int64
	for k, vs := range h {
		for _, v := range vs {
			n += int64(len(k) + len(v) + 4)
		}
	}
	return n
}

type prefCookies struct {
	secure bool
}

func (p prefCookies) names() [4]string {
	base := [4]string{"doxland_locale", "doxland_theme", "doxland_keys", "doxland_code"}
	if p.secure {
		for i := range base {
			base[i] = "__Host-" + base[i]
		}
	}
	return base
}

func cookieValue(s string) bool {
	if len(s) > maxPrefCookieBytes {
		return false
	}
	for i := 0; i < len(s); i++ {
		if c := s[i]; c <= ' ' || c >= 0x7f || c == '"' || c == ',' || c == ';' || c == '\\' {
			return false
		}
	}
	return true
}

func (p prefCookies) values(lines []string) ([4]string, bool) {
	var out [4]string
	var seen [4]bool
	names := p.names()
	if len(lines) > 1 {
		return out, false
	}
	for _, line := range lines {
		for part := range strings.SplitSeq(line, ";") {
			part = strings.TrimSpace(part)
			if part == "" {
				continue
			}
			name, value, ok := strings.Cut(part, "=")
			if !ok || !cookieValue(value) {
				return out, false
			}
			i := indexOf(names, name)
			if i < 0 || seen[i] {
				return out, false
			}
			seen[i], out[i] = true, value
		}
	}
	return out, true
}

func indexOf(names [4]string, name string) int {
	for i, n := range names {
		if n == name {
			return i
		}
	}
	return -1
}

func navCandidate(rt route) bool {
	return rt.kind == routeWeb && !rt.asset && !rt.icon && !rt.manifest && !rt.json && !rt.download && !rt.embed &&
		rt.class.Name == "" && rt.upload == 0
}

func (g *Gateway) navKey(r *http.Request, rt route, coding string) (string, bool) {
	h := r.Header
	if _, ok := navPurpose(h); !ok || r.Method != http.MethodGet || !navCandidate(rt) || r.URL.RawQuery != "" || r.URL.ForceQuery {
		return "", false
	}
	if dest, ok := single(h, "Sec-Fetch-Dest"); !ok || dest != "empty" {
		return "", false
	}
	if len(h.Values("Authorization")) > 0 || len(h.Values("Range")) > 0 || len(h.Values("If-Range")) > 0 {
		return "", false
	}
	o := g.originFor(r)
	prefs, ok := prefCookies{secure: o.scheme == "https"}.values(h.Values("Cookie"))
	if !ok {
		return "", false
	}
	lang := "c:" + prefs[0]
	if prefs[0] == "" {
		al := h.Values("Accept-Language")
		switch {
		case len(al) > 1:
			return "", false
		case len(al) == 1 && len(al[0]) > maxNavLanguage:
			return "", false
		case len(al) == 1:
			lang = "a:" + al[0]
		default:
			lang = "a:"
		}
	}
	var b strings.Builder
	for _, part := range []string{o.name, http.MethodGet, r.URL.Path, "nav" + navMarker, lang, prefs[1], prefs[2], prefs[3], coding} {
		b.WriteString(part)
		b.WriteByte(0)
	}
	return b.String(), true
}

func navCacheTTL(h http.Header) int {
	ttl, public, refused := 0, false, false
	for _, v := range h.Values("Cache-Control") {
		for item := range strings.SplitSeq(v, ",") {
			name, value, _ := strings.Cut(strings.TrimSpace(item), "=")
			switch strings.ToLower(strings.TrimSpace(name)) {
			case "public":
				public = true
			case "private", "no-store", "no-cache":
				refused = true
			case "s-maxage":
				n, err := strconv.Atoi(value)
				if err != nil || strconv.Itoa(n) != value || n < 1 || n > maxNavTTL || ttl != 0 {
					refused = true
					continue
				}
				ttl = n
			}
		}
	}
	if !public || refused {
		return 0
	}
	return ttl
}

func shapeNavResponse(st *requestState, h http.Header) {
	mt, _, err := mime.ParseMediaType(h.Get("Content-Type"))
	if err != nil || (mt != navType && mt != "text/html") {
		return
	}
	addVary(h, navHeader)
	if mt != navType {
		return
	}
	if !st.noCompress && len(h.Values("Set-Cookie")) == 0 {
		st.navTTL = navCacheTTL(h)
	}
	d := cacheDirectives(h.Values("Cache-Control"))
	if d["public"] || d["s-maxage"] {
		h.Set("Cache-Control", "private, no-cache")
	}
}

type navCapture struct {
	http.ResponseWriter
	st      *requestState
	active  bool
	header  http.Header
	body    bytes.Buffer
	scan    bytes.Buffer
	invalid bool
}

func (c *navCapture) WriteHeader(code int) {
	if code >= http.StatusOK && c.header == nil {
		h := c.Header()
		c.active = c.st.navKey != "" && c.st.navTTL > 0 && code == http.StatusOK && len(h.Values("Set-Cookie")) == 0 && !c.st.noCompress
		c.header = http.Header{}
		for _, name := range navStoredHeaders {
			if vs := h.Values(name); len(vs) > 0 {
				c.header[name] = append([]string(nil), vs...)
			}
		}
	}
	c.ResponseWriter.WriteHeader(code)
}

func (c *navCapture) Write(b []byte) (int, error) {
	if c.header == nil {
		c.WriteHeader(http.StatusOK)
	}
	if c.active {
		if c.body.Len()+len(b) > maxNavEntryBytes {
			c.active = false
			c.body = bytes.Buffer{}
		} else {
			c.body.Write(b)
		}
	}
	return c.ResponseWriter.Write(b)
}

func (c *navCapture) observe(plain []byte) {
	if !c.active || c.invalid {
		return
	}
	tail := len(navTokenField) - 1
	c.scan.Write(plain)
	if bytes.Contains(c.scan.Bytes(), navTokenField) {
		c.invalid = true
		return
	}
	if c.scan.Len() > tail {
		keep := append([]byte(nil), c.scan.Bytes()[c.scan.Len()-tail:]...)
		c.scan.Reset()
		c.scan.Write(keep)
	}
}

func (c *navCapture) Flush() {
	_ = http.NewResponseController(c.ResponseWriter).Flush()
}

func (c *navCapture) Unwrap() http.ResponseWriter {
	return c.ResponseWriter
}

func (c *navCapture) entry(now time.Time) *navEntry {
	if !c.active || c.invalid || c.body.Len() == 0 {
		return nil
	}
	body := append([]byte(nil), c.body.Bytes()...)
	e := &navEntry{key: c.st.navKey, header: c.header, body: body, etag: c.header.Get("Etag"),
		expires: now.Add(time.Duration(c.st.navTTL) * time.Second)}
	e.size = int64(len(body)+len(e.key)+navEntryOverhead) + headerBytes(e.header)
	return e
}

func etagMatches(values []string, etag string) bool {
	weak := strings.TrimPrefix(etag, "W/")
	for _, v := range values {
		for item := range strings.SplitSeq(v, ",") {
			item = strings.TrimSpace(item)
			if item == "*" || strings.TrimPrefix(item, "W/") == weak {
				return true
			}
		}
	}
	return false
}

func (g *Gateway) serveNav(w http.ResponseWriter, r *http.Request, e *navEntry) {
	h := w.Header()
	for k, vs := range e.header {
		h[k] = append([]string(nil), vs...)
	}
	h.Set("Cache-Control", "private, no-cache")
	if st := stateFrom(r.Context()); st != nil {
		h.Set("X-Request-Id", st.requestID)
	}
	if e.etag != "" && etagMatches(r.Header.Values("If-None-Match"), e.etag) {
		for _, name := range []string{"Content-Type", "Content-Encoding", "Content-Length"} {
			h.Del(name)
		}
		w.WriteHeader(http.StatusNotModified)
		return
	}
	h.Set("Content-Length", strconv.Itoa(len(e.body)))
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(e.body)
}
