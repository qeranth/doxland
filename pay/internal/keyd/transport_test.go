package keyd

import (
	"context"
	"errors"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"
)

type clock struct{ now time.Time }

func (c *clock) Now() time.Time { return c.now }

func TestDialFailuresKeepTheirKindAndBackOff(t *testing.T) {
	dir := t.TempDir()
	c := &clock{now: time.Unix(1_800_000_000, 0)}
	conn := &Conn{Path: filepath.Join(dir, "missing.sock"), Now: c.Now}
	_, err := conn.Hello(context.Background())
	stage, kind, ok := TransportOf(err)
	if !errors.Is(err, ErrUnreachable) || !ok || stage != "dial" || kind != "missing" {
		t.Fatalf("missing socket: %v %s %s", err, stage, kind)
	}
	_, err = conn.Hello(context.Background())
	if _, kind, _ := TransportOf(err); kind != "backoff" || !errors.Is(err, ErrUnreachable) {
		t.Fatalf("second dial within the back-off: %v", err)
	}
	waits := []time.Duration{}
	for range 9 {
		c.now = conn.retryAt
		_, _ = conn.Hello(context.Background())
		waits = append(waits, conn.retryAt.Sub(c.now))
	}
	if waits[0] != 2*dialBackoffBase || waits[len(waits)-1] != dialBackoffMax {
		t.Fatalf("back-off steps %v", waits)
	}
	ln, err := net.Listen("unix", conn.Path)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go func() {
		c, err := ln.Accept()
		if err == nil {
			_ = c.Close()
		}
	}()
	c.now = conn.retryAt
	_, err = conn.Hello(context.Background())
	if stage, kind, ok := TransportOf(err); !ok || (stage != "read" && stage != "write") || kind != "closed" {
		t.Fatalf("closed by the peer: %v %s %s", err, stage, kind)
	}
	if conn.failures != 0 {
		t.Fatal("a successful dial must reset the back-off")
	}
}

func TestDialKinds(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "refused.sock")
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	if ul, ok := ln.(*net.UnixListener); ok {
		ul.SetUnlinkOnClose(false)
	}
	_ = ln.Close()
	_, err = (&Conn{Path: path}).Hello(context.Background())
	if _, kind, _ := TransportOf(err); kind != "refused" {
		t.Fatalf("refused: %v", err)
	}
	locked := filepath.Join(dir, "locked")
	if err := os.Mkdir(locked, 0o000); err != nil {
		t.Fatal(err)
	}
	defer os.Chmod(locked, 0o700)
	_, err = (&Conn{Path: filepath.Join(locked, "k.sock")}).Hello(context.Background())
	if _, kind, _ := TransportOf(err); kind != "permission" && os.Geteuid() != 0 {
		t.Fatalf("permission: %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	conn := &Conn{Path: path}
	_, err = conn.Hello(ctx)
	if _, kind, _ := TransportOf(err); kind != "canceled" || conn.failures != 0 {
		t.Fatalf("a cancelled caller must not start the back-off: %v %d", err, conn.failures)
	}
}
