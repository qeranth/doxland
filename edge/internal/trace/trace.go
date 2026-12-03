package trace

import (
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"math"
	"net/http"
	"strings"
)

const (
	version          = "00"
	traceparentLen   = 55
	maxTracestate    = 512
	maxStateMembers  = 32
	maxSimpleKey     = 256
	maxTenantID      = 241
	maxSystemID      = 14
	maxStateValueLen = 256
	flagSampled      = 0x01
)

type TraceID [16]byte

type SpanID [8]byte

func (t TraceID) String() string { return hex.EncodeToString(t[:]) }

func (s SpanID) String() string { return hex.EncodeToString(s[:]) }

func (t TraceID) IsZero() bool { return t == TraceID{} }

func (s SpanID) IsZero() bool { return s == SpanID{} }

type Parent struct {
	TraceID TraceID
	SpanID  SpanID
	Flags   byte
}

func (p Parent) Sampled() bool { return p.Flags&flagSampled != 0 }

func ParseTraceparent(values []string) (Parent, bool) {
	if len(values) != 1 {
		return Parent{}, false
	}
	v := values[0]
	if len(v) != traceparentLen || v[2] != '-' || v[35] != '-' || v[52] != '-' || v[:2] != version {
		return Parent{}, false
	}
	var p Parent
	if !decodeLowerHex(p.TraceID[:], v[3:35]) || !decodeLowerHex(p.SpanID[:], v[36:52]) {
		return Parent{}, false
	}
	var flags [1]byte
	if !decodeLowerHex(flags[:], v[53:55]) {
		return Parent{}, false
	}
	if p.TraceID.IsZero() || p.SpanID.IsZero() {
		return Parent{}, false
	}
	p.Flags = flags[0]
	return p, true
}

func decodeLowerHex(dst []byte, s string) bool {
	if len(s) != 2*len(dst) {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	_, err := hex.Decode(dst, []byte(s))
	return err == nil
}

func ParseTracestate(values []string) (string, bool) {
	if len(values) == 0 {
		return "", false
	}
	total := len(values) - 1
	for _, v := range values {
		total += len(v)
		if total > maxTracestate {
			return "", false
		}
	}
	members := make([]string, 0, 4)
	seen := make(map[string]struct{}, 4)
	for _, v := range values {
		for item := range strings.SplitSeq(v, ",") {
			item = strings.Trim(item, " \t")
			if item == "" {
				continue
			}
			key, value, ok := strings.Cut(item, "=")
			if !ok || !validStateKey(key) || !validStateValue(value) {
				return "", false
			}
			if _, dup := seen[key]; dup {
				return "", false
			}
			seen[key] = struct{}{}
			members = append(members, item)
			if len(members) > maxStateMembers {
				return "", false
			}
		}
	}
	if len(members) == 0 {
		return "", false
	}
	return strings.Join(members, ","), true
}

func isLcalpha(c byte) bool { return c >= 'a' && c <= 'z' }

func isKeyChar(c byte) bool {
	return isLcalpha(c) || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '*' || c == '/'
}

func validKeyPart(s string, first func(byte) bool, max int) bool {
	if s == "" || len(s) > max || !first(s[0]) {
		return false
	}
	for i := 1; i < len(s); i++ {
		if !isKeyChar(s[i]) {
			return false
		}
	}
	return true
}

func validStateKey(key string) bool {
	tenant, system, multi := strings.Cut(key, "@")
	if !multi {
		return validKeyPart(key, isLcalpha, maxSimpleKey)
	}
	tenantFirst := func(c byte) bool { return isLcalpha(c) || (c >= '0' && c <= '9') }
	return validKeyPart(tenant, tenantFirst, maxTenantID) && validKeyPart(system, isLcalpha, maxSystemID)
}

func validStateValue(v string) bool {
	if v == "" || len(v) > maxStateValueLen || v[len(v)-1] == ' ' {
		return false
	}
	for i := 0; i < len(v); i++ {
		c := v[i]
		if c < 0x20 || c > 0x7e || c == ',' || c == '=' {
			return false
		}
	}
	return true
}

type Sampler struct {
	threshold uint64
	always    bool
}

var ErrInvalidRatio = errors.New("trace sample ratio must be a number between 0 and 1")

func NewSampler(ratio float64) (Sampler, error) {
	if math.IsNaN(ratio) || ratio < 0 || ratio > 1 {
		return Sampler{}, ErrInvalidRatio
	}
	if ratio == 1 {
		return Sampler{always: true}, nil
	}
	return Sampler{threshold: uint64(ratio * (1 << 63))}, nil
}

func (s Sampler) Sample(id TraceID) bool {
	if s.always {
		return true
	}
	return binary.BigEndian.Uint64(id[8:])>>1 < s.threshold
}

type Span struct {
	TraceID    TraceID
	SpanID     SpanID
	Parent     SpanID
	Sampled    bool
	Tracestate string
}

func (s Span) Traceparent() string {
	flags := "00"
	if s.Sampled {
		flags = "01"
	}
	return version + "-" + s.TraceID.String() + "-" + s.SpanID.String() + "-" + flags
}

type Tracer struct {
	sampler Sampler
}

func NewTracer(sampler Sampler) *Tracer {
	return &Tracer{sampler: sampler}
}

func (t *Tracer) Start(h http.Header, trusted bool) Span {
	span := Span{SpanID: newSpanID()}
	if trusted {
		if parent, ok := ParseTraceparent(h.Values("Traceparent")); ok {
			span.TraceID = parent.TraceID
			span.Parent = parent.SpanID
			span.Sampled = parent.Sampled()
			if state, ok := ParseTracestate(h.Values("Tracestate")); ok {
				span.Tracestate = state
			}
			for span.SpanID == parent.SpanID {
				span.SpanID = newSpanID()
			}
			return span
		}
	}
	span.TraceID = newTraceID()
	span.Sampled = t != nil && t.sampler.Sample(span.TraceID)
	return span
}

func newTraceID() TraceID {
	var id TraceID
	for id.IsZero() {
		_, _ = rand.Read(id[:])
	}
	return id
}

func newSpanID() SpanID {
	var id SpanID
	for id.IsZero() {
		_, _ = rand.Read(id[:])
	}
	return id
}
