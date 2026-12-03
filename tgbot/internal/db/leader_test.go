package db_test

import (
	"context"
	"testing"
	"time"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/testkit"
)

func TestLeaderLeadsAgainAfterTheLeadStops(t *testing.T) {
	pool := testkit.Migrated(t).Pool
	calls := make(chan struct{}, 4)
	leader := db.NewLeader(pool, func(bool) {})
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	done := make(chan struct{})
	go func() {
		defer close(done)
		leader.Run(ctx, func(context.Context) { calls <- struct{}{} })
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})
	for i := range 2 {
		select {
		case <-calls:
		case <-ctx.Done():
			t.Fatalf("lead ran %d times; a lead that stops must be started again", i)
		}
	}
}
