package activation

import (
	"errors"
	"net"
	"os"
	"strings"
	"syscall"
	"testing"
)

type fakeEnv map[string]string

func (f fakeEnv) env(pid int) Env {
	return Env{
		Getenv:   func(k string) string { return f[k] },
		Unsetenv: func(k string) error { delete(f, k); return nil },
		Pid:      pid,
	}
}

func listenerFD(t *testing.T) (*net.TCPListener, int) {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	tl := l.(*net.TCPListener)
	f, err := tl.File()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = tl.Close() })
	return tl, int(f.Fd())
}

func TestNotActivatedForOtherPid(t *testing.T) {
	env := fakeEnv{"LISTEN_PID": "1", "LISTEN_FDS": "1"}
	got, err := inherited(env.env(42), 3)
	if err != nil || len(got) != 0 {
		t.Fatalf("got %v %v", got, err)
	}
	if env["LISTEN_FDS"] != "1" {
		t.Fatal("environment of another process consumed")
	}
}

func TestInheritsNamedListener(t *testing.T) {
	orig, fd := listenerFD(t)
	env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": "1", "LISTEN_FDNAMES": "public"}
	got, err := inherited(env.env(7), fd)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := env["LISTEN_PID"]; ok {
		t.Fatal("activation variables not cleared")
	}
	l, err := Listen(got, "public", orig.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	if l.Addr().String() != orig.Addr().String() {
		t.Fatalf("address %v", l.Addr())
	}
}

func TestRejectsMismatchedAddress(t *testing.T) {
	_, fd := listenerFD(t)
	env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": "1", "LISTEN_FDNAMES": "public"}
	got, err := inherited(env.env(7), fd)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := Listen(got, "public", "127.0.0.1:1"); !errors.Is(err, ErrMismatch) {
		t.Fatalf("got %v", err)
	}
}

func TestRejectsBadCount(t *testing.T) {
	for _, n := range []string{"0", "-1", "x", "99"} {
		env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": n}
		if _, err := inherited(env.env(7), 3); err == nil {
			t.Errorf("LISTEN_FDS=%s accepted", n)
		}
	}
}

func TestFallsBackToBind(t *testing.T) {
	l, err := Listen(map[string]net.Listener{}, "public", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	if a, ok := l.Addr().(*net.TCPAddr); !ok || !a.IP.IsLoopback() || a.Port == 0 {
		t.Fatalf("address %v", l.Addr())
	}
}

func openFDs(t *testing.T) int {
	t.Helper()
	entries, err := os.ReadDir("/proc/self/fd")
	if err != nil {
		t.Skip("no /proc/self/fd")
	}
	return len(entries)
}

func TestPartialFailureClosesInheritedListeners(t *testing.T) {
	_, fd := listenerFD(t)
	file, err := os.CreateTemp(t.TempDir(), "not-a-socket")
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	const base = 200
	if err := syscall.Dup2(fd, base); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Dup2(int(file.Fd()), base+1); err != nil {
		t.Fatal(err)
	}
	before := openFDs(t)
	env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": "2", "LISTEN_FDNAMES": "public:metrics"}
	if got, err := inherited(env.env(7), base); err == nil {
		CloseUnused(got)
		t.Fatal("a regular file was accepted as a listener")
	}
	if after := openFDs(t); after > before {
		t.Fatalf("listeners leaked: %d descriptors before, %d after", before, after)
	}
}

func TestRejectsBadNames(t *testing.T) {
	for _, names := range []string{"public:metrics", "pub lic", "a:a", strings.Repeat("n", 256)} {
		_, fd := listenerFD(t)
		env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": "1", "LISTEN_FDNAMES": names}
		if got, err := inherited(env.env(7), fd); err == nil {
			CloseUnused(got)
			t.Errorf("LISTEN_FDNAMES=%q accepted", names)
		}
		if _, ok := env["LISTEN_FDS"]; ok {
			t.Error("activation variables kept after a refusal")
		}
	}
}

func TestDefaultNames(t *testing.T) {
	_, fd := listenerFD(t)
	env := fakeEnv{"LISTEN_PID": "7", "LISTEN_FDS": "1"}
	got, err := inherited(env.env(7), fd)
	if err != nil {
		t.Fatal(err)
	}
	defer CloseUnused(got)
	if _, ok := got["fd0"]; !ok || len(got) != 1 {
		t.Fatalf("default name missing: %v", got)
	}
}
