package framing

import (
	"bufio"
	"bytes"
	"errors"
	"net/http"
	"strings"
	"testing"
)

var testLimits = Limits{MaxRequestLine: 4160, MaxHeaderBytes: 16384, MaxHeaders: 100}

func TestParseHeadAccepts(t *testing.T) {
	cases := []struct {
		name string
		in   string
		body BodyKind
		cl   int64
	}{
		{"get", "GET / HTTP/1.1\r\nHost: a\r\n\r\n", BodyNone, 0},
		{"bare lf", "GET / HTTP/1.1\nHost: a\n\n", BodyNone, 0},
		{"post length", "POST /new HTTP/1.1\r\nHost: a\r\nContent-Length: 12\r\n\r\n", BodyLength, 12},
		{"zero length", "POST /new HTTP/1.1\r\nHost: a\r\nContent-Length: 0\r\n\r\n", BodyNone, 0},
		{"chunked", "POST /new HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: Chunked \r\n\r\n", BodyChunked, 0},
		{"http10", "GET / HTTP/1.0\r\n\r\n", BodyNone, 0},
		{"obs text", "GET / HTTP/1.1\r\nHost: a\r\nX-A: caf\xc3\xa9\r\n\r\n", BodyNone, 0},
		{"empty value", "GET / HTTP/1.1\r\nHost: a\r\nX-A:\r\n\r\n", BodyNone, 0},
	}
	for _, c := range cases {
		h, err := ParseHead([]byte(c.in+"trailing"), testLimits)
		if err != nil {
			t.Errorf("%s: %v", c.name, err)
			continue
		}
		if h.Size != len(c.in) || h.Body != c.body || h.ContentLength != c.cl {
			t.Errorf("%s: got %+v", c.name, h)
		}
	}
}

func TestParseHeadRejects(t *testing.T) {
	many := strings.Repeat("X-A: b\r\n", 101)
	big := "X-Big: " + strings.Repeat("a", 16400) + "\r\n"
	cases := map[string]string{
		"cl and te":          "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n",
		"te and cl":          "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nContent-Length: 3\r\n\r\n",
		"te gzip":            "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip, chunked\r\n\r\n",
		"te identity":        "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: identity\r\n\r\n",
		"two te":             "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n",
		"two cl":             "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\ncontent-length: 3\r\n\r\n",
		"cl list":            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3, 3\r\n\r\n",
		"cl sign":            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: +3\r\n\r\n",
		"cl empty":           "POST / HTTP/1.1\r\nHost: a\r\nContent-Length:\r\n\r\n",
		"cl huge":            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 9999999999999999999\r\n\r\n",
		"te http10":          "POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n",
		"obs fold":           "GET / HTTP/1.1\r\nHost: a\r\nX-A: b\r\n c\r\n\r\n",
		"space before colon": "GET / HTTP/1.1\r\nHost : a\r\n\r\n",
		"no colon":           "GET / HTTP/1.1\r\nHost a\r\n\r\n",
		"ctl in value":       "GET / HTTP/1.1\r\nHost: a\x01\r\n\r\n",
		"bare cr":            "GET / HTTP/1.1\r\nHost: a\rb\r\n\r\n",
		"nul in value":       "GET / HTTP/1.1\r\nHost: a\x00\r\n\r\n",
		"too many headers":   "GET / HTTP/1.1\r\nHost: a\r\n" + many + "\r\n",
		"headers too large":  "GET / HTTP/1.1\r\nHost: a\r\n" + big + "\r\n",
		"version":            "GET / HTTP/1.2\r\nHost: a\r\n\r\n",
		"h2 preface":         "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n",
		"lowercase version":  "GET / http/1.1\r\nHost: a\r\n\r\n",
		"space in target":    "GET /a b HTTP/1.1\r\nHost: a\r\n\r\n",
		"double space":       "GET  / HTTP/1.1\r\nHost: a\r\n\r\n",
		"empty line first":   "\r\nGET / HTTP/1.1\r\nHost: a\r\n\r\n",
		"high byte target":   "GET /\xff HTTP/1.1\r\nHost: a\r\n\r\n",
		"bad method":         "G(T / HTTP/1.1\r\nHost: a\r\n\r\n",
		"long line":          "GET /" + strings.Repeat("a", 4200) + " HTTP/1.1\r\nHost: a\r\n\r\n",
	}
	for name, in := range cases {
		_, err := ParseHead([]byte(in), testLimits)
		var re *RejectError
		if !errors.As(err, &re) {
			t.Errorf("%s: got %v, want rejection", name, err)
		}
	}
}

func TestParseHeadIncomplete(t *testing.T) {
	for _, in := range []string{"", "GET / HTTP/1.1", "GET / HTTP/1.1\r\nHost: a\r\n", "GET / HTTP/1.1\r\nHost: a\r\n\r"} {
		if _, err := ParseHead([]byte(in), testLimits); !errors.Is(err, errIncomplete) {
			t.Errorf("%q: got %v", in, err)
		}
	}
	if _, err := ParseHead([]byte(strings.Repeat("a", 5000)), testLimits); err == nil || errors.Is(err, errIncomplete) {
		t.Errorf("unterminated long line: %v", err)
	}
	partial := "GET / HTTP/1.1\r\n" + strings.Repeat("X-A: b\r\n", 3000)
	if _, err := ParseHead([]byte(partial), testLimits); err == nil || errors.Is(err, errIncomplete) {
		t.Errorf("oversized partial headers: %v", err)
	}
}

func FuzzParseHead(f *testing.F) {
	seeds := []string{
		"GET / HTTP/1.1\r\nHost: a\r\n\r\n",
		"POST /new HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\n\r\nbody",
		"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n",
		"GET / HTTP/1.0\nX: y\n\n",
		"GET /x HTTP/1.1\r\nHost: a\r\nX: \tv\t\r\n\r\n",
	}
	for _, s := range seeds {
		f.Add([]byte(s))
	}
	f.Fuzz(func(t *testing.T, in []byte) {
		h, err := ParseHead(in, testLimits)
		if err != nil {
			return
		}
		if h.Size <= 0 || h.Size > len(in) {
			t.Fatalf("size %d of %d", h.Size, len(in))
		}
		if h.Size > testLimits.MaxRequestLine+testLimits.MaxHeaderBytes+4 {
			t.Fatalf("head of %d bytes accepted", h.Size)
		}
		if h.Body == BodyLength && h.ContentLength <= 0 {
			t.Fatalf("length body with %d", h.ContentLength)
		}
		te, cl := 0, 0
		for _, line := range bytes.Split(bytes.ToLower(in[:h.Size]), []byte("\n"))[1:] {
			if bytes.HasPrefix(line, []byte("transfer-encoding:")) {
				te++
			}
			if bytes.HasPrefix(line, []byte("content-length:")) {
				cl++
			}
		}
		if te > 1 || cl > 1 || (te > 0 && cl > 0) {
			t.Fatalf("ambiguous framing accepted: te=%d cl=%d", te, cl)
		}
		br := bufio.NewReaderSize(bytes.NewReader(in), 64<<10)
		req, rerr := http.ReadRequest(br)
		if rerr != nil {
			return
		}
		consumed := len(in) - br.Buffered()
		if consumed != h.Size {
			t.Fatalf("go consumed %d head bytes, guard %d", consumed, h.Size)
		}
		switch h.Body {
		case BodyChunked:
			if req.ContentLength != -1 || len(req.TransferEncoding) != 1 {
				t.Fatalf("chunked mismatch: %d %v", req.ContentLength, req.TransferEncoding)
			}
		case BodyLength:
			if req.ContentLength != h.ContentLength || len(req.TransferEncoding) != 0 {
				t.Fatalf("length mismatch: %d vs %d", req.ContentLength, h.ContentLength)
			}
		case BodyNone:
			if req.ContentLength != 0 || len(req.TransferEncoding) != 0 {
				t.Fatalf("none mismatch: %d %v", req.ContentLength, req.TransferEncoding)
			}
		}
	})
}
