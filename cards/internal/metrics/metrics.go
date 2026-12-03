package metrics

import (
	"bytes"
	"io"
	"math"
	"strconv"
	"sync"
)

var (
	Kinds   = []string{"paste", "user", "default"}
	Results = []string{"ok", "cached", "not_found", "busy", "timeout", "too_large", "core_error"}
	buckets = []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2}
)

type Registry struct {
	mu        sync.Mutex
	renders   map[[2]string]uint64
	counts    []uint64
	sum       float64
	total     uint64
	cacheSize int64
}

func New() *Registry {
	return &Registry{renders: map[[2]string]uint64{}, counts: make([]uint64, len(buckets))}
}

func (r *Registry) Render(kind, result string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.renders[[2]string{kind, result}]++
}

func (r *Registry) Renders(kind, result string) uint64 {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.renders[[2]string{kind, result}]
}

func (r *Registry) Observe(seconds float64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	for i, b := range buckets {
		if seconds <= b {
			r.counts[i]++
		}
	}
	r.sum += seconds
	r.total++
}

func (r *Registry) CacheBytes(n int64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.cacheSize = n
}

func num(v float64) string {
	if math.IsInf(v, 1) {
		return "+Inf"
	}
	return strconv.FormatFloat(v, 'g', -1, 64)
}

func (r *Registry) WriteTo(w io.Writer) (int64, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	var b bytes.Buffer
	b.WriteString("# HELP doxland_cards_renders_total Preview card requests by kind and result.\n# TYPE doxland_cards_renders_total counter\n")
	for _, k := range Kinds {
		for _, res := range Results {
			b.WriteString(`doxland_cards_renders_total{kind="` + k + `",result="` + res + `"} ` +
				strconv.FormatUint(r.renders[[2]string{k, res}], 10) + "\n")
		}
	}
	b.WriteString("# HELP doxland_cards_render_seconds Time to render one card.\n# TYPE doxland_cards_render_seconds histogram\n")
	for i, le := range buckets {
		b.WriteString(`doxland_cards_render_seconds_bucket{le="` + num(le) + `"} ` + strconv.FormatUint(r.counts[i], 10) + "\n")
	}
	b.WriteString(`doxland_cards_render_seconds_bucket{le="+Inf"} ` + strconv.FormatUint(r.total, 10) + "\n")
	b.WriteString("doxland_cards_render_seconds_sum " + num(r.sum) + "\n")
	b.WriteString("doxland_cards_render_seconds_count " + strconv.FormatUint(r.total, 10) + "\n")
	b.WriteString("# HELP doxland_cards_cache_bytes Bytes of rendered cards held in memory.\n# TYPE doxland_cards_cache_bytes gauge\n")
	b.WriteString("doxland_cards_cache_bytes " + strconv.FormatInt(r.cacheSize, 10) + "\n")
	n, err := w.Write(b.Bytes())
	return int64(n), err
}
