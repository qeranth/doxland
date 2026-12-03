package metrics

import (
	"bytes"
	"fmt"
	"io"
	"math"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
)

type collector interface {
	name() string
	write(w *bytes.Buffer)
}

type Registry struct {
	mu         sync.Mutex
	collectors []collector
}

func NewRegistry() *Registry {
	return &Registry{}
}

var (
	metricName = regexp.MustCompile(`^[a-zA-Z_:][a-zA-Z0-9_:]*$`)
	labelName  = regexp.MustCompile(`^[a-zA-Z_][a-zA-Z0-9_]*$`)
)

func validFamily(name string, labels []string) bool {
	if !metricName.MatchString(name) {
		return false
	}
	for i, l := range labels {
		if !labelName.MatchString(l) || strings.HasPrefix(l, "__") || l == "le" || slices.Contains(labels[:i], l) {
			return false
		}
	}
	return true
}

func (r *Registry) register(c collector, labels []string) {
	if !validFamily(c.name(), labels) {
		panic("metrics: invalid metric or label name for " + c.name())
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	for _, existing := range r.collectors {
		if existing.name() == c.name() {
			panic("metrics: duplicate metric " + c.name())
		}
	}
	r.collectors = append(r.collectors, c)
}

func (r *Registry) WriteTo(w io.Writer) (int64, error) {
	r.mu.Lock()
	cs := slices.Clone(r.collectors)
	r.mu.Unlock()
	slices.SortFunc(cs, func(a, b collector) int { return strings.Compare(a.name(), b.name()) })
	var buf bytes.Buffer
	for _, c := range cs {
		c.write(&buf)
	}
	return buf.WriteTo(w)
}

type family struct {
	metricName string
	help       string
	kind       string
	labels     []string
}

func (f *family) name() string { return f.metricName }

func (f *family) header(w *bytes.Buffer) {
	fmt.Fprintf(w, "# HELP %s %s\n# TYPE %s %s\n", f.metricName, f.help, f.metricName, f.kind)
}

func (f *family) labelString(values []string, extra ...string) string {
	if len(f.labels) == 0 && len(extra) == 0 {
		return ""
	}
	var b strings.Builder
	b.WriteByte('{')
	for i, l := range f.labels {
		if i > 0 {
			b.WriteByte(',')
		}
		b.WriteString(l)
		b.WriteString(`="`)
		b.WriteString(escape(values[i]))
		b.WriteByte('"')
	}
	for i := 0; i+1 < len(extra); i += 2 {
		if b.Len() > 1 {
			b.WriteByte(',')
		}
		b.WriteString(extra[i])
		b.WriteString(`="`)
		b.WriteString(escape(extra[i+1]))
		b.WriteByte('"')
	}
	b.WriteByte('}')
	return b.String()
}

var labelEscaper = strings.NewReplacer(`\`, `\\`, `"`, `\"`, "\n", `\n`)

func escape(s string) string {
	return labelEscaper.Replace(s)
}

func key(values []string) string {
	return strings.Join(values, "\x00")
}

type CounterVec struct {
	family
	mu     sync.Mutex
	series map[string]*counterSeries
}

type counterSeries struct {
	values []string
	n      atomic.Uint64
}

func (r *Registry) NewCounterVec(name, help string, labels ...string) *CounterVec {
	c := &CounterVec{family: family{metricName: name, help: help, kind: "counter", labels: labels}, series: map[string]*counterSeries{}}
	r.register(c, labels)
	return c
}

func (c *CounterVec) Inc(values ...string) {
	c.Add(1, values...)
}

func (c *CounterVec) Add(n uint64, values ...string) {
	if len(values) != len(c.labels) {
		panic("metrics: label count mismatch for " + c.metricName)
	}
	k := key(values)
	c.mu.Lock()
	s, ok := c.series[k]
	if !ok {
		s = &counterSeries{values: slices.Clone(values)}
		c.series[k] = s
	}
	c.mu.Unlock()
	s.n.Add(n)
}

func (c *CounterVec) Value(values ...string) uint64 {
	c.mu.Lock()
	s, ok := c.series[key(values)]
	c.mu.Unlock()
	if !ok {
		return 0
	}
	return s.n.Load()
}

func (c *CounterVec) write(w *bytes.Buffer) {
	c.header(w)
	c.mu.Lock()
	keys := make([]string, 0, len(c.series))
	for k := range c.series {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	for _, k := range keys {
		s := c.series[k]
		fmt.Fprintf(w, "%s%s %d\n", c.metricName, c.labelString(s.values), s.n.Load())
	}
	c.mu.Unlock()
	if len(c.labels) == 0 && len(keys) == 0 {
		fmt.Fprintf(w, "%s 0\n", c.metricName)
	}
}

type Gauge struct {
	family
	v atomic.Int64
}

func (r *Registry) NewGauge(name, help string) *Gauge {
	g := &Gauge{family: family{metricName: name, help: help, kind: "gauge"}}
	r.register(g, nil)
	return g
}

type CounterFunc struct {
	family
	fn func() uint64
}

func (r *Registry) NewCounterFunc(name, help string, fn func() uint64) *CounterFunc {
	c := &CounterFunc{family: family{metricName: name, help: help, kind: "counter"}, fn: fn}
	r.register(c, nil)
	return c
}

func (c *CounterFunc) write(w *bytes.Buffer) {
	c.header(w)
	fmt.Fprintf(w, "%s %d\n", c.metricName, c.fn())
}

type GaugeFunc struct {
	family
	fn func() float64
}

func (r *Registry) NewGaugeFunc(name, help string, fn func() float64) *GaugeFunc {
	g := &GaugeFunc{family: family{metricName: name, help: help, kind: "gauge"}, fn: fn}
	r.register(g, nil)
	return g
}

func (g *GaugeFunc) write(w *bytes.Buffer) {
	g.header(w)
	v := g.fn()
	if math.IsNaN(v) || math.IsInf(v, 0) {
		v = 0
	}
	fmt.Fprintf(w, "%s %s\n", g.metricName, formatFloat(v))
}

func (g *Gauge) Add(d int64) { g.v.Add(d) }

func (g *Gauge) Set(v int64) { g.v.Store(v) }

func (g *Gauge) Value() int64 { return g.v.Load() }

func (g *Gauge) write(w *bytes.Buffer) {
	g.header(w)
	fmt.Fprintf(w, "%s %d\n", g.metricName, g.v.Load())
}

type HistogramVec struct {
	family
	buckets []float64
	mu      sync.Mutex
	series  map[string]*histSeries
}

type histSeries struct {
	values []string
	counts []uint64
	count  uint64
	sum    float64
}

func (r *Registry) NewHistogramVec(name, help string, buckets []float64, labels ...string) *HistogramVec {
	b := slices.Clone(buckets)
	slices.Sort(b)
	h := &HistogramVec{family: family{metricName: name, help: help, kind: "histogram", labels: labels}, buckets: b, series: map[string]*histSeries{}}
	r.register(h, labels)
	return h
}

func (h *HistogramVec) Observe(v float64, values ...string) {
	if len(values) != len(h.labels) {
		panic("metrics: label count mismatch for " + h.metricName)
	}
	if math.IsNaN(v) || v < 0 {
		v = 0
	}
	k := key(values)
	h.mu.Lock()
	defer h.mu.Unlock()
	s, ok := h.series[k]
	if !ok {
		s = &histSeries{values: slices.Clone(values), counts: make([]uint64, len(h.buckets))}
		h.series[k] = s
	}
	for i, ub := range h.buckets {
		if v <= ub {
			s.counts[i]++
		}
	}
	s.count++
	s.sum += v
}

func (h *HistogramVec) Count(values ...string) uint64 {
	h.mu.Lock()
	defer h.mu.Unlock()
	if s, ok := h.series[key(values)]; ok {
		return s.count
	}
	return 0
}

func (h *HistogramVec) write(w *bytes.Buffer) {
	h.header(w)
	h.mu.Lock()
	defer h.mu.Unlock()
	keys := make([]string, 0, len(h.series))
	for k := range h.series {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	for _, k := range keys {
		s := h.series[k]
		for i, ub := range h.buckets {
			fmt.Fprintf(w, "%s_bucket%s %d\n", h.metricName, h.labelString(s.values, "le", formatFloat(ub)), s.counts[i])
		}
		fmt.Fprintf(w, "%s_bucket%s %d\n", h.metricName, h.labelString(s.values, "le", "+Inf"), s.count)
		fmt.Fprintf(w, "%s_sum%s %s\n", h.metricName, h.labelString(s.values), formatFloat(s.sum))
		fmt.Fprintf(w, "%s_count%s %d\n", h.metricName, h.labelString(s.values), s.count)
	}
}

func formatFloat(f float64) string {
	return strconv.FormatFloat(f, 'g', -1, 64)
}
