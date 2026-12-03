package ratelimit

import (
	"sync"
	"time"
)

const pruneAbove = 10000

type GCRA struct {
	interval time.Duration
	tau      time.Duration

	mu  sync.Mutex
	tat map[string]time.Time
}

func NewGCRA(quota int, window time.Duration, burst int) *GCRA {
	if quota < 1 || burst < 1 || window <= 0 {
		panic("ratelimit: invalid gcra parameters")
	}
	interval := window / time.Duration(quota)
	return &GCRA{interval: interval, tau: time.Duration(burst-1) * interval, tat: map[string]time.Time{}}
}

func (g *GCRA) Allow(key string, now time.Time) (bool, time.Duration) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if len(g.tat) > pruneAbove {
		for k, t := range g.tat {
			if !t.After(now) {
				delete(g.tat, k)
			}
		}
	}
	tat := g.tat[key]
	if tat.Before(now) {
		tat = now
	}
	if wait := tat.Sub(now) - g.tau; wait > 0 {
		return false, wait
	}
	g.tat[key] = tat.Add(g.interval)
	return true, 0
}

type Notice struct {
	every time.Duration

	mu   sync.Mutex
	last map[string]time.Time
}

func NewNotice(every time.Duration) *Notice {
	return &Notice{every: every, last: map[string]time.Time{}}
}

func (n *Notice) Due(key string, now time.Time) bool {
	n.mu.Lock()
	defer n.mu.Unlock()
	if len(n.last) > pruneAbove {
		for k, t := range n.last {
			if now.Sub(t) >= n.every {
				delete(n.last, k)
			}
		}
	}
	if t, ok := n.last[key]; ok && now.Sub(t) < n.every {
		return false
	}
	n.last[key] = now
	return true
}

type Bucket struct {
	capacity float64
	rate     float64

	mu     sync.Mutex
	tokens float64
	at     time.Time
}

func NewBucket(capacity int, every time.Duration) *Bucket {
	return &Bucket{capacity: float64(capacity), rate: 1 / every.Seconds(), tokens: float64(capacity)}
}

func (b *Bucket) refill(now time.Time) {
	if b.at.IsZero() {
		b.at = now
		return
	}
	if dt := now.Sub(b.at).Seconds(); dt > 0 {
		b.tokens = min(b.capacity, b.tokens+dt*b.rate)
		b.at = now
	}
}

func (b *Bucket) Take(now time.Time) (bool, time.Duration) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.refill(now)
	if b.tokens >= 1 {
		b.tokens--
		return true, 0
	}
	return false, time.Duration((1 - b.tokens) / b.rate * float64(time.Second))
}

func (b *Bucket) Available(now time.Time) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.refill(now)
	return b.tokens >= 1
}
