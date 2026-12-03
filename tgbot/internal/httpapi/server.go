package httpapi

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"mime"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/jsonx"
	"doxland/tgbot/internal/metrics"
	"doxland/tgbot/internal/sign"
)

const (
	bodyCap         = 64 << 10
	requestTimeout  = 10 * time.Second
	maxInFlight     = 64
	maxSkew         = 60 * time.Second
	nonceTTL        = 300 * time.Second
	maxQuery        = 2048
	deadlineMinimum = 50 * time.Millisecond
)

var (
	keyIDPattern     = regexp.MustCompile(`^(web|tgbot|pay)-[0-9]{1,4}$`)
	timestampPattern = regexp.MustCompile(`^[1-9][0-9]{9}$`)
	noncePattern     = regexp.MustCompile(`^[A-Za-z0-9_-]{22}$`)
	signaturePattern = regexp.MustCompile(`^[0-9a-f]{64}$`)
	userActorPattern = regexp.MustCompile(`^user:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}):(user|moderator|admin)$`)
	usernamePattern  = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)
	uuidPattern      = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
)

type Caller int

const (
	CallerWeb Caller = iota
	CallerPay
)

type Principal struct {
	Caller   Caller
	KeyID    string
	UserID   string
	Role     string
	Username string
}

func (p Principal) Staff() bool {
	return p.Role == "moderator" || p.Role == "admin"
}

func (p Principal) Admin() bool {
	return p.Role == "admin"
}

type apiError struct {
	Status     int
	Code       string
	Message    string
	Fields     map[string][]string
	Reason     string
	RetryAfter int
}

func (e *apiError) Error() string {
	return e.Code
}

func fail(status int, code, message string) *apiError {
	return &apiError{Status: status, Code: code, Message: message}
}

var (
	errNotFound     = fail(404, "not_found", "The resource does not exist.")
	errForbidden    = fail(403, "forbidden", "The actor may not use this route.")
	errUnauthorized = fail(401, "unauthorized", "Request signature is invalid.")
	errBadRequest   = fail(400, "bad_request", "The request is invalid.")
	errInvalidJSON  = fail(400, "invalid_json", "The request body is not valid JSON.")
	errUnavailable  = &apiError{Status: 503, Code: "service_unavailable", Message: "A dependency is unavailable.", RetryAfter: 5}
	errOverloaded   = &apiError{Status: 503, Code: "overloaded", Message: "The service is overloaded.", RetryAfter: 1}
	errSealed       = &apiError{Status: 503, Code: "service_unavailable", Message: "The key service is sealed.", RetryAfter: 30}
	errInternal     = fail(500, "internal", "An internal error occurred.")
	errTimeout      = fail(504, "timeout", "The request took too long.")
)

func validation(fields map[string][]string) *apiError {
	return &apiError{Status: 422, Code: "validation_failed", Message: "The request is invalid.", Fields: fields}
}

type Request struct {
	*http.Request
	Principal Principal
	Body      []byte
	Params    []string
}

type handler func(ctx context.Context, r *Request) (int, any, error)

type access int

const (
	accessUser access = iota
	accessStaff
	accessAdmin
	accessPay
)

type route struct {
	method  string
	pattern *regexp.Regexp
	name    string
	access  access
	body    bool
	handle  handler
}

type Server struct {
	Pool    *db.Pool
	Keys    map[string][]byte
	Metrics *metrics.Registry
	Log     *slog.Logger
	Now     func() time.Time
	Ready   func() bool

	routes []route
	slots  chan struct{}
}

func (s *Server) add(method, pattern, name string, a access, body bool, h handler) {
	s.routes = append(s.routes, route{method: method, pattern: regexp.MustCompile("^/internal/v1" + pattern + "$"), name: name, access: a,
		body: body, handle: h})
}

func (s *Server) writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Cache-Control", "no-store")
	if status == http.StatusNoContent || v == nil {
		w.WriteHeader(status)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	body := jsonx.Marshal(v)
	w.Header().Set("Content-Length", strconv.Itoa(len(body)))
	w.WriteHeader(status)
	_, _ = w.Write(body)
}

func (s *Server) writeError(w http.ResponseWriter, e *apiError) {
	inner := map[string]any{"code": e.Code, "message": e.Message}
	if len(e.Fields) > 0 {
		inner["fields"] = e.Fields
	}
	if e.Reason != "" {
		inner["reason"] = e.Reason
	}
	if e.RetryAfter > 0 {
		inner["retry_after"] = e.RetryAfter
		w.Header().Set("Retry-After", strconv.Itoa(e.RetryAfter))
	}
	s.writeJSON(w, e.Status, map[string]any{"error": inner})
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	name := "not_found"
	status := s.serve(w, r, &name)
	s.Metrics.Inc("doxland_tg_http_requests_total", name, strconv.Itoa(status))
}

func (s *Server) hmacFailure(reason string) *apiError {
	s.Metrics.Inc("doxland_tg_hmac_failures_total", reason)
	s.Log.Info("hmac_failure", "code", "hmac_failure", "reason", reason)
	return errUnauthorized
}

func (s *Server) serve(w http.ResponseWriter, r *http.Request, name *string) int {
	select {
	case s.slots <- struct{}{}:
		defer func() { <-s.slots }()
	default:
		s.writeError(w, errOverloaded)
		return errOverloaded.Status
	}
	if !s.Ready() {
		s.writeError(w, errSealed)
		return errSealed.Status
	}
	status, err := s.dispatch(w, r, name)
	if err != nil {
		var e *apiError
		if !errors.As(err, &e) {
			if errors.Is(err, context.DeadlineExceeded) {
				e = errTimeout
			} else {
				s.Log.Error("request_failed", "code", "request_failed", "route", *name)
				e = errInternal
			}
		}
		s.writeError(w, e)
		return e.Status
	}
	return status
}

func (s *Server) match(r *http.Request) (*route, []string, bool) {
	pathMatched := false
	for i := range s.routes {
		rt := &s.routes[i]
		m := rt.pattern.FindStringSubmatch(r.URL.EscapedPath())
		if m == nil {
			continue
		}
		pathMatched = true
		if rt.method == r.Method {
			return rt, m[1:], true
		}
	}
	return nil, nil, pathMatched
}

func (s *Server) deadline(r *http.Request) (time.Time, error) {
	now := s.Now()
	limit := now.Add(requestTimeout)
	values := r.Header.Values(sign.HeaderDeadline)
	if len(values) != 1 {
		return limit, nil
	}
	ms, err := strconv.ParseInt(values[0], 10, 64)
	if err != nil || values[0] != strconv.FormatInt(ms, 10) {
		return limit, nil
	}
	d := time.UnixMilli(ms)
	if !d.After(now) {
		return time.Time{}, errTimeout
	}
	if d.Before(now.Add(deadlineMinimum)) {
		d = now.Add(deadlineMinimum)
	}
	if d.Before(limit) {
		return d, nil
	}
	return limit, nil
}

func (s *Server) dispatch(w http.ResponseWriter, r *http.Request, name *string) (int, error) {
	if !strings.HasPrefix(r.URL.EscapedPath(), "/internal/v1/") {
		return 0, errNotFound
	}
	if len(r.URL.RawQuery) > maxQuery {
		return 0, errBadRequest
	}
	rt, params, pathMatched := s.match(r)
	if rt == nil {
		if pathMatched {
			return 0, fail(405, "method_not_allowed", "The method is not allowed.")
		}
		return 0, errNotFound
	}
	*name = rt.name
	deadline, err := s.deadline(r)
	if err != nil {
		return 0, err
	}
	ctx, cancel := context.WithDeadline(r.Context(), deadline)
	defer cancel()
	if r.ContentLength > bodyCap {
		return 0, fail(413, "payload_too_large", "The request body is too large.")
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, bodyCap+1))
	if err != nil {
		return 0, errBadRequest
	}
	if len(body) > bodyCap {
		return 0, fail(413, "payload_too_large", "The request body is too large.")
	}
	if (r.Method == http.MethodGet || r.Method == http.MethodHead || r.Method == http.MethodDelete) && len(body) > 0 {
		return 0, errBadRequest
	}
	principal, err := s.verify(ctx, r, body)
	if err != nil {
		return 0, err
	}
	if err := authorize(rt.access, principal); err != nil {
		return 0, err
	}
	if rt.body && r.Method == http.MethodPost {
		mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
		if err != nil || mt != "application/json" {
			return 0, fail(415, "unsupported_media_type", "The request needs application/json.")
		}
	}
	status, out, err := rt.handle(ctx, &Request{Request: r, Principal: principal, Body: body, Params: params})
	if err != nil {
		if ctx.Err() != nil && !errors.As(err, new(*apiError)) {
			return 0, errTimeout
		}
		return 0, err
	}
	s.writeJSON(w, status, out)
	return status, nil
}

func authorize(a access, p Principal) error {
	switch a {
	case accessPay:
		if p.Caller != CallerPay {
			return errForbidden
		}
	case accessUser:
		if p.Caller != CallerWeb {
			return errForbidden
		}
	case accessStaff:
		if p.Caller != CallerWeb || !p.Staff() {
			return errForbidden
		}
	case accessAdmin:
		if p.Caller != CallerWeb || !p.Admin() {
			return errForbidden
		}
	}
	return nil
}

func single(h http.Header, name string) (string, bool) {
	v := h.Values(name)
	if len(v) != 1 {
		return "", false
	}
	return v[0], true
}

func (s *Server) verify(ctx context.Context, r *http.Request, body []byte) (Principal, error) {
	keyID, ok1 := single(r.Header, sign.HeaderKeyID)
	ts, ok2 := single(r.Header, sign.HeaderTimestamp)
	nonce, ok3 := single(r.Header, sign.HeaderNonce)
	actor, ok4 := single(r.Header, sign.HeaderActor)
	actorName, ok5 := single(r.Header, sign.HeaderActorName)
	clientIP, ok6 := single(r.Header, sign.HeaderClientIP)
	signature, ok7 := single(r.Header, sign.HeaderSignature)
	if !ok1 || !ok2 || !ok3 || !ok4 || !ok5 || !ok6 || !ok7 || !keyIDPattern.MatchString(keyID) || !timestampPattern.MatchString(ts) ||
		!noncePattern.MatchString(nonce) || !signaturePattern.MatchString(signature) || len(actor) > 128 || len(actorName) > 64 {
		return Principal{}, s.hmacFailure("headers")
	}
	path := r.URL.EscapedPath()
	if !sign.PathOK(path) {
		return Principal{}, s.hmacFailure("path")
	}
	query, err := sign.CanonicalQuery(r.URL.RawQuery)
	if errors.Is(err, sign.ErrDuplicate) {
		return Principal{}, errBadRequest
	}
	if err != nil {
		return Principal{}, s.hmacFailure("query")
	}
	key, ok := s.Keys[keyID]
	if !ok {
		return Principal{}, s.hmacFailure("unknown_key")
	}
	sec, _ := strconv.ParseInt(ts, 10, 64)
	skew := s.Now().Sub(time.Unix(sec, 0))
	if skew > maxSkew || skew < -maxSkew {
		return Principal{}, s.hmacFailure("skew")
	}
	canonical := sign.Fields{Prefix: sign.PrefixTg, Method: r.Method, Path: path, Query: query, Timestamp: ts, Nonce: nonce, KeyID: keyID,
		Actor: actor, ActorName: actorName, ClientIP: clientIP, BodyHash: sign.BodyHash(body)}.Canonical()
	if !sign.Equal(key, canonical, signature) {
		return Principal{}, s.hmacFailure("signature")
	}
	p := Principal{KeyID: keyID}
	switch {
	case strings.HasPrefix(keyID, "web-"):
		m := userActorPattern.FindStringSubmatch(actor)
		if m == nil || !usernamePattern.MatchString(actorName) || clientIP != "-" {
			return Principal{}, s.hmacFailure("actor")
		}
		p.Caller, p.UserID, p.Role, p.Username = CallerWeb, m[1], m[2], actorName
	case strings.HasPrefix(keyID, "pay-"):
		if actor != "service:pay" || actorName != "-" || clientIP != "-" {
			return Principal{}, s.hmacFailure("actor")
		}
		p.Caller = CallerPay
	default:
		return Principal{}, s.hmacFailure("actor")
	}
	tag, err := s.Pool.Exec(ctx, "INSERT INTO nonces (key_id, nonce, expires_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
		keyID, nonce, s.Now().UTC().Add(nonceTTL))
	if err != nil {
		return Principal{}, errUnavailable
	}
	if tag.RowsAffected() != 1 {
		return Principal{}, s.hmacFailure("replay")
	}
	return p, nil
}

func NewHTTPServer(addr string, h http.Handler) *http.Server {
	return &http.Server{
		Addr:              addr,
		Handler:           h,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       15 * time.Second,
		WriteTimeout:      20 * time.Second,
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    64 << 10,
	}
}

func NonceCleanup(ctx context.Context, pool *db.Pool, now time.Time) error {
	_, err := pool.Exec(ctx, "DELETE FROM nonces WHERE expires_at < $1", now)
	return db.Op("httpapi: prune nonces", err)
}
