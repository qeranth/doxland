package loadgen

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net/http"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	maxStreams    = 4096
	maxTopics     = 16
	maxFrameBytes = 1 << 20
	maxDelays     = 100_000
)

var (
	tokenPattern = regexp.MustCompile(`^dxe_[A-Za-z0-9_-]{43}$`)
	topicPattern = regexp.MustCompile(`^(me|live|staff|paste:[0-9A-Za-z]{12}|device:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$`)
)

type EventReport struct {
	Streams      int              `json:"streams"`
	Opened       int64            `json:"opened"`
	Refused      map[string]int64 `json:"refused"`
	ReadyMS      Latency          `json:"ready_ms"`
	Events       map[string]int64 `json:"events"`
	Keepalives   int64            `json:"keepalives"`
	Bytes        int64            `json:"bytes"`
	Published    int64            `json:"published"`
	DeliveryMS   Latency          `json:"delivery_ms"`
	Disconnected int64            `json:"disconnected"`
}

type eventRun struct {
	r          *runner
	wg         sync.WaitGroup
	mu         sync.Mutex
	refused    map[string]int64
	events     map[string]int64
	ready      []time.Duration
	delays     []time.Duration
	opened     atomic.Int64
	keepalives atomic.Int64
	bytes      atomic.Int64
	published  atomic.Int64
	dropped    atomic.Int64
	lastCreate atomic.Int64
}

func parseTopics(spec string) ([]string, error) {
	topics := strings.Split(spec, ",")
	if len(topics) == 0 || len(topics) > maxTopics {
		return nil, fmt.Errorf("--topics takes 1 to %d topics", maxTopics)
	}
	for _, t := range topics {
		if !topicPattern.MatchString(t) {
			return nil, errors.New("--topics names me, live, staff, paste:ID or device:UUID")
		}
	}
	seen := map[string]bool{}
	for _, t := range topics {
		if seen[t] {
			return nil, errors.New("--topics lists a topic twice")
		}
		seen[t] = true
	}
	return topics, nil
}

func (r *runner) mintToken(ctx context.Context) (string, int, error) {
	body, err := json.Marshal(map[string]any{"topics": r.cfg.Topics})
	if err != nil {
		return "", 0, err
	}
	status, data, err := r.send(ctx, "events_token", http.MethodPost, "/api/v1/events/tokens", nil, body)
	if err != nil {
		return "", 0, err
	}
	if status != http.StatusCreated && status != http.StatusOK {
		return "", status, nil
	}
	var out struct {
		Token string `json:"token"`
	}
	if json.Unmarshal(data, &out) != nil || !tokenPattern.MatchString(out.Token) {
		return "", status, errors.New("malformed event token")
	}
	return out.Token, status, nil
}

func (r *runner) startEvents(ctx context.Context) *eventRun {
	e := &eventRun{r: r, refused: map[string]int64{}, events: map[string]int64{}}
	for range r.cfg.Streams {
		e.wg.Add(1)
		go func() {
			defer e.wg.Done()
			e.stream(ctx)
		}()
	}
	return e
}

func (e *eventRun) refuse(reason string) {
	e.mu.Lock()
	e.refused[reason]++
	e.mu.Unlock()
}

func (e *eventRun) stream(ctx context.Context) {
	token, status, err := e.r.mintToken(ctx)
	switch {
	case err != nil:
		e.refuse("token_error")
		return
	case token == "":
		e.refuse("token_" + strconv.Itoa(status))
		return
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, e.r.endpoint("/api/v1/events", nil), nil)
	if err != nil {
		e.refuse("request")
		return
	}
	req.Header.Set("Accept", "text/event-stream")
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("User-Agent", "doxland-loadgen/1.0")
	client := &http.Client{Transport: e.r.client.Transport, CheckRedirect: e.r.client.CheckRedirect}
	start := time.Now()
	resp, err := client.Do(req)
	if err != nil {
		if ctx.Err() == nil {
			e.refuse("transport")
		}
		return
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		_, _ = io.Copy(io.Discard, io.LimitReader(resp.Body, 64<<10))
		e.refuse("status_" + strconv.Itoa(resp.StatusCode))
		return
	}
	e.opened.Add(1)
	e.read(ctx, resp.Body, start)
}

func (e *eventRun) read(ctx context.Context, body io.Reader, start time.Time) {
	reader := bufio.NewReaderSize(body, 64<<10)
	event := ""
	readySeen := false
	for {
		line, err := reader.ReadSlice('\n')
		e.bytes.Add(int64(len(line)))
		if err != nil {
			if !errors.Is(err, context.Canceled) && ctx.Err() == nil {
				e.dropped.Add(1)
			}
			return
		}
		if len(line) > maxFrameBytes {
			e.dropped.Add(1)
			return
		}
		text := strings.TrimRight(string(line), "\r\n")
		switch {
		case text == "":
			if event == "" {
				continue
			}
			e.count(event)
			if event == "ready" && !readySeen {
				readySeen = true
				e.mu.Lock()
				e.ready = append(e.ready, time.Since(start))
				e.mu.Unlock()
			}
			if event == "live.item" {
				e.delivered()
			}
			if event == "bye" {
				return
			}
			event = ""
		case strings.HasPrefix(text, ":"):
			e.keepalives.Add(1)
		case strings.HasPrefix(text, "event:"):
			event = strings.TrimSpace(strings.TrimPrefix(text, "event:"))
		}
	}
}

func (e *eventRun) count(event string) {
	if len(event) > 32 {
		event = "other"
	}
	e.mu.Lock()
	e.events[event]++
	e.mu.Unlock()
}

func (e *eventRun) delivered() {
	at := e.lastCreate.Load()
	if at == 0 {
		return
	}
	delay := time.Since(time.Unix(0, at))
	e.mu.Lock()
	if len(e.delays) < maxDelays {
		e.delays = append(e.delays, delay)
	}
	e.mu.Unlock()
}

func (r *runner) publish(ctx context.Context, e *eventRun) {
	ticker := time.NewTicker(time.Duration(float64(time.Second) / r.cfg.PublishRate))
	defer ticker.Stop()
	rng := rand.New(rand.NewPCG(rand.Uint64(), rand.Uint64()))
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
		if r.createPaste(ctx, rng, "public") {
			e.published.Add(1)
			e.lastCreate.Store(time.Now().UnixNano())
		}
	}
}

func (e *eventRun) finish() *EventReport {
	e.wg.Wait()
	e.mu.Lock()
	defer e.mu.Unlock()
	rep := &EventReport{
		Streams:      e.r.cfg.Streams,
		Opened:       e.opened.Load(),
		Refused:      e.refused,
		Events:       e.events,
		Keepalives:   e.keepalives.Load(),
		Bytes:        e.bytes.Load(),
		Published:    e.published.Load(),
		Disconnected: e.dropped.Load(),
	}
	ready := (&OpStats{samples: e.ready})
	ready.finish()
	rep.ReadyMS = ready.LatencyMS
	delays := (&OpStats{samples: e.delays})
	delays.finish()
	rep.DeliveryMS = delays.LatencyMS
	return rep
}

func writeEvents(w io.Writer, rep *EventReport) {
	var b bytes.Buffer
	fmt.Fprintf(&b, "events: %d of %d streams opened, %d disconnected, %d keep-alives, %d bytes\n", rep.Opened, rep.Streams,
		rep.Disconnected, rep.Keepalives, rep.Bytes)
	fmt.Fprintf(&b, "  ready ms p50 %.2f p95 %.2f max %.2f\n", rep.ReadyMS.P50, rep.ReadyMS.P95, rep.ReadyMS.Max)
	if rep.Published > 0 {
		fmt.Fprintf(&b, "  %d published, create to live.item ms p50 %.2f p95 %.2f max %.2f\n", rep.Published, rep.DeliveryMS.P50,
			rep.DeliveryMS.P95, rep.DeliveryMS.Max)
	}
	for _, m := range []map[string]int64{rep.Events, rep.Refused} {
		names := slices.Sorted(func(yield func(string) bool) {
			for k := range m {
				if !yield(k) {
					return
				}
			}
		})
		for _, k := range names {
			fmt.Fprintf(&b, "  %s %d\n", k, m[k])
		}
	}
	_, _ = w.Write(b.Bytes())
}
