package httpapi

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"math"
	"mime"
	"net"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/clock"
	"doxland/pay/internal/config"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/jsonx"
	"doxland/pay/internal/metrics"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/sign"
	"doxland/pay/internal/watcher"
)

const (
	bodyCap        = 64 << 10
	queryCap       = 2 << 10
	maxInflight    = 64
	requestTimeout = 10 * time.Second
	skew           = 60 * time.Second
	nonceTTL       = 300 * time.Second
)

type Principal struct {
	Caller string
	KeyID  string
	Kind   string
	UserID string
	Role   string
	Name   string
}

func (p Principal) Admin() bool { return p.Kind == "user" && p.Role == "admin" }

type Server struct {
	Cfg        *config.Config
	Svc        *payments.Service
	Pool       *pgxpool.Pool
	Clock      clock.Clock
	Log        *slog.Logger
	Metrics    *metrics.Registry
	Invariants *invariants.Runner
	Watchers   map[string]*watcher.Watcher
	sem        chan struct{}
	routes     []route
	limiter    *limiter
	once       sync.Once
}

type request struct {
	r      *http.Request
	p      Principal
	params map[string]string
	query  map[string]string
	body   []byte
}

type handler func(ctx context.Context, q *request) (int, any, error)

type route struct {
	method  string
	parts   []string
	name    string
	allow   func(Principal) bool
	handler handler
}

var (
	keyIDRe    = regexp.MustCompile(`^(web|tgbot)-[0-9]{1,4}$`)
	tsRe       = regexp.MustCompile(`^[1-9][0-9]{9}$`)
	sigRe      = regexp.MustCompile(`^[0-9a-f]{64}$`)
	userActor  = regexp.MustCompile(`^user:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}):(user|moderator|admin)$`)
	usernameRe = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	fieldRe    = regexp.MustCompile(`^[a-z][a-z0-9_]{0,31}$`)
	cursorRe   = regexp.MustCompile(`^[A-Za-z0-9_-]{16,200}$`)
	requestRe  = regexp.MustCompile(`^[A-Za-z0-9-]{8,64}$`)
)

type apiError struct {
	status     int
	code       string
	message    string
	fields     map[string][]string
	retryAfter int
	reason     string
}

func (e *apiError) Error() string { return e.code }

var messages = map[string]string{
	"unauthorized":           "Request signature is invalid.",
	"forbidden":              "The actor may not use this route.",
	"not_found":              "Not found.",
	"bad_request":            "The request is malformed.",
	"invalid_json":           "The request body is not valid JSON.",
	"invalid_cursor":         "The cursor is invalid.",
	"validation_failed":      "The request is invalid.",
	"payload_too_large":      "The request body is too large.",
	"unsupported_media_type": "The request body must be JSON.",
	"method_not_allowed":     "Method not allowed.",
	"overloaded":             "The service is overloaded.",
	"service_unavailable":    "A dependency is unavailable.",
	"timeout":                "The request timed out.",
	"internal":               "Internal error.",
	"rate_limited":           "Too many requests.",
}

func errResp(status int, code string) *apiError { return &apiError{status: status, code: code} }

func (s *Server) init() {
	s.once.Do(func() {
		s.sem = make(chan struct{}, maxInflight)
		s.limiter = newLimiter(1200, time.Hour)
		s.routes = s.table()
	})
}

func (s *Server) Handler() http.Handler {
	s.init()
	return http.HandlerFunc(s.serve)
}

type recorder struct {
	status int
	route  string
}

func (s *Server) serve(w http.ResponseWriter, r *http.Request) {
	start := time.Now()
	rec := &recorder{route: "-"}
	defer func() {
		s.Metrics.Inc("doxland_pay_http_requests_total", rec.route, strconv.Itoa(rec.status))
		s.Metrics.Observe("doxland_pay_http_request_duration_seconds", time.Since(start).Seconds(), rec.route)
		s.Log.Info("request", "request_id", requestID(r), "method", r.Method, "route", rec.route, "status", rec.status,
			"duration_ms", time.Since(start).Milliseconds())
	}()
	select {
	case s.sem <- struct{}{}:
		defer func() { <-s.sem }()
	default:
		s.writeError(w, rec, errResp(http.StatusServiceUnavailable, "overloaded"))
		return
	}
	ctx, cancel, err := s.deadline(r)
	if err != nil {
		s.writeError(w, rec, err)
		return
	}
	defer cancel()
	status, body, err := s.dispatch(ctx, r, rec)
	if err != nil {
		s.writeError(w, rec, err)
		return
	}
	rec.status = status
	w.Header().Set("Cache-Control", "no-store")
	if status == http.StatusNoContent {
		w.WriteHeader(status)
		return
	}
	data, merr := json.Marshal(body)
	if merr != nil {
		s.writeError(w, rec, errResp(http.StatusInternalServerError, "internal"))
		return
	}
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_, _ = w.Write(data)
}

func requestID(r *http.Request) string {
	v := r.Header.Values("X-Request-Id")
	if len(v) == 1 && requestRe.MatchString(v[0]) {
		return v[0]
	}
	return "-"
}

func (s *Server) deadline(r *http.Request) (context.Context, context.CancelFunc, error) {
	limit := requestTimeout
	if v := r.Header.Values("X-Doxland-Deadline"); len(v) == 1 {
		if ms, err := strconv.ParseInt(v[0], 10, 64); err == nil && ms > 0 {
			remaining := time.Until(time.UnixMilli(ms))
			if remaining <= 0 {
				return nil, nil, errResp(http.StatusGatewayTimeout, "timeout")
			}
			limit = min(max(remaining, 50*time.Millisecond), requestTimeout)
		}
	}
	ctx, cancel := context.WithTimeout(r.Context(), limit)
	return ctx, cancel, nil
}

func (s *Server) unauthorized(reason string) error {
	s.Metrics.Inc("doxland_pay_hmac_failures_total", reason)
	s.Log.Warn("hmac_failure", "reason", reason)
	return errResp(http.StatusUnauthorized, "unauthorized")
}

func header(r *http.Request, name string) (string, bool) {
	v := r.Header.Values(name)
	if len(v) != 1 {
		return "", false
	}
	return v[0], true
}

func (s *Server) dispatch(ctx context.Context, r *http.Request, rec *recorder) (int, any, error) {
	path := r.URL.EscapedPath()
	if !strings.HasPrefix(path, "/internal/v1/") {
		return 0, nil, errResp(http.StatusNotFound, "not_found")
	}
	if len(r.URL.RawQuery) > queryCap {
		return 0, nil, errResp(http.StatusBadRequest, "bad_request")
	}
	rt, params, methodOK := s.match(r.Method, path)
	if rt == nil {
		if methodOK {
			return 0, nil, errResp(http.StatusMethodNotAllowed, "method_not_allowed")
		}
		return 0, nil, errResp(http.StatusNotFound, "not_found")
	}
	rec.route = rt.name
	if r.ContentLength > bodyCap {
		return 0, nil, errResp(http.StatusRequestEntityTooLarge, "payload_too_large")
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, bodyCap+1))
	if err != nil {
		return 0, nil, errResp(http.StatusBadRequest, "bad_request")
	}
	if len(body) > bodyCap {
		return 0, nil, errResp(http.StatusRequestEntityTooLarge, "payload_too_large")
	}
	p, err := s.authenticate(ctx, r, path, body)
	if err != nil {
		return 0, nil, err
	}
	if !rt.allow(p) {
		return 0, nil, errResp(http.StatusForbidden, "forbidden")
	}
	if (r.Method == http.MethodGet || r.Method == http.MethodHead) && len(body) > 0 {
		return 0, nil, errResp(http.StatusBadRequest, "bad_request")
	}
	if len(body) > 0 {
		mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
		if err != nil || mt != "application/json" {
			return 0, nil, errResp(http.StatusUnsupportedMediaType, "unsupported_media_type")
		}
	}
	query, _, err := sign.ParseQuery(r.URL.RawQuery)
	if err != nil {
		return 0, nil, errResp(http.StatusBadRequest, "bad_request")
	}
	status, out, err := rt.handler(ctx, &request{r: r, p: p, params: params, query: query, body: body})
	if err != nil {
		return 0, nil, s.translate(ctx, err)
	}
	return status, out, nil
}

func (s *Server) translate(ctx context.Context, err error) error {
	var ae *apiError
	if errors.As(err, &ae) {
		return ae
	}
	var pe *payments.Error
	if errors.As(err, &pe) {
		return &apiError{status: pe.Status, code: pe.Code, fields: pe.Fields, retryAfter: pe.RetryAfter, reason: pe.Reason}
	}
	if ctx.Err() != nil || errors.Is(err, context.DeadlineExceeded) {
		return errResp(http.StatusGatewayTimeout, "timeout")
	}
	switch db.Code(err) {
	case "57014", "55P03":
		return errResp(http.StatusServiceUnavailable, "overloaded")
	case "":
		var ne net.Error
		if errors.As(err, &ne) {
			return &apiError{status: http.StatusServiceUnavailable, code: "service_unavailable", retryAfter: 5}
		}
	}
	s.Log.Error("internal_error", "kind", errKind(err))
	return errResp(http.StatusInternalServerError, "internal")
}

func errKind(err error) string {
	if c := db.Code(err); c != "" {
		return "db_" + c
	}
	return "other"
}

func (s *Server) authenticate(ctx context.Context, r *http.Request, path string, body []byte) (Principal, error) {
	var vals [7]string
	for i, h := range []string{"X-Doxland-Key-Id", "X-Doxland-Timestamp", "X-Doxland-Nonce", "X-Doxland-Actor",
		"X-Doxland-Actor-Name", "X-Doxland-Client-Ip", "X-Doxland-Signature"} {
		v, ok := header(r, h)
		if !ok {
			return Principal{}, s.unauthorized("headers")
		}
		vals[i] = v
	}
	keyID, ts, nonce, actor, actorName, clientIP, sig := vals[0], vals[1], vals[2], vals[3], vals[4], vals[5], vals[6]
	if !keyIDRe.MatchString(keyID) || !tsRe.MatchString(ts) || !ids.IsNonce(nonce) || !sigRe.MatchString(sig) {
		return Principal{}, s.unauthorized("headers")
	}
	if sign.CheckPath(path) != nil {
		return Principal{}, s.unauthorized("path")
	}
	key, ok := s.Cfg.VerifyKeys[keyID]
	if !ok {
		return Principal{}, s.unauthorized("unknown_key")
	}
	t, _ := strconv.ParseInt(ts, 10, 64)
	if d := time.Since(time.Unix(t, 0)); d > skew || d < -skew {
		return Principal{}, s.unauthorized("skew")
	}
	canonical, err := sign.Canonical(sign.Request{Prefix: sign.PrefixPay, Method: r.Method, Path: path, RawQuery: r.URL.RawQuery,
		Timestamp: ts, Nonce: nonce, KeyID: keyID, Actor: actor, ActorName: actorName, ClientIP: clientIP, Body: body})
	if errors.Is(err, sign.ErrDuplicateQuery) {
		return Principal{}, errResp(http.StatusBadRequest, "bad_request")
	}
	if err != nil {
		return Principal{}, s.unauthorized("query")
	}
	if !sign.Verify(key, canonical, sig) {
		return Principal{}, s.unauthorized("signature")
	}
	p := Principal{Caller: keyID[:strings.IndexByte(keyID, '-')], KeyID: keyID}
	switch {
	case p.Caller == "web" && actor == "anon" && actorName == "-":
		p.Kind = "anon"
	case p.Caller == "web" && userActor.MatchString(actor) && usernameRe.MatchString(actorName):
		m := userActor.FindStringSubmatch(actor)
		p.Kind, p.UserID, p.Role, p.Name = "user", m[1], m[2], actorName
	case p.Caller == "tgbot" && actor == "service:tgbot" && actorName == "-":
		p.Kind = "service"
	default:
		return Principal{}, s.unauthorized("actor")
	}
	if clientIP != "-" {
		return Principal{}, s.unauthorized("actor")
	}
	_, err = s.Pool.Exec(ctx, `INSERT INTO nonces (key_id, nonce, expires_at) VALUES ($1, $2, $3)`, keyID, nonce,
		s.Clock.Now().Add(nonceTTL))
	if db.IsUnique(err) {
		return Principal{}, s.unauthorized("replay")
	}
	if err != nil {
		return Principal{}, &apiError{status: http.StatusServiceUnavailable, code: "service_unavailable", retryAfter: 5}
	}
	return p, nil
}

func (s *Server) match(method, path string) (*route, map[string]string, bool) {
	parts := strings.Split(strings.TrimPrefix(path, "/internal/v1/"), "/")
	pathMatched := false
	for i := range s.routes {
		rt := &s.routes[i]
		if len(rt.parts) != len(parts) {
			continue
		}
		params := map[string]string{}
		ok := true
		for j, seg := range rt.parts {
			if strings.HasPrefix(seg, "{") {
				if !validParam(seg, parts[j]) {
					ok = false
					break
				}
				params[strings.Trim(seg, "{}")] = parts[j]
				continue
			}
			if seg != parts[j] {
				ok = false
				break
			}
		}
		if !ok {
			continue
		}
		pathMatched = true
		if rt.method == method {
			return rt, params, true
		}
	}
	return nil, nil, pathMatched
}

func validParam(kind, v string) bool {
	switch kind {
	case "{ref}":
		return ids.IsRef(v)
	case "{uuid}":
		return ids.IsUUID(v)
	case "{id}":
		n, err := strconv.ParseInt(v, 10, 64)
		return err == nil && n > 0 && strconv.FormatInt(n, 10) == v
	case "{network}":
		return registry.IsNetwork(v)
	}
	return false
}

func (s *Server) writeError(w http.ResponseWriter, rec *recorder, err error) {
	var ae *apiError
	if !errors.As(err, &ae) {
		ae = errResp(http.StatusInternalServerError, "internal")
	}
	rec.status = ae.status
	msg := ae.message
	if msg == "" {
		msg = messages[ae.code]
	}
	if msg == "" {
		msg = "The request was refused."
	}
	body := map[string]any{"code": ae.code, "message": msg}
	if len(ae.fields) > 0 {
		body["fields"] = ae.fields
	}
	if ae.reason != "" {
		body["reason"] = ae.reason
	}
	if ae.status == http.StatusServiceUnavailable && ae.retryAfter == 0 && ae.code == "service_unavailable" {
		ae.retryAfter = 5
	}
	if ae.retryAfter > 0 {
		body["retry_after"] = ae.retryAfter
		w.Header().Set("Retry-After", strconv.Itoa(ae.retryAfter))
	}
	data, _ := json.Marshal(map[string]any{"error": body})
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(ae.status)
	_, _ = w.Write(data)
}

type object struct {
	m      map[string]json.RawMessage
	fields map[string][]string
}

func parseObject(body []byte, keys ...string) (*object, error) {
	if len(bytes.TrimSpace(body)) == 0 {
		body = []byte("{}")
	}
	m, err := jsonx.Object(body, jsonx.Request)
	if errors.Is(err, jsonx.ErrDuplicate) {
		return nil, errResp(http.StatusBadRequest, "invalid_json")
	}
	if err != nil {
		return nil, errResp(http.StatusBadRequest, "invalid_json")
	}
	o := &object{m: m, fields: map[string][]string{}}
	allowed := map[string]bool{}
	for _, k := range keys {
		allowed[k] = true
		if _, ok := m[k]; !ok {
			o.fail(k, "required")
		}
	}
	for k := range m {
		if !allowed[k] {
			name := k
			if !fieldRe.MatchString(name) {
				name = "unknown"
			}
			o.fail(name, "unknown_member")
		}
	}
	if len(o.fields) > 0 {
		return nil, o.err()
	}
	return o, nil
}

func (o *object) fail(field, code string) {
	for _, c := range o.fields[field] {
		if c == code {
			return
		}
	}
	o.fields[field] = append(o.fields[field], code)
}

func (o *object) err() error {
	if len(o.fields) == 0 {
		return nil
	}
	return &apiError{status: http.StatusUnprocessableEntity, code: "validation_failed", fields: o.fields}
}

func (o *object) nullable(k string) bool { return jsonx.IsNull(o.m[k]) }

func (o *object) str(k string) string {
	var s string
	if err := json.Unmarshal(o.m[k], &s); err != nil {
		o.fail(k, "invalid")
		return ""
	}
	return s
}

func (o *object) optStr(k string) *string {
	if o.nullable(k) {
		return nil
	}
	s := o.str(k)
	return &s
}

func (o *object) boolean(k string) bool {
	var b bool
	if err := json.Unmarshal(o.m[k], &b); err != nil {
		o.fail(k, "invalid")
	}
	return b
}

func (o *object) integer(k string, lo, hi int64) int64 {
	raw := strings.TrimSpace(string(o.m[k]))
	v, err := strconv.ParseInt(raw, 10, 64)
	if err != nil || strconv.FormatInt(v, 10) != raw || v < lo || v > hi {
		o.fail(k, "invalid")
		return 0
	}
	return v
}

func (o *object) optInteger(k string, lo, hi int64) *int64 {
	if o.nullable(k) {
		return nil
	}
	v := o.integer(k, lo, hi)
	return &v
}

func (o *object) oneOf(k string, values ...string) string {
	s := o.str(k)
	for _, v := range values {
		if s == v {
			return s
		}
	}
	o.fail(k, "invalid")
	return ""
}

func (o *object) uuid(k string) string {
	s := o.str(k)
	if !ids.IsUUID(s) {
		o.fail(k, "invalid")
	}
	return s
}

var bidi = []rune{'؜', '‎', '‏', '‪', '‫', '‬', '‭', '‮', '⁦', '⁧', '⁨', '⁩'}

func (o *object) reason(k string) string {
	s := strings.TrimSpace(o.str(k))
	if _, bad := o.fields[k]; bad {
		return ""
	}
	switch {
	case strings.ContainsRune(s, 0):
		o.fail(k, "contains_nul")
	case !utf8.ValidString(s):
		o.fail(k, "invalid")
	case s == "":
		o.fail(k, "required")
	case utf8.RuneCountInString(s) > 500:
		o.fail(k, "too_long")
	default:
		for _, r := range s {
			if (r < 0x20 && r != '\t' && r != '\n' && r != '\r') || r == 0x7f || (r >= 0x80 && r <= 0x9f) || containsRune(bidi, r) {
				o.fail(k, "invalid")
				break
			}
		}
	}
	return s
}

func containsRune(list []rune, r rune) bool {
	for _, x := range list {
		if x == r {
			return true
		}
	}
	return false
}

func (q *request) limit() (int, error) {
	v, ok := q.query["limit"]
	if !ok {
		return 50, nil
	}
	n, err := strconv.Atoi(v)
	if err != nil || strconv.Itoa(n) != v || n < 1 || n > 100 {
		return 0, &apiError{status: http.StatusBadRequest, code: "bad_request"}
	}
	return n, nil
}

func (q *request) after() (*string, error) {
	v, ok := q.query["after"]
	if !ok || v == "" {
		return nil, nil
	}
	if !cursorRe.MatchString(v) {
		return nil, errResp(http.StatusBadRequest, "invalid_cursor")
	}
	return &v, nil
}

func (q *request) filter(name string, values ...string) (*string, error) {
	v, ok := q.query[name]
	if !ok || v == "" {
		return nil, nil
	}
	for _, x := range values {
		if v == x {
			return &v, nil
		}
	}
	return nil, errResp(http.StatusBadRequest, "bad_request")
}

func (q *request) only(names ...string) error {
	for k := range q.query {
		found := false
		for _, n := range names {
			if k == n {
				found = true
			}
		}
		if !found {
			return errResp(http.StatusBadRequest, "bad_request")
		}
	}
	return nil
}

type limiter struct {
	mu     sync.Mutex
	rate   float64
	burst  float64
	window time.Duration
	state  map[string]bucket
}

type bucket struct {
	tokens float64
	at     time.Time
}

func newLimiter(n int, window time.Duration) *limiter {
	return &limiter{rate: float64(n) / window.Seconds(), burst: float64(n), window: window, state: map[string]bucket{}}
}

func (l *limiter) allow(key string, now time.Time) (bool, int) {
	l.mu.Lock()
	defer l.mu.Unlock()
	b, ok := l.state[key]
	if !ok {
		b = bucket{tokens: l.burst, at: now}
	}
	b.tokens = math.Min(l.burst, b.tokens+now.Sub(b.at).Seconds()*l.rate)
	b.at = now
	if b.tokens < 1 {
		l.state[key] = b
		return false, int(math.Ceil((1 - b.tokens) / l.rate))
	}
	b.tokens--
	l.state[key] = b
	if len(l.state) > 100000 {
		for k, v := range l.state {
			if now.Sub(v.at) > l.window {
				delete(l.state, k)
			}
		}
	}
	return true, 0
}

func MetricsHandler(reg *metrics.Registry, ready func(context.Context) error) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /metrics", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/plain; version=0.0.4")
		_, _ = reg.WriteTo(w)
	})
	mux.HandleFunc("GET /healthz", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"status":"ok"}`))
	})
	mux.HandleFunc("GET /readyz", func(w http.ResponseWriter, r *http.Request) {
		ctx, cancel := context.WithTimeout(r.Context(), 2*time.Second)
		defer cancel()
		w.Header().Set("Content-Type", "application/json")
		if err := ready(ctx); err != nil {
			w.WriteHeader(http.StatusServiceUnavailable)
			_, _ = w.Write([]byte(`{"status":"unavailable"}`))
			return
		}
		_, _ = w.Write([]byte(`{"status":"ready"}`))
	})
	return mux
}
