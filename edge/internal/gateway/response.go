package gateway

import (
	"errors"
	"net/http"
	"strings"
)

const (
	immutableCache  = "public, max-age=31536000, immutable"
	maxPolicyBytes  = 4096
	maxPolicyTokens = 64
)

var assetTypes = map[string]string{
	".js":    "text/javascript; charset=utf-8",
	".mjs":   "text/javascript; charset=utf-8",
	".css":   "text/css; charset=utf-8",
	".wasm":  "application/wasm",
	".json":  "application/json",
	".woff2": "font/woff2",
}

var embedPolicy = map[string]string{
	"default-src": "'none'",
	"script-src":  "'none'",
	"object-src":  "'none'",
	"base-uri":    "'none'",
	"form-action": "'none'",
}

func extension(path string) string {
	slash := strings.LastIndexByte(path, '/')
	dot := strings.LastIndexByte(path, '.')
	if dot <= slash+1 {
		return ""
	}
	return strings.ToLower(path[dot:])
}

const siblingSuffix = ".br"

var errNoSibling = errors.New("no precompressed sibling")

var precompressedTypes = map[string]bool{".js": true, ".css": true, ".wasm": true}

func precompressible(r *http.Request, rt route, coding string) bool {
	return rt.asset && coding == codingBr && (r.Method == http.MethodGet || r.Method == http.MethodHead) &&
		precompressedTypes[extension(r.URL.Path)] && len(r.Header.Values("Range")) == 0 && len(r.Header.Values("If-Range")) == 0
}

func siblingHeaders(h http.Header, status int) error {
	switch status {
	case http.StatusOK:
		h.Set("Content-Encoding", codingBr)
		h.Del("Accept-Ranges")
	case http.StatusNotModified:
	default:
		return errNoSibling
	}
	addVary(h, "Accept-Encoding")
	return nil
}

func assetHeaders(h http.Header, status int, path string) {
	switch status {
	case http.StatusOK, http.StatusPartialContent:
		h.Set("Cache-Control", immutableCache)
		if ct, ok := assetTypes[extension(path)]; ok {
			h.Set("Content-Type", ct)
		}
	case http.StatusNotModified:
		h.Set("Cache-Control", immutableCache)
	default:
		h.Set("Cache-Control", "no-store")
	}
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Cross-Origin-Resource-Policy", "same-origin")
}

func manifestHeaders(h http.Header, status int) {
	if status == http.StatusOK || status == http.StatusNotModified {
		h.Set("Cache-Control", "no-cache")
		return
	}
	h.Set("Cache-Control", "no-store")
}

func cacheDirectives(values []string) map[string]bool {
	out := map[string]bool{}
	for _, v := range values {
		for item := range strings.SplitSeq(v, ",") {
			name, _, _ := strings.Cut(strings.TrimSpace(item), "=")
			if name = strings.ToLower(strings.TrimSpace(name)); name != "" {
				out[name] = true
			}
		}
	}
	return out
}

func forbidTransform(h http.Header) {
	values := h.Values("Cache-Control")
	if cacheDirectives(values)["no-transform"] {
		return
	}
	h.Set("Cache-Control", strings.Join(append(values, "no-transform"), ", "))
}

func guardSharedCache(h http.Header) bool {
	if len(h.Values("Set-Cookie")) == 0 {
		return false
	}
	d := cacheDirectives(h.Values("Cache-Control"))
	if d["no-store"] || (d["private"] && !d["s-maxage"] && !d["public"]) {
		return false
	}
	h.Set("Cache-Control", "no-store, private")
	return true
}

func parsePolicy(raw string) (map[string][]string, bool) {
	if len(raw) > maxPolicyBytes {
		return nil, false
	}
	out := map[string][]string{}
	for item := range strings.SplitSeq(raw, ";") {
		fields := strings.Fields(item)
		if len(fields) == 0 {
			continue
		}
		if len(fields) > maxPolicyTokens {
			return nil, false
		}
		name := strings.ToLower(fields[0])
		if _, dup := out[name]; dup {
			return nil, false
		}
		out[name] = fields[1:]
	}
	return out, true
}

func embeddable(h http.Header) bool {
	if len(h.Values("Set-Cookie")) > 0 {
		return false
	}
	values := h.Values("Content-Security-Policy")
	if len(values) != 1 {
		return false
	}
	policy, ok := parsePolicy(values[0])
	if !ok {
		return false
	}
	if _, ok := policy["frame-ancestors"]; !ok {
		return false
	}
	for name, want := range embedPolicy {
		got := policy[name]
		if len(got) != 1 || got[0] != want {
			return false
		}
	}
	return true
}
