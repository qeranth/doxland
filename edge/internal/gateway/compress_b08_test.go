package gateway

import (
	"bufio"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"io"
	"net"
	"net/http"
	"testing"
	"time"
)

type brokenEncoder struct{ w io.Writer }

func (b *brokenEncoder) Write(p []byte) (int, error) { return len(p), nil }
func (b *brokenEncoder) Flush() error                { return nil }
func (b *brokenEncoder) Close() error                { return errors.New("encoder state broken") }
func (b *brokenEncoder) Reset(w io.Writer)           { b.w = w }

func swapEncoders(t *testing.T, get func(string) (encoder, bool)) {
	t.Helper()
	savedGet, savedRelease := encoderFor, releaseEncoder
	encoderFor = get
	releaseEncoder = func(string, encoder) {}
	t.Cleanup(func() { encoderFor, releaseEncoder = savedGet, savedRelease })
}

func TestClientAbortIsNotAnEncoderError(t *testing.T) {
	release := make(chan struct{})
	noise := make([]byte, 96<<10)
	_, _ = rand.Read(noise)
	chunk := base64.StdEncoding.EncodeToString(noise)
	h := newHarness(t, harnessOpts{webHandler: func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		for i := 0; i < 200; i++ {
			if _, err := io.WriteString(w, chunk); err != nil {
				return
			}
			w.(http.Flusher).Flush()
			if i == 2 {
				<-release
			}
		}
	}})
	c, err := net.Dial("tcp", h.addr)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = io.WriteString(c, "GET /archive HTTP/1.1\r\nHost: paste.test\r\nAccept-Encoding: br\r\n\r\n")
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil || resp.Header.Get("Content-Encoding") != "br" {
		t.Fatalf("no brotli answer: %v %v", err, resp)
	}
	_ = c.(*net.TCPConn).SetLinger(0)
	_ = c.Close()
	time.Sleep(50 * time.Millisecond)
	close(release)
	h.settle(t)
	if h.m.CompressErrors.Value("br") != 0 || h.m.CompressAborts.Value("br") != 1 {
		t.Fatalf("errors %v aborts %v", h.m.CompressErrors.Value("br"), h.m.CompressAborts.Value("br"))
	}
}

func TestEncoderFailureAfterHeadersIsCounted(t *testing.T) {
	swapEncoders(t, func(string) (encoder, bool) { return &brokenEncoder{}, true })
	h := newHarness(t, harnessOpts{})
	r := h.do(t, "GET", "/archive", nil, map[string]string{"Accept-Encoding": "br"})
	_ = readAll(t, r)
	h.settle(t)
	if r.Header.Get("Content-Encoding") != "br" || h.m.CompressErrors.Value("br") != 1 || h.m.CompressAborts.Value("br") != 0 {
		t.Fatalf("encoder failure: %q errors %v aborts %v", r.Header.Get("Content-Encoding"), h.m.CompressErrors.Value("br"), h.m.CompressAborts.Value("br"))
	}
}

func TestEncoderFailureBeforeHeadersFallsBackToIdentity(t *testing.T) {
	swapEncoders(t, func(string) (encoder, bool) { return nil, false })
	h := newHarness(t, harnessOpts{})
	r := h.do(t, "GET", "/archive", nil, map[string]string{"Accept-Encoding": "br"})
	if body := readAll(t, r); r.Header.Get("Content-Encoding") != "" || body != bigHTML {
		t.Fatalf("fallback answered %q with %d bytes", r.Header.Get("Content-Encoding"), len(body))
	}
	if h.m.Compression.Value(codingIdentity, "html", "encoder") != 1 || h.m.CompressErrors.Value("br") != 1 {
		t.Fatal("the fallback was not counted")
	}
}
