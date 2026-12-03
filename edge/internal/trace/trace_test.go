package trace

import (
	"net/http"
	"strconv"
	"strings"
	"testing"
)

const validParent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"

func TestParseTraceparent(t *testing.T) {
	p, ok := ParseTraceparent([]string{validParent})
	if !ok || p.TraceID.String() != "4bf92f3577b34da6a3ce929d0e0e4736" || p.SpanID.String() != "00f067aa0ba902b7" || !p.Sampled() {
		t.Fatalf("valid traceparent: %+v %v", p, ok)
	}
	if p, ok := ParseTraceparent([]string{"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00"}); !ok || p.Sampled() {
		t.Fatalf("unsampled traceparent: %+v %v", p, ok)
	}
	for _, bad := range [][]string{
		nil,
		{""},
		{validParent, validParent},
		{"01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"},
		{"ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"},
		{"00-00000000000000000000000000000000-00f067aa0ba902b7-01"},
		{"00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01"},
		{"00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01"},
		{"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-1"},
		{"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-extra"},
		{"00_4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"},
		{"00-4bf92f3577b34da6a3ce929d0e0e473g-00f067aa0ba902b7-01"},
		{"00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0x"},
		{" 00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"},
	} {
		if _, ok := ParseTraceparent(bad); ok {
			t.Errorf("accepted %q", bad)
		}
	}
}

func TestParseTracestate(t *testing.T) {
	cases := map[string]string{
		"rojo=00f067aa0ba902b7":                     "rojo=00f067aa0ba902b7",
		"rojo=00f067aa0ba902b7 , congo=t61rcWkgMzE": "rojo=00f067aa0ba902b7,congo=t61rcWkgMzE",
		"tenant1@vendor=x,,  ,a-b_c*d/e=1":          "tenant1@vendor=x,a-b_c*d/e=1",
		"k=value with spaces":                       "k=value with spaces",
		"1tenant@sys=v":                             "1tenant@sys=v",
		"k= leading":                                "k= leading",
	}
	for in, want := range cases {
		got, ok := ParseTracestate([]string{in})
		if !ok || got != want {
			t.Errorf("%q: got %q %v, want %q", in, got, ok, want)
		}
	}
	if got, ok := ParseTracestate([]string{"a=1", "b=2"}); !ok || got != "a=1,b=2" {
		t.Errorf("combined headers: %q %v", got, ok)
	}
	many := make([]string, 33)
	for i := range many {
		many[i] = "k" + strconv.Itoa(i) + "=v"
	}
	for _, bad := range []string{
		"",
		" , ",
		"Rojo=1",
		"1abc=1",
		"k=",
		"k=a,b",
		"k=a=b",
		"k=café",
		"k=\x01",
		"noequals",
		"a=1,a=2",
		"tenant@=v",
		"tenant@Sys=v",
		"tenant@sys" + strings.Repeat("x", 14) + "=v",
		strings.Join(many, ","),
		"k=" + strings.Repeat("v", 257),
		strings.Repeat("a", 257) + "=v",
		"k=" + strings.Repeat("v", 511),
	} {
		if got, ok := ParseTracestate([]string{bad}); ok {
			t.Errorf("accepted %q as %q", bad, got)
		}
	}
	if _, ok := ParseTracestate([]string{strings.Repeat("a", 255) + "=v", strings.Repeat("b", 255) + "=v"}); ok {
		t.Error("combined value over 512 bytes accepted")
	}
	if _, ok := ParseTracestate(many[:32]); !ok {
		t.Error("32 members refused")
	}
}

func TestSampler(t *testing.T) {
	for _, r := range []float64{-0.1, 1.01} {
		if _, err := NewSampler(r); err == nil {
			t.Errorf("ratio %v accepted", r)
		}
	}
	never, _ := NewSampler(0)
	always, _ := NewSampler(1)
	half, _ := NewSampler(0.5)
	hits := 0
	for range 4000 {
		id := newTraceID()
		if never.Sample(id) {
			t.Fatal("ratio 0 sampled")
		}
		if !always.Sample(id) {
			t.Fatal("ratio 1 did not sample")
		}
		if half.Sample(id) {
			hits++
		}
		again := id
		if half.Sample(again) != half.Sample(id) {
			t.Fatal("sampling is not deterministic per trace id")
		}
	}
	if hits < 1700 || hits > 2300 {
		t.Fatalf("ratio 0.5 sampled %d of 4000", hits)
	}
	var low, high TraceID
	high[8] = 0xff
	if !half.Sample(low) || half.Sample(high) {
		t.Fatal("threshold compares the wrong bits")
	}
}

func TestTracerStart(t *testing.T) {
	never, _ := NewSampler(0)
	always, _ := NewSampler(1)
	h := http.Header{}
	h.Set("Traceparent", validParent)
	h.Set("Tracestate", "rojo=1, congo=2")

	kept := NewTracer(never).Start(h, true)
	if kept.TraceID.String() != "4bf92f3577b34da6a3ce929d0e0e4736" || kept.Parent.String() != "00f067aa0ba902b7" || !kept.Sampled || kept.Tracestate != "rojo=1,congo=2" {
		t.Fatalf("trusted parent not continued: %+v", kept)
	}
	if kept.SpanID.IsZero() || kept.SpanID == kept.Parent {
		t.Fatal("edge span id must be fresh")
	}
	if got := kept.Traceparent(); !strings.HasPrefix(got, "00-4bf92f3577b34da6a3ce929d0e0e4736-") || !strings.HasSuffix(got, "-01") || strings.Contains(got, "00f067aa0ba902b7") {
		t.Fatalf("upstream traceparent %q", got)
	}
	if _, ok := ParseTraceparent([]string{kept.Traceparent()}); !ok {
		t.Fatal("emitted traceparent does not parse")
	}

	fresh := NewTracer(never).Start(h, false)
	if fresh.TraceID.String() == "4bf92f3577b34da6a3ce929d0e0e4736" || !fresh.Parent.IsZero() || fresh.Sampled || fresh.Tracestate != "" {
		t.Fatalf("untrusted parent continued: %+v", fresh)
	}
	if !NewTracer(always).Start(h, false).Sampled {
		t.Fatal("root trace not sampled at ratio 1")
	}

	unsampled := http.Header{}
	unsampled.Set("Traceparent", "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00")
	if NewTracer(always).Start(unsampled, true).Sampled {
		t.Fatal("unsampled parent flag not inherited")
	}

	badParent := http.Header{}
	badParent.Set("Traceparent", "00-00000000000000000000000000000000-00f067aa0ba902b7-01")
	badParent.Set("Tracestate", "rojo=1")
	if s := NewTracer(never).Start(badParent, true); s.Tracestate != "" || !s.Parent.IsZero() || s.Sampled {
		t.Fatalf("tracestate kept without a valid parent: %+v", s)
	}

	badState := http.Header{}
	badState.Set("Traceparent", validParent)
	badState.Set("Tracestate", "Bad=1")
	if s := NewTracer(never).Start(badState, true); s.Tracestate != "" || s.Parent.IsZero() {
		t.Fatalf("invalid tracestate kept: %+v", s)
	}

	var nilTracer *Tracer
	if s := nilTracer.Start(http.Header{}, false); s.TraceID.IsZero() || s.SpanID.IsZero() || s.Sampled {
		t.Fatalf("nil tracer: %+v", s)
	}
}

func FuzzParseTraceparent(f *testing.F) {
	f.Add(validParent)
	f.Add("00-00000000000000000000000000000000-0000000000000000-00")
	f.Add("ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01")
	f.Fuzz(func(t *testing.T, in string) {
		p, ok := ParseTraceparent([]string{in})
		if !ok {
			return
		}
		if p.TraceID.IsZero() || p.SpanID.IsZero() {
			t.Fatalf("zero id accepted from %q", in)
		}
		s := Span{TraceID: p.TraceID, SpanID: p.SpanID, Sampled: p.Sampled()}
		if in[:53] != s.Traceparent()[:53] {
			t.Fatalf("round trip of %q gave %q", in, s.Traceparent())
		}
	})
}

func FuzzParseTracestate(f *testing.F) {
	f.Add("rojo=00f067aa0ba902b7,congo=t61rcWkgMzE")
	f.Add("a@b=c, ,d=e")
	f.Fuzz(func(t *testing.T, in string) {
		out, ok := ParseTracestate([]string{in})
		if !ok {
			return
		}
		if len(out) > maxTracestate || len(strings.Split(out, ",")) > maxStateMembers {
			t.Fatalf("over limits: %q", out)
		}
		for i := 0; i < len(out); i++ {
			if out[i] < 0x20 || out[i] > 0x7e {
				t.Fatalf("control or non-ASCII byte kept: %q", out)
			}
		}
		again, ok := ParseTracestate([]string{out})
		if !ok || again != out {
			t.Fatalf("normalisation is not stable: %q -> %q", out, again)
		}
	})
}
