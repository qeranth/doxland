package framing

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"io"
	"net"
	"net/http"
	"slices"
	"sync"
	"sync/atomic"
)

const (
	readChunk    = 4096
	rejectPrefix = "/.doxland-edge-rejected/"
)

type Listener struct {
	net.Listener
	limits     Limits
	slots      chan struct{}
	onReject   func(reason string)
	onOverflow func()
	active     atomic.Int64
}

type Options struct {
	Limits         Limits
	MaxConnections int
	OnReject       func(reason string)
	OnOverflow     func()
}

func NewListener(inner net.Listener, opts Options) *Listener {
	l := &Listener{
		Listener:   inner,
		limits:     opts.Limits,
		slots:      make(chan struct{}, opts.MaxConnections),
		onReject:   opts.OnReject,
		onOverflow: opts.OnOverflow,
	}
	if l.onReject == nil {
		l.onReject = func(string) {}
	}
	if l.onOverflow == nil {
		l.onOverflow = func() {}
	}
	return l
}

func (l *Listener) Active() int64 {
	return l.active.Load()
}

func (l *Listener) Accept() (net.Conn, error) {
	for {
		c, err := l.Listener.Accept()
		if err != nil {
			return nil, err
		}
		select {
		case l.slots <- struct{}{}:
			l.active.Add(1)
			return &Conn{Conn: c, l: l}, nil
		default:
			l.onOverflow()
			_ = c.Close()
		}
	}
}

func (l *Listener) release() {
	l.active.Add(-1)
	<-l.slots
}

type state int

const (
	stateHead state = iota
	stateBody
	statePassthrough
	stateRejected
)

type Conn struct {
	net.Conn
	l          *Listener
	mu         sync.Mutex
	buf        []byte
	ready      int
	state      state
	remaining  int64
	readErr    error
	rejectPath atomic.Pointer[string]
	closeOnce  sync.Once
}

type connKey struct{}

func ConnContext(ctx context.Context, c net.Conn) context.Context {
	if gc, ok := c.(*Conn); ok {
		return context.WithValue(ctx, connKey{}, gc)
	}
	return ctx
}

func IsRejection(r *http.Request) bool {
	c, ok := r.Context().Value(connKey{}).(*Conn)
	if !ok {
		return false
	}
	path := c.rejectPath.Load()
	return path != nil && r.RequestURI == *path
}

func (c *Conn) Read(p []byte) (int, error) {
	if len(p) == 0 {
		return 0, nil
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	for {
		if c.ready > 0 {
			n := copy(p, c.buf[:c.ready])
			c.consume(n)
			return n, nil
		}
		if c.state == stateRejected {
			return 0, io.EOF
		}
		if len(c.buf) > 0 && c.advance() {
			continue
		}
		if c.readErr != nil {
			return 0, c.readErr
		}
		if len(c.buf) == 0 && c.state != stateHead {
			return c.readDirect(p)
		}
		if err := c.fillHead(); err != nil {
			if isTimeout(err) {
				return 0, err
			}
			c.readErr = err
		}
	}
}

func (c *Conn) consume(n int) {
	c.ready -= n
	c.buf = c.buf[n:]
	if len(c.buf) == 0 {
		c.buf = nil
	}
}

func (c *Conn) readDirect(p []byte) (int, error) {
	if c.state == stateBody && int64(len(p)) > c.remaining {
		p = p[:c.remaining]
	}
	n, err := c.Conn.Read(p)
	if c.state == stateBody {
		c.remaining -= int64(n)
		if c.remaining == 0 {
			c.state = stateHead
		}
	}
	if n > 0 && err != nil {
		if !isTimeout(err) {
			c.readErr = err
		}
		return n, nil
	}
	return n, err
}

func (c *Conn) fillHead() error {
	if len(c.buf) >= c.l.limits.MaxRequestLine+c.l.limits.MaxHeaderBytes+readChunk {
		c.setRejected("headers_too_large")
		return nil
	}
	c.buf = slices.Grow(c.buf, readChunk)
	n, err := c.Conn.Read(c.buf[len(c.buf) : len(c.buf)+readChunk])
	c.buf = c.buf[:len(c.buf)+n]
	return err
}

func (c *Conn) advance() bool {
	switch c.state {
	case stateBody:
		k := min(int64(len(c.buf)), c.remaining)
		c.ready = int(k)
		c.remaining -= k
		if c.remaining == 0 {
			c.state = stateHead
		}
		return k > 0
	case statePassthrough:
		c.ready = len(c.buf)
		return c.ready > 0
	case stateRejected:
		return false
	default:
		h, err := ParseHead(c.buf, c.l.limits)
		if errors.Is(err, errIncomplete) {
			return false
		}
		if err != nil {
			reason := "invalid"
			var re *RejectError
			if errors.As(err, &re) {
				reason = re.Reason
			}
			c.setRejected(reason)
			return true
		}
		c.ready = h.Size
		switch h.Body {
		case BodyLength:
			c.state = stateBody
			c.remaining = h.ContentLength
		case BodyChunked:
			c.state = statePassthrough
		}
		return true
	}
}

func (c *Conn) setRejected(reason string) {
	token := make([]byte, 16)
	_, _ = rand.Read(token)
	path := rejectPrefix + hex.EncodeToString(token)
	c.rejectPath.Store(&path)
	c.buf = []byte("GET " + path + " HTTP/1.1\r\nHost: edge.invalid\r\nConnection: close\r\n\r\n")
	c.ready = len(c.buf)
	c.state = stateRejected
	c.l.onReject(reason)
}

func (c *Conn) CloseWrite() error {
	if cw, ok := c.Conn.(interface{ CloseWrite() error }); ok {
		return cw.CloseWrite()
	}
	return nil
}

func (c *Conn) Close() error {
	err := c.Conn.Close()
	c.closeOnce.Do(c.l.release)
	return err
}

func isTimeout(err error) bool {
	var ne net.Error
	return errors.As(err, &ne) && ne.Timeout()
}
