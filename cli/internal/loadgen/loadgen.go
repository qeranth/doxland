package loadgen

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"maps"
	"math/rand/v2"
	"net"
	"net/http"
	"net/url"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"text/tabwriter"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/pow"
)

var Ops = []string{"health", "languages", "list", "get", "raw", "create", "home", "page", "diff", "feed",
	"trending", "stats", "ranks", "discover", "comments", "reactions", "revisions", "etag"}

const (
	maxSamples   = 200_000
	maxBodyBytes = 16 << 20
)

type Config struct {
	URL         *url.URL
	Duration    time.Duration
	Requests    int64
	Concurrency int
	Rate        float64
	Mix         map[string]int
	Size        int
	Seed        int
	IDs         []string
	Pow         bool
	Timeout     time.Duration
	AllowRemote bool
	APIKey      string
	JSON        bool
	Streams     int
	Topics      []string
	PublishRate float64
}

type OpStats struct {
	Count     int64          `json:"count"`
	Errors    int64          `json:"transport_errors"`
	Status    map[string]int `json:"status"`
	LatencyMS Latency        `json:"latency_ms"`
	samples   []time.Duration
	seen      int64
}

type Latency struct {
	P50 float64 `json:"p50"`
	P90 float64 `json:"p90"`
	P95 float64 `json:"p95"`
	P99 float64 `json:"p99"`
	Max float64 `json:"max"`
}

type Report struct {
	Target          string              `json:"target"`
	DurationSeconds float64             `json:"duration_s"`
	Total           int64               `json:"total"`
	TransportErrors int64               `json:"transport_errors"`
	RequestsPerSec  float64             `json:"requests_per_second"`
	Seeded          int                 `json:"seeded_pastes"`
	Ops             map[string]*OpStats `json:"ops"`
	Events          *EventReport        `json:"events,omitempty"`
}

type collector struct {
	mu    sync.Mutex
	rng   *rand.Rand
	ops   map[string]*OpStats
	ids   []string
	idMu  sync.RWMutex
	etags sync.Map
}

func newCollector() *collector {
	c := &collector{ops: map[string]*OpStats{}, rng: rand.New(rand.NewPCG(rand.Uint64(), rand.Uint64()))}
	c.reset()
	return c
}

func (c *collector) record(op string, status int, latency time.Duration, transportErr bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	s := c.ops[op]
	if s == nil {
		s = &OpStats{Status: map[string]int{}}
		c.ops[op] = s
	}
	s.Count++
	if transportErr {
		s.Errors++
	} else {
		s.Status[strconv.Itoa(status)]++
	}
	s.seen++
	if len(s.samples) < maxSamples {
		s.samples = append(s.samples, latency)
	} else if j := c.rng.Int64N(s.seen); j < maxSamples {
		s.samples[j] = latency
	}
}

func (c *collector) reset() {
	c.mu.Lock()
	defer c.mu.Unlock()
	for _, op := range Ops {
		c.ops[op] = &OpStats{Status: map[string]int{}}
	}
}

func (c *collector) addID(id string) {
	c.idMu.Lock()
	defer c.idMu.Unlock()
	if len(c.ids) < 10_000 {
		c.ids = append(c.ids, id)
	}
}

func (c *collector) idCount() int {
	c.idMu.RLock()
	defer c.idMu.RUnlock()
	return len(c.ids)
}

func (c *collector) randomID(rng *rand.Rand) (string, bool) {
	c.idMu.RLock()
	defer c.idMu.RUnlock()
	if len(c.ids) == 0 {
		return "", false
	}
	return c.ids[rng.IntN(len(c.ids))], true
}

func percentile(sorted []time.Duration, p float64) float64 {
	if len(sorted) == 0 {
		return 0
	}
	idx := int(float64(len(sorted)-1) * p)
	return float64(sorted[idx].Microseconds()) / 1000
}

func (s *OpStats) finish() {
	sorted := slices.Clone(s.samples)
	slices.Sort(sorted)
	s.LatencyMS = Latency{P50: percentile(sorted, 0.50), P90: percentile(sorted, 0.90), P95: percentile(sorted, 0.95), P99: percentile(sorted, 0.99), Max: percentile(sorted, 1)}
}

type runner struct {
	cfg    Config
	client *http.Client
	stats  *collector
	weight []string
}

func isLoopback(host string) bool {
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

func ParseMix(spec string) (map[string]int, error) {
	mix := map[string]int{}
	total := 0
	for _, part := range strings.Split(spec, ",") {
		name, value, ok := strings.Cut(strings.TrimSpace(part), "=")
		if !ok || !slices.Contains(Ops, name) {
			return nil, fmt.Errorf("mix entries are op=weight with op one of %s", strings.Join(Ops, ", "))
		}
		if _, dup := mix[name]; dup {
			return nil, fmt.Errorf("op %s listed twice", name)
		}
		weight, err := strconv.Atoi(value)
		if err != nil || weight < 0 || weight > 1000 {
			return nil, errors.New("weights are integers from 0 to 1000")
		}
		mix[name] = weight
		total += weight
	}
	if total == 0 {
		return nil, errors.New("the mix needs at least one positive weight")
	}
	return mix, nil
}

func newRunner(cfg Config) *runner {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.MaxIdleConns = cfg.Concurrency * 2
	transport.MaxIdleConnsPerHost = cfg.Concurrency * 2
	transport.ResponseHeaderTimeout = cfg.Timeout
	transport.Proxy = nil
	r := &runner{
		cfg:   cfg,
		stats: newCollector(),
		client: &http.Client{
			Timeout:   cfg.Timeout,
			Transport: transport,
			CheckRedirect: func(*http.Request, []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
	}
	for _, name := range slices.Sorted(maps.Keys(cfg.Mix)) {
		for range cfg.Mix[name] {
			r.weight = append(r.weight, name)
		}
	}
	for _, id := range cfg.IDs {
		r.stats.addID(id)
	}
	return r
}

func (r *runner) endpoint(path string, query url.Values) string {
	u := *r.cfg.URL
	u.Path = path
	u.RawQuery = query.Encode()
	return u.String()
}

func (r *runner) send(ctx context.Context, op, method, path string, query url.Values, body []byte) (int, []byte, error) {
	var reader io.Reader
	if body != nil {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, r.endpoint(path, query), reader)
	if err != nil {
		return 0, nil, err
	}
	req.Header.Set("User-Agent", "doxland-loadgen/1.0")
	switch op {
	case "home", "page":
		req.Header.Set("Accept", "text/html")
		req.Header.Set("Accept-Language", "en")
	case "feed":
		req.Header.Set("Accept", "application/atom+xml")
		req.Header.Set("Accept-Language", "en")
	default:
		req.Header.Set("Accept", "application/json")
	}
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if r.cfg.APIKey != "" {
		req.Header.Set("Authorization", "Bearer "+r.cfg.APIKey)
	}
	if op == "etag" {
		if tag, ok := r.stats.etags.Load(path); ok {
			req.Header.Set("If-None-Match", tag.(string))
		}
	}
	start := time.Now()
	resp, err := r.client.Do(req)
	if err != nil {
		if ctx.Err() == nil {
			r.stats.record(op, 0, time.Since(start), true)
		}
		return 0, nil, err
	}
	data, readErr := io.ReadAll(io.LimitReader(resp.Body, maxBodyBytes))
	_ = resp.Body.Close()
	elapsed := time.Since(start)
	if readErr != nil {
		if ctx.Err() == nil {
			r.stats.record(op, 0, elapsed, true)
		}
		return 0, nil, readErr
	}
	r.stats.record(op, resp.StatusCode, elapsed, false)
	if tag := resp.Header.Get("ETag"); op == "etag" && tag != "" && len(tag) <= 128 {
		r.stats.etags.Store(path, tag)
	}
	return resp.StatusCode, data, nil
}

func randomText(rng *rand.Rand, size int) string {
	const alphabet = "abcdefghijklmnopqrstuvwxyz0123456789 \n"
	b := make([]byte, size)
	for i := range b {
		b[i] = alphabet[rng.IntN(len(alphabet))]
	}
	b[len(b)-1] = '\n'
	return string(b)
}

func (r *runner) create(ctx context.Context, rng *rand.Rand) {
	r.createPaste(ctx, rng, "unlisted")
}

func (r *runner) createPaste(ctx context.Context, rng *rand.Rand, visibility string) bool {
	body := api.CreatePaste{
		Title:           "loadgen",
		Content:         randomText(rng, r.cfg.Size),
		Syntax:          "text",
		Expiry:          "10m",
		Visibility:      visibility,
		CommentsEnabled: false,
	}
	if r.cfg.APIKey == "" && r.cfg.Pow {
		status, data, err := r.send(ctx, "create", http.MethodGet, "/api/v1/pow/challenge", url.Values{"scope": {"paste"}}, nil)
		if err != nil || status != http.StatusOK {
			return false
		}
		var issued api.Challenge
		if json.Unmarshal(data, &issued) != nil {
			return false
		}
		challenge, err := pow.Parse(issued.Challenge)
		if err != nil {
			return false
		}
		nonce, err := pow.Solve(ctx, challenge, pow.Options{Workers: 1})
		if err != nil {
			return false
		}
		body.Pow = &api.PowSolution{Challenge: challenge.Raw, Nonce: nonce}
	}
	encoded, err := json.Marshal(body)
	if err != nil {
		return false
	}
	status, data, err := r.send(ctx, "create", http.MethodPost, "/api/v1/pastes", nil, encoded)
	if err != nil || status != http.StatusCreated {
		return false
	}
	var created api.Created
	if json.Unmarshal(data, &created) == nil && api.ValidID(created.Paste.ID) {
		r.stats.addID(created.Paste.ID)
	}
	return true
}

func (r *runner) one(ctx context.Context, rng *rand.Rand, op string) {
	switch op {
	case "health":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/api/v1/health", nil, nil)
	case "languages":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/api/v1/languages", nil, nil)
	case "list":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/api/v1/pastes", url.Values{"limit": {"20"}}, nil)
	case "home":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/", nil, nil)
	case "feed":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/feed/recent.atom", nil, nil)
	case "trending", "stats", "ranks":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/api/v1/"+op, nil, nil)
	case "discover":
		_, _, _ = r.send(ctx, op, http.MethodGet, "/api/v1/discover/home", nil, nil)
	case "get", "raw", "page", "diff", "comments", "reactions", "revisions", "etag":
		id, ok := r.stats.randomID(rng)
		if !ok {
			r.create(ctx, rng)
			return
		}
		path := "/api/v1/pastes/" + id
		switch op {
		case "raw":
			path = "/raw/" + id
		case "page":
			path = "/p/" + id
		case "diff":
			path += "/diff/1/2"
		case "comments", "reactions", "revisions":
			path += "/" + op
		}
		_, _, _ = r.send(ctx, op, http.MethodGet, path, nil, nil)
	case "create":
		r.create(ctx, rng)
	}
}

func (r *runner) run(ctx context.Context) Report {
	needsIDs := false
	for _, op := range []string{"get", "raw", "page", "comments", "reactions", "revisions", "etag"} {
		needsIDs = needsIDs || r.cfg.Mix[op] > 0
	}
	if needsIDs && len(r.cfg.IDs) == 0 {
		rng := rand.New(rand.NewPCG(rand.Uint64(), rand.Uint64()))
		for range r.cfg.Seed {
			if ctx.Err() != nil {
				break
			}
			r.create(ctx, rng)
		}
	}
	seeded := r.stats.idCount()
	r.stats.reset()
	runCtx := ctx
	var cancel context.CancelFunc
	if r.cfg.Duration > 0 {
		runCtx, cancel = context.WithTimeout(ctx, r.cfg.Duration)
		defer cancel()
	}
	var tokens <-chan time.Time
	if r.cfg.Rate > 0 {
		ticker := time.NewTicker(time.Duration(float64(time.Second) / r.cfg.Rate))
		defer ticker.Stop()
		tokens = ticker.C
	}
	var issued atomic.Int64
	var wg sync.WaitGroup
	var events *eventRun
	if r.cfg.Streams > 0 {
		events = r.startEvents(runCtx)
	}
	start := time.Now()
	for range r.cfg.Concurrency {
		wg.Add(1)
		go func() {
			defer wg.Done()
			rng := rand.New(rand.NewPCG(rand.Uint64(), rand.Uint64()))
			for runCtx.Err() == nil {
				if r.cfg.Requests > 0 && issued.Add(1) > r.cfg.Requests {
					return
				}
				if tokens != nil {
					select {
					case <-tokens:
					case <-runCtx.Done():
						return
					}
				}
				r.one(runCtx, rng, r.weight[rng.IntN(len(r.weight))])
			}
		}()
	}
	if events != nil && r.cfg.PublishRate > 0 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			r.publish(runCtx, events)
		}()
	}
	wg.Wait()
	elapsed := time.Since(start)
	report := Report{Target: r.cfg.URL.String(), DurationSeconds: elapsed.Seconds(), Seeded: seeded, Ops: map[string]*OpStats{}}
	if events != nil {
		report.Events = events.finish()
	}
	for name, s := range r.stats.ops {
		if s.Count == 0 {
			continue
		}
		s.finish()
		report.Ops[name] = s
		report.Total += s.Count
		report.TransportErrors += s.Errors
	}
	if elapsed > 0 {
		report.RequestsPerSec = float64(report.Total) / elapsed.Seconds()
	}
	return report
}

func parse(args []string, getenv func(string) string) (Config, error) {
	fs := flag.NewFlagSet("loadgen", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	rawURL := fs.String("url", "http://127.0.0.1:21080", "")
	duration := fs.Duration("duration", 10*time.Second, "")
	requests := fs.Int64("requests", 0, "")
	concurrency := fs.Int("concurrency", 8, "")
	rate := fs.Float64("rate", 0, "")
	mix := fs.String("mix", "get=50,raw=20,list=15,languages=5,health=5,create=5", "")
	size := fs.Int("size", 512, "")
	seed := fs.Int("seed", 5, "")
	ids := fs.String("ids", "", "")
	withPow := fs.Bool("pow", false, "")
	timeout := fs.Duration("timeout", 10*time.Second, "")
	allowRemote := fs.Bool("allow-remote", false, "")
	asJSON := fs.Bool("json", false, "")
	streams := fs.Int("streams", 0, "")
	topics := fs.String("topics", "live", "")
	publish := fs.Float64("publish-rate", 0, "")
	if err := fs.Parse(args); err != nil {
		return Config{}, err
	}
	if fs.NArg() != 0 {
		return Config{}, errors.New("loadgen takes no positional arguments")
	}
	base, err := api.ParseBase(*rawURL)
	if err != nil {
		return Config{}, err
	}
	if !*allowRemote && !isLoopback(base.Hostname()) {
		return Config{}, errors.New("refusing a non-loopback target without --allow-remote")
	}
	m, err := ParseMix(*mix)
	if err != nil {
		return Config{}, err
	}
	cfg := Config{URL: base, Duration: *duration, Requests: *requests, Concurrency: *concurrency, Rate: *rate, Mix: m, Size: *size, Seed: *seed, Pow: *withPow, Timeout: *timeout, AllowRemote: *allowRemote, JSON: *asJSON,
		Streams: *streams, PublishRate: *publish}
	if cfg.Topics, err = parseTopics(*topics); err != nil {
		return Config{}, err
	}
	switch {
	case cfg.Duration < 0 || cfg.Duration > 24*time.Hour:
		return Config{}, errors.New("--duration must be between 0 and 24h")
	case cfg.Duration == 0 && cfg.Requests == 0:
		return Config{}, errors.New("set --duration or --requests")
	case cfg.Requests < 0:
		return Config{}, errors.New("--requests must not be negative")
	case cfg.Concurrency < 1 || cfg.Concurrency > 1024:
		return Config{}, errors.New("--concurrency must be between 1 and 1024")
	case cfg.Rate < 0 || cfg.Rate > 100_000:
		return Config{}, errors.New("--rate must be between 0 and 100000 requests per second")
	case cfg.Size < 1 || cfg.Size > 2_097_152:
		return Config{}, errors.New("--size must be between 1 and 2097152 bytes")
	case cfg.Seed < 0 || cfg.Seed > 1000:
		return Config{}, errors.New("--seed must be between 0 and 1000")
	case cfg.Timeout <= 0 || cfg.Timeout > 5*time.Minute:
		return Config{}, errors.New("--timeout must be between 1ns and 5m")
	case cfg.Streams < 0 || cfg.Streams > maxStreams:
		return Config{}, fmt.Errorf("--streams must be between 0 and %d", maxStreams)
	case cfg.PublishRate < 0 || cfg.PublishRate > 50:
		return Config{}, errors.New("--publish-rate must be between 0 and 50 pastes per second")
	case cfg.PublishRate > 0 && cfg.Streams == 0:
		return Config{}, errors.New("--publish-rate needs --streams")
	}
	if *ids != "" {
		for _, id := range strings.Split(*ids, ",") {
			if !api.ValidID(id) {
				return Config{}, errors.New("--ids takes comma-separated paste ids")
			}
			cfg.IDs = append(cfg.IDs, id)
		}
	}
	if cfg.Mix["diff"] > 0 && len(cfg.IDs) == 0 {
		return Config{}, errors.New("diff needs --ids naming pastes that have a second revision")
	}
	if key := getenv("DOXLAND_API_KEY"); key != "" {
		if !api.ValidAPIKey(key) {
			return Config{}, api.ErrInvalidAPIKey
		}
		if base.Scheme != "https" && !isLoopback(base.Hostname()) {
			return Config{}, api.ErrInsecureKey
		}
		cfg.APIKey = key
	}
	return cfg, nil
}

func writeText(w io.Writer, rep Report) {
	fmt.Fprintf(w, "target %s, %.3f s, %d requests, %.1f req/s, %d transport errors, %d seeded pastes\n", rep.Target, rep.DurationSeconds, rep.Total, rep.RequestsPerSec, rep.TransportErrors, rep.Seeded)
	tw := tabwriter.NewWriter(w, 0, 4, 2, ' ', 0)
	fmt.Fprintln(tw, "OP\tCOUNT\tERRORS\tP50 MS\tP90 MS\tP95 MS\tP99 MS\tMAX MS\tSTATUS")
	names := make([]string, 0, len(rep.Ops))
	for name := range rep.Ops {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		s := rep.Ops[name]
		codes := make([]string, 0, len(s.Status))
		for code, n := range s.Status {
			codes = append(codes, code+"="+strconv.Itoa(n))
		}
		sort.Strings(codes)
		fmt.Fprintf(tw, "%s\t%d\t%d\t%.2f\t%.2f\t%.2f\t%.2f\t%.2f\t%s\n", name, s.Count, s.Errors, s.LatencyMS.P50, s.LatencyMS.P90, s.LatencyMS.P95, s.LatencyMS.P99, s.LatencyMS.Max, strings.Join(codes, " "))
	}
	_ = tw.Flush()
	if rep.Events != nil {
		writeEvents(w, rep.Events)
	}
}

const usage = `usage: loadgen [flags]
  --url URL            target (default http://127.0.0.1:21080, loopback only unless --allow-remote)
  --duration D         run time (default 10s)
  --requests N         stop after N requests (0 = no limit)
  --concurrency N      parallel workers (default 8)
  --rate R             overall requests per second (0 = unlimited)
  --mix SPEC           op weights, ops: health languages list get raw create home page diff feed
                       (home and page fetch the HTML of / and /p/{id}, diff the JSON diff of
                       revisions 1 and 2 of an --ids paste, feed /feed/recent.atom)
  --size N             bytes per created paste (default 512)
  --seed N             pastes created before the run for get, raw and page (default 5)
  --ids A,B            existing paste ids for get, raw and page instead of seeding
  --pow                solve proof of work for anonymous creates
  --timeout D          per-request timeout (default 10s)
  --json               machine-readable report
  --streams N          also hold N event streams of /api/v1/events for the run (0 = none, at most 4096)
  --topics T,U         topics of the streams (default live; me, live, staff, paste:ID, device:UUID)
  --publish-rate R     public pastes created per second while the streams run; the report gives the delay
                       from each create to the next live.item event per stream
  ops also: trending stats ranks discover (v1 reads), comments reactions revisions (of a paste),
            etag (a paste read repeating its ETag in If-None-Match, mostly 304)
  DOXLAND_API_KEY         optional API key (created pastes are unlisted and expire after 10 minutes)
`

func Main(ctx context.Context, args []string, stdout, stderr io.Writer, getenv func(string) string) int {
	cfg, err := parse(args, getenv)
	if err != nil {
		if errors.Is(err, flag.ErrHelp) {
			fmt.Fprint(stdout, usage)
			return 0
		}
		fmt.Fprintf(stderr, "loadgen: %s\n%s", api.Printable(err.Error()), usage)
		return 2
	}
	rep := newRunner(cfg).run(ctx)
	if cfg.JSON {
		enc := json.NewEncoder(stdout)
		enc.SetIndent("", "  ")
		_ = enc.Encode(rep)
	} else {
		writeText(stdout, rep)
	}
	if rep.Total > 0 && rep.TransportErrors == rep.Total {
		fmt.Fprintln(stderr, "loadgen: every request failed at the transport level; is the target running?")
		return 1
	}
	return 0
}
