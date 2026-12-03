package outbox_test

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
	"time"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/outbox"
	"doxland/pay/internal/sign"
	"doxland/pay/internal/testenv"
)

var ctx = context.Background()

type peer struct {
	mu       sync.Mutex
	prefix   string
	key      []byte
	status   int
	received []string
	srv      *httptest.Server
}

func newPeer(t *testing.T, prefix string, key []byte) *peer {
	p := &peer{prefix: prefix, key: key, status: 200}
	p.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		c, err := sign.Canonical(sign.Request{Prefix: p.prefix, Method: r.Method, Path: r.URL.EscapedPath(), RawQuery: r.URL.RawQuery,
			Timestamp: r.Header.Get("X-Doxland-Timestamp"), Nonce: r.Header.Get("X-Doxland-Nonce"), KeyID: r.Header.Get("X-Doxland-Key-Id"),
			Actor: r.Header.Get("X-Doxland-Actor"), ActorName: r.Header.Get("X-Doxland-Actor-Name"),
			ClientIP: r.Header.Get("X-Doxland-Client-Ip"), Body: body})
		if err != nil || !sign.Verify(p.key, c, r.Header.Get("X-Doxland-Signature")) || r.Header.Get("X-Doxland-Actor") != "service:pay" {
			w.WriteHeader(401)
			return
		}
		p.mu.Lock()
		p.received = append(p.received, r.Method+" "+r.URL.Path+" "+string(body))
		status := p.status
		p.mu.Unlock()
		w.WriteHeader(status)
		_, _ = w.Write([]byte(`{"applied":true,"version":1}`))
	}))
	t.Cleanup(p.srv.Close)
	return p
}

func (p *peer) client(keyID string) *sign.Client {
	u, _ := url.Parse(p.srv.URL)
	return sign.NewClient(u, p.prefix, keyID, p.key, "service:pay")
}

func key(n byte) []byte {
	b := make([]byte, 32)
	for i := range b {
		b[i] = n + byte(i)
	}
	return b
}

func TestRelayDeliversAndClassifies(t *testing.T) {
	e := testenv.New(t)
	core := newPeer(t, sign.PrefixCore, key(0x50))
	tg := newPeer(t, sign.PrefixTg, key(0x70))
	relay := &outbox.Relay{Pool: e.DB.Runtime, Core: core.client("pay-1"), Tg: tg.client("pay-1"), Clock: e.Clock, Log: e.Log}
	user := "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	if err := e.Svc.SetRank(ctx, user, "elite", "gift", testenvAdmin()); err != nil {
		t.Fatal(err)
	}
	if err := relay.Tick(ctx); err != nil {
		t.Fatal(err)
	}
	if len(core.received) != 1 || len(tg.received) != 1 {
		t.Fatalf("core %v tg %v", core.received, tg.received)
	}
	var push map[string]any
	_ = json.Unmarshal([]byte(core.received[0][len("PUT /internal/v1/accounts/"+user+"/rank "):]), &push)
	if push["rank"] != "elite" || push["version"] != float64(1) {
		t.Fatalf("push %v", core.received[0])
	}
	var pushed int64
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT pushed_version FROM entitlements WHERE user_id = $1`, user).Scan(&pushed)
	if pushed != 1 {
		t.Fatal("pushed_version not recorded")
	}
	core.status = 503
	if err := e.Svc.SetRank(ctx, user, "none", "revoke", testenvAdmin()); err != nil {
		t.Fatal(err)
	}
	_ = relay.Tick(ctx)
	var attempts int
	var next time.Time
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT attempts, next_at FROM outbox WHERE kind = 'rank.push' AND state = 'queued'`).Scan(&attempts, &next)
	if attempts != 1 || !next.After(e.Clock.Now()) {
		t.Fatalf("retry scheduling %d %v", attempts, next)
	}
	core.status = 422
	e.Clock.Advance(10 * time.Second)
	_ = relay.Tick(ctx)
	var state, last string
	_ = e.DB.Runtime.QueryRow(ctx, `SELECT state, last_error FROM outbox WHERE kind = 'rank.push' ORDER BY id DESC LIMIT 1`).Scan(&state, &last)
	if state != "dead" || last != "http_422" {
		t.Fatalf("contract error must be dead at once: %s %s", state, last)
	}
	core.status = 200
	n, err := relay.AntiEntropy(ctx, false)
	if err != nil || n != 1 {
		t.Fatalf("anti-entropy pushed %d: %v", n, err)
	}
	if n, _ := relay.AntiEntropy(ctx, false); n != 0 {
		t.Fatal("anti-entropy repeats acknowledged pushes")
	}
	if n, _ := relay.AntiEntropy(ctx, true); n != 1 {
		t.Fatal("daily full push")
	}
	for i := 1; i <= 12; i++ {
		d := outbox.Backoff(i)
		limit := 600 * time.Second
		if i <= 10 {
			limit = min(limit, time.Duration(1<<(i-1))*time.Second)
		}
		if d > limit || d < limit/2 {
			t.Fatalf("backoff %d: %v", i, d)
		}
	}
}

func testenvAdmin() audit.Actor {
	return audit.Actor{Type: "admin", ID: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c", Name: "qa_admin"}
}

func TestEnqueueRefusesIdempotencyKeysOutsideTheLimits(t *testing.T) {
	e := testenv.New(t)
	tx, err := e.DB.Runtime.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = tx.Rollback(ctx) }()
	for _, idem := range []string{"", "short", string(make([]byte, 161))} {
		err := outbox.Enqueue(ctx, tx, e.Clock.Now(), outbox.Core, outbox.RankPush, idem, map[string]any{})
		if err == nil || !strings.Contains(err.Error(), "outbox: enqueue rank.push: idempotency key") {
			t.Errorf("key of %d bytes: %v", len(idem), err)
		}
	}
	if err := outbox.Enqueue(ctx, tx, e.Clock.Now(), outbox.Core, outbox.RankPush, "rank.push:edge", map[string]any{"x": 1}); err != nil {
		t.Fatal(err)
	}
	err = outbox.Enqueue(ctx, tx, e.Clock.Now(), outbox.Core, outbox.RankPush, "rank.push:bad", map[string]any{"x": make(chan int)})
	if err == nil || !strings.Contains(err.Error(), "encode the payload") {
		t.Fatalf("unencodable payload: %v", err)
	}
}
