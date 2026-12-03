package api

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"math/big"
	"net/http"
	"regexp"
	"time"
)

const (
	UploadChunk       = 1 << 20
	MaxDeclaredBytes  = 64 << 20
	MaxPhotoSlots     = 32
	MaxEnvelopeBytes  = 12_586_091
	MaxPublicImage    = 12_582_912
	MaxAltChars       = 280
	uploadResumes     = 4
	uploadWaitDefault = 90 * time.Second
	pollFloor         = 250 * time.Millisecond
	pollCeiling       = 2 * time.Second
)

var (
	uploadIDPattern    = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)
	uploadTokenPattern = regexp.MustCompile(`^[A-Za-z0-9_-]{43}$`)
	capPattern         = regexp.MustCompile(`^[A-Za-z0-9_-]{72}$`)
	servePattern       = regexp.MustCompile(`^[A-Za-z0-9_-]{22}$`)
	attPattern         = regexp.MustCompile(`^[0-9a-f]{32}$`)
	uploadStates       = map[string]bool{"receiving": true, "processing": true, "complete": true, "failed": true, "expired": true}
	uploadFailures     = map[string]string{
		"format":    "the file is not a JPEG, PNG, WebP or GIF image the server accepts",
		"too_large": "the photo is larger than the server accepts",
		"pixels":    "the photo has more pixels or frames than the server accepts",
		"decode":    "the photo could not be decoded",
		"timeout":   "preparing the photo took too long",
		"worker":    "the server could not prepare the photo",
		"blocked":   "the photo cannot be published",
	}
	PhotoVariants = map[string]bool{"thumb": true, "medium": true, "display": true, "full": true}

	ErrNeedsKey       = errors.New("photos need an API key of a signed-in account (doxland config set api-key)")
	ErrUploadRequest  = errors.New("invalid upload request")
	ErrUploadAnswer   = errors.New("the server answered an upload with a malformed body")
	ErrUploadExpired  = errors.New("the upload expired before it was finished")
	ErrUploadStalled  = errors.New("the upload did not finish: the server kept missing chunks")
	ErrUploadTimedOut = errors.New("the server did not finish preparing the photo in time")
	ErrInvalidCap     = errors.New("the server sent a malformed photo capability")
)

type UploadRequest struct {
	Purpose       string `json:"purpose"`
	Mode          string `json:"mode"`
	DeclaredBytes int    `json:"declared_bytes"`
	AttID         string `json:"att_id,omitempty"`
	Variant       int    `json:"variant,omitempty"`
	Orientation   int    `json:"orientation,omitempty"`
}

func (r UploadRequest) valid() bool {
	if r.DeclaredBytes < 1 || r.DeclaredBytes > MaxDeclaredBytes || (r.Purpose != "paste_photo" && r.Purpose != "message_photo") {
		return false
	}
	switch r.Mode {
	case "e2e":
		return attPattern.MatchString(r.AttID) && r.Variant >= 1 && r.Variant <= 4 && r.Orientation == 0
	case "public":
		return r.Purpose == "paste_photo" && r.AttID == "" && r.Variant == 0 && r.Orientation >= 1 && r.Orientation <= 8
	default:
		return false
	}
}

type Upload struct {
	ID        string `json:"id"`
	Token     string `json:"token"`
	Chunk     int    `json:"chunk"`
	ExpiresAt string `json:"expires_at"`
}

func (u Upload) String() string   { return "Upload(" + u.ID + ")" }
func (u Upload) GoString() string { return u.String() }

func (u Upload) valid() bool {
	_, err := time.Parse(time.RFC3339, u.ExpiresAt)
	return uploadIDPattern.MatchString(u.ID) && uploadTokenPattern.MatchString(u.Token) && u.Chunk == UploadChunk && err == nil
}

type UploadState struct {
	Received [][2]int64 `json:"received"`
	Total    int64      `json:"total"`
	State    string     `json:"state"`
	Failure  *string    `json:"failure"`
}

func (s UploadState) valid(total int64) bool {
	if s.Total != total || !uploadStates[s.State] || len(s.Received) > int(total/UploadChunk)+1 {
		return false
	}
	if s.Failure != nil {
		if _, ok := uploadFailures[*s.Failure]; !ok || s.State != "failed" {
			return false
		}
	}
	end := int64(-1)
	for _, r := range s.Received {
		if r[0] <= end || r[0] >= r[1] || r[1] > total {
			return false
		}
		end = r[1]
	}
	return true
}

func (s UploadState) has(start, end int64) bool {
	for _, r := range s.Received {
		if r[0] <= start && end <= r[1] {
			return true
		}
	}
	return false
}

func (s UploadState) missing(total int64) []int64 {
	var out []int64
	for start := int64(0); start < total; start += UploadChunk {
		if !s.has(start, min(start+UploadChunk, total)) {
			out = append(out, start)
		}
	}
	return out
}

type UploadFailure struct {
	Code string
}

func (e *UploadFailure) Error() string {
	return "the server refused the photo: " + uploadFailures[e.Code]
}

func (c *Client) CreateUpload(ctx context.Context, body UploadRequest) (Upload, error) {
	if !c.HasKey() {
		return Upload{}, ErrNeedsKey
	}
	if !body.valid() {
		return Upload{}, ErrUploadRequest
	}
	var out Upload
	if err := c.json(ctx, request{method: http.MethodPost, path: "/api/v1/uploads", body: body, retry: retryUnsent}, &out); err != nil {
		return Upload{}, err
	}
	if !out.valid() {
		return Upload{}, ErrUploadAnswer
	}
	return out, nil
}

func (c *Client) uploadState(ctx context.Context, r request, total int64) (UploadState, error) {
	var out UploadState
	if err := c.json(ctx, r, &out); err != nil {
		return UploadState{}, err
	}
	if !out.valid(total) {
		return UploadState{}, ErrUploadAnswer
	}
	return out, nil
}

func (c *Client) UploadStatus(ctx context.Context, u Upload, total int64) (UploadState, error) {
	if !u.valid() {
		return UploadState{}, ErrUploadRequest
	}
	return c.uploadState(ctx, request{method: http.MethodGet, path: "/up/" + u.ID, bearer: u.Token, label: "/up", retry: retrySafe}, total)
}

func (c *Client) putChunk(ctx context.Context, u Upload, start int64, data []byte) (UploadState, error) {
	total := int64(len(data))
	end := min(start+UploadChunk, total)
	return c.uploadState(ctx, request{
		method:       http.MethodPut,
		path:         "/up/" + u.ID,
		payload:      data[start:end],
		bearer:       u.Token,
		contentRange: fmt.Sprintf("bytes %d-%d/%d", start, end-1, total),
		label:        "/up",
		retry:        retrySafe,
	}, total)
}

func resumable(err error) bool {
	var te *TransportError
	var apiErr *Error
	switch {
	case errors.As(err, &te):
		return te.transient()
	case errors.As(err, &apiErr):
		return apiErr.Status >= 500 || apiErr.Status == http.StatusTooManyRequests
	default:
		return false
	}
}

func uploadError(err error) error {
	var apiErr *Error
	if errors.As(err, &apiErr) && apiErr.Status == http.StatusGone {
		return ErrUploadExpired
	}
	return err
}

func (c *Client) SendUpload(ctx context.Context, u Upload, data []byte) (UploadState, error) {
	total := int64(len(data))
	if !u.valid() || total < 1 || total > MaxDeclaredBytes {
		return UploadState{}, ErrUploadRequest
	}
	state := UploadState{Total: total, State: "receiving"}
	for round := 0; ; round++ {
		var err error
		for _, start := range state.missing(total) {
			if state, err = c.putChunk(ctx, u, start, data); err != nil {
				break
			}
		}
		if err == nil && len(state.missing(total)) == 0 {
			return state, nil
		}
		if err != nil && (!resumable(err) || round >= uploadResumes) {
			return UploadState{}, uploadError(err)
		}
		if round >= uploadResumes {
			return UploadState{}, ErrUploadStalled
		}
		if err := c.pause(ctx, round); err != nil {
			return UploadState{}, err
		}
		if state, err = c.UploadStatus(ctx, u, total); err != nil {
			return UploadState{}, uploadError(err)
		}
	}
}

func (c *Client) pause(ctx context.Context, attempt int) error {
	full := max(c.backoff, pollFloor) << min(attempt, 5)
	half := full / 2
	wait := full
	if n, err := rand.Int(rand.Reader, big.NewInt(int64(half)+1)); err == nil {
		wait = half + time.Duration(n.Int64())
	}
	timer := time.NewTimer(wait)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}

func (c *Client) WaitUpload(ctx context.Context, u Upload, total int64, limit time.Duration) (UploadState, error) {
	if limit <= 0 {
		limit = uploadWaitDefault
	}
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	interval := pollFloor
	for {
		state, err := c.UploadStatus(ctx, u, total)
		switch {
		case errors.Is(err, context.DeadlineExceeded) || (err != nil && ctx.Err() != nil):
			return UploadState{}, ErrUploadTimedOut
		case err != nil:
			return UploadState{}, uploadError(err)
		case state.State == "complete":
			return state, nil
		case state.State == "failed":
			code := "worker"
			if state.Failure != nil {
				code = *state.Failure
			}
			return state, &UploadFailure{Code: code}
		case state.State == "expired":
			return state, ErrUploadExpired
		}
		timer := time.NewTimer(interval)
		select {
		case <-ctx.Done():
			timer.Stop()
			return UploadState{}, ErrUploadTimedOut
		case <-timer.C:
		}
		interval = min(interval*2, pollCeiling)
	}
}

type Attachment struct {
	AttID    string   `json:"att_id,omitempty"`
	Position int      `json:"position"`
	Uploads  []string `json:"uploads,omitempty"`
	Upload   string   `json:"upload,omitempty"`
	Alt      *string  `json:"alt,omitempty"`
}

type SlotVariant struct {
	Cap string `json:"cap"`
	Len int    `json:"len"`
}

type PhotoSlot struct {
	Att      string                 `json:"att"`
	Position int                    `json:"position"`
	Variants map[string]SlotVariant `json:"variants"`
}

type PublicPhoto struct {
	Att      string   `json:"att"`
	Position int      `json:"position"`
	State    string   `json:"state"`
	Width    int      `json:"w"`
	Height   int      `json:"h"`
	Alt      string   `json:"alt"`
	Serve    *string  `json:"serve"`
	Variants []string `json:"variants"`
}

type Photos struct {
	World    string        `json:"world"`
	Manifest *string       `json:"manifest"`
	Slots    []PhotoSlot   `json:"slots"`
	Items    []PublicPhoto `json:"items"`
}

func (p *Photos) Valid() bool {
	if p == nil {
		return true
	}
	seen := map[int]bool{}
	position := func(n int) bool {
		ok := n >= 0 && n < MaxPhotoSlots && !seen[n]
		seen[n] = true
		return ok
	}
	switch p.World {
	case "e2e":
		if len(p.Items) != 0 || len(p.Slots) > MaxPhotoSlots || (p.Manifest == nil) != (len(p.Slots) == 0) {
			return false
		}
		for _, s := range p.Slots {
			if !attPattern.MatchString(s.Att) || !position(s.Position) || len(s.Variants) == 0 {
				return false
			}
			for name, v := range s.Variants {
				if !PhotoVariants[name] || !capPattern.MatchString(v.Cap) || v.Len < 1 || v.Len > MaxEnvelopeBytes {
					return false
				}
			}
		}
		return true
	case "public":
		if len(p.Slots) != 0 || p.Manifest != nil || len(p.Items) > MaxPhotoSlots {
			return false
		}
		for _, it := range p.Items {
			if !attPattern.MatchString(it.Att) || !position(it.Position) || (it.Serve != nil && !servePattern.MatchString(*it.Serve)) {
				return false
			}
			for _, name := range it.Variants {
				if !PhotoVariants[name] {
					return false
				}
			}
		}
		return true
	default:
		return false
	}
}

func (c *Client) FetchEnvelope(ctx context.Context, capability string, length int) ([]byte, error) {
	if !capPattern.MatchString(capability) || length < 1 || length > MaxEnvelopeBytes {
		return nil, ErrInvalidCap
	}
	_, data, err := c.do(ctx, request{method: http.MethodGet, path: "/e/" + capability, raw: true, anonymous: true,
		maxResponse: length, label: "/e", retry: retrySafe})
	if err != nil {
		return nil, err
	}
	if len(data) != length {
		return nil, errors.New("the server sent a photo of another length than it announced")
	}
	return data, nil
}

func (c *Client) FetchPublicPhoto(ctx context.Context, serve, variant string) ([]byte, string, error) {
	if !servePattern.MatchString(serve) || !PhotoVariants[variant] {
		return nil, "", ErrInvalidCap
	}
	resp, data, err := c.do(ctx, request{method: http.MethodGet, path: "/i/" + serve + "/" + variant, raw: true, anonymous: true,
		maxResponse: MaxPublicImage, retry: retrySafe})
	if err != nil {
		return nil, "", err
	}
	kind := resp.Header.Get("Content-Type")
	if kind != "image/jpeg" && kind != "image/webp" {
		return nil, "", errors.New("the server sent a photo of a type other than JPEG or WebP")
	}
	return data, kind, nil
}
