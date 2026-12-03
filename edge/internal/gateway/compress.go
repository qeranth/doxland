package gateway

import (
	"compress/gzip"
	"io"
	"mime"
	"net/http"
	"strconv"
	"strings"
	"sync"

	"github.com/andybalholm/brotli"
)

const (
	minCompressBytes       = 256
	gzipLevel              = 6
	brotliQuality          = 5
	codingBr               = "br"
	codingGzip             = "gzip"
	codingIdentity         = "identity"
	compressHeader         = "X-Doxland-Compress"
	maxAcceptEncodingBytes = 256
)

type encoder interface {
	io.Writer
	Flush() error
	Close() error
	Reset(io.Writer)
}

var (
	gzipPool = sync.Pool{New: func() any {
		w, err := gzip.NewWriterLevel(io.Discard, gzipLevel)
		if err != nil {
			panic(err)
		}
		return w
	}}
	brotliPool = sync.Pool{New: func() any {
		return brotli.NewWriterLevel(io.Discard, brotliQuality)
	}}
)

func encoderPool(coding string) *sync.Pool {
	if coding == codingBr {
		return &brotliPool
	}
	return &gzipPool
}

var encoderFor = func(coding string) (encoder, bool) {
	enc, ok := encoderPool(coding).Get().(encoder)
	return enc, ok
}

var releaseEncoder = func(coding string, enc encoder) {
	encoderPool(coding).Put(enc)
}

type sink struct {
	w   io.Writer
	err error
}

func (s *sink) Write(p []byte) (int, error) {
	n, err := s.w.Write(p)
	if err != nil && s.err == nil {
		s.err = err
	}
	return n, err
}

var compressibleTypes = map[string]string{
	"text/html":                 "html",
	navType:                     "nav",
	"application/json":          "json",
	"application/manifest+json": "json",
	"text/plain":                "other",
	"text/css":                  "other",
	"text/javascript":           "other",
	"application/javascript":    "other",
	"application/yaml":          "other",
	"application/xml":           "other",
	"application/atom+xml":      "other",
	"application/wasm":          "other",
	"image/svg+xml":             "other",
}

func parseQuality(s string) (float64, bool) {
	if s == "" || len(s) > 5 || (s[0] != '0' && s[0] != '1') {
		return 0, false
	}
	if len(s) > 1 {
		if s[1] != '.' || len(s) == 2 {
			return 0, false
		}
		for i := 2; i < len(s); i++ {
			if s[i] < '0' || s[i] > '9' || (s[0] == '1' && s[i] != '0') {
				return 0, false
			}
		}
	}
	f, err := strconv.ParseFloat(s, 64)
	return f, err == nil
}

func parseAcceptEncoding(values []string) map[string]float64 {
	out := map[string]float64{}
	for _, v := range values {
		for item := range strings.SplitSeq(v, ",") {
			name, params, _ := strings.Cut(strings.TrimSpace(item), ";")
			name = strings.ToLower(strings.TrimSpace(name))
			if name == "" {
				continue
			}
			q := 1.0
			for p := range strings.SplitSeq(params, ";") {
				k, val, ok := strings.Cut(strings.TrimSpace(p), "=")
				if !ok || strings.ToLower(strings.TrimSpace(k)) != "q" {
					continue
				}
				f, valid := parseQuality(strings.TrimSpace(val))
				if !valid {
					f = 0
				}
				q = f
			}
			if name == "x-gzip" {
				if _, explicit := out["gzip"]; explicit {
					continue
				}
				name = "gzip"
			}
			out[name] = q
		}
	}
	return out
}

func codingQuality(q map[string]float64, name string) float64 {
	if v, ok := q[name]; ok {
		return v
	}
	if v, ok := q["*"]; ok {
		return v
	}
	return 0
}

func withinLimit(values []string) bool {
	total := len(values) - 1
	for _, v := range values {
		total += len(v)
	}
	return total <= maxAcceptEncodingBytes
}

func chooseCoding(values []string) string {
	if len(values) == 0 || !withinLimit(values) {
		return ""
	}
	q := parseAcceptEncoding(values)
	best, bestQ := "", 0.0
	for _, c := range []string{codingBr, codingGzip} {
		if v := codingQuality(q, c); v > bestQ {
			best, bestQ = c, v
		}
	}
	return best
}

func acceptsGzip(h http.Header) bool {
	values := h.Values("Accept-Encoding")
	return len(values) > 0 && withinLimit(values) && codingQuality(parseAcceptEncoding(values), codingGzip) > 0
}

func normalizeAcceptEncoding(values []string) string {
	if len(values) == 0 || !withinLimit(values) {
		return ""
	}
	q := parseAcceptEncoding(values)
	zstd, gz := codingQuality(q, "zstd") > 0, codingQuality(q, codingGzip) > 0
	switch {
	case zstd && gz:
		return "zstd, gzip"
	case zstd:
		return "zstd"
	case gz:
		return "gzip"
	default:
		return ""
	}
}

func compressibleStatus(code int) bool {
	return code == http.StatusOK || (code >= http.StatusBadRequest && code != http.StatusRequestedRangeNotSatisfiable)
}

type compressor struct {
	http.ResponseWriter
	m        *Metrics
	st       *requestState
	eligible bool
	coding   string
	head     bool
	decided  bool
	active   string
	enc      encoder
	out      sink
	reported bool
	observe  func([]byte)
}

func (c *compressor) WriteHeader(code int) {
	if code < http.StatusOK {
		c.ResponseWriter.WriteHeader(code)
		return
	}
	if !c.decided {
		c.decide(code)
	}
	c.ResponseWriter.WriteHeader(code)
}

func (c *compressor) decide(code int) {
	c.decided = true
	h := c.Header()
	if !c.eligible || h.Get("Content-Encoding") != "" || code == http.StatusNotModified {
		return
	}
	mt, _, err := mime.ParseMediaType(h.Get("Content-Type"))
	class, known := compressibleTypes[mt]
	if err != nil || !known {
		return
	}
	if c.st.rt.asset {
		class = "asset"
	}
	addVary(h, "Accept-Encoding")
	switch {
	case c.st.noCompress:
		c.m.Compression.Inc(codingIdentity, class, "secret")
		return
	case c.coding == "", c.head, !compressibleStatus(code):
		c.m.Compression.Inc(codingIdentity, class, "not_accepted")
		return
	}
	if cl := h.Get("Content-Length"); cl != "" {
		if n, err := strconv.ParseInt(cl, 10, 64); err == nil && n < minCompressBytes {
			c.m.Compression.Inc(codingIdentity, class, "small")
			return
		}
	}
	enc, ok := encoderFor(c.coding)
	if !ok || enc == nil {
		c.m.CompressErrors.Inc(c.coding)
		c.m.Compression.Inc(codingIdentity, class, "encoder")
		return
	}
	h.Del("Content-Length")
	h.Del("Accept-Ranges")
	h.Set("Content-Encoding", c.coding)
	if etag := h.Get("Etag"); etag != "" && !strings.HasPrefix(etag, "W/") {
		h.Set("Etag", "W/"+etag)
	}
	c.out = sink{w: c.ResponseWriter}
	enc.Reset(&c.out)
	c.enc, c.active = enc, c.coding
	c.m.Compression.Inc(c.coding, class, "compressed")
}

func (c *compressor) failed(err error) {
	if err == nil || c.reported {
		return
	}
	c.reported = true
	if c.out.err != nil {
		c.m.CompressAborts.Inc(c.active)
		return
	}
	c.m.CompressErrors.Inc(c.active)
}

func (c *compressor) Write(b []byte) (int, error) {
	if !c.decided {
		c.WriteHeader(http.StatusOK)
	}
	if c.observe != nil {
		c.observe(b)
	}
	if c.enc != nil {
		return c.enc.Write(b)
	}
	return c.ResponseWriter.Write(b)
}

func (c *compressor) Flush() {
	if c.enc != nil {
		c.failed(c.enc.Flush())
	}
	_ = http.NewResponseController(c.ResponseWriter).Flush()
}

func (c *compressor) Unwrap() http.ResponseWriter {
	return c.ResponseWriter
}

func (c *compressor) finish() {
	if c.enc == nil {
		return
	}
	c.failed(c.enc.Close())
	c.enc.Reset(io.Discard)
	releaseEncoder(c.active, c.enc)
	c.enc = nil
}
