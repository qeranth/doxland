package gateway

import (
	"crypto/rand"
	"encoding/hex"
	"mime"
	"net/http"
	"strings"
)

type upstreamKind int

const (
	upstreamWeb upstreamKind = iota
	upstreamCore
	upstreamTg
	upstreamCards
)

func (k upstreamKind) label() string {
	switch k {
	case upstreamCore:
		return "core"
	case upstreamTg:
		return "tg"
	case upstreamCards:
		return "cards"
	default:
		return "web"
	}
}

var strippedRequestHeaders = lowerSet(
	"Forwarded",
	"X-Real-Ip",
	"X-Client-Ip",
	"True-Client-Ip",
	"Cf-Connecting-Ip",
	"X-Original-Url",
	"X-Rewrite-Url",
	"X-Http-Method-Override",
	"X-Method-Override",
	"X-Http-Method",
	"Proxy",
	"Connection",
	"Keep-Alive",
	"Te",
	"Trailer",
	"Transfer-Encoding",
	"Upgrade",
	"Proxy-Connection",
	"Proxy-Authorization",
	"Proxy-Authenticate",
	"Accept-Encoding",
	"Expect",
	"X-Request-Id",
	"Traceparent",
	"Tracestate",
)

const deadlineHeader = "X-Doxland-Deadline"

var forwardingHeaders = lowerSet(
	"Forwarded",
	"X-Real-Ip",
	"X-Client-Ip",
	"True-Client-Ip",
	"Cf-Connecting-Ip",
)

var strippedResponseHeaders = lowerSet("Server", "X-Powered-By", "Host", onionLocationHeader)

func lowerSet(names ...string) map[string]bool {
	m := make(map[string]bool, len(names))
	for _, n := range names {
		m[strings.ToLower(n)] = true
	}
	return m
}

var baselineHeaders = [][2]string{
	{"X-Content-Type-Options", "nosniff"},
	{"Referrer-Policy", "no-referrer"},
	{"Cross-Origin-Opener-Policy", "same-origin"},
	{"Permissions-Policy", "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=(), browsing-topics=()"},
}

var framingHeaders = [][2]string{
	{"X-Frame-Options", "DENY"},
	{"Cross-Origin-Resource-Policy", "same-origin"},
}

const (
	hstsValue           = "max-age=63072000; includeSubDomains; preload"
	hstsHeader          = "Strict-Transport-Security"
	onionLocationHeader = "Onion-Location"
)

func connectionTokens(h http.Header) map[string]bool {
	out := map[string]bool{}
	for name, vs := range h {
		if !strings.EqualFold(name, "Connection") {
			continue
		}
		for _, v := range vs {
			for tok := range strings.SplitSeq(v, ",") {
				if tok = strings.TrimSpace(tok); tok != "" {
					out[strings.ToLower(tok)] = true
				}
			}
		}
	}
	return out
}

func sanitizeRequestHeaders(in, out http.Header, kind upstreamKind) {
	hop := connectionTokens(in)
	for tok := range connectionTokens(out) {
		hop[tok] = true
	}
	for name := range out {
		lower := strings.ToLower(name)
		switch {
		case hop[lower], strippedRequestHeaders[lower]:
		case strings.HasPrefix(lower, "x-forwarded-"), strings.HasPrefix(lower, "x-doxland-"):
		case kind != upstreamWeb && lower == "cookie":
		case kind != upstreamCore && lower == "authorization":
		default:
			continue
		}
		delete(out, name)
	}
}

const (
	navHeader         = "X-Doxland-Nav"
	navPurposeHeader  = "X-Doxland-Nav-Purpose"
	navPrefetchHeader = "X-Doxland-Nav-Prefetch"
	navMarker         = "1"
)

func single(h http.Header, name string) (string, bool) {
	vs := h.Values(name)
	if len(vs) != 1 {
		return "", false
	}
	return vs[0], true
}

func navPurpose(h http.Header) (string, bool) {
	if v, ok := single(h, navHeader); !ok || v != navMarker {
		return "", false
	}
	switch v, _ := single(h, navPurposeHeader); v {
	case "navigate", "prefetch":
		return v, true
	}
	return "", false
}

func forwardNavHeaders(in, out http.Header, kind upstreamKind) {
	if kind != upstreamWeb {
		return
	}
	if purpose, ok := navPurpose(in); ok {
		out.Set(navHeader, navMarker)
		out.Set(navPurposeHeader, purpose)
	}
}

var navResponseHeaders = map[string]string{
	strings.ToLower(navHeader):         navMarker,
	strings.ToLower(navPrefetchHeader): "refused",
}

func keepNavResponseHeader(h http.Header, name, lower string, kind upstreamKind) bool {
	want, known := navResponseHeaders[lower]
	if !known || kind != upstreamWeb {
		return false
	}
	vs := h[name]
	return len(vs) == 1 && vs[0] == want
}

func hasForwardingHeaders(h http.Header) bool {
	for name := range h {
		lower := strings.ToLower(name)
		if strings.HasPrefix(lower, "x-forwarded-") || forwardingHeaders[lower] {
			return true
		}
	}
	return false
}

func sanitizeResponseHeaders(h http.Header, kind upstreamKind) {
	for name := range h {
		lower := strings.ToLower(name)
		switch {
		case strings.HasPrefix(lower, "x-doxland-") && keepNavResponseHeader(h, name, lower, kind):
		case strippedResponseHeaders[lower] || strings.HasPrefix(lower, "x-doxland-") || strings.HasPrefix(lower, "access-control-") || (kind != upstreamWeb && lower == "set-cookie"):
			delete(h, name)
		}
	}
}

func addVary(h http.Header, token string) {
	for _, v := range h.Values("Vary") {
		for item := range strings.SplitSeq(v, ",") {
			item = strings.TrimSpace(item)
			if item == "*" || strings.EqualFold(item, token) {
				return
			}
		}
	}
	h.Add("Vary", token)
}

func addBaselineHeaders(h http.Header, hsts, framable bool) {
	setMissing(h, baselineHeaders)
	if !framable {
		setMissing(h, framingHeaders)
	}
	if hsts {
		if _, ok := h[hstsHeader]; !ok {
			h.Set(hstsHeader, hstsValue)
		}
	}
}

func addOriginHeaders(h http.Header, o *origin, framable bool) {
	if o.onion {
		h.Del(hstsHeader)
		h.Del(onionLocationHeader)
	}
	addBaselineHeaders(h, o.hsts, framable)
}

func advertisesOnion(st *requestState, status int, h http.Header) bool {
	if status != http.StatusOK || st.fragment || st.rt.embed || (st.method != http.MethodGet && st.method != http.MethodHead) {
		return false
	}
	mt, _, err := mime.ParseMediaType(h.Get("Content-Type"))
	return err == nil && mt == "text/html"
}

func setMissing(h http.Header, pairs [][2]string) {
	for _, kv := range pairs {
		if _, ok := h[kv[0]]; !ok {
			h.Set(kv[0], kv[1])
		}
	}
}

func validRequestID(s string) bool {
	if len(s) < 8 || len(s) > 64 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9') && c != '-' {
			return false
		}
	}
	return true
}

func newRequestID() string {
	b := make([]byte, 16)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func requestID(h http.Header, trustedPeer bool) string {
	if trustedPeer {
		if vs := h.Values("X-Request-Id"); len(vs) == 1 && validRequestID(vs[0]) {
			return vs[0]
		}
	}
	return newRequestID()
}
