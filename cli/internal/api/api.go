package api

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"mime"
	"net"
	"net/http"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"
	"unicode"
	"unicode/utf8"
)

const (
	MaxResponseBytes = 16 << 20
	UserAgent        = "doxland-cli/1.7"
	MaxRetries       = 5
	DefaultBackoff   = 500 * time.Millisecond
	maxRetryAfter    = 30 * time.Second
	maxErrorFields   = 32
	maxFieldCodes    = 8
)

var (
	idPattern                = regexp.MustCompile(`^[0-9A-Za-z]{12}$`)
	apiKeyPattern            = regexp.MustCompile(`^doxland_[0-9A-Za-z]{32}$`)
	deleteTokenPattern       = regexp.MustCompile(`^dlt_[A-Za-z0-9_-]{43}$`)
	cursorPattern            = regexp.MustCompile(`^[A-Za-z0-9_-]{16,200}$`)
	idempotencyPattern       = regexp.MustCompile(`^[A-Za-z0-9_.:-]{16,64}$`)
	requestIDPattern         = regexp.MustCompile(`^[A-Za-z0-9-]{8,64}$`)
	ErrInvalidID             = errors.New("invalid paste id")
	ErrInvalidAPIKey         = errors.New("the API key has an invalid format")
	ErrInvalidToken          = errors.New("the delete token has an invalid format")
	ErrInvalidCursor         = errors.New("invalid cursor")
	ErrInvalidKind           = errors.New("a kind is text, code, mixed, data, log, diff, markdown or art")
	ErrInsecureKey           = errors.New("refusing to send the API key over plain http to a non-loopback host")
	ErrInsecureSecret        = errors.New("refusing to send a password or delete token over plain http to a non-loopback host")
	ErrInvalidIdempotencyKey = errors.New("invalid idempotency key")
)

type Error struct {
	Status     int
	Code       string
	Message    string
	RetryAfter int
	Reason     string
	Fields     map[string][]string
	Meta       *FieldsMeta
	Redirect   string
	RequestID  string
}

func (e *Error) Error() string {
	var b strings.Builder
	fmt.Fprintf(&b, "server answered %d", e.Status)
	if e.Code != "" {
		fmt.Fprintf(&b, " %s", e.Code)
	}
	if e.Message != "" {
		fmt.Fprintf(&b, ": %s", e.Message)
	}
	if e.Reason != "" {
		fmt.Fprintf(&b, " (reason: %s)", e.Reason)
	}
	if len(e.Fields) > 0 {
		names := make([]string, 0, len(e.Fields))
		for name, codes := range e.Fields {
			names = append(names, name+"="+strings.Join(codes, ","))
		}
		slices.Sort(names)
		fmt.Fprintf(&b, " [%s]", strings.Join(names, " "))
	}
	if e.RetryAfter > 0 {
		fmt.Fprintf(&b, ", retry after %d s", e.RetryAfter)
	}
	return Printable(b.String())
}

func Printable(s string) string {
	return strings.Map(func(r rune) rune {
		if r == utf8.RuneError || unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return '?'
		}
		return r
	}, s)
}

type TransportError struct {
	Op   string
	Kind string
	Err  error
}

func (e *TransportError) Error() string {
	return "request failed (" + e.Op + "): " + transportMessages[e.Kind]
}

func (e *TransportError) Unwrap() error { return e.Err }

var transportMessages = map[string]string{
	"cancelled":  "cancelled",
	"timeout":    "timeout",
	"dns":        "the host name could not be resolved",
	"refused":    "connection refused",
	"tls":        "TLS handshake failed",
	"tls_cert":   "the server's TLS certificate is not trusted",
	"connect":    "could not connect",
	"reset":      "the connection was reset",
	"connection": "connection error",
}

func transportKind(err error) string {
	var urlErr *url.Error
	if errors.As(err, &urlErr) {
		err = urlErr.Err
	}
	var netErr net.Error
	var dnsErr *net.DNSError
	var opErr *net.OpError
	var verifyErr *tls.CertificateVerificationError
	var unknownCA x509.UnknownAuthorityError
	var hostErr x509.HostnameError
	var invalidCert x509.CertificateInvalidError
	var recordErr tls.RecordHeaderError
	switch {
	case errors.Is(err, context.Canceled):
		return "cancelled"
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &netErr) && netErr.Timeout():
		return "timeout"
	case errors.As(err, &dnsErr):
		return "dns"
	case errors.As(err, &verifyErr), errors.As(err, &unknownCA), errors.As(err, &hostErr), errors.As(err, &invalidCert):
		return "tls_cert"
	case errors.As(err, &recordErr), strings.Contains(err.Error(), "server gave HTTP response to HTTPS client"):
		return "tls"
	case errors.Is(err, syscall.ECONNREFUSED):
		return "refused"
	case errors.As(err, &opErr) && opErr.Op == "dial":
		return "connect"
	case errors.Is(err, syscall.ECONNRESET), errors.Is(err, syscall.EPIPE), errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF):
		return "reset"
	default:
		return "connection"
	}
}

func newTransportError(op string, err error) *TransportError {
	return &TransportError{Op: op, Kind: transportKind(err), Err: err}
}

func (e *TransportError) notSent() bool {
	switch e.Kind {
	case "refused", "connect":
		return true
	case "dns":
		var dnsErr *net.DNSError
		return errors.As(e.Err, &dnsErr) && (dnsErr.IsTemporary || dnsErr.IsTimeout)
	default:
		return false
	}
}

func (e *TransportError) transient() bool {
	switch e.Kind {
	case "timeout", "reset", "connection":
		return true
	default:
		return e.notSent()
	}
}

type Paste struct {
	ID              string     `json:"id"`
	Title           string     `json:"title"`
	Author          *string    `json:"author"`
	AuthorRank      Rank       `json:"author_rank"`
	Syntax          string     `json:"syntax"`
	Visibility      string     `json:"visibility"`
	Encrypted       bool       `json:"encrypted"`
	BurnAfterRead   bool       `json:"burn_after_read"`
	HasPassword     bool       `json:"has_password"`
	CommentsEnabled bool       `json:"comments_enabled"`
	SizeBytes       int64      `json:"size_bytes"`
	LineCount       int64      `json:"line_count"`
	Views           int64      `json:"views"`
	CommentCount    int64      `json:"comment_count"`
	CreatedAt       string     `json:"created_at"`
	ExpiresAt       *string    `json:"expires_at"`
	URL             string     `json:"url"`
	RawURL          string     `json:"raw_url"`
	Revision        int        `json:"revision"`
	UpdatedAt       *string    `json:"updated_at"`
	RevisionChanges []string   `json:"revision_changes"`
	RevisionMessage string     `json:"revision_message"`
	SyntaxDetected  bool       `json:"syntax_detected"`
	Display         Display    `json:"display"`
	Kind            Kind       `json:"kind"`
	Lang            Lang       `json:"lang"`
	Dir             Dir        `json:"dir"`
	ForkedFrom      *ForkRef   `json:"forked_from"`
	MaxViews        *int       `json:"max_views"`
	ViewsLeft       *int       `json:"views_left"`
	Reactions       Reactions  `json:"reactions"`
	Consumed        bool       `json:"consumed"`
	E2E             *E2EObject `json:"e2e"`
}

type ForkRef struct {
	PasteID  *string `json:"paste_id"`
	Revision *int    `json:"revision"`
}

type E2EObject struct {
	V    int    `json:"v"`
	ID   string `json:"id"`
	Mode string `json:"mode"`
}

type PowSolution struct {
	Challenge string `json:"challenge"`
	Nonce     string `json:"nonce"`
}

type CreatePaste struct {
	Title           string       `json:"title"`
	Content         string       `json:"content"`
	Syntax          string       `json:"syntax"`
	Expiry          string       `json:"expiry,omitempty"`
	Visibility      string       `json:"visibility"`
	BurnAfterRead   bool         `json:"burn_after_read"`
	Encrypted       bool         `json:"encrypted"`
	CommentsEnabled bool         `json:"comments_enabled"`
	Pow             *PowSolution `json:"pow"`
	MaxViews        *int         `json:"max_views,omitempty"`
	ForkOf          *ForkOf      `json:"fork_of,omitempty"`
	Display         string       `json:"display,omitempty"`
	Attachments     []Attachment `json:"attachments,omitempty"`
	Manifest        string       `json:"manifest,omitempty"`
}

type ForkOf struct {
	PasteID  string `json:"paste_id"`
	Revision int    `json:"revision"`
}

type Created struct {
	Paste       Paste   `json:"paste"`
	DeleteToken *string `json:"delete_token"`
}

type PasteContent struct {
	Paste   Paste   `json:"paste"`
	Content string  `json:"content"`
	Stats   *Stats  `json:"stats"`
	Grant   *Grant  `json:"grant,omitempty"`
	Photos  *Photos `json:"photos,omitempty"`
}

type Grant struct {
	ExpiresAt string `json:"expires_at"`
	ViewsLeft *int   `json:"views_left"`
}

type Page struct {
	Items []Paste `json:"items"`
	Next  *string `json:"next"`
}

type Language struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type Challenge struct {
	Challenge  string    `json:"challenge"`
	Bits       int       `json:"bits"`
	ExpiresAt  string    `json:"expires_at"`
	ServerTime time.Time `json:"-"`
}

type Client struct {
	base    *url.URL
	apiKey  string
	http    *http.Client
	retries int
	backoff time.Duration
}

func ValidID(id string) bool { return idPattern.MatchString(id) }

func ValidAPIKey(key string) bool { return apiKeyPattern.MatchString(key) }

func ValidDeleteToken(token string) bool { return deleteTokenPattern.MatchString(token) }

func ParseBase(raw string) (*url.URL, error) {
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" {
		return nil, errors.New("the server URL must be http(s)://host[:port] without credentials, query or fragment")
	}
	if u.Path != "" && u.Path != "/" {
		return nil, errors.New("the server URL must not have a path")
	}
	return &url.URL{Scheme: u.Scheme, Host: u.Host}, nil
}

func isLoopback(host string) bool {
	h := host
	if hostOnly, _, err := net.SplitHostPort(host); err == nil {
		h = hostOnly
	}
	if strings.EqualFold(h, "localhost") {
		return true
	}
	ip := net.ParseIP(strings.Trim(h, "[]"))
	return ip != nil && ip.IsLoopback()
}

func SameOrigin(a, b *url.URL) bool {
	return strings.EqualFold(a.Scheme, b.Scheme) && strings.EqualFold(a.Host, b.Host)
}

func confidential(base *url.URL) bool {
	return base.Scheme == "https" || isLoopback(base.Host)
}

func New(base *url.URL, apiKey string, timeout time.Duration) (*Client, error) {
	if apiKey != "" {
		if !ValidAPIKey(apiKey) {
			return nil, ErrInvalidAPIKey
		}
		if !confidential(base) {
			return nil, ErrInsecureKey
		}
	}
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.TLSHandshakeTimeout = 10 * time.Second
	transport.ResponseHeaderTimeout = 30 * time.Second
	transport.MaxResponseHeaderBytes = 64 << 10
	transport.TLSClientConfig = &tls.Config{MinVersion: tls.VersionTLS12}
	return &Client{
		base:    base,
		apiKey:  apiKey,
		backoff: DefaultBackoff,
		http: &http.Client{
			Timeout:   timeout,
			Transport: transport,
			CheckRedirect: func(*http.Request, []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
	}, nil
}

func (c *Client) SetRetries(retries int, backoff time.Duration) {
	c.retries = min(max(retries, 0), MaxRetries)
	if backoff > 0 {
		c.backoff = backoff
	}
}

func NewIdempotencyKey() string {
	b := make([]byte, 24)
	_, _ = rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

func ValidIdempotencyKey(key string) bool { return idempotencyPattern.MatchString(key) }

func (c *Client) Base() *url.URL { return c.base }

func (c *Client) HasKey() bool { return c.apiKey != "" }

func (c *Client) endpoint(path string, query url.Values) string {
	u := *c.base
	u.Path = path
	if len(query) > 0 {
		u.RawQuery = query.Encode()
	}
	return u.String()
}

type retryPolicy int

const (
	retryUnsent retryPolicy = iota
	retrySafe
)

type request struct {
	method         string
	path           string
	query          url.Values
	body           any
	deleteToken    string
	idempotencyKey string
	retry          retryPolicy
	raw            bool
	payload        []byte
	bearer         string
	contentRange   string
	maxResponse    int
	label          string
	anonymous      bool
}

func (r request) name() string {
	if r.label != "" {
		return r.label
	}
	return r.path
}

func (c *Client) do(ctx context.Context, r request) (*http.Response, []byte, error) {
	var encoded []byte
	if r.body != nil {
		var err error
		if encoded, err = json.Marshal(r.body); err != nil {
			return nil, nil, fmt.Errorf("encode request: %w", err)
		}
	}
	for attempt := 0; ; attempt++ {
		resp, data, err := c.once(ctx, r, encoded)
		wait, again := c.retryAfter(r.retry, attempt, err)
		if !again {
			return resp, data, err
		}
		timer := time.NewTimer(wait)
		select {
		case <-ctx.Done():
			timer.Stop()
			return resp, data, err
		case <-timer.C:
		}
	}
}

func (c *Client) retryAfter(policy retryPolicy, attempt int, err error) (time.Duration, bool) {
	if err == nil || attempt >= c.retries {
		return 0, false
	}
	var te *TransportError
	var apiErr *Error
	switch {
	case errors.As(err, &te):
		if !te.notSent() && (policy != retrySafe || !te.transient()) {
			return 0, false
		}
	case errors.As(err, &apiErr):
		retryable := apiErr.Status == http.StatusBadGateway || apiErr.Status == http.StatusServiceUnavailable || apiErr.Status == http.StatusGatewayTimeout ||
			(apiErr.Status == http.StatusConflict && apiErr.Code == "idempotency_in_progress")
		if policy != retrySafe || !retryable {
			return 0, false
		}
		if apiErr.RetryAfter > 0 {
			wait := time.Duration(apiErr.RetryAfter) * time.Second
			return wait, wait <= maxRetryAfter
		}
	default:
		return 0, false
	}
	full := c.backoff << min(attempt, 6)
	half := full / 2
	n, rerr := rand.Int(rand.Reader, big.NewInt(int64(half)+1))
	if rerr != nil {
		return full, true
	}
	return half + time.Duration(n.Int64()), true
}

func (c *Client) once(ctx context.Context, r request, encoded []byte) (*http.Response, []byte, error) {
	var body io.Reader
	switch {
	case r.payload != nil:
		body = bytes.NewReader(r.payload)
	case r.body != nil:
		body = bytes.NewReader(encoded)
	}
	req, err := http.NewRequestWithContext(ctx, r.method, c.endpoint(r.path, r.query), body)
	if err != nil {
		return nil, nil, fmt.Errorf("build request: %w", err)
	}
	req.Header.Set("User-Agent", UserAgent)
	req.Header.Set("Accept", "application/json")
	if r.raw {
		req.Header.Set("Accept", "*/*")
	}
	if r.body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	switch {
	case r.payload != nil:
		req.Header.Set("Content-Type", "application/octet-stream")
		req.Header.Set("Content-Range", r.contentRange)
		req.Header.Set("Authorization", "Bearer "+r.bearer)
	case r.bearer != "":
		req.Header.Set("Authorization", "Bearer "+r.bearer)
	case c.apiKey != "" && !r.anonymous:
		req.Header.Set("Authorization", "Bearer "+c.apiKey)
	}
	if r.deleteToken != "" {
		req.Header.Set("X-Delete-Token", r.deleteToken)
	}
	if r.idempotencyKey != "" {
		req.Header.Set("Idempotency-Key", `"`+r.idempotencyKey+`"`)
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return nil, nil, newTransportError(r.method+" "+r.name(), err)
	}
	defer resp.Body.Close()
	limit := MaxResponseBytes
	if r.maxResponse > 0 {
		limit = r.maxResponse
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, int64(limit)+1))
	if err != nil {
		return nil, nil, newTransportError("read "+r.name(), err)
	}
	if len(data) > limit {
		if r.maxResponse > 0 {
			return nil, nil, errors.New("the response is larger than announced")
		}
		return nil, nil, errors.New("the response is larger than 16 MiB")
	}
	if resp.StatusCode >= 300 {
		return resp, data, decodeError(resp, data)
	}
	return resp, data, nil
}

func parseRetryAfter(v string, now time.Time) int {
	v = strings.TrimSpace(v)
	if v == "" {
		return 0
	}
	if n, err := strconv.Atoi(v); err == nil {
		if n <= 0 {
			return 0
		}
		return min(n, 86400)
	}
	t, err := http.ParseTime(v)
	if err != nil {
		return 0
	}
	secs := int(t.Sub(now).Round(time.Second) / time.Second)
	return min(max(secs, 1), 86400)
}

func clipFields(in map[string][]string) map[string][]string {
	if len(in) == 0 {
		return nil
	}
	names := make([]string, 0, len(in))
	for name := range in {
		names = append(names, name)
	}
	slices.Sort(names)
	out := make(map[string][]string, min(len(names), maxErrorFields))
	for _, name := range names[:min(len(names), maxErrorFields)] {
		codes := in[name]
		clipped := make([]string, 0, min(len(codes), maxFieldCodes))
		for _, code := range codes[:min(len(codes), maxFieldCodes)] {
			clipped = append(clipped, clip(code, 64))
		}
		out[clip(name, 64)] = clipped
	}
	return out
}

func redirectOrigin(location string) string {
	u, err := url.Parse(location)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" || u.User != nil {
		return ""
	}
	return Printable(strings.ToLower(u.Scheme) + "://" + strings.ToLower(u.Host))
}

func decodeError(resp *http.Response, data []byte) error {
	e := &Error{Status: resp.StatusCode, RetryAfter: parseRetryAfter(resp.Header.Get("Retry-After"), time.Now())}
	if id := resp.Header.Get("X-Request-Id"); requestIDPattern.MatchString(id) {
		e.RequestID = id
	}
	if isJSON(resp) {
		var envelope struct {
			Error struct {
				Code       string              `json:"code"`
				Message    string              `json:"message"`
				Reason     string              `json:"reason"`
				RetryAfter int                 `json:"retry_after"`
				Fields     map[string][]string `json:"fields"`
				FieldsMeta json.RawMessage     `json:"fields_meta"`
				RequestID  string              `json:"request_id"`
			} `json:"error"`
		}
		if json.Unmarshal(data, &envelope) == nil {
			e.Code = clip(envelope.Error.Code, 64)
			e.Message = clip(envelope.Error.Message, 200)
			e.Reason = clip(envelope.Error.Reason, 64)
			e.Fields = clipFields(envelope.Error.Fields)
			e.Meta = parseFieldsMeta(envelope.Error.FieldsMeta)
			if requestIDPattern.MatchString(envelope.Error.RequestID) {
				e.RequestID = envelope.Error.RequestID
			}
			if envelope.Error.RetryAfter > 0 {
				e.RetryAfter = min(envelope.Error.RetryAfter, 86400)
			}
		}
	}
	if resp.StatusCode >= 300 && resp.StatusCode < 400 {
		e.Code = "unexpected_redirect"
		e.Message = "The server answered with a redirect."
		e.Redirect = redirectOrigin(resp.Header.Get("Location"))
	}
	return e
}

func clip(s string, n int) string {
	r := []rune(s)
	if len(r) > n {
		r = r[:n]
	}
	return string(r)
}

func isJSON(resp *http.Response) bool {
	media, _, err := mime.ParseMediaType(resp.Header.Get("Content-Type"))
	return err == nil && media == "application/json"
}

func (c *Client) json(ctx context.Context, r request, into any) error {
	_, err := c.jsonResponse(ctx, r, into)
	return err
}

func (c *Client) jsonResponse(ctx context.Context, r request, into any) (*http.Response, error) {
	resp, data, err := c.do(ctx, r)
	if err != nil {
		return resp, err
	}
	if into == nil {
		return resp, nil
	}
	if !isJSON(resp) {
		return resp, errors.New("the server did not answer with JSON")
	}
	if err := json.Unmarshal(data, into); err != nil {
		return resp, errors.New("the server answered with malformed JSON")
	}
	return resp, nil
}

func (c *Client) Health(ctx context.Context) error {
	var out struct {
		Status string `json:"status"`
	}
	if err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/health", retry: retrySafe}, &out); err != nil {
		return err
	}
	if out.Status != "ok" {
		return errors.New("the server is not healthy")
	}
	return nil
}

func (c *Client) Languages(ctx context.Context) ([]Language, error) {
	var out struct {
		Languages []Language `json:"languages"`
	}
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/languages", retry: retrySafe}, &out)
	return out.Languages, err
}

func (c *Client) PowChallenge(ctx context.Context, scope string) (Challenge, error) {
	var out Challenge
	resp, err := c.jsonResponse(ctx, request{method: http.MethodGet, path: "/api/v1/pow/challenge", query: url.Values{"scope": {scope}}, retry: retrySafe}, &out)
	out.ServerTime = time.Now()
	if resp != nil {
		if t, perr := http.ParseTime(resp.Header.Get("Date")); perr == nil {
			out.ServerTime = t
		}
	}
	return out, err
}

func (c *Client) CreatePaste(ctx context.Context, body CreatePaste, idempotencyKey string) (Created, error) {
	if idempotencyKey != "" && !ValidIdempotencyKey(idempotencyKey) {
		return Created{}, ErrInvalidIdempotencyKey
	}
	r := request{method: http.MethodPost, path: "/api/v1/pastes", body: body, idempotencyKey: idempotencyKey}
	if idempotencyKey != "" {
		r.retry = retrySafe
	}
	var out Created
	err := c.json(ctx, r, &out)
	if err == nil && !ValidID(out.Paste.ID) {
		return out, errors.New("the server returned an invalid paste id")
	}
	return out, err
}

func (c *Client) GetPaste(ctx context.Context, id string) (PasteContent, error) {
	if !ValidID(id) {
		return PasteContent{}, ErrInvalidID
	}
	return c.pasteContent(ctx, request{method: http.MethodGet, path: "/api/v1/pastes/" + id, retry: retrySafe})
}

func (c *Client) pasteContent(ctx context.Context, r request) (PasteContent, error) {
	var out PasteContent
	err := c.json(ctx, r, &out)
	out.Stats = plausibleStats(out.Stats)
	if err == nil && !out.Photos.Valid() {
		return out, errors.New("the server sent a malformed photo list")
	}
	return out, err
}

func (c *Client) Consume(ctx context.Context, id string) (PasteContent, error) {
	if !ValidID(id) {
		return PasteContent{}, ErrInvalidID
	}
	return c.pasteContent(ctx, request{method: http.MethodPost, path: "/api/v1/pastes/" + id + "/consume", body: map[string]any{}})
}

func (c *Client) DeletePaste(ctx context.Context, id, deleteToken string) error {
	if !ValidID(id) {
		return ErrInvalidID
	}
	if deleteToken != "" && !ValidDeleteToken(deleteToken) {
		return ErrInvalidToken
	}
	if deleteToken != "" && !confidential(c.base) {
		return ErrInsecureSecret
	}
	return c.json(ctx, request{method: http.MethodDelete, path: "/api/v1/pastes/" + id, deleteToken: deleteToken}, nil)
}

func pageQuery(after string, limit int) (url.Values, error) {
	q := url.Values{}
	if after != "" {
		if !cursorPattern.MatchString(after) {
			return nil, ErrInvalidCursor
		}
		q.Set("after", after)
	}
	if limit > 0 {
		q.Set("limit", strconv.Itoa(limit))
	}
	return q, nil
}

func (c *Client) ListPublic(ctx context.Context, after string, limit int, kind string) (Page, error) {
	q, err := pageQuery(after, limit)
	if err != nil {
		return Page{}, err
	}
	if kind != "" {
		if !ValidKind(kind) {
			return Page{}, ErrInvalidKind
		}
		q.Set("kind", kind)
	}
	var out Page
	err = c.json(ctx, request{method: http.MethodGet, path: "/api/v1/pastes", query: q, retry: retrySafe}, &out)
	return out, err
}

func (c *Client) ListMine(ctx context.Context, after string, limit int) (Page, error) {
	q, err := pageQuery(after, limit)
	if err != nil {
		return Page{}, err
	}
	var out Page
	err = c.json(ctx, request{method: http.MethodGet, path: "/api/v1/me/pastes", query: q, retry: retrySafe}, &out)
	return out, err
}

var reactionGlyphs = [][2]string{{"plus", "+1"}, {"lol", "lol"}, {"heart", "<3"}, {"wow", "wow"}, {"hmm", "hmm"}, {"thanks", "thx"},
	{"cheer", "\\o/"}, {"confused", "o_O"}, {"approve", "(y)"}, {"ugh", ">_<"}, {"happy", "^_^"}, {"starry", "*_*"}}

type Reactions map[string]int64

func (r *Reactions) UnmarshalJSON(b []byte) error {
	var raw map[string]int64
	if err := json.Unmarshal(b, &raw); err != nil {
		return err
	}
	out := Reactions{}
	for _, g := range reactionGlyphs {
		if n := raw[g[0]]; n > 0 {
			out[g[0]] = n
		}
	}
	*r = out
	return nil
}

func (r Reactions) Line() string {
	parts := make([]string, 0, len(r))
	for _, g := range reactionGlyphs {
		if n := r[g[0]]; n > 0 {
			parts = append(parts, g[1]+" "+strconv.FormatInt(n, 10))
		}
	}
	return strings.Join(parts, " · ")
}
