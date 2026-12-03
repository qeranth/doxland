package gateway

import (
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"doxland/edge/internal/ratelimit"
)

type apiOwner int

const (
	apiOwnerCore apiOwner = iota
	apiOwnerWeb
)

const (
	apiPrefix          = "/api/v1"
	eventsPath         = "/api/v1/events"
	eventTokenPrefix   = "dxe_"
	maxEventStreams    = 8
	maxAPISegments     = 12
	maxAPISegmentBytes = 256
	productionSession  = "__Host-doxland_session"
	qaSession          = "doxland_session"
)

type apiOperation struct {
	method string
	id     string
	body   int64
	stream bool
}

type apiRoute struct {
	template string
	segments []string
	owner    apiOwner
	ops      []apiOperation
}

type apiIndex map[int][]*apiRoute

var (
	apiRoutes     = buildAPIIndex(apiRouteTable)
	classPolicies = map[string][2]int64{}
	classEvent    = newClass("events", 120, time.Minute, 30)
)

func newClass(name string, quota int64, window time.Duration, burst int64) ratelimit.Class {
	classPolicies[name] = [2]int64{quota, int64(window / time.Second)}
	return ratelimit.NewClass(name, quota, window, burst)
}

func buildAPIIndex(table []apiRoute) apiIndex {
	idx := apiIndex{}
	for i := range table {
		r := &table[i]
		idx[len(r.segments)] = append(idx[len(r.segments)], r)
	}
	return idx
}

func (idx apiIndex) match(path string) *apiRoute {
	rest, ok := strings.CutPrefix(path, apiPrefix+"/")
	if !ok || rest == "" {
		return nil
	}
	parts := strings.Split(rest, "/")
	if len(parts) > maxAPISegments {
		return nil
	}
	for _, p := range parts {
		if p == "" || len(p) > maxAPISegmentBytes {
			return nil
		}
	}
	var best *apiRoute
	var bestScore []bool
	for _, cand := range idx[len(parts)] {
		score := make([]bool, len(parts))
		matched := true
		for i, seg := range cand.segments {
			switch {
			case seg == "":
			case seg == parts[i]:
				score[i] = true
			default:
				matched = false
			}
			if !matched {
				break
			}
		}
		if matched && (best == nil || better(score, bestScore)) {
			best, bestScore = cand, score
		}
	}
	return best
}

func better(a, b []bool) bool {
	for i := range a {
		if a[i] != b[i] {
			return a[i]
		}
	}
	return false
}

func (r *apiRoute) methods() []string {
	out := make([]string, 0, len(r.ops)+1)
	for _, op := range r.ops {
		out = append(out, op.method)
		if op.method == http.MethodGet {
			out = append(out, http.MethodHead)
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
}

func (r *apiRoute) op(method string) (apiOperation, bool) {
	if method == http.MethodHead {
		method = http.MethodGet
	}
	for _, op := range r.ops {
		if op.method == method {
			return op, true
		}
	}
	return apiOperation{}, false
}

var apiMethods = []string{http.MethodDelete, http.MethodGet, http.MethodHead, http.MethodPatch, http.MethodPost, http.MethodPut}

func hasSessionCookie(h http.Header) bool {
	for _, line := range h.Values("Cookie") {
		for part := range strings.SplitSeq(line, ";") {
			name, _, _ := strings.Cut(strings.TrimSpace(part), "=")
			if name == productionSession || name == qaSession {
				return true
			}
		}
	}
	return false
}

func validEventToken(values []string) bool {
	if len(values) != 1 {
		return false
	}
	token, ok := strings.CutPrefix(values[0], "Bearer "+eventTokenPrefix)
	return ok && isBase64URL(token, bearerChars)
}

func (g *Gateway) routeAPI(r *http.Request, rt route, path string) route {
	matched := apiRoutes.match(path)
	if matched != nil {
		rt.label = matched.template
		rt.apiMethods = matched.methods()
		if op, ok := matched.op(r.Method); ok && op.body > 0 {
			rt.upload = op.body
		}
	} else {
		rt.apiMethods = apiMethods
	}
	switch {
	case path == eventsPath:
		rt.kind, rt.stream, rt.events, rt.class, rt.identity = routeCore, true, true, classEvent, true
		if !g.cfg.Events {
			rt.kind = routeAPIOff
		}
	case !g.cfg.APISession:
		rt.kind = routeCore
	case matched != nil && matched.owner == apiOwnerWeb:
		rt.kind = routeWeb
	case len(r.Header.Values("Authorization")) > 0:
		rt.kind = routeCore
	case hasSessionCookie(r.Header):
		rt.kind = routeWeb
	default:
		rt.kind = routeCore
	}
	return rt
}

func ratePolicy(class string) (string, bool) {
	p, ok := classPolicies[class]
	if !ok {
		return "", false
	}
	return `"` + class + `";q=` + strconv.FormatInt(p[0], 10) + ";w=" + strconv.FormatInt(p[1], 10), true
}

func rateLimitHeaders(h http.Header, d ratelimit.Decision, fallback ratelimit.Class) {
	class := d.Class
	if class == "" {
		class = fallback.Name
	}
	policy, ok := ratePolicy(class)
	if !ok {
		return
	}
	left, reset := d.Remaining, int64(0)
	if !d.Allowed {
		left, reset = 0, d.RetryAfterSeconds()
	} else if c := fallback; c.Name == class && left < c.Burst {
		reset = int64(((c.Burst-left)*c.Interval.Milliseconds() + 999) / 1000)
	}
	h.Set("RateLimit-Policy", policy)
	h.Set("RateLimit", `"`+class+`";r=`+strconv.FormatInt(max(left, 0), 10)+";t="+strconv.FormatInt(reset, 10))
}

func privateAPI(h http.Header) {
	values := h.Values("Cache-Control")
	if len(values) == 0 {
		h.Set("Cache-Control", "no-store")
		return
	}
	keep := []string{"private"}
	changed := false
	for _, v := range values {
		for d := range strings.SplitSeq(v, ",") {
			d = strings.TrimSpace(d)
			name, _, _ := strings.Cut(strings.ToLower(d), "=")
			switch name {
			case "public", "s-maxage", "proxy-revalidate":
				changed = true
			case "private", "":
			default:
				keep = append(keep, d)
			}
		}
	}
	if changed {
		h.Set("Cache-Control", strings.Join(keep, ", "))
	}
}
