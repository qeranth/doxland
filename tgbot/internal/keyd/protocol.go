package keyd

import (
	"context"
	"encoding/binary"
	"errors"
	"io"
	"net"
	"sync"
	"syscall"
	"time"

	"doxland/tgbot/internal/seal"
)

const (
	magic        = "DXK1"
	maxFrame     = 32768
	maxBatch     = 256
	maxRef       = 64
	headerSize   = 4 + 1 + 4
	itemMaxSize  = 1 + 1 + maxRef + seal.WrappedSize
	requestLimit = 2 * time.Second

	opHello      = 0x01
	opNewDEK     = 0x02
	opUnwrap     = 0x03
	opRewrap     = 0x04
	opPurposeKey = 0x05
	opGenUsage   = 0x06
)

type Status uint8

const (
	StatusOK                Status = 0
	StatusSealed            Status = 1
	StatusDenied            Status = 2
	StatusMalformed         Status = 3
	StatusUnknownGeneration Status = 4
	StatusRetiredGeneration Status = 5
	StatusAuthFailed        Status = 6
	StatusLimit             Status = 7
	StatusBusy              Status = 8
)

var statusNames = [...]string{"ok", "sealed", "denied", "malformed", "unknown_generation", "retired_generation", "auth_failed",
	"limit", "busy"}

func (s Status) String() string {
	if int(s) < len(statusNames) {
		return statusNames[s]
	}
	return "unknown"
}

const PurposeTgIDs uint8 = 5

var (
	ErrUnreachable = errors.New("keyd: unreachable")
	ErrProtocol    = errors.New("keyd: protocol violation")
)

type StatusError struct {
	Status Status
}

func (e *StatusError) Error() string {
	return "keyd: " + e.Status.String()
}

func StatusOf(err error) (Status, bool) {
	var e *StatusError
	if errors.As(err, &e) {
		return e.Status, true
	}
	return 0, false
}

type Hello struct {
	Unsealed        bool
	Principal       uint8
	CurrentGen      uint32
	KeyringRevision uint64
	IPEpoch         uint32
	CacheEpoch      uint32
}

type Item struct {
	Domain  seal.Domain
	Ref     string
	Wrapped []byte
}

type Result struct {
	Status Status
	Key    []byte
}

type PurposeKey struct {
	Version  uint32
	Key      []byte
	NotAfter time.Time
}

func ValidRef(ref string) bool {
	if len(ref) < 1 || len(ref) > maxRef {
		return false
	}
	for i := 0; i < len(ref); i++ {
		c := ref[i]
		if !(c >= '0' && c <= '9' || c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c == '_' || c == '.' || c == '/' || c == ':' || c == '-') {
			return false
		}
	}
	return true
}

type Conn struct {
	Path string
	Now  func() time.Time

	mu       sync.Mutex
	conn     net.Conn
	next     uint32
	failures int
	retryAt  time.Time
}

const (
	dialBackoffBase = 100 * time.Millisecond
	dialBackoffMax  = 5 * time.Second
)

type TransportError struct {
	Stage string
	Kind  string
	err   error
}

func (e *TransportError) Error() string {
	return "keyd: unreachable (" + e.Stage + ": " + e.Kind + ")"
}

func (e *TransportError) Unwrap() []error {
	if e.err == nil {
		return []error{ErrUnreachable}
	}
	return []error{ErrUnreachable, e.err}
}

func TransportOf(err error) (stage, kind string, ok bool) {
	var te *TransportError
	if errors.As(err, &te) {
		return te.Stage, te.Kind, true
	}
	return "", "", false
}

func transport(stage string, err error) *TransportError {
	return &TransportError{Stage: stage, Kind: errorKind(err), err: err}
}

func errorKind(err error) string {
	var ne net.Error
	switch {
	case errors.Is(err, syscall.ECONNREFUSED):
		return "refused"
	case errors.Is(err, syscall.ENOENT):
		return "missing"
	case errors.Is(err, syscall.EACCES), errors.Is(err, syscall.EPERM):
		return "permission"
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, context.Canceled):
		return "canceled"
	case errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF), errors.Is(err, syscall.ECONNRESET), errors.Is(err, syscall.EPIPE):
		return "closed"
	}
	return "other"
}

func (c *Conn) now() time.Time {
	if c.Now != nil {
		return c.Now()
	}
	return time.Now()
}

func (c *Conn) backoff() time.Duration {
	wait := dialBackoffBase << min(c.failures-1, 6)
	return min(wait, dialBackoffMax)
}

func (c *Conn) Close() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.drop()
}

func (c *Conn) drop() {
	if c.conn != nil {
		_ = c.conn.Close()
		c.conn = nil
	}
}

func (c *Conn) dial(ctx context.Context) error {
	if c.conn != nil {
		return nil
	}
	now := c.now()
	if now.Before(c.retryAt) {
		return &TransportError{Stage: "dial", Kind: "backoff"}
	}
	d := net.Dialer{Timeout: requestLimit}
	conn, err := d.DialContext(ctx, "unix", c.Path)
	if err != nil {
		te := transport("dial", err)
		if te.Kind != "canceled" {
			c.failures++
			c.retryAt = now.Add(c.backoff())
		}
		return te
	}
	c.failures, c.retryAt = 0, time.Time{}
	c.conn = conn
	return nil
}

func (c *Conn) call(ctx context.Context, op byte, fields []byte) ([]byte, error) {
	if headerSize+len(fields) > maxFrame {
		return nil, ErrProtocol
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if err := c.dial(ctx); err != nil {
		return nil, err
	}
	c.next++
	id := c.next
	frame := make([]byte, 4, 4+headerSize+len(fields))
	binary.BigEndian.PutUint32(frame, uint32(headerSize+len(fields)))
	frame = append(frame, magic...)
	frame = append(frame, op)
	frame = binary.BigEndian.AppendUint32(frame, id)
	frame = append(frame, fields...)
	defer clear(frame)
	deadline := time.Now().Add(requestLimit)
	if d, ok := ctx.Deadline(); ok && d.Before(deadline) {
		deadline = d
	}
	if err := c.conn.SetDeadline(deadline); err != nil {
		c.drop()
		return nil, transport("deadline", err)
	}
	if _, err := c.conn.Write(frame); err != nil {
		c.drop()
		return nil, transport("write", err)
	}
	var lenBuf [4]byte
	if _, err := io.ReadFull(c.conn, lenBuf[:]); err != nil {
		c.drop()
		return nil, transport("read", err)
	}
	n := binary.BigEndian.Uint32(lenBuf[:])
	if n < headerSize || n > maxFrame {
		c.drop()
		return nil, ErrProtocol
	}
	body := make([]byte, n)
	if _, err := io.ReadFull(c.conn, body); err != nil {
		clear(body)
		c.drop()
		return nil, transport("read", err)
	}
	if string(body[:4]) != magic || binary.BigEndian.Uint32(body[5:9]) != id {
		clear(body)
		c.drop()
		return nil, ErrProtocol
	}
	status := Status(body[4])
	if status != StatusOK {
		clear(body)
		if len(body) != headerSize || status > StatusBusy {
			c.drop()
			return nil, ErrProtocol
		}
		if status == StatusDenied || status == StatusMalformed {
			c.drop()
		}
		return nil, &StatusError{Status: status}
	}
	return body[headerSize:], nil
}

func appendRef(b []byte, domain seal.Domain, ref string) []byte {
	b = append(b, byte(domain), byte(len(ref)))
	return append(b, ref...)
}

func (c *Conn) Hello(ctx context.Context) (Hello, error) {
	body, err := c.call(ctx, opHello, nil)
	if err != nil {
		return Hello{}, err
	}
	if len(body) != 1+1+4+8+4+4 || body[0] > 1 {
		c.Close()
		return Hello{}, ErrProtocol
	}
	return Hello{
		Unsealed:        body[0] == 1,
		Principal:       body[1],
		CurrentGen:      binary.BigEndian.Uint32(body[2:6]),
		KeyringRevision: binary.BigEndian.Uint64(body[6:14]),
		IPEpoch:         binary.BigEndian.Uint32(body[14:18]),
		CacheEpoch:      binary.BigEndian.Uint32(body[18:22]),
	}, nil
}

func (c *Conn) NewDEK(ctx context.Context, domain seal.Domain, ref string) ([]byte, []byte, error) {
	if !ValidRef(ref) {
		return nil, nil, ErrProtocol
	}
	body, err := c.call(ctx, opNewDEK, appendRef(nil, domain, ref))
	if err != nil {
		return nil, nil, err
	}
	defer clear(body)
	if len(body) != seal.KeySize+seal.WrappedSize {
		c.Close()
		return nil, nil, ErrProtocol
	}
	dek := append([]byte(nil), body[:seal.KeySize]...)
	wrapped := append([]byte(nil), body[seal.KeySize:]...)
	if _, err := seal.WrappedGeneration(wrapped); err != nil || allZero(dek) {
		clear(dek)
		c.Close()
		return nil, nil, ErrProtocol
	}
	return dek, wrapped, nil
}

func batchFields(items []Item) ([]byte, error) {
	if len(items) < 1 || len(items) > maxBatch {
		return nil, ErrProtocol
	}
	b := make([]byte, 2, 2+len(items)*itemMaxSize)
	binary.BigEndian.PutUint16(b, uint16(len(items)))
	for _, it := range items {
		if !ValidRef(it.Ref) || len(it.Wrapped) != seal.WrappedSize {
			return nil, ErrProtocol
		}
		b = appendRef(b, it.Domain, it.Ref)
		b = append(b, it.Wrapped...)
	}
	return b, nil
}

func chunks(items []Item) [][]Item {
	var out [][]Item
	size := 2
	start := 0
	for i, it := range items {
		n := 2 + len(it.Ref) + len(it.Wrapped)
		if i > start && (headerSize+size+n > maxFrame || i-start == maxBatch) {
			out = append(out, items[start:i])
			start, size = i, 2
		}
		size += n
	}
	if start < len(items) {
		out = append(out, items[start:])
	}
	return out
}

func (c *Conn) batch(ctx context.Context, op byte, items []Item, width int) ([]Result, error) {
	out := make([]Result, 0, len(items))
	for _, part := range chunks(items) {
		fields, err := batchFields(part)
		if err != nil {
			return nil, err
		}
		body, err := c.call(ctx, op, fields)
		if err != nil {
			wipeResults(out)
			return nil, err
		}
		if len(body) != len(part)*(1+width) {
			clear(body)
			wipeResults(out)
			c.Close()
			return nil, ErrProtocol
		}
		for i := range part {
			rec := body[i*(1+width) : (i+1)*(1+width)]
			r := Result{Status: Status(rec[0])}
			if r.Status == StatusOK {
				r.Key = append([]byte(nil), rec[1:]...)
			}
			out = append(out, r)
		}
		clear(body)
	}
	return out, nil
}

func wipeResults(rs []Result) {
	for _, r := range rs {
		clear(r.Key)
	}
}

func (c *Conn) Unwrap(ctx context.Context, items []Item) ([]Result, error) {
	return c.batch(ctx, opUnwrap, items, seal.KeySize)
}

func (c *Conn) Rewrap(ctx context.Context, items []Item) ([]Result, error) {
	rs, err := c.batch(ctx, opRewrap, items, seal.WrappedSize)
	if err != nil {
		return nil, err
	}
	for _, r := range rs {
		if r.Status == StatusOK {
			if _, err := seal.WrappedGeneration(r.Key); err != nil {
				c.Close()
				return nil, ErrProtocol
			}
		}
	}
	return rs, nil
}

func (c *Conn) PurposeKey(ctx context.Context, purpose uint8, version uint32) (PurposeKey, error) {
	fields := append([]byte{purpose}, binary.BigEndian.AppendUint32(nil, version)...)
	body, err := c.call(ctx, opPurposeKey, fields)
	if err != nil {
		return PurposeKey{}, err
	}
	defer clear(body)
	if len(body) != 4+seal.KeySize+8 {
		c.Close()
		return PurposeKey{}, ErrProtocol
	}
	pk := PurposeKey{Version: binary.BigEndian.Uint32(body[:4]), Key: append([]byte(nil), body[4:4+seal.KeySize]...)}
	if na := binary.BigEndian.Uint64(body[4+seal.KeySize:]); na > 0 {
		pk.NotAfter = time.Unix(int64(min(na, 1<<62)), 0)
	}
	if allZero(pk.Key) {
		clear(pk.Key)
		c.Close()
		return PurposeKey{}, ErrProtocol
	}
	return pk, nil
}

func (c *Conn) GenUsage(ctx context.Context, gen uint32, domain seal.Domain, rows uint64) error {
	fields := binary.BigEndian.AppendUint32(nil, gen)
	fields = append(fields, byte(domain))
	fields = binary.BigEndian.AppendUint64(fields, rows)
	body, err := c.call(ctx, opGenUsage, fields)
	if err != nil {
		return err
	}
	if len(body) != 0 {
		c.Close()
		return ErrProtocol
	}
	return nil
}

func allZero(b []byte) bool {
	var acc byte
	for _, c := range b {
		acc |= c
	}
	return acc == 0
}
