package framing

import (
	"bytes"
	"errors"
)

type Limits struct {
	MaxRequestLine int
	MaxHeaderBytes int
	MaxHeaders     int
}

type BodyKind int

const (
	BodyNone BodyKind = iota
	BodyLength
	BodyChunked
)

type Head struct {
	Size          int
	Body          BodyKind
	ContentLength int64
}

type RejectError struct {
	Reason string
}

func (e *RejectError) Error() string {
	return "rejected request framing: " + e.Reason
}

var errIncomplete = errors.New("incomplete head")

const maxContentLengthDigits = 18

func reject(reason string) error {
	return &RejectError{Reason: reason}
}

func ParseHead(buf []byte, lim Limits) (Head, error) {
	pos := 0
	line, next, ok := nextLine(buf, pos)
	if !ok {
		if len(buf) > lim.MaxRequestLine {
			return Head{}, reject("request_line_too_long")
		}
		return Head{}, errIncomplete
	}
	if len(line) > lim.MaxRequestLine {
		return Head{}, reject("request_line_too_long")
	}
	http10, err := parseRequestLine(line)
	if err != nil {
		return Head{}, err
	}
	pos = next
	headerStart := pos
	headers := 0
	contentLengths := 0
	transferEncodings := 0
	var contentLength int64
	chunked := false
	for {
		line, next, ok = nextLine(buf, pos)
		if !ok {
			if len(buf)-headerStart > lim.MaxHeaderBytes+len("\r\n") {
				return Head{}, reject("headers_too_large")
			}
			return Head{}, errIncomplete
		}
		pos = next
		if len(line) == 0 {
			break
		}
		if next-headerStart > lim.MaxHeaderBytes {
			return Head{}, reject("headers_too_large")
		}
		headers++
		if headers > lim.MaxHeaders {
			return Head{}, reject("too_many_headers")
		}
		if line[0] == ' ' || line[0] == '\t' {
			return Head{}, reject("obsolete_line_folding")
		}
		name, value, found := bytes.Cut(line, []byte{':'})
		if !found || len(name) == 0 || !isToken(name) {
			return Head{}, reject("invalid_header_name")
		}
		if !validFieldValue(value) {
			return Head{}, reject("invalid_header_value")
		}
		value = trimOWS(value)
		switch {
		case asciiEqualFold(name, "content-length"):
			contentLengths++
			n, ok := parseContentLength(value)
			if !ok {
				return Head{}, reject("invalid_content_length")
			}
			contentLength = n
		case asciiEqualFold(name, "transfer-encoding"):
			transferEncodings++
			if !asciiEqualFold(value, "chunked") {
				return Head{}, reject("unsupported_transfer_encoding")
			}
			chunked = true
		}
	}
	switch {
	case contentLengths > 1:
		return Head{}, reject("duplicate_content_length")
	case transferEncodings > 1:
		return Head{}, reject("duplicate_transfer_encoding")
	case transferEncodings > 0 && contentLengths > 0:
		return Head{}, reject("content_length_with_transfer_encoding")
	case transferEncodings > 0 && http10:
		return Head{}, reject("transfer_encoding_http10")
	}
	h := Head{Size: pos}
	switch {
	case chunked:
		h.Body = BodyChunked
	case contentLengths == 1 && contentLength > 0:
		h.Body = BodyLength
		h.ContentLength = contentLength
	}
	return h, nil
}

func nextLine(buf []byte, pos int) ([]byte, int, bool) {
	i := bytes.IndexByte(buf[pos:], '\n')
	if i < 0 {
		return nil, 0, false
	}
	line := buf[pos : pos+i]
	if n := len(line); n > 0 && line[n-1] == '\r' {
		line = line[:n-1]
	}
	return line, pos + i + 1, true
}

func parseRequestLine(line []byte) (bool, error) {
	method, rest, ok := bytes.Cut(line, []byte{' '})
	if !ok || len(method) == 0 || !isToken(method) {
		return false, reject("invalid_request_line")
	}
	target, version, ok := bytes.Cut(rest, []byte{' '})
	if !ok || len(target) == 0 {
		return false, reject("invalid_request_line")
	}
	for _, c := range target {
		if c < 0x21 || c > 0x7e {
			return false, reject("invalid_request_target")
		}
	}
	switch string(version) {
	case "HTTP/1.1":
		return false, nil
	case "HTTP/1.0":
		return true, nil
	default:
		return false, reject("unsupported_version")
	}
}

func parseContentLength(v []byte) (int64, bool) {
	if len(v) == 0 || len(v) > maxContentLengthDigits {
		return 0, false
	}
	var n int64
	for _, c := range v {
		if c < '0' || c > '9' {
			return 0, false
		}
		n = n*10 + int64(c-'0')
	}
	return n, true
}

func isToken(b []byte) bool {
	for _, c := range b {
		if !isTchar(c) {
			return false
		}
	}
	return true
}

func isTchar(c byte) bool {
	switch {
	case c >= 'a' && c <= 'z', c >= 'A' && c <= 'Z', c >= '0' && c <= '9':
		return true
	}
	switch c {
	case '!', '#', '$', '%', '&', '\'', '*', '+', '-', '.', '^', '_', '`', '|', '~':
		return true
	}
	return false
}

func validFieldValue(v []byte) bool {
	for _, c := range v {
		if c == '\t' {
			continue
		}
		if c < 0x20 || c == 0x7f {
			return false
		}
	}
	return true
}

func trimOWS(v []byte) []byte {
	return bytes.Trim(v, " \t")
}

func asciiEqualFold(b []byte, lower string) bool {
	if len(b) != len(lower) {
		return false
	}
	for i := range b {
		c := b[i]
		if c >= 'A' && c <= 'Z' {
			c += 'a' - 'A'
		}
		if c != lower[i] {
			return false
		}
	}
	return true
}
