package keyd_test

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
	"doxland/tgbot/internal/testkit"
)

func TestHelloAndKeysAgainstTheFake(t *testing.T) {
	fake := testkit.NewKeyd(t)
	clock := testkit.NewClock(time.Date(2026, 11, 4, 12, 0, 0, 0, time.UTC))
	k := fake.Keys(clock.Now)
	if k.State() != keyd.StateUnsealed || !k.Ready() || k.Revision() != 1 {
		t.Fatalf("state %d revision %d", k.State(), k.Revision())
	}
	ctx := context.Background()
	dek, wrapped, err := k.NewDEK(ctx, seal.DomainTgDay, "2026-11-04")
	if err != nil || len(dek) != 32 || len(wrapped) != seal.WrappedSize {
		t.Fatalf("new dek: %v", err)
	}
	calls := fake.Calls.Load()
	got, err := k.Unwrap(ctx, seal.DomainTgDay, "2026-11-04", wrapped)
	if err != nil || !bytes.Equal(got, dek) || fake.Calls.Load() != calls {
		t.Fatal("a fresh key must come from the cache")
	}
	k.Wipe()
	got, err = k.Unwrap(ctx, seal.DomainTgDay, "2026-11-04", wrapped)
	if err != nil || !bytes.Equal(got, dek) || fake.Calls.Load() != calls+1 {
		t.Fatal("after a wipe the key must be unwrapped by keyd")
	}
	if _, err := k.Unwrap(ctx, seal.DomainTgDay, "2026-11-05", wrapped); err == nil {
		t.Fatal("a wrapped key opened under another ref")
	} else if s, ok := keyd.StatusOf(err); !ok || s != keyd.StatusAuthFailed {
		t.Fatalf("want auth_failed, got %v", err)
	}
	if _, err := k.Unwrap(ctx, seal.DomainTgUser, "2026-11-04", wrapped); err == nil {
		t.Fatal("a wrapped key opened under another domain")
	}
	clock.Advance(keyd.CacheTTL + time.Second)
	calls = fake.Calls.Load()
	if _, err := k.Unwrap(ctx, seal.DomainTgDay, "2026-11-04", wrapped); err != nil || fake.Calls.Load() != calls+1 {
		t.Fatal("an expired cache entry must be fetched again")
	}
	ta, err := k.Tagger(ctx)
	if err != nil {
		t.Fatal(err)
	}
	direct, _ := seal.NewTagger(fake.TgIDs())
	if !bytes.Equal(ta.User(99), direct.User(99)) {
		t.Fatal("the tagger must use tg.ids from keyd")
	}
}

func TestSealedStateWipesAndRefuses(t *testing.T) {
	fake := testkit.NewKeyd(t)
	clock := testkit.NewClock(time.Now())
	k := fake.Keys(clock.Now)
	ctx := context.Background()
	_, wrapped, err := k.NewDEK(ctx, seal.DomainTgUser, strings.Repeat("ab", 32))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := k.Tagger(ctx); err != nil {
		t.Fatal(err)
	}
	wipes := k.Wipes()
	fake.SetUnsealed(false)
	if st := k.PollOnce(ctx); st != keyd.StateSealed || k.Ready() || k.Wipes() == wipes {
		t.Fatalf("sealed poll: state %d", st)
	}
	if _, err := k.Unwrap(ctx, seal.DomainTgUser, strings.Repeat("ab", 32), wrapped); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatalf("unwrap while sealed: %v", err)
	}
	if _, _, err := k.NewDEK(ctx, seal.DomainTgDay, "2026-11-04"); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatalf("new dek while sealed: %v", err)
	}
	if _, err := k.Tagger(ctx); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatal("tagger while sealed")
	}
	fake.SetUnsealed(true)
	if st := k.PollOnce(ctx); st != keyd.StateUnsealed || !k.Ready() {
		t.Fatal("unsealed again")
	}
	fake.SetUnsealed(false)
	if _, err := k.Unwrap(ctx, seal.DomainTgUser, strings.Repeat("ab", 32), wrapped); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatalf("a sealed answer must switch the state at once: %v", err)
	}
	if k.State() != keyd.StateSealed {
		t.Fatal("state after a sealed answer")
	}
}

func TestUnreachableKeepsKeysForTheGraceWindowOnly(t *testing.T) {
	fake := testkit.NewKeyd(t)
	clock := testkit.NewClock(time.Now())
	k := fake.Keys(clock.Now)
	ctx := context.Background()
	dek, wrapped, err := k.NewDEK(ctx, seal.DomainTgDay, "2026-11-04")
	if err != nil {
		t.Fatal(err)
	}
	k.Conn.Close()
	k.Conn.Path = filepath.Join(t.TempDir(), "missing.sock")
	if st := k.PollOnce(ctx); st != keyd.StateUnreachable || !k.Ready() {
		t.Fatal("unreachable within the window must stay usable")
	}
	got, err := k.Unwrap(ctx, seal.DomainTgDay, "2026-11-04", wrapped)
	if err != nil || !bytes.Equal(got, dek) {
		t.Fatal("cached keys serve during the window")
	}
	if _, _, err := k.NewDEK(ctx, seal.DomainTgDay, "2026-11-05"); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatal("creates must fail at once while unreachable")
	}
	clock.Advance(keyd.UnreachableOK + time.Second)
	if k.Ready() {
		t.Fatal("past the window the service must behave as sealed")
	}
	if st := k.PollOnce(ctx); st != keyd.StateUnreachable || k.Ready() {
		t.Fatal("poll past the window")
	}
	if _, err := k.Unwrap(ctx, seal.DomainTgDay, "2026-11-04", wrapped); !errors.Is(err, keyd.ErrNotReady) {
		t.Fatal("keys must be gone past the window")
	}
}

func TestRewrapAndGenUsage(t *testing.T) {
	fake := testkit.NewKeyd(t)
	k := fake.Keys(time.Now)
	ctx := context.Background()
	var items []keyd.Item
	var deks [][]byte
	for i := range 300 {
		ref := "2026-10-" + string(rune('a'+i%26)) + strings.Repeat("x", i%40)
		dek, w, err := k.NewDEK(ctx, seal.DomainTgDay, ref)
		if err != nil {
			t.Fatal(err)
		}
		items = append(items, keyd.Item{Domain: seal.DomainTgDay, Ref: ref, Wrapped: w})
		deks = append(deks, dek)
	}
	gen := fake.Rotate()
	rs, err := k.Rewrap(ctx, items)
	if err != nil || len(rs) != len(items) {
		t.Fatalf("rewrap: %v", err)
	}
	for i, r := range rs {
		g, err := seal.WrappedGeneration(r.Key)
		if r.Status != keyd.StatusOK || err != nil || g != gen {
			t.Fatalf("item %d: status %s gen %d", i, r.Status, g)
		}
		k.Wipe()
		got, err := k.Unwrap(ctx, seal.DomainTgDay, items[i].Ref, r.Key)
		if err != nil || !bytes.Equal(got, deks[i]) {
			t.Fatalf("item %d does not open after rewrap", i)
		}
	}
	fake.Retire(1)
	k.Wipe()
	if _, err := k.Unwrap(ctx, seal.DomainTgDay, items[0].Ref, items[0].Wrapped); err == nil {
		t.Fatal("a retired generation unwrapped")
	} else if s, _ := keyd.StatusOf(err); s != keyd.StatusRetiredGeneration {
		t.Fatalf("want retired_generation, got %v", err)
	}
	if err := k.GenUsage(ctx, 1, seal.DomainTgDay, 0); err != nil {
		t.Fatal(err)
	}
	if n, ok := fake.Usage(1, seal.DomainTgDay); !ok || n != 0 {
		t.Fatal("usage not recorded")
	}
	if err := k.GenUsage(ctx, 9, seal.DomainTgDay, 0); err == nil {
		t.Fatal("unknown generation accepted")
	}
}

func TestDeniedClosesTheConnection(t *testing.T) {
	fake := testkit.NewKeyd(t)
	conn := &keyd.Conn{Path: fake.Path}
	ctx := context.Background()
	if _, _, err := conn.NewDEK(ctx, 0x01, "paste"); err == nil {
		t.Fatal("a core domain was granted")
	} else if s, _ := keyd.StatusOf(err); s != keyd.StatusDenied {
		t.Fatalf("want denied, got %v", err)
	}
	if _, err := conn.PurposeKey(ctx, 1, 0); err == nil {
		t.Fatal("core.ids was granted")
	}
	if _, err := conn.Hello(ctx); err != nil {
		t.Fatal("a new connection must be dialled after a denial")
	}
	if _, _, err := conn.NewDEK(ctx, seal.DomainTgDay, "bad ref"); !errors.Is(err, keyd.ErrProtocol) {
		t.Fatal("an invalid ref must never be sent")
	}
}

func TestClientRejectsMalformedAnswers(t *testing.T) {
	cases := map[string]func(id []byte) []byte{
		"wrong id": func(id []byte) []byte {
			return frame(append([]byte{0}, 9, 9, 9, 9), 0)
		},
		"bad magic": func(id []byte) []byte {
			b := frame(append([]byte{0}, id...), 22)
			copy(b[4:8], "DXK2")
			return b
		},
		"short hello": func(id []byte) []byte { return frame(append([]byte{0}, id...), 5) },
		"oversized":   func(id []byte) []byte { return binary.BigEndian.AppendUint32(nil, 40000) },
		"error with fields": func(id []byte) []byte {
			return frame(append([]byte{byte(keyd.StatusSealed)}, id...), 3)
		},
		"unknown status": func(id []byte) []byte { return frame(append([]byte{42}, id...), 0) },
	}
	for name, answer := range cases {
		t.Run(name, func(t *testing.T) {
			path := serveOnce(t, answer)
			c := &keyd.Conn{Path: path}
			if _, err := c.Hello(context.Background()); !errors.Is(err, keyd.ErrProtocol) {
				t.Fatalf("want a protocol error, got %v", err)
			}
		})
	}
}

func frame(statusAndID []byte, fields int) []byte {
	body := append([]byte("DXK1"), statusAndID...)
	body = append(body, make([]byte, fields)...)
	return append(binary.BigEndian.AppendUint32(nil, uint32(len(body))), body...)
}

func serveOnce(t *testing.T, answer func(id []byte) []byte) string {
	dir, err := os.MkdirTemp("", "kd")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	path := filepath.Join(dir, "k.sock")
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ln.Close() })
	go func() {
		c, err := ln.Accept()
		if err != nil {
			return
		}
		defer c.Close()
		var lb [4]byte
		if _, err := io.ReadFull(c, lb[:]); err != nil {
			return
		}
		body := make([]byte, binary.BigEndian.Uint32(lb[:]))
		if _, err := io.ReadFull(c, body); err != nil {
			return
		}
		_, _ = c.Write(answer(body[5:9]))
	}()
	return path
}

func TestValidRef(t *testing.T) {
	for _, ok := range []string{"2026-11-04", strings.Repeat("a", 64), "a/b:c.d_e-f"} {
		if !keyd.ValidRef(ok) {
			t.Errorf("%q refused", ok)
		}
	}
	for _, bad := range []string{"", strings.Repeat("a", 65), "a b", "ä", "a\x00"} {
		if keyd.ValidRef(bad) {
			t.Errorf("%q accepted", bad)
		}
	}
}
