package gateway

import (
	"net/http"
	"net/url"
	"strings"
	"unicode/utf8"
)

const (
	maxURLBytes    = 4096
	maxHeaderCount = 100
	maxHeaderBytes = 16384
)

const (
	reasonTarget      = "target"
	reasonPath        = "path"
	reasonQuery       = "query"
	reasonHeaders     = "headers"
	reasonFraming     = "framing"
	reasonMethod      = "method"
	reasonBody        = "body_too_large"
	reasonConns       = "connections"
	reasonPeer        = "peer"
	reasonBodyRead    = "body_read"
	reasonBearer      = "bearer"
	reasonRange       = "content_range"
	reasonStreams     = "streams"
	reasonOnionClient = "onion_client"
)

func validateRequest(r *http.Request) (string, string) {
	uri := r.RequestURI
	if uri == "" || uri[0] != '/' || len(uri) > maxURLBytes {
		return "", reasonTarget
	}
	for i := 0; i < len(uri); i++ {
		if c := uri[i]; c < 0x21 || c > 0x7e || c == '#' {
			return "", reasonTarget
		}
	}
	rawPath, rawQuery, hasQuery := strings.Cut(uri, "?")
	if !validEscapes(rawPath) || !validEscapes(rawQuery) {
		return "", reasonTarget
	}
	lower := strings.ToLower(rawPath)
	if strings.Contains(lower, "%2f") || strings.Contains(lower, "%5c") || strings.Contains(lower, "%00") {
		return "", reasonPath
	}
	path, ok := percentDecode(rawPath)
	if !ok || !validDecodedPath(path) || path != r.URL.Path {
		return "", reasonPath
	}
	if hasQuery {
		if _, err := url.ParseQuery(rawQuery); err != nil || r.URL.RawQuery != rawQuery {
			return "", reasonQuery
		}
	}
	if !headersWithinLimits(r) {
		return "", reasonHeaders
	}
	if te := r.TransferEncoding; len(te) > 1 || (len(te) == 1 && te[0] != "chunked") {
		return "", reasonFraming
	}
	return path, ""
}

func validEscapes(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] != '%' {
			continue
		}
		if i+2 >= len(s) || !isHex(s[i+1]) || !isHex(s[i+2]) {
			return false
		}
		i += 2
	}
	return true
}

func isHex(c byte) bool {
	return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
}

func unhex(c byte) byte {
	switch {
	case c >= '0' && c <= '9':
		return c - '0'
	case c >= 'a' && c <= 'f':
		return c - 'a' + 10
	default:
		return c - 'A' + 10
	}
}

func percentDecode(s string) (string, bool) {
	if !strings.Contains(s, "%") {
		return s, true
	}
	var b strings.Builder
	b.Grow(len(s))
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c != '%' {
			b.WriteByte(c)
			continue
		}
		if i+2 >= len(s) || !isHex(s[i+1]) || !isHex(s[i+2]) {
			return "", false
		}
		b.WriteByte(unhex(s[i+1])<<4 | unhex(s[i+2]))
		i += 2
	}
	return b.String(), true
}

func validDecodedPath(p string) bool {
	if p == "" || p[0] != '/' || !utf8.ValidString(p) {
		return false
	}
	if strings.Contains(p, "//") || strings.ContainsRune(p, '\\') {
		return false
	}
	for _, r := range p {
		if r < 0x20 || (r >= 0x7f && r <= 0x9f) {
			return false
		}
	}
	for seg := range strings.SplitSeq(p[1:], "/") {
		if seg == "." || seg == ".." {
			return false
		}
	}
	return true
}

func headersWithinLimits(r *http.Request) bool {
	count := 1
	size := len("Host: \r\n") + len(r.Host)
	for k, vs := range r.Header {
		for _, v := range vs {
			count++
			size += len(k) + len(": \r\n") + len(v)
		}
	}
	return count <= maxHeaderCount && size <= maxHeaderBytes
}

func methodLabel(m string) string {
	switch m {
	case http.MethodGet, http.MethodHead, http.MethodPost, http.MethodPut, http.MethodPatch, http.MethodDelete:
		return m
	default:
		return "OTHER"
	}
}
