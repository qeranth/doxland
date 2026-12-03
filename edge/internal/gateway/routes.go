package gateway

import (
	"net/http"
	"slices"
	"strings"
	"time"
	"unicode/utf8"

	"doxland/edge/internal/ratelimit"
)

type routeKind int

const (
	routeWeb routeKind = iota
	routeCore
	routeHealth
	routeReady
	routeHidden
	routeTg
	routeCards
	routeAPIOff
)

const (
	limitWebUpload = 7 << 20
	limitAPIUpload = 13 << 20
	limitDefault   = 64 << 10
	limitDM        = 320 << 10
	limitChunk     = 1 << 20
	maxUploadTotal = 20 << 20
	serveTagChars  = 22
	capChars       = 72
	bearerChars    = 43
	maxDMSegments  = 6
	maxDMSegment   = 64
	livePath       = "/dm/live"
	ogDefaultPath  = "/og/default.png"
)

type media int

const (
	mediaNone media = iota
	mediaImage
	mediaCiphertext
)

type route struct {
	kind       routeKind
	label      string
	class      ratelimit.Class
	raw        bool
	api        bool
	readOnly   bool
	writeOnly  bool
	putOnly    bool
	put        bool
	del        bool
	upload     int64
	encoding   bool
	embed      bool
	asset      bool
	manifest   bool
	download   bool
	chunk      bool
	bearer     bool
	stripAuth  bool
	media      media
	stream     bool
	icon       bool
	json       bool
	identity   bool
	fallback   bool
	events     bool
	apiMethods []string
}

func hiddenPath(path string) bool {
	trimmed := strings.TrimSuffix(path, "/")
	return trimmed == "/up" || trimmed == "/_internal" || strings.HasPrefix(path, "/_internal/") ||
		strings.Contains(strings.ToLower(path), "/index.php")
}

func classify(path string) route {
	switch {
	case path == "/healthz":
		return route{kind: routeHealth, label: "/healthz"}
	case path == "/readyz":
		return route{kind: routeReady, label: "/readyz"}
	case hiddenPath(path):
		return route{kind: routeHidden, label: "/_internal"}
	case path == tgHookPath:
		return route{kind: routeTg, label: tgHookPath, class: classTg, writeOnly: true, upload: limitTgHook}
	case strings.HasPrefix(path, "/og/"):
		return cardRoute(path)
	case strings.HasPrefix(path, "/i/"), strings.HasPrefix(path, "/e/"):
		return mediaRoute(path)
	case strings.HasPrefix(path, "/up/"):
		return uploadRoute(path)
	case path == livePath:
		return route{kind: routeCore, label: livePath, class: classDM, readOnly: true, bearer: true, stream: true, json: true, identity: true}
	case path == "/api/v1" || strings.HasPrefix(path, "/api/v1/"):
		return v1Route(path)
	case path == "/raw" || strings.HasPrefix(path, "/raw/"):
		return rawRoute(path)
	default:
		return webRoute(path)
	}
}

func cardRoute(path string) route {
	rt := route{kind: routeCards, label: "/og/*", class: classOG, readOnly: true, fallback: true}
	if path == ogDefaultPath {
		rt.label = ogDefaultPath
		return rt
	}
	seg := strings.Split(path, "/")
	if len(seg) != 4 || !strings.HasSuffix(seg[3], ".png") {
		return route{kind: routeHidden, label: "/og/*"}
	}
	name := strings.TrimSuffix(seg[3], ".png")
	switch {
	case seg[2] == "p" && isPasteID(name):
		rt.label = "/og/p/*.png"
	case seg[2] == "u" && isUsername(name):
		rt.label = "/og/u/*.png"
	default:
		return route{kind: routeHidden, label: "/og/*"}
	}
	return rt
}

var photoVariants = map[string]bool{"thumb": true, "medium": true, "display": true, "full": true}

func mediaRoute(path string) route {
	seg := strings.Split(path, "/")
	switch {
	case len(seg) == 4 && seg[1] == "i" && isBase64URL(seg[2], serveTagChars) && photoVariants[seg[3]]:
		return route{kind: routeCore, label: "/i/*/" + seg[3], class: classPhoto, readOnly: true, stripAuth: true, media: mediaImage,
			json: true, identity: true}
	case len(seg) == 3 && seg[1] == "e" && isBase64URL(seg[2], capChars):
		return route{kind: routeCore, label: "/e/*", class: classPhoto, readOnly: true, stripAuth: true, media: mediaCiphertext,
			json: true, identity: true}
	}
	return route{kind: routeHidden, label: "/" + seg[1] + "/*"}
}

func uploadRoute(path string) route {
	seg := strings.Split(path, "/")
	if len(seg) != 3 || !isUUID(seg[2]) {
		return route{kind: routeHidden, label: "/up/*"}
	}
	return route{kind: routeCore, label: "/up/*", class: classUpload, readOnly: true, put: true, chunk: true, bearer: true, json: true,
		identity: true}
}

func dmRoute(path string) route {
	rest := strings.TrimPrefix(path, "/j/dm/")
	seg := strings.Split(rest, "/")
	if len(seg) > maxDMSegments {
		return route{kind: routeHidden, label: "/j/dm/*"}
	}
	for _, s := range seg {
		if s == "" || len(s) > maxDMSegment || !isBase64URL(s, len(s)) {
			return route{kind: routeHidden, label: "/j/dm/*"}
		}
	}
	return route{kind: routeWeb, label: "/j/dm/*", class: classDM, put: true, del: true, upload: limitDM, json: true}
}

func isBase64URL(s string, n int) bool {
	if len(s) != n || n == 0 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && c != '_' && c != '-' {
			return false
		}
	}
	return true
}

var iconTypes = map[string]string{
	".svg":         "image/svg+xml",
	".ico":         "image/x-icon",
	".png":         "image/png",
	".webmanifest": "application/manifest+json",
}

var manifestThemes = map[string]bool{"classic": true, "green": true, "amber": true, "ice": true, "white": true}

func iconRoute(path string) (route, bool) {
	rt := route{kind: routeWeb, readOnly: true, icon: true}
	switch {
	case path == "/favicon.svg" || path == "/favicon.ico":
		rt.label = path
		return rt, true
	case strings.HasPrefix(path, "/icons/"):
		name, ok := strings.CutSuffix(strings.TrimPrefix(path, "/icons/"), ".png")
		if !ok || !isIconName(name) {
			return route{kind: routeHidden, label: "/icons/*"}, true
		}
		rt.label = "/icons/*"
		return rt, true
	case strings.HasPrefix(path, "/manifest/"):
		theme, ok := strings.CutSuffix(strings.TrimPrefix(path, "/manifest/"), ".webmanifest")
		if !ok || !manifestThemes[theme] {
			return route{kind: routeHidden, label: "/manifest/*"}, true
		}
		rt.label = "/manifest/*"
		return rt, true
	}
	return route{}, false
}

func isIconName(s string) bool {
	if s == "" || len(s) > 40 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && c != '-' {
			return false
		}
	}
	return true
}

func isUsername(s string) bool {
	if len(s) < 3 || len(s) > 24 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && c != '_' {
			return false
		}
	}
	return true
}

func v1Route(path string) route {
	rt := route{kind: routeCore, label: "/api/v1/*", api: true, class: classAPI}
	rest, ok := strings.CutPrefix(path, "/api/v1/pastes")
	switch {
	case !ok:
	case rest == "":
		rt.upload = limitAPIUpload
	case strings.HasPrefix(rest, "/"):
		id, tail, nested := strings.Cut(rest[1:], "/")
		switch {
		case !isPasteID(id):
		case !nested:
			rt.encoding = true
		case tail == "revisions":
			rt.upload = limitAPIUpload
		}
	}
	return rt
}

func rawRoute(path string) route {
	rt := route{kind: routeCore, label: "/raw/*", raw: true, class: classRaw, encoding: strings.HasPrefix(path, "/raw/")}
	if seg := strings.Split(path, "/"); len(seg) == 5 && seg[2] != "" && seg[3] == "rev" && seg[4] != "" {
		rt.label = "/raw/*/rev/*"
	}
	return rt
}

func webRoute(path string) route {
	rt := route{kind: routeWeb, label: "/*"}
	switch path {
	case "/new":
		rt.label, rt.upload = path, limitWebUpload
		return rt
	case "/stats", "/verify", "/trending":
		rt.label, rt.readOnly = path, true
		return rt
	case "/feed/recent.atom":
		return feedRoute(path)
	case "/build/integrity.json":
		rt.label, rt.readOnly, rt.manifest = path, true, true
		return rt
	case "/prefs/code":
		rt.label = path
		return rt
	}
	if strings.HasPrefix(path, "/build/assets/") {
		if strings.HasSuffix(path, siblingSuffix) {
			return route{kind: routeHidden, label: "/build/assets/*"}
		}
		rt.label, rt.readOnly, rt.asset = "/build/assets/*", true, true
		return rt
	}
	if icon, ok := iconRoute(path); ok {
		return icon
	}
	if strings.HasPrefix(path, "/j/dm/") {
		return dmRoute(path)
	}
	seg := strings.Split(path, "/")
	if page, ok := pageRoute(seg); ok {
		return page
	}
	switch {
	case len(seg) >= 4 && seg[1] == "archive" && seg[2] == "kind":
		return kindRoute(rt, "/archive/kind/*", seg[3:])
	case len(seg) >= 5 && seg[1] == "search" && isQuery(seg[2]) && seg[3] == "kind":
		return kindRoute(rt, "/search/*/kind/*", seg[4:])
	case len(seg) >= 5 && seg[1] == "p" && isPasteID(seg[2]) && seg[len(seg)-2] == "as":
		return viewRoute(rt, seg[3:])
	}
	if len(seg) != 4 || seg[2] == "" {
		return rt
	}
	switch head, id, tail := seg[1], seg[2], seg[3]; head {
	case "p":
		return pasteRoute(rt, id, tail)
	case "u":
		if tail == "feed.atom" {
			return feedRoute("/u/*/feed.atom")
		}
	case "c":
		if tail == "feed.atom" && isPasteID(id) {
			return feedRoute("/c/*/feed.atom")
		}
	}
	return rt
}

func feedRoute(label string) route {
	return route{kind: routeWeb, label: label, class: classFeed, readOnly: true}
}

func pasteRoute(rt route, id, tail string) route {
	if tail == "download" {
		rt.label, rt.download = "/p/*/download", true
		return rt
	}
	if !isPasteID(id) {
		return rt
	}
	switch tail {
	case "embed":
		rt.label, rt.class, rt.readOnly, rt.embed = "/p/*/embed", classEmbed, true, true
	case "qr", "qr.svg":
		rt.label, rt.class, rt.readOnly = "/p/*/"+tail, classQR, true
	case "edit":
		rt.label, rt.upload = "/p/*/edit", limitWebUpload
	}
	return rt
}

func kindRoute(rt route, label string, rest []string) route {
	if !kinds[rest[0]] {
		return rt
	}
	switch {
	case len(rest) == 1:
		rt.label, rt.readOnly = label, true
	case len(rest) == 3 && rest[1] == "after" && isCursor(rest[2]):
		rt.label, rt.readOnly = label+"/after/*", true
	}
	return rt
}

func viewRoute(rt route, rest []string) route {
	switch {
	case len(rest) == 2 && views[rest[1]]:
		rt.label, rt.readOnly = "/p/*/as/*", true
	case len(rest) == 4 && rest[0] == "rev" && isRevision(rest[1]) && views[rest[3]]:
		rt.label, rt.readOnly = "/p/*/rev/*/as/*", true
	}
	return rt
}

var (
	kinds = map[string]bool{"text": true, "code": true, "mixed": true, "data": true, "log": true, "diff": true, "markdown": true, "art": true}
	views = map[string]bool{"text": true, "code": true}
)

const (
	maxQueryRunes  = 300
	minCursorBytes = 16
	maxCursorBytes = 200
)

func isQuery(s string) bool {
	return s != "" && utf8.RuneCountInString(s) <= maxQueryRunes
}

func isRevision(s string) bool {
	switch len(s) {
	case 1:
		return s[0] >= '1' && s[0] <= '9'
	case 2:
		return s[0] >= '1' && s[0] <= '9' && s[1] >= '0' && s[1] <= '9'
	default:
		return s == "100"
	}
}

func isCursor(s string) bool {
	if len(s) < minCursorBytes || len(s) > maxCursorBytes {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && c != '_' && c != '-' {
			return false
		}
	}
	return true
}

func isPasteID(s string) bool {
	if len(s) != 12 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') {
			return false
		}
	}
	return true
}

func (rt route) methods() []string {
	if rt.api && rt.apiMethods != nil {
		return rt.apiMethods
	}
	switch {
	case rt.putOnly:
		return []string{http.MethodPut}
	case rt.writeOnly:
		return []string{http.MethodPost}
	}
	out := []string{http.MethodGet, http.MethodHead}
	if !rt.readOnly {
		out = append(out, http.MethodPost)
	}
	if rt.put {
		out = append(out, http.MethodPut)
	}
	if rt.api || rt.del {
		out = append(out, http.MethodDelete)
	}
	return out
}

func (rt route) allows(method string) bool {
	return slices.Contains(rt.methods(), method)
}

func (rt route) allowHeader() string {
	return strings.Join(rt.methods(), ", ")
}

func writes(method string) bool {
	return method == http.MethodPost || method == http.MethodPut || method == http.MethodPatch || method == http.MethodDelete
}

func (rt route) bodyLimit(method string) int64 {
	switch {
	case rt.chunk && method == http.MethodPut:
		return limitChunk
	case writes(method) && rt.upload > 0:
		return rt.upload
	}
	return limitDefault
}

func (rt route) budget(method string) time.Duration {
	if rt.chunk && method == http.MethodPut || writes(method) && rt.upload > limitDefault && rt.class != classDM {
		return createBudget
	}
	return defaultBudget
}

func (rt route) passesEncoding(method string) bool {
	return rt.encoding && (method == http.MethodGet || method == http.MethodHead)
}

func (rt route) classes(method string) []ratelimit.Class {
	switch {
	case rt.kind == routeTg:
		return []ratelimit.Class{classAll, classTg}
	case rt.kind == routeCards:
		return []ratelimit.Class{classAll, classOG}
	case rt.media != mediaNone:
		return []ratelimit.Class{classPhoto}
	case rt.chunk, rt.class == classDM:
		return []ratelimit.Class{classAll, rt.class}
	case writes(method):
		return []ratelimit.Class{classAll, classWrite}
	case rt.class.Name != "":
		return []ratelimit.Class{classAll, rt.class}
	default:
		return []ratelimit.Class{classAll}
	}
}
