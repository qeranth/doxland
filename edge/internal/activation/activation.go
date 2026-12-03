package activation

import (
	"errors"
	"fmt"
	"net"
	"os"
	"strconv"
	"strings"
)

const firstFD = 3

var ErrMismatch = errors.New("inherited listener does not match the configured address")

type Env struct {
	Getenv   func(string) string
	Unsetenv func(string) error
	Pid      int
}

func Inherited(env Env) (map[string]net.Listener, error) {
	return inherited(env, firstFD)
}

const (
	maxListeners = 8
	maxNameBytes = 255
)

func validName(name string) bool {
	if name == "" || len(name) > maxNameBytes {
		return false
	}
	for i := 0; i < len(name); i++ {
		if c := name[i]; c < 0x21 || c > 0x7e || c == ':' {
			return false
		}
	}
	return true
}

func inherited(env Env, base int) (map[string]net.Listener, error) {
	pid, err := strconv.Atoi(env.Getenv("LISTEN_PID"))
	if err != nil || pid != env.Pid {
		return map[string]net.Listener{}, nil
	}
	count, err := strconv.Atoi(env.Getenv("LISTEN_FDS"))
	rawNames := env.Getenv("LISTEN_FDNAMES")
	for _, k := range []string{"LISTEN_PID", "LISTEN_FDS", "LISTEN_FDNAMES"} {
		_ = env.Unsetenv(k)
	}
	if err != nil || count < 1 || count > maxListeners {
		return nil, errors.New("invalid LISTEN_FDS")
	}
	names := make([]string, count)
	if rawNames != "" {
		given := strings.Split(rawNames, ":")
		if len(given) != count {
			return nil, errors.New("LISTEN_FDNAMES does not match LISTEN_FDS")
		}
		copy(names, given)
	}
	out := make(map[string]net.Listener, count)
	fail := func(err error) (map[string]net.Listener, error) {
		CloseUnused(out)
		return nil, err
	}
	for i := range count {
		name := names[i]
		if name == "" {
			name = "fd" + strconv.Itoa(i)
		}
		if !validName(name) {
			return fail(fmt.Errorf("invalid inherited listener name at position %d", i))
		}
		if _, dup := out[name]; dup {
			return fail(fmt.Errorf("duplicate inherited listener name %q", name))
		}
		f := os.NewFile(uintptr(base+i), name)
		if f == nil {
			return fail(fmt.Errorf("inherited descriptor %d unavailable", base+i))
		}
		l, err := net.FileListener(f)
		_ = f.Close()
		if err != nil {
			return fail(fmt.Errorf("inherited descriptor %d is not a listener", base+i))
		}
		out[name] = l
	}
	return out, nil
}

func Listen(inherited map[string]net.Listener, name, addr string) (net.Listener, error) {
	if l, ok := inherited[name]; ok {
		delete(inherited, name)
		if _, isTCP := l.Addr().(*net.TCPAddr); !isTCP || l.Addr().String() != addr {
			_ = l.Close()
			return nil, ErrMismatch
		}
		return l, nil
	}
	return net.Listen("tcp", addr)
}

func CloseUnused(inherited map[string]net.Listener) {
	for name, l := range inherited {
		_ = l.Close()
		delete(inherited, name)
	}
}
