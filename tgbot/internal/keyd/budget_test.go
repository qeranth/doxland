package keyd

import (
	"context"
	"fmt"
	"os"
	"slices"
	"testing"
	"time"

	"doxland/tgbot/internal/seal"
)

const budgetFrames = 3000

type budget struct {
	name  string
	p99   time.Duration
	timed func(ctx context.Context, c *Conn) error
}

func percentile(samples []time.Duration, q float64) time.Duration {
	slices.Sort(samples)
	return samples[min(len(samples)-1, int(float64(len(samples))*q))]
}

func TestStorageBudgetAgainstRunningKeyd(t *testing.T) {
	path := os.Getenv("DOXLAND_KEYD_BENCH_SOCKET")
	if path == "" {
		t.Skip("DOXLAND_KEYD_BENCH_SOCKET is not set (make storage-bench)")
	}
	ctx := context.Background()
	c := &Conn{Path: path}
	if _, err := c.Hello(ctx); err != nil {
		t.Fatalf("hello: %v", err)
	}
	dek, wrapped, err := c.NewDEK(ctx, seal.DomainTgDay, "2026-01-01")
	if err != nil {
		t.Fatalf("new key (is keyd unsealed?): %v", err)
	}
	clear(dek)
	c.Close()
	one := []Item{{Domain: seal.DomainTgDay, Ref: "2026-01-01", Wrapped: wrapped}}
	hundred := make([]Item, 100)
	for i := range hundred {
		hundred[i] = one[0]
	}
	unwrap := func(items []Item) func(context.Context, *Conn) error {
		return func(ctx context.Context, c *Conn) error {
			rs, err := c.Unwrap(ctx, items)
			if err != nil {
				return err
			}
			defer wipeResults(rs)
			for _, r := range rs {
				if r.Status != StatusOK {
					return fmt.Errorf("unwrap status %s", r.Status)
				}
			}
			return nil
		}
	}
	for _, b := range []budget{
		{"HELLO", 300 * time.Microsecond, func(ctx context.Context, c *Conn) error { _, err := c.Hello(ctx); return err }},
		{"UNWRAP of 1", 300 * time.Microsecond, unwrap(one)},
		{"NEW_DEK", 300 * time.Microsecond, func(ctx context.Context, c *Conn) error {
			k, _, err := c.NewDEK(ctx, seal.DomainTgDay, "2026-01-02")
			clear(k)
			return err
		}},
		{"UNWRAP of 100", time.Millisecond, unwrap(hundred)},
	} {
		conn := &Conn{Path: path}
		samples := make([]time.Duration, 0, budgetFrames)
		for range budgetFrames {
			start := time.Now()
			if err := b.timed(ctx, conn); err != nil {
				t.Fatalf("%s: %v", b.name, err)
			}
			samples = append(samples, time.Since(start))
		}
		conn.Close()
		p50, p99 := percentile(samples, 0.50), percentile(samples, 0.99)
		t.Logf("%-14s p50 %8s  p99 %8s  budget p99 %s", b.name, p50, p99, b.p99)
		if p99 > b.p99 {
			t.Errorf("%s: p99 %s exceeds the budget of %s (STORAGE §11)", b.name, p99, b.p99)
		}
	}
	c = &Conn{Path: path}
	defer c.Close()
	start, items := time.Now(), 0
	for range budgetFrames {
		if err := unwrap(hundred)(ctx, c); err != nil {
			t.Fatal(err)
		}
		items += len(hundred)
	}
	rate := float64(items) / time.Since(start).Seconds()
	t.Logf("throughput     %.0f unwraps/s on one connection (budget 50000)", rate)
	if rate < 50000 {
		t.Errorf("throughput %.0f unwraps/s is below the budget of 50000 (STORAGE §11)", rate)
	}
}
