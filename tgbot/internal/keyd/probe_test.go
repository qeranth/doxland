package keyd_test

import (
	"context"
	"errors"
	"sync/atomic"
	"testing"
	"time"

	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/testkit"
)

func TestStatusIsPolledEveryTenSecondsAndProbedAfterASealedRefusal(t *testing.T) {
	if keyd.PollEvery != 10*time.Second {
		t.Fatalf("status poll every %v, want 10s", keyd.PollEvery)
	}
	fake := testkit.NewKeyd(t)
	k := fake.Keys(time.Now)
	var hellos atomic.Int32
	k.OnHello = func(keyd.State, uint64, float64) { hellos.Add(1) }
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		k.Poll(ctx)
		close(done)
	}()
	defer func() {
		cancel()
		<-done
	}()
	waitFor(t, func() bool { return hellos.Load() == 1 })
	time.Sleep(1100 * time.Millisecond)
	if hellos.Load() != 1 {
		t.Fatalf("%d hellos within a second, want one", hellos.Load())
	}
	fake.SetUnsealed(false)
	if _, _, err := k.NewDEK(ctx, seal.DomainTgDay, "2026-11-11"); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatalf("new dek from a sealed keyd: %v", err)
	}
	waitFor(t, func() bool { return hellos.Load() == 2 })
	if k.State() != keyd.StateSealed {
		t.Fatal("the probe must confirm the sealed state")
	}
}

func waitFor(t *testing.T, ok func() bool) {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for !ok() {
		if time.Now().After(deadline) {
			t.Fatal("condition not reached within 3 s")
		}
		time.Sleep(10 * time.Millisecond)
	}
}
