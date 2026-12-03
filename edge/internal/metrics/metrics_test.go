package metrics

import (
	"math"
	"strings"
	"sync"
	"testing"
)

func TestExposition(t *testing.T) {
	r := NewRegistry()
	c := r.NewCounterVec("doxland_test_requests_total", "Requests.", "upstream", "status_class")
	g := r.NewGauge("doxland_test_inflight", "In flight.")
	h := r.NewHistogramVec("doxland_test_seconds", "Durations.", []float64{0.5, 0.1, 1}, "upstream")
	plain := r.NewCounterVec("doxland_test_plain_total", "Plain.")
	c.Inc("web", "2xx")
	c.Add(2, "core", "5xx")
	c.Inc("we\"b\n", "4xx")
	g.Add(3)
	g.Add(-1)
	h.Observe(0.05, "web")
	h.Observe(0.7, "web")
	h.Observe(-1, "web")
	_ = plain
	var b strings.Builder
	if _, err := r.WriteTo(&b); err != nil {
		t.Fatal(err)
	}
	out := b.String()
	for _, want := range []string{
		"# TYPE doxland_test_requests_total counter\n",
		`doxland_test_requests_total{upstream="core",status_class="5xx"} 2` + "\n",
		`doxland_test_requests_total{upstream="web",status_class="2xx"} 1` + "\n",
		`doxland_test_requests_total{upstream="we\"b\n",status_class="4xx"} 1` + "\n",
		"doxland_test_inflight 2\n",
		`doxland_test_seconds_bucket{upstream="web",le="0.1"} 2` + "\n",
		`doxland_test_seconds_bucket{upstream="web",le="0.5"} 2` + "\n",
		`doxland_test_seconds_bucket{upstream="web",le="1"} 3` + "\n",
		`doxland_test_seconds_bucket{upstream="web",le="+Inf"} 3` + "\n",
		`doxland_test_seconds_count{upstream="web"} 3` + "\n",
		"doxland_test_plain_total 0\n",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q in\n%s", want, out)
		}
	}
	if strings.Index(out, "doxland_test_inflight") > strings.Index(out, "doxland_test_requests_total") {
		t.Error("families not sorted")
	}
	if c.Value("web", "2xx") != 1 || c.Value("nope", "x") != 0 {
		t.Error("value lookup")
	}
}

func TestConcurrentCounters(t *testing.T) {
	r := NewRegistry()
	c := r.NewCounterVec("doxland_test_total", "Total.", "k")
	var wg sync.WaitGroup
	for range 32 {
		wg.Go(func() {
			for range 1000 {
				c.Inc("a")
			}
		})
	}
	wg.Wait()
	if c.Value("a") != 32000 {
		t.Fatalf("got %d", c.Value("a"))
	}
}

func TestDuplicateRegistrationPanics(t *testing.T) {
	r := NewRegistry()
	r.NewGauge("doxland_dup", "x")
	defer func() {
		if recover() == nil {
			t.Fatal("duplicate accepted")
		}
	}()
	r.NewGauge("doxland_dup", "y")
}

func TestGaugeFunc(t *testing.T) {
	r := NewRegistry()
	v := 3.5
	r.NewGaugeFunc("doxland_test_subjects", "Subjects.", func() float64 { return v })
	var b strings.Builder
	_, _ = r.WriteTo(&b)
	if !strings.Contains(b.String(), "# TYPE doxland_test_subjects gauge\ndoxland_test_subjects 3.5\n") {
		t.Fatalf("gauge func output:\n%s", b.String())
	}
	v = math.Inf(1)
	b.Reset()
	_, _ = r.WriteTo(&b)
	if !strings.Contains(b.String(), "doxland_test_subjects 0\n") {
		t.Fatalf("non-finite value written:\n%s", b.String())
	}
}

func TestCounterFunc(t *testing.T) {
	r := NewRegistry()
	var n uint64 = 7
	r.NewCounterFunc("doxland_test_refusals_total", "Refusals.", func() uint64 { return n })
	var b strings.Builder
	_, _ = r.WriteTo(&b)
	if !strings.Contains(b.String(), "# TYPE doxland_test_refusals_total counter\ndoxland_test_refusals_total 7\n") {
		t.Fatalf("counter func output:\n%s", b.String())
	}
}

func TestInvalidNamesPanic(t *testing.T) {
	cases := []func(r *Registry){
		func(r *Registry) { r.NewGauge("doxland-bad", "x") },
		func(r *Registry) { r.NewGauge("", "x") },
		func(r *Registry) { r.NewCounterVec("doxland_ok_total", "x", "bad-label") },
		func(r *Registry) { r.NewCounterVec("doxland_ok_total", "x", "__reserved") },
		func(r *Registry) { r.NewCounterVec("doxland_ok_total", "x", "a", "a") },
		func(r *Registry) { r.NewHistogramVec("doxland_ok_seconds", "x", []float64{1}, "le") },
	}
	for i, c := range cases {
		func() {
			defer func() {
				if recover() == nil {
					t.Errorf("case %d accepted", i)
				}
			}()
			c(NewRegistry())
		}()
	}
}
