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

const Other = "other"

type Label struct {
	Name   string
	Values []string
}

type Spec struct {
	Name    string
	Help    string
	Kind    string
	Labels  []Label
	Buckets []float64
}

type Registry struct {
	families map[string]*family
}

var (
	metricName = regexp.MustCompile(`^doxland_(tg|keyd|keys)_[a-z0-9_]+$`)
	labelName  = regexp.MustCompile(`^[a-z][a-z0-9_]*$`)
	labelValue = regexp.MustCompile(`^[A-Za-z0-9_.]{1,48}$`)
)

func Validate(specs []Spec) error {
	seen := map[string]bool{}
	for _, s := range specs {
		if !metricName.MatchString(s.Name) || seen[s.Name] {
			return fmt.Errorf("metrics: invalid or duplicate metric %q", s.Name)
		}
		seen[s.Name] = true
		switch s.Kind {
		case "counter", "gauge":
			if len(s.Buckets) != 0 {
				return fmt.Errorf("metrics: %s: buckets on a %s", s.Name, s.Kind)
			}
		case "histogram":
			if len(s.Buckets) == 0 || !slices.IsSorted(s.Buckets) {
				return fmt.Errorf("metrics: %s: histogram buckets", s.Name)
			}
		default:
			return fmt.Errorf("metrics: %s: unknown kind", s.Name)
		}
		if s.Help == "" || strings.ContainsAny(s.Help, "\n\\") {
			return fmt.Errorf("metrics: %s: help", s.Name)
		}
		names := map[string]bool{}
		for _, l := range s.Labels {
			if !labelName.MatchString(l.Name) || names[l.Name] || l.Name == "le" || len(l.Values) == 0 {
				return fmt.Errorf("metrics: %s: label %q", s.Name, l.Name)
			}
			names[l.Name] = true
			vals := map[string]bool{}
			for _, v := range l.Values {
				if !labelValue.MatchString(v) || vals[v] || v == Other {
					return fmt.Errorf("metrics: %s: label value %q", s.Name, v)
				}
				vals[v] = true
			}
		}
	}
	return nil
}

func New(specs []Spec) *Registry {
	if err := Validate(specs); err != nil {
		panic(err)
	}
	r := &Registry{families: map[string]*family{}}
	for _, s := range specs {
		allowed := make([]map[string]bool, len(s.Labels))
		for i, l := range s.Labels {
			allowed[i] = map[string]bool{}
			for _, v := range l.Values {
				allowed[i][v] = true
			}
		}
		r.families[s.Name] = &family{spec: s, allowed: allowed, series: map[string]*series{}}
	}
	return r
}

type family struct {
	spec    Spec
	allowed []map[string]bool
	mu      sync.Mutex
	series  map[string]*series
}

type series struct {
	values  []string
	bits    atomic.Uint64
	count   atomic.Uint64
	buckets []atomic.Uint64
	sumBits atomic.Uint64
}

func (r *Registry) family(name string) *family {
	f, ok := r.families[name]
	if !ok {
		panic("metrics: undeclared metric " + name)
	}
	return f
}

func (f *family) get(values []string) *series {
	if len(values) != len(f.spec.Labels) {
		panic("metrics: label count mismatch for " + f.spec.Name)
	}
	clean := make([]string, len(values))
	for i, v := range values {
		if f.allowed[i][v] {
			clean[i] = v
		} else {
			clean[i] = Other
		}
	}
	k := strings.Join(clean, "\x00")
	f.mu.Lock()
	defer f.mu.Unlock()
	s, ok := f.series[k]
	if !ok {
		s = &series{values: clean}
		if f.spec.Kind == "histogram" {
			s.buckets = make([]atomic.Uint64, len(f.spec.Buckets))
		}
		f.series[k] = s
	}
	return s
}

func addFloat(u *atomic.Uint64, d float64) {
	for {
		old := u.Load()
		if u.CompareAndSwap(old, math.Float64bits(math.Float64frombits(old)+d)) {
			return
		}
	}
}

func (r *Registry) Inc(name string, values ...string) {
	r.Add(name, 1, values...)
}

func (r *Registry) Add(name string, n float64, values ...string) {
	f := r.family(name)
	if f.spec.Kind != "counter" || n < 0 {
		panic("metrics: Add on a non-counter " + name)
	}
	addFloat(&f.get(values).bits, n)
}

func (r *Registry) Set(name string, v float64, values ...string) {
	f := r.family(name)
	if f.spec.Kind != "gauge" {
		panic("metrics: Set on a non-gauge " + name)
	}
	f.get(values).bits.Store(math.Float64bits(v))
}

func (r *Registry) Observe(name string, v float64, values ...string) {
	f := r.family(name)
	if f.spec.Kind != "histogram" {
		panic("metrics: Observe on a non-histogram " + name)
	}
	s := f.get(values)
	for i, b := range f.spec.Buckets {
		if v <= b {
			s.buckets[i].Add(1)
		}
	}
	s.count.Add(1)
	addFloat(&s.sumBits, v)
}

func (r *Registry) Value(name string, values ...string) float64 {
	f := r.family(name)
	k := strings.Join(values, "\x00")
	f.mu.Lock()
	s, ok := f.series[k]
	f.mu.Unlock()
	if !ok {
		return 0
	}
	if f.spec.Kind == "histogram" {
		return float64(s.count.Load())
	}
	return math.Float64frombits(s.bits.Load())
}

func (r *Registry) WriteTo(w io.Writer) (int64, error) {
	names := make([]string, 0, len(r.families))
	for n := range r.families {
		names = append(names, n)
	}
	slices.Sort(names)
	var buf bytes.Buffer
	for _, n := range names {
		r.families[n].write(&buf)
	}
	return buf.WriteTo(w)
}

func formatFloat(v float64) string {
	switch {
	case math.IsInf(v, 1):
		return "+Inf"
	case math.IsInf(v, -1):
		return "-Inf"
	case math.IsNaN(v):
		return "NaN"
	}
	return strconv.FormatFloat(v, 'g', -1, 64)
}

func (f *family) labels(values []string, extra ...string) string {
	if len(values) == 0 && len(extra) == 0 {
		return ""
	}
	parts := make([]string, 0, len(values)+1)
	for i, v := range values {
		parts = append(parts, f.spec.Labels[i].Name+`="`+v+`"`)
	}
	for i := 0; i+1 < len(extra); i += 2 {
		parts = append(parts, extra[i]+`="`+extra[i+1]+`"`)
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func (f *family) write(w *bytes.Buffer) {
	fmt.Fprintf(w, "# HELP %s %s\n# TYPE %s %s\n", f.spec.Name, f.spec.Help, f.spec.Name, f.spec.Kind)
	f.mu.Lock()
	keys := make([]string, 0, len(f.series))
	for k := range f.series {
		keys = append(keys, k)
	}
	slices.Sort(keys)
	list := make([]*series, len(keys))
	for i, k := range keys {
		list[i] = f.series[k]
	}
	f.mu.Unlock()
	if len(list) == 0 && len(f.spec.Labels) == 0 {
		if f.spec.Kind == "histogram" {
			list = append(list, &series{buckets: make([]atomic.Uint64, len(f.spec.Buckets))})
		} else {
			fmt.Fprintf(w, "%s 0\n", f.spec.Name)
			return
		}
	}
	for _, s := range list {
		if f.spec.Kind != "histogram" {
			fmt.Fprintf(w, "%s%s %s\n", f.spec.Name, f.labels(s.values), formatFloat(math.Float64frombits(s.bits.Load())))
			continue
		}
		for i, b := range f.spec.Buckets {
			fmt.Fprintf(w, "%s_bucket%s %d\n", f.spec.Name, f.labels(s.values, "le", formatFloat(b)), s.buckets[i].Load())
		}
		fmt.Fprintf(w, "%s_bucket%s %d\n", f.spec.Name, f.labels(s.values, "le", "+Inf"), s.count.Load())
		fmt.Fprintf(w, "%s_sum%s %s\n", f.spec.Name, f.labels(s.values), formatFloat(math.Float64frombits(s.sumBits.Load())))
		fmt.Fprintf(w, "%s_count%s %d\n", f.spec.Name, f.labels(s.values), s.count.Load())
	}
}
