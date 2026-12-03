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
)

type Kind string

const (
	Counter   Kind = "counter"
	Gauge     Kind = "gauge"
	Histogram Kind = "histogram"
)

type Family struct {
	Name   string
	Help   string
	Kind   Kind
	Labels []string
}

var Families = []Family{
	{"doxland_pay_http_requests_total", "Internal API requests.", Counter, []string{"route", "status"}},
	{"doxland_pay_http_request_duration_seconds", "Internal API request duration.", Histogram, []string{"route"}},
	{"doxland_pay_hmac_failures_total", "Refused signed requests.", Counter, []string{"reason"}},
	{"doxland_pay_orders_total", "Order creation attempts.", Counter, []string{"product", "method", "result"}},
	{"doxland_pay_orders_open", "Open orders.", Gauge, []string{"method"}},
	{"doxland_pay_invoices_open", "Open or confirming invoices.", Gauge, []string{"network", "asset"}},
	{"doxland_pay_transfers_total", "Transfers by state transition.", Counter, []string{"network", "asset", "state"}},
	{"doxland_pay_credited_cents_total", "USD cents credited.", Counter, []string{"method"}},
	{"doxland_pay_credited_stars_total", "Stars credited.", Counter, nil},
	{"doxland_pay_refunds_total", "Refunds.", Counter, []string{"method", "result"}},
	{"doxland_pay_review_open", "Open review items.", Gauge, []string{"kind"}},
	{"doxland_pay_review_oldest_seconds", "Age of the oldest open review item.", Gauge, nil},
	{"doxland_pay_watcher_state", "Watcher state (1 for the current state).", Gauge, []string{"network", "state"}},
	{"doxland_pay_watcher_lag_blocks", "Finality lag in blocks.", Gauge, []string{"network"}},
	{"doxland_pay_watcher_last_ok_timestamp_seconds", "Last successful poll.", Gauge, []string{"network"}},
	{"doxland_pay_watcher_errors_total", "Watcher errors.", Counter, []string{"network", "endpoint", "kind"}},
	{"doxland_pay_reorgs_total", "Reorganisations handled before finality.", Counter, []string{"network"}},
	{"doxland_pay_post_final_reorgs_total", "Reversals after finality.", Counter, []string{"network"}},
	{"doxland_pay_disputed", "Transfers whose endpoint lists disagree.", Gauge, []string{"network"}},
	{"doxland_pay_oracle_state", "Oracle state per asset (1 for the current state).", Gauge, []string{"asset", "state"}},
	{"doxland_pay_oracle_age_seconds", "Age of the snapshot per asset.", Gauge, []string{"asset"}},
	{"doxland_pay_reservations_live", "Live amount reservations.", Gauge, []string{"network", "asset"}},
	{"doxland_pay_gap_used_ratio", "Share of the BIP84 gap limit in use.", Gauge, []string{"network"}},
	{"doxland_pay_address_integrity", "1 when the active address or xpub passes integrity checks.", Gauge, []string{"network"}},
	{"doxland_pay_outbox_pending", "Queued outbox rows.", Gauge, []string{"target"}},
	{"doxland_pay_outbox_dead", "Dead outbox rows.", Gauge, []string{"target"}},
	{"doxland_pay_outbox_pushed_total", "Rank pushes recorded as delivered, by result.", Counter, []string{"result"}},
	{"doxland_pay_outbox_pruned_total", "Finished outbox rows deleted by the prune loop.", Counter, nil},
	{"doxland_pay_invariant_violations", "Violations found by the last invariant run.", Gauge, nil},
	{"doxland_pay_invariant_last_run_timestamp_seconds", "Finish time of the last invariant run.", Gauge, nil},
	{"doxland_pay_leader", "1 while this process is the leader.", Gauge, nil},
	{"doxland_pay_db_up", "1 while the database answers.", Gauge, nil},
	{"doxland_keyd_state", "Key service state seen by this process: 0 unreachable, 1 sealed, 2 unsealed.", Gauge, []string{"service"}},
	{"doxland_keyd_request_seconds", "Duration of key service HELLO round trips.", Histogram, nil},
	{"doxland_keyd_errors_total", "Key service errors by status.", Counter, []string{"status"}},
	{"doxland_keyd_transport_errors_total", "Key service socket failures by stage and kind.", Counter, []string{"stage", "kind"}},
	{"doxland_keyd_keyring_revision", "Keyring revision reported by the key service.", Gauge, nil},
	{"doxland_keys_rewrap_remaining", "Wrapped keys of this service still under an older key generation.", Gauge, []string{"service"}},
	{"doxland_keys_rewrap_total", "Wrapped keys moved to the current generation, by result.", Counter, []string{"service", "result"}},
	{"doxland_pay_reseal_remaining", "Rows whose reason is still in clear text, waiting for the sealing job.", Gauge, nil},
	{"doxland_pay_reseal_total", "Reasons moved from clear text to sealed columns, by result.", Counter, []string{"result"}},
	{"doxland_pay_db_tx_total", "Database transactions by mode and outcome (ok, retried, conflict, timeout, cancelled, error).", Counter, []string{"mode", "outcome"}},
	{"doxland_pay_db_tx_seconds", "Duration of database transactions including retries, by mode.", Histogram, []string{"mode"}},
}

var (
	nameRe  = regexp.MustCompile(`^[a-z_][a-z0-9_]*$`)
	valueRe = regexp.MustCompile(`^[A-Za-z0-9_.:/{}-]{0,96}$`)
	buckets = []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2.5, 5, 10}
)

type series struct {
	labels []string
	value  float64
	counts []uint64
	sum    float64
	count  uint64
}

type family struct {
	Family
	series map[string]*series
}

type Registry struct {
	mu       sync.Mutex
	families map[string]*family
}

func New() *Registry {
	r := &Registry{families: map[string]*family{}}
	for _, f := range Families {
		if !nameRe.MatchString(f.Name) || r.families[f.Name] != nil {
			panic("metrics: invalid or duplicate family " + f.Name)
		}
		for _, l := range f.Labels {
			if !nameRe.MatchString(l) || l == "le" {
				panic("metrics: invalid label " + l)
			}
		}
		r.families[f.Name] = &family{Family: f, series: map[string]*series{}}
	}
	return r
}

func (r *Registry) get(name string, values []string) *series {
	f := r.families[name]
	if f == nil || len(values) != len(f.Labels) {
		panic("metrics: unknown family or label count for " + name)
	}
	for i, v := range values {
		if !valueRe.MatchString(v) {
			values[i] = "invalid"
		}
	}
	key := strings.Join(values, "\x00")
	s := f.series[key]
	if s == nil {
		s = &series{labels: slices.Clone(values)}
		if f.Kind == Histogram {
			s.counts = make([]uint64, len(buckets))
		}
		f.series[key] = s
	}
	return s
}

func (r *Registry) Add(name string, v float64, labels ...string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.get(name, labels).value += v
}

func (r *Registry) Inc(name string, labels ...string) { r.Add(name, 1, labels...) }

func (r *Registry) Set(name string, v float64, labels ...string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.get(name, labels).value = v
}

func (r *Registry) Reset(name string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if f := r.families[name]; f != nil {
		f.series = map[string]*series{}
	}
}

func (r *Registry) Observe(name string, v float64, labels ...string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	s := r.get(name, labels)
	for i, b := range buckets {
		if v <= b {
			s.counts[i]++
		}
	}
	s.sum += v
	s.count++
}

func (r *Registry) Value(name string, labels ...string) float64 {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.get(name, labels).value
}

func escape(v string) string {
	return strings.NewReplacer(`\`, `\\`, `"`, `\"`, "\n", `\n`).Replace(v)
}

func labelText(names, values []string, extra ...string) string {
	var parts []string
	for i, n := range names {
		parts = append(parts, n+`="`+escape(values[i])+`"`)
	}
	parts = append(parts, extra...)
	if len(parts) == 0 {
		return ""
	}
	return "{" + strings.Join(parts, ",") + "}"
}

func format(v float64) string {
	if math.IsInf(v, 1) {
		return "+Inf"
	}
	return strconv.FormatFloat(v, 'g', -1, 64)
}

func (r *Registry) WriteTo(w io.Writer) (int64, error) {
	r.mu.Lock()
	var buf bytes.Buffer
	names := make([]string, 0, len(r.families))
	for n := range r.families {
		names = append(names, n)
	}
	slices.Sort(names)
	for _, n := range names {
		f := r.families[n]
		fmt.Fprintf(&buf, "# HELP %s %s\n# TYPE %s %s\n", f.Name, f.Help, f.Name, f.Kind)
		keys := make([]string, 0, len(f.series))
		for k := range f.series {
			keys = append(keys, k)
		}
		slices.Sort(keys)
		for _, k := range keys {
			s := f.series[k]
			if f.Kind != Histogram {
				fmt.Fprintf(&buf, "%s%s %s\n", f.Name, labelText(f.Labels, s.labels), format(s.value))
				continue
			}
			for i, b := range buckets {
				fmt.Fprintf(&buf, "%s_bucket%s %d\n", f.Name, labelText(f.Labels, s.labels, `le="`+format(b)+`"`), s.counts[i])
			}
			fmt.Fprintf(&buf, "%s_bucket%s %d\n", f.Name, labelText(f.Labels, s.labels, `le="+Inf"`), s.count)
			fmt.Fprintf(&buf, "%s_sum%s %s\n", f.Name, labelText(f.Labels, s.labels), format(s.sum))
			fmt.Fprintf(&buf, "%s_count%s %d\n", f.Name, labelText(f.Labels, s.labels), s.count)
		}
	}
	r.mu.Unlock()
	return buf.WriteTo(w)
}
