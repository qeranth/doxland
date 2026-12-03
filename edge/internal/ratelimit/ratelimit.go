package ratelimit

import (
	"context"
	"errors"
	"fmt"
	"hash/maphash"
	"io"
	"net"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/redis/go-redis/v9"
)

const (
	MaxClasses     = 4
	maxNameLen     = 32
	maxSubjectLen  = 64
	shardCount     = 64
	sweepCooldown  = time.Second
	maxReplyMillis = int64(24 * time.Hour / time.Millisecond)
)

type Class struct {
	Name     string
	Interval time.Duration
	Burst    int64
}

func NewClass(name string, quota int64, window time.Duration, burst int64) Class {
	ms := max((window.Milliseconds()+quota-1)/quota, 1)
	return Class{Name: name, Interval: time.Duration(ms) * time.Millisecond, Burst: burst}
}

func (c Class) valid() bool {
	if c.Name == "" || len(c.Name) > maxNameLen || c.Interval < time.Millisecond || c.Burst < 1 {
		return false
	}
	for i := 0; i < len(c.Name); i++ {
		ch := c.Name[i]
		if (ch < 'a' || ch > 'z') && (ch < '0' || ch > '9') && ch != '_' {
			return false
		}
	}
	return true
}

type Decision struct {
	Allowed    bool
	Remaining  int64
	RetryAfter time.Duration
	Class      string
}

func (d Decision) RetryAfterSeconds() int64 {
	s := int64((d.RetryAfter + time.Second - 1) / time.Second)
	return max(s, 1)
}

var (
	ErrRequest  = errors.New("ratelimit: invalid classes or subject")
	errBadReply = errors.New("ratelimit: unexpected reply")
)

func checkRequest(classes []Class, subject string) error {
	if len(classes) == 0 || len(classes) > MaxClasses || subject == "" || len(subject) > maxSubjectLen || strings.ContainsAny(subject, ": \r\n") {
		return ErrRequest
	}
	for i, c := range classes {
		if !c.valid() {
			return ErrRequest
		}
		for _, prev := range classes[:i] {
			if prev.Name == c.Name {
				return ErrRequest
			}
		}
	}
	return nil
}

func denyRequest() Decision {
	return Decision{RetryAfter: time.Second, Class: "invalid"}
}

const gcraScript = `
local t = redis.call('TIME')
local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local n = #KEYS
local nexts = {}
local remaining = -1
for i = 1, n do
  local interval = tonumber(ARGV[2 * i - 1])
  local burst = tonumber(ARGV[2 * i])
  local tat = now
  local stored = tonumber(redis.call('GET', KEYS[i]))
  if stored and stored > now then
    tat = stored
  end
  local nxt = tat + interval
  local allow = nxt - burst * interval
  if now < allow then
    return {0, allow - now, i}
  end
  nexts[i] = nxt
  local left = math.floor((now - allow) / interval)
  if remaining < 0 or left < remaining then
    remaining = left
  end
end
for i = 1, n do
  redis.call('SET', KEYS[i], nexts[i], 'PX', nexts[i] - now)
end
return {1, remaining, 0}
`

type Valkey struct {
	client redis.Scripter
	script *redis.Script
	prefix string
}

func NewValkey(client redis.Scripter, prefix string) *Valkey {
	return &Valkey{client: client, script: redis.NewScript(gcraScript), prefix: prefix}
}

func (v *Valkey) Allow(ctx context.Context, classes []Class, subject string) (Decision, error) {
	if err := checkRequest(classes, subject); err != nil {
		return Decision{}, err
	}
	keys := make([]string, len(classes))
	args := make([]any, 0, 2*len(classes))
	for i, c := range classes {
		keys[i] = v.prefix + c.Name + ":" + subject
		args = append(args, c.Interval.Milliseconds(), c.Burst)
	}
	res, err := v.script.Run(ctx, v.client, keys, args...).Int64Slice()
	if err != nil {
		return Decision{}, fmt.Errorf("valkey gcra: %w", err)
	}
	if len(res) != 3 || res[1] < 0 || res[1] > maxReplyMillis {
		return Decision{}, errBadReply
	}
	switch {
	case res[0] == 1 && res[2] == 0:
		return Decision{Allowed: true, Remaining: res[1]}, nil
	case res[0] == 0 && res[2] >= 1 && res[2] <= int64(len(classes)):
		return Decision{RetryAfter: time.Duration(res[1]) * time.Millisecond, Class: classes[res[2]-1].Name}, nil
	default:
		return Decision{}, errBadReply
	}
}

func ErrorKind(err error) string {
	var ne net.Error
	var rerr redis.Error
	var op *net.OpError
	switch {
	case err == nil:
		return ""
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &ne) && ne.Timeout():
		return "timeout"
	case errors.Is(err, context.Canceled):
		return "canceled"
	case errors.Is(err, redis.ErrPoolTimeout):
		return "pool"
	case errors.Is(err, errBadReply):
		return "reply"
	case errors.Is(err, ErrRequest):
		return "request"
	case errors.As(err, &rerr):
		return serverErrorKind(rerr.Error())
	case errors.As(err, &op) && op.Op == "dial":
		return "connect"
	case errors.As(err, &op), errors.Is(err, io.EOF), errors.Is(err, io.ErrUnexpectedEOF), errors.Is(err, redis.ErrClosed):
		return "network"
	default:
		return "other"
	}
}

func serverErrorKind(msg string) string {
	prefix, _, _ := strings.Cut(msg, " ")
	switch prefix {
	case "NOPERM":
		return "noperm"
	case "WRONGPASS", "NOAUTH":
		return "auth"
	case "BUSY":
		return "busy"
	case "LOADING":
		return "loading"
	case "OOM":
		return "oom"
	case "NOSCRIPT":
		return "noscript"
	default:
		return "server"
	}
}

type Memory struct {
	shards       [shardCount]memShard
	seed         maphash.Seed
	perShard     int
	now          func() time.Time
	denyWhenFull time.Duration
	refusals     atomic.Uint64
}

type memShard struct {
	mu        sync.Mutex
	tat       map[string]int64
	nextSweep int64
}

func NewMemory(capacity int, now func() time.Time) *Memory {
	m := &Memory{
		seed:         maphash.MakeSeed(),
		perShard:     max(capacity/shardCount, 1),
		now:          now,
		denyWhenFull: sweepCooldown,
	}
	for i := range m.shards {
		m.shards[i].tat = make(map[string]int64)
	}
	return m
}

func (m *Memory) Len() int {
	n := 0
	for i := range m.shards {
		s := &m.shards[i]
		s.mu.Lock()
		n += len(s.tat)
		s.mu.Unlock()
	}
	return n
}

func (m *Memory) Refusals() uint64 {
	return m.refusals.Load()
}

type memSlot struct {
	key   string
	shard int
	next  int64
	isNew bool
}

func (m *Memory) Allow(classes []Class, subject string) Decision {
	if checkRequest(classes, subject) != nil {
		return denyRequest()
	}
	slots := make([]memSlot, len(classes))
	order := make([]int, 0, len(classes))
	for i, c := range classes {
		key := c.Name + ":" + subject
		idx := int(maphash.String(m.seed, key) % shardCount)
		slots[i] = memSlot{key: key, shard: idx}
		if !slices.Contains(order, idx) {
			order = append(order, idx)
		}
	}
	slices.Sort(order)
	for _, idx := range order {
		m.shards[idx].mu.Lock()
	}
	defer func() {
		for _, idx := range order {
			m.shards[idx].mu.Unlock()
		}
	}()
	now := m.now().UnixMilli()
	remaining := int64(-1)
	for i, c := range classes {
		s := &m.shards[slots[i].shard]
		interval := c.Interval.Milliseconds()
		tat, ok := s.tat[slots[i].key]
		if !ok || tat < now {
			tat = now
		}
		next := tat + interval
		allowAt := next - c.Burst*interval
		if now < allowAt {
			return Decision{RetryAfter: time.Duration(allowAt-now) * time.Millisecond, Class: c.Name}
		}
		slots[i].next = next
		slots[i].isNew = !ok
		if left := (now - allowAt) / interval; remaining < 0 || left < remaining {
			remaining = left
		}
	}
	for i, c := range classes {
		if slots[i].isNew && !m.makeRoom(slots[i].shard, now, slots[:i]) {
			m.refusals.Add(1)
			return Decision{RetryAfter: m.denyWhenFull, Class: c.Name}
		}
	}
	for _, slot := range slots {
		m.shards[slot.shard].tat[slot.key] = slot.next
	}
	return Decision{Allowed: true, Remaining: remaining}
}

func (m *Memory) makeRoom(idx int, now int64, earlier []memSlot) bool {
	s := &m.shards[idx]
	pending := 0
	for _, prev := range earlier {
		if prev.isNew && prev.shard == idx {
			pending++
		}
	}
	if len(s.tat)+pending < m.perShard {
		return true
	}
	if now < s.nextSweep {
		return false
	}
	s.nextSweep = now + m.denyWhenFull.Milliseconds()
	for k, v := range s.tat {
		if v <= now {
			delete(s.tat, k)
		}
	}
	return len(s.tat)+pending < m.perShard
}

type Fallback struct {
	primary   *Valkey
	secondary *Memory
	timeout   time.Duration
	cooldown  time.Duration
	now       func() time.Time
	downUntil atomic.Int64
	active    atomic.Bool
	probing   atomic.Bool
	onChange  func(active bool, kind string)
	onError   func(kind string)
}

type FallbackOptions struct {
	Timeout  time.Duration
	Cooldown time.Duration
	Now      func() time.Time
	OnChange func(active bool, kind string)
	OnError  func(kind string)
}

func NewFallback(primary *Valkey, secondary *Memory, opts FallbackOptions) *Fallback {
	f := &Fallback{
		primary:   primary,
		secondary: secondary,
		timeout:   opts.Timeout,
		cooldown:  opts.Cooldown,
		now:       opts.Now,
		onChange:  opts.OnChange,
		onError:   opts.OnError,
	}
	if f.timeout <= 0 {
		f.timeout = 300 * time.Millisecond
	}
	if f.cooldown <= 0 {
		f.cooldown = 5 * time.Second
	}
	if f.now == nil {
		f.now = time.Now
	}
	if f.onChange == nil {
		f.onChange = func(bool, string) {}
	}
	if f.onError == nil {
		f.onError = func(string) {}
	}
	return f
}

func (f *Fallback) Active() bool {
	return f.active.Load()
}

func (f *Fallback) Allow(ctx context.Context, classes []Class, subject string) Decision {
	if checkRequest(classes, subject) != nil {
		return denyRequest()
	}
	now := f.now()
	if f.active.Load() {
		if now.UnixNano() < f.downUntil.Load() || !f.probing.CompareAndSwap(false, true) {
			return f.secondary.Allow(classes, subject)
		}
		defer f.probing.Store(false)
	}
	callerBound := false
	if dl, ok := ctx.Deadline(); ok && dl.Before(now.Add(f.timeout)) {
		callerBound = true
	}
	cctx, cancel := context.WithTimeout(ctx, f.timeout)
	defer cancel()
	d, err := f.primary.Allow(cctx, classes, subject)
	if err != nil {
		kind := ErrorKind(err)
		if ctx.Err() != nil || (callerBound && kind == "timeout") {
			return f.secondary.Allow(classes, subject)
		}
		f.onError(kind)
		f.downUntil.Store(now.Add(f.cooldown).UnixNano())
		if f.active.CompareAndSwap(false, true) {
			f.onChange(true, kind)
		}
		return f.secondary.Allow(classes, subject)
	}
	if f.active.CompareAndSwap(true, false) {
		f.onChange(false, "")
	}
	return d
}
