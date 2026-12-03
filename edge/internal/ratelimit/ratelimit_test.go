package ratelimit

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"hash/maphash"
	"io"
	"net"
	"os"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/redis/go-redis/v9"
	"github.com/redis/go-redis/v9/maintnotifications"
)

type clock struct {
	mu sync.Mutex
	t  time.Time
}

func (c *clock) now() time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.t
}

func (c *clock) advance(d time.Duration) {
	c.mu.Lock()
	c.t = c.t.Add(d)
	c.mu.Unlock()
}

func subject() string {
	b := make([]byte, 16)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func testValkey(t *testing.T) *redis.Client {
	t.Helper()
	url := os.Getenv("DOXLAND_EDGE_TEST_VALKEY_URL")
	if url == "" {
		t.Fatal("DOXLAND_EDGE_TEST_VALKEY_URL is required (make edge-test loads it)")
	}
	opts, err := redis.ParseURL(url)
	if err != nil {
		t.Fatalf("parse valkey url: %v", err)
	}
	opts.Protocol = 2
	opts.DisableIdentity = true
	opts.MaintNotificationsConfig = &maintnotifications.Config{Mode: maintnotifications.ModeDisabled}
	c := redis.NewClient(opts)
	t.Cleanup(func() { _ = c.Close() })
	return c
}

func TestNewClass(t *testing.T) {
	cases := []struct {
		q, b int64
		w    time.Duration
		want time.Duration
	}{
		{3000, 200, time.Minute, 20 * time.Millisecond},
		{300, 30, time.Minute, 200 * time.Millisecond},
		{1200, 100, time.Minute, 50 * time.Millisecond},
		{7, 1, time.Second, 143 * time.Millisecond},
		{100000, 1, time.Second, time.Millisecond},
	}
	for _, c := range cases {
		if got := NewClass("x", c.q, c.w, c.b); got.Interval != c.want || got.Burst != c.b {
			t.Errorf("NewClass(%d/%v) = %+v", c.q, c.w, got)
		}
	}
}

func TestRetryAfterSeconds(t *testing.T) {
	cases := map[time.Duration]int64{0: 1, time.Millisecond: 1, time.Second: 1, 1001 * time.Millisecond: 2}
	for d, want := range cases {
		if got := (Decision{RetryAfter: d}).RetryAfterSeconds(); got != want {
			t.Errorf("%v: %d", d, got)
		}
	}
}

func one(c Class) []Class { return []Class{c} }

func TestMemoryGCRA(t *testing.T) {
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	m := NewMemory(1024, clk.now)
	c := NewClass("write", 300, time.Minute, 30)
	for i := range 30 {
		d := m.Allow(one(c), "a")
		if !d.Allowed {
			t.Fatalf("request %d denied", i)
		}
		if d.Remaining != int64(29-i) {
			t.Fatalf("request %d remaining %d", i, d.Remaining)
		}
	}
	d := m.Allow(one(c), "a")
	if d.Allowed || d.RetryAfter != 200*time.Millisecond || d.Class != "write" {
		t.Fatalf("31st: %+v", d)
	}
	if !m.Allow(one(c), "b").Allowed {
		t.Fatal("other subject limited")
	}
	clk.advance(200 * time.Millisecond)
	if !m.Allow(one(c), "a").Allowed {
		t.Fatal("not refilled")
	}
	if m.Allow(one(c), "a").Allowed {
		t.Fatal("refilled too much")
	}
}

func TestMemoryClassesAreAllOrNothing(t *testing.T) {
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	m := NewMemory(1024, clk.now)
	all := NewClass("all", 1, time.Hour, 10)
	write := NewClass("write", 1, time.Hour, 2)
	for i := range 2 {
		if d := m.Allow([]Class{all, write}, "s"); !d.Allowed || d.Remaining != 1-int64(i) {
			t.Fatalf("request %d: %+v", i, d)
		}
	}
	for range 5 {
		if d := m.Allow([]Class{all, write}, "s"); d.Allowed || d.Class != "write" {
			t.Fatalf("write limit not applied: %+v", d)
		}
	}
	for i := range 8 {
		if !m.Allow(one(all), "s").Allowed {
			t.Fatalf("a denied write consumed the shared budget (request %d)", i)
		}
	}
	if d := m.Allow(one(all), "s"); d.Allowed || d.Class != "all" {
		t.Fatalf("all budget: %+v", d)
	}
}

func TestInvalidRequestsFailClosed(t *testing.T) {
	m := NewMemory(1024, time.Now)
	c := NewClass("all", 10, time.Second, 5)
	bad := []struct {
		classes []Class
		subject string
	}{
		{nil, "s"},
		{[]Class{c, c}, "s"},
		{[]Class{c, NewClass("b", 1, time.Second, 1), NewClass("x", 1, time.Second, 1), NewClass("y", 1, time.Second, 1), NewClass("z", 1, time.Second, 1)}, "s"},
		{[]Class{{Name: "Bad", Interval: time.Second, Burst: 1}}, "s"},
		{[]Class{{Name: "zero", Interval: 0, Burst: 1}}, "s"},
		{[]Class{{Name: "noburst", Interval: time.Second, Burst: 0}}, "s"},
		{[]Class{c}, ""},
		{[]Class{c}, "a:b"},
		{[]Class{c}, "a b"},
		{[]Class{c}, string(make([]byte, 65))},
	}
	for _, b := range bad {
		if d := m.Allow(b.classes, b.subject); d.Allowed || d.Class != "invalid" {
			t.Errorf("memory accepted %v %q", b.classes, b.subject)
		}
		if _, err := NewValkey(nil, "p:").Allow(context.Background(), b.classes, b.subject); !errors.Is(err, ErrRequest) {
			t.Errorf("valkey accepted %v %q: %v", b.classes, b.subject, err)
		}
		f := NewFallback(NewValkey(nil, "p:"), m, FallbackOptions{})
		if d := f.Allow(context.Background(), b.classes, b.subject); d.Allowed {
			t.Errorf("fallback accepted %v %q", b.classes, b.subject)
		}
	}
	if m.Len() != 0 {
		t.Fatal("invalid requests stored state")
	}
}

func TestMemoryBoundedAndFailsClosed(t *testing.T) {
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	m := NewMemory(shardCount, clk.now)
	c := NewClass("all", 1, time.Hour, 5)
	allowed := 0
	for i := range 10 * shardCount {
		if m.Allow(one(c), subject()+string(rune('a'+i%26))).Allowed {
			allowed++
		}
	}
	if m.Len() > shardCount {
		t.Fatalf("memory grew to %d entries", m.Len())
	}
	if allowed == 10*shardCount {
		t.Fatal("full table did not deny new subjects")
	}
	if m.Refusals() == 0 {
		t.Fatal("refusals not counted")
	}
	clk.advance(2 * time.Hour)
	if !m.Allow(one(c), "fresh").Allowed {
		t.Fatal("expired entries not swept")
	}
}

func TestMemorySweepIsThrottled(t *testing.T) {
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	m := NewMemory(shardCount, clk.now)
	c := NewClass("all", 1000, time.Second, 1)
	held := map[int]string{}
	for len(held) < shardCount {
		s := subject()
		idx := int(maphashIndex(m, c, s))
		if _, ok := held[idx]; ok {
			continue
		}
		if !m.Allow(one(c), s).Allowed {
			t.Fatal("empty shard refused a subject")
		}
		held[idx] = s
	}
	var probe string
	for {
		probe = subject()
		if _, ok := held[int(maphashIndex(m, c, probe))]; ok {
			break
		}
	}
	idx := int(maphashIndex(m, c, probe))
	clk.advance(500 * time.Microsecond)
	if m.Allow(one(c), probe).Allowed {
		t.Fatal("full shard admitted a new subject")
	}
	clk.advance(10 * time.Millisecond)
	if d := m.Allow(one(c), probe); d.Allowed || d.RetryAfter != time.Second {
		t.Fatalf("shard swept again within the cooldown: %+v", d)
	}
	if next := m.shards[idx].nextSweep; next != clk.now().UnixMilli()-10+1000 {
		t.Fatalf("next sweep %d", next)
	}
	clk.advance(time.Second)
	if !m.Allow(one(c), probe).Allowed {
		t.Fatal("expired entry not swept after the cooldown")
	}
}

func maphashIndex(m *Memory, c Class, s string) uint64 {
	return maphash.String(m.seed, c.Name+":"+s) % shardCount
}

func TestValkeyGCRA(t *testing.T) {
	v := NewValkey(testValkey(t), "doxland:edge:rl:")
	ctx := context.Background()
	c := NewClass("write", 300, time.Minute, 30)
	s := subject()
	for i := range 30 {
		d, err := v.Allow(ctx, one(c), s)
		if err != nil {
			t.Fatalf("allow: %v", err)
		}
		if !d.Allowed {
			t.Fatalf("request %d denied", i)
		}
	}
	d, err := v.Allow(ctx, one(c), s)
	if err != nil {
		t.Fatal(err)
	}
	if d.Allowed || d.RetryAfter <= 0 || d.RetryAfter > 200*time.Millisecond || d.Class != "write" {
		t.Fatalf("31st: %+v", d)
	}
	other, err := v.Allow(ctx, one(c), subject())
	if err != nil || !other.Allowed {
		t.Fatalf("other subject: %+v %v", other, err)
	}
	time.Sleep(250 * time.Millisecond)
	d, err = v.Allow(ctx, one(c), s)
	if err != nil || !d.Allowed {
		t.Fatalf("after refill: %+v %v", d, err)
	}
}

func TestValkeyClassesAreAllOrNothing(t *testing.T) {
	client := testValkey(t)
	v := NewValkey(client, "doxland:edge:rl:")
	ctx := context.Background()
	all := NewClass("all", 1, time.Hour, 10)
	write := NewClass("write", 1, time.Hour, 2)
	s := subject()
	for i := range 2 {
		if d, err := v.Allow(ctx, []Class{all, write}, s); err != nil || !d.Allowed || d.Remaining != 1-int64(i) {
			t.Fatalf("request %d: %+v %v", i, d, err)
		}
	}
	for range 5 {
		if d, err := v.Allow(ctx, []Class{all, write}, s); err != nil || d.Allowed || d.Class != "write" {
			t.Fatalf("write limit: %+v %v", d, err)
		}
	}
	for i := range 8 {
		if d, err := v.Allow(ctx, one(all), s); err != nil || !d.Allowed {
			t.Fatalf("a denied write consumed the shared budget (request %d): %v", i, err)
		}
	}
	ttl, err := client.PTTL(ctx, "doxland:edge:rl:all:"+s).Result()
	if err != nil || ttl <= 0 || ttl > 10*time.Hour {
		t.Fatalf("key expiry %v %v", ttl, err)
	}
	if err := client.Set(ctx, "doxland:edge:rl:all:"+subject(), "garbage", time.Minute).Err(); err != nil {
		t.Fatal(err)
	}
	g := subject()
	if err := client.Set(ctx, "doxland:edge:rl:all:"+g, "garbage", time.Minute).Err(); err != nil {
		t.Fatal(err)
	}
	if d, err := v.Allow(ctx, one(all), g); err != nil || !d.Allowed {
		t.Fatalf("garbage state not treated as empty: %+v %v", d, err)
	}
}

func TestValkeyConcurrentNeverExceedsBurst(t *testing.T) {
	v := NewValkey(testValkey(t), "doxland:edge:rl:")
	c := NewClass("api", 1, time.Hour, 20)
	s := subject()
	var mu sync.Mutex
	allowed := 0
	var wg sync.WaitGroup
	for range 60 {
		wg.Go(func() {
			d, err := v.Allow(context.Background(), one(c), s)
			if err != nil {
				t.Error(err)
				return
			}
			if d.Allowed {
				mu.Lock()
				allowed++
				mu.Unlock()
			}
		})
	}
	wg.Wait()
	if allowed != 20 {
		t.Fatalf("allowed %d of burst 20", allowed)
	}
}

func TestFallbackUsesMemoryWhenValkeyDown(t *testing.T) {
	dead := redis.NewClient(&redis.Options{
		Addr:                     "127.0.0.1:1",
		Protocol:                 2,
		DisableIdentity:          true,
		MaxRetries:               -1,
		DialerRetries:            1,
		DialTimeout:              50 * time.Millisecond,
		MaintNotificationsConfig: &maintnotifications.Config{Mode: maintnotifications.ModeDisabled},
	})
	defer dead.Close()
	var changes []string
	var kinds []string
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	f := NewFallback(NewValkey(dead, "doxland:edge:rl:"), NewMemory(1024, clk.now), FallbackOptions{
		Timeout:  100 * time.Millisecond,
		Cooldown: 5 * time.Second,
		Now:      clk.now,
		OnChange: func(a bool, kind string) { changes = append(changes, fmt.Sprintf("%v %s", a, kind)) },
		OnError:  func(kind string) { kinds = append(kinds, kind) },
	})
	c := NewClass("write", 300, time.Minute, 3)
	for i := range 3 {
		if !f.Allow(context.Background(), one(c), "x").Allowed {
			t.Fatalf("request %d denied", i)
		}
	}
	if f.Allow(context.Background(), one(c), "x").Allowed {
		t.Fatal("fallback did not limit")
	}
	if !f.Active() || len(changes) != 1 || changes[0] != "true connect" || len(kinds) != 1 || kinds[0] != "connect" {
		t.Fatalf("fallback state %v %v %v", f.Active(), changes, kinds)
	}
}

func TestFallbackIgnoresCallerCancellation(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			go func() { _, _ = io.Copy(io.Discard, c) }()
		}
	}()
	silent := redis.NewClient(&redis.Options{
		Addr: ln.Addr().String(), Protocol: 2, DisableIdentity: true, MaxRetries: -1, ContextTimeoutEnabled: true,
		MaintNotificationsConfig: &maintnotifications.Config{Mode: maintnotifications.ModeDisabled},
	})
	defer silent.Close()
	f := NewFallback(NewValkey(silent, "p:"), NewMemory(1024, time.Now), FallbackOptions{Timeout: 2 * time.Second})
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	if !f.Allow(ctx, one(NewClass("all", 10, time.Second, 5)), "x").Allowed {
		t.Fatal("cancelled caller denied")
	}
	if f.Active() {
		t.Fatal("a cancelled caller marked Valkey down")
	}
}

func TestFallbackProbesWithOneRequest(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	var conns atomic.Int64
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			conns.Add(1)
			go func() { _, _ = io.Copy(io.Discard, c) }()
		}
	}()
	silent := redis.NewClient(&redis.Options{
		Addr: ln.Addr().String(), Protocol: 2, DisableIdentity: true, MaxRetries: -1, ContextTimeoutEnabled: true, PoolSize: 64,
		MaintNotificationsConfig: &maintnotifications.Config{Mode: maintnotifications.ModeDisabled},
	})
	defer silent.Close()
	clk := &clock{t: time.UnixMilli(1_800_000_000_000)}
	f := NewFallback(NewValkey(silent, "p:"), NewMemory(1024, clk.now), FallbackOptions{Timeout: 200 * time.Millisecond, Cooldown: time.Second, Now: clk.now})
	f.active.Store(true)
	f.downUntil.Store(clk.now().Add(-time.Millisecond).UnixNano())
	c := NewClass("all", 3000, time.Minute, 200)
	var slow atomic.Int64
	var wg sync.WaitGroup
	start := make(chan struct{})
	for range 20 {
		wg.Go(func() {
			<-start
			began := time.Now()
			if !f.Allow(context.Background(), one(c), subject()).Allowed {
				t.Error("denied while probing")
			}
			if time.Since(began) >= 150*time.Millisecond {
				slow.Add(1)
			}
		})
	}
	close(start)
	wg.Wait()
	if slow.Load() != 1 || conns.Load() != 1 {
		t.Fatalf("%d requests waited for Valkey over %d connections, want one probe", slow.Load(), conns.Load())
	}
	if !f.Active() || f.downUntil.Load() <= clk.now().UnixNano() {
		t.Fatal("failed probe did not restart the cooldown")
	}
}

func TestErrorKind(t *testing.T) {
	cases := map[string]error{
		"":         nil,
		"timeout":  context.DeadlineExceeded,
		"canceled": context.Canceled,
		"pool":     redis.ErrPoolTimeout,
		"reply":    errBadReply,
		"request":  ErrRequest,
		"connect":  &net.OpError{Op: "dial", Err: errors.New("refused")},
		"network":  io.ErrUnexpectedEOF,
		"other":    errors.New("x"),
	}
	for want, err := range cases {
		if got := ErrorKind(fmt.Errorf("wrapped: %w", err)); err != nil && got != want {
			t.Errorf("%v: %q, want %q", err, got, want)
		}
	}
	if ErrorKind(nil) != "" {
		t.Error("nil error has a kind")
	}
	for msg, want := range map[string]string{
		"NOPERM this user has no permissions": "noperm", "WRONGPASS invalid": "auth", "NOAUTH required": "auth",
		"BUSY script": "busy", "LOADING dataset": "loading", "OOM command": "oom", "NOSCRIPT x": "noscript", "ERR other": "server",
	} {
		if got := serverErrorKind(msg); got != want {
			t.Errorf("%q: %q", msg, got)
		}
	}
}

func TestFallbackRecovers(t *testing.T) {
	clk := &clock{t: time.Now()}
	var changes []bool
	f := NewFallback(NewValkey(testValkey(t), "doxland:edge:rl:"), NewMemory(1024, clk.now), FallbackOptions{
		Timeout:  time.Second,
		Cooldown: time.Second,
		Now:      clk.now,
		OnChange: func(a bool, _ string) { changes = append(changes, a) },
	})
	f.active.Store(true)
	f.downUntil.Store(clk.now().Add(time.Second).UnixNano())
	c := NewClass("all", 3000, time.Minute, 200)
	if !f.Allow(context.Background(), one(c), subject()).Allowed {
		t.Fatal("denied during cooldown")
	}
	if !f.Active() {
		t.Fatal("left fallback during cooldown")
	}
	clk.advance(2 * time.Second)
	if !f.Allow(context.Background(), one(c), subject()).Allowed {
		t.Fatal("denied after recovery")
	}
	if f.Active() || len(changes) != 1 || changes[0] {
		t.Fatalf("state %v %v", f.Active(), changes)
	}
}
