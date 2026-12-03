package ratelimit

import (
	"strconv"
	"testing"
	"time"
)

func TestGCRA(t *testing.T) {
	g := NewGCRA(20, time.Minute, 10)
	now := time.Unix(1000, 0)
	for i := range 10 {
		if ok, _ := g.Allow("u", now); !ok {
			t.Fatalf("burst request %d refused", i)
		}
	}
	ok, wait := g.Allow("u", now)
	if ok || wait != 3*time.Second {
		t.Fatalf("11th: %v %v", ok, wait)
	}
	if ok, _ := g.Allow("v", now); !ok {
		t.Fatal("keys share state")
	}
	if ok, _ := g.Allow("u", now.Add(3*time.Second)); !ok {
		t.Fatal("not refilled after one interval")
	}
	if ok, _ := g.Allow("u", now.Add(3*time.Second)); ok {
		t.Fatal("refilled too much")
	}
	hourly := NewGCRA(5, time.Hour, 5)
	for range 5 {
		hourly.Allow("x", now)
	}
	if ok, _ := hourly.Allow("x", now.Add(11*time.Minute)); ok {
		t.Fatal("hourly quota exceeded")
	}
	if ok, _ := hourly.Allow("x", now.Add(12*time.Minute)); !ok {
		t.Fatal("hourly quota does not refill")
	}
}

func TestGCRAPrunes(t *testing.T) {
	g := NewGCRA(1, time.Second, 1)
	now := time.Unix(1000, 0)
	for i := range pruneAbove + 10 {
		g.Allow(strconv.Itoa(i), now)
	}
	g.Allow("late", now.Add(time.Hour))
	if len(g.tat) > 2 {
		t.Fatalf("map not pruned: %d", len(g.tat))
	}
}

func TestNotice(t *testing.T) {
	n := NewNotice(time.Minute)
	now := time.Unix(1000, 0)
	if !n.Due("u", now) || n.Due("u", now.Add(59*time.Second)) || !n.Due("u", now.Add(time.Minute)) {
		t.Fatal("notice once a minute")
	}
}

func TestBucket(t *testing.T) {
	b := NewBucket(3, 3200*time.Millisecond)
	now := time.Unix(1000, 0)
	for i := range 3 {
		if ok, _ := b.Take(now); !ok {
			t.Fatalf("token %d", i)
		}
	}
	ok, wait := b.Take(now)
	if ok || wait != 3200*time.Millisecond {
		t.Fatalf("%v %v", ok, wait)
	}
	if b.Available(now.Add(3100 * time.Millisecond)) {
		t.Fatal("refilled early")
	}
	if !b.Available(now.Add(3200 * time.Millisecond)) {
		t.Fatal("not refilled")
	}
	if ok, _ := b.Take(now.Add(time.Hour)); !ok {
		t.Fatal("capacity")
	}
	for range 2 {
		b.Take(now.Add(time.Hour))
	}
	if ok, _ := b.Take(now.Add(time.Hour)); ok {
		t.Fatal("capacity exceeded after idle")
	}
}
