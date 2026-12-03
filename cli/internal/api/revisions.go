package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"regexp"
	"strconv"
)

const (
	MaxRevision    = 100
	MaxDiffLines   = 5000
	MaxDiffLineSeg = 64
)

var (
	envelopeIDPattern  = regexp.MustCompile(`^[A-Za-z0-9_-]{43}$`)
	ErrInvalidRevision = errors.New("a revision number is 1 to 100")
	errMalformedDiff   = errors.New("the server answered with a malformed diff")
)

type RemovedBy struct {
	At string `json:"at"`
	By string `json:"by"`
}

type Revision struct {
	PasteID      string     `json:"paste_id"`
	Revision     int        `json:"revision"`
	Current      bool       `json:"current"`
	Title        string     `json:"title"`
	Syntax       string     `json:"syntax"`
	Display      Display    `json:"display"`
	Visibility   string     `json:"visibility"`
	ExpiresAt    *string    `json:"expires_at"`
	SizeBytes    int64      `json:"size_bytes"`
	LineCount    int64      `json:"line_count"`
	Changes      []string   `json:"changes"`
	Message      string     `json:"message"`
	CreatedAt    string     `json:"created_at"`
	SupersededAt *string    `json:"superseded_at"`
	Removed      *RemovedBy `json:"removed"`
	E2E          *E2EObject `json:"e2e"`
}

type RevisionNumber int

var ErrRevisionRange = errors.New("the server sent a revision number outside 1 to 100")

func (n *RevisionNumber) UnmarshalJSON(data []byte) error {
	var number int
	if err := json.Unmarshal(data, &number); err != nil {
		var object struct {
			Revision int `json:"revision"`
		}
		if err := json.Unmarshal(data, &object); err != nil {
			return err
		}
		number = object.Revision
	}
	if number < 1 || number > MaxRevision {
		return ErrRevisionRange
	}
	*n = RevisionNumber(number)
	return nil
}

type RevisionList struct {
	Paste Paste      `json:"paste"`
	Items []Revision `json:"items"`
}

type RevisionContent struct {
	Paste    Paste          `json:"paste"`
	Revision RevisionNumber `json:"revision"`
	Content  string         `json:"content"`
	Detail   *Revision      `json:"-"`
}

func (rc *RevisionContent) UnmarshalJSON(data []byte) error {
	var raw struct {
		Paste    Paste           `json:"paste"`
		Revision json.RawMessage `json:"revision"`
		Content  string          `json:"content"`
	}
	if err := json.Unmarshal(data, &raw); err != nil {
		return err
	}
	rc.Paste, rc.Content, rc.Revision, rc.Detail = raw.Paste, raw.Content, 0, nil
	if len(raw.Revision) == 0 {
		return nil
	}
	if err := rc.Revision.UnmarshalJSON(raw.Revision); err != nil {
		return err
	}
	var detail Revision
	if bytes.HasPrefix(bytes.TrimSpace(raw.Revision), []byte("{")) && json.Unmarshal(raw.Revision, &detail) == nil {
		rc.Detail = &detail
	}
	return nil
}

type EditPaste struct {
	BaseRevision int     `json:"base_revision"`
	Title        *string `json:"title,omitempty"`
	Content      *string `json:"content,omitempty"`
	Syntax       *string `json:"syntax,omitempty"`
	Display      *string `json:"display,omitempty"`
	Visibility   *string `json:"visibility,omitempty"`
	Expiry       *string `json:"expiry,omitempty"`
	Message      *string `json:"message,omitempty"`
}

type Edited struct {
	Paste    Paste          `json:"paste"`
	Revision RevisionNumber `json:"revision"`
}

type Segment struct {
	Class string
	Text  string
}

type DiffLine struct {
	Kind     string
	Old      *int
	New      *int
	Segments []Segment
	Cut      bool
}

func (l *DiffLine) UnmarshalJSON(data []byte) error {
	var parts []json.RawMessage
	if err := json.Unmarshal(data, &parts); err != nil || len(parts) != 5 {
		return errMalformedDiff
	}
	var segments [][]string
	if json.Unmarshal(parts[0], &l.Kind) != nil || json.Unmarshal(parts[1], &l.Old) != nil ||
		json.Unmarshal(parts[2], &l.New) != nil || json.Unmarshal(parts[3], &segments) != nil ||
		json.Unmarshal(parts[4], &l.Cut) != nil {
		return errMalformedDiff
	}
	if l.Kind != "eq" && l.Kind != "del" && l.Kind != "ins" || len(segments) > MaxDiffLineSeg {
		return errMalformedDiff
	}
	l.Segments = make([]Segment, 0, len(segments))
	for _, s := range segments {
		if len(s) != 2 || (s[0] != "t" && s[0] != "d" && s[0] != "a") || bytes.ContainsRune([]byte(s[1]), '\n') {
			return errMalformedDiff
		}
		l.Segments = append(l.Segments, Segment{Class: s[0], Text: s[1]})
	}
	return nil
}

type Hunk struct {
	OldStart int        `json:"old_start"`
	OldCount int        `json:"old_count"`
	NewStart int        `json:"new_start"`
	NewCount int        `json:"new_count"`
	Lines    []DiffLine `json:"lines"`
}

type Diff struct {
	From      int    `json:"from"`
	To        int    `json:"to"`
	Mode      string `json:"mode"`
	Identical bool   `json:"identical"`
	Stats     struct {
		Added     int `json:"added"`
		Removed   int `json:"removed"`
		Unchanged int `json:"unchanged"`
	} `json:"stats"`
	Hunks     []Hunk `json:"hunks"`
	Truncated bool   `json:"truncated"`
}

func ValidRevision(n int) bool { return n >= 1 && n <= MaxRevision }

func ValidEnvelopeID(id string) bool { return envelopeIDPattern.MatchString(id) }

func revisionPath(id string, n int) string {
	return "/api/v1/pastes/" + id + "/revisions/" + strconv.Itoa(n)
}

func (c *Client) Revisions(ctx context.Context, id string) (RevisionList, error) {
	if !ValidID(id) {
		return RevisionList{}, ErrInvalidID
	}
	var out RevisionList
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/pastes/" + id + "/revisions", retry: retrySafe}, &out)
	if err == nil && len(out.Items) > MaxRevision {
		return out, errors.New("the server listed more than 100 revisions")
	}
	return out, err
}

func (c *Client) GetRevision(ctx context.Context, id string, n int) (RevisionContent, error) {
	if !ValidID(id) {
		return RevisionContent{}, ErrInvalidID
	}
	if !ValidRevision(n) {
		return RevisionContent{}, ErrInvalidRevision
	}
	var out RevisionContent
	err := c.json(ctx, request{method: http.MethodGet, path: revisionPath(id, n), retry: retrySafe}, &out)
	if err == nil && int(out.Revision) != n {
		return out, errors.New("the server answered with another revision")
	}
	return out, err
}

func (c *Client) EnvelopeByID(ctx context.Context, id, envelopeID string) (RevisionContent, error) {
	if !ValidID(id) {
		return RevisionContent{}, ErrInvalidID
	}
	if !ValidEnvelopeID(envelopeID) {
		return RevisionContent{}, errors.New("invalid envelope id")
	}
	var out RevisionContent
	err := c.json(ctx, request{method: http.MethodGet, path: "/api/v1/pastes/" + id + "/e2e/" + envelopeID, retry: retrySafe}, &out)
	return out, err
}

func (c *Client) EditPaste(ctx context.Context, id string, body EditPaste) (Edited, error) {
	if !ValidID(id) {
		return Edited{}, ErrInvalidID
	}
	if body.BaseRevision < 1 || body.BaseRevision >= MaxRevision {
		return Edited{}, ErrInvalidRevision
	}
	var out Edited
	err := c.json(ctx, request{method: http.MethodPost, path: "/api/v1/pastes/" + id + "/revisions", body: body, retry: retrySafe}, &out)
	return out, err
}

func (c *Client) RemoveRevision(ctx context.Context, id string, n int) (Revision, error) {
	if !ValidID(id) {
		return Revision{}, ErrInvalidID
	}
	if !ValidRevision(n) {
		return Revision{}, ErrInvalidRevision
	}
	var out struct {
		Revision Revision `json:"revision"`
	}
	err := c.json(ctx, request{method: http.MethodPost, path: revisionPath(id, n) + "/remove"}, &out)
	return out.Revision, err
}

func (c *Client) Diff(ctx context.Context, id string, a, b int) (Diff, error) {
	if !ValidID(id) {
		return Diff{}, ErrInvalidID
	}
	if !ValidRevision(a) || !ValidRevision(b) || a >= b {
		return Diff{}, ErrInvalidRevision
	}
	var out struct {
		Diff Diff `json:"diff"`
	}
	path := "/api/v1/pastes/" + id + "/diff/" + strconv.Itoa(a) + "/" + strconv.Itoa(b)
	err := c.json(ctx, request{method: http.MethodGet, path: path, retry: retrySafe}, &out)
	if err != nil {
		return Diff{}, err
	}
	lines := 0
	for _, h := range out.Diff.Hunks {
		lines += len(h.Lines)
	}
	if lines > MaxDiffLines || out.Diff.From != a || out.Diff.To != b {
		return Diff{}, errMalformedDiff
	}
	return out.Diff, nil
}

func (c *Client) Forks(ctx context.Context, id, after string, limit int) (Page, error) {
	if !ValidID(id) {
		return Page{}, ErrInvalidID
	}
	q, err := pageQuery(after, limit)
	if err != nil {
		return Page{}, err
	}
	var out Page
	err = c.json(ctx, request{method: http.MethodGet, path: "/api/v1/pastes/" + id + "/forks", query: q, retry: retrySafe}, &out)
	return out, err
}
