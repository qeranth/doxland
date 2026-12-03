package framing

import (
	"bufio"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type testServer struct {
	addr     string
	listener *Listener
	hits     atomic.Int64
	mu       sync.Mutex
	bodies   []string
	rejects  atomic.Int64
	overflow atomic.Int64
}

func startServer(t *testing.T, maxConns int) *testServer {
	t.Helper()
	inner, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	ts := &testServer{addr: inner.Addr().String()}
	ts.listener = NewListener(inner, Options{
		Limits:         testLimits,
		MaxConnections: maxConns,
		OnReject:       func(string) { ts.rejects.Add(1) },
		OnOverflow:     func() { ts.overflow.Add(1) },
	})
	srv := &http.Server{
		ReadHeaderTimeout: 2 * time.Second,
		IdleTimeout:       5 * time.Second,
		MaxHeaderBytes:    64 << 10,
		ConnContext:       ConnContext,
		Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if IsRejection(r) {
				w.Header().Set("Connection", "close")
				http.Error(w, "bad request", http.StatusBadRequest)
				return
			}
			if len(r.TransferEncoding) > 0 {
				w.Header().Set("Connection", "close")
			}
			b, _ := io.ReadAll(r.Body)
			ts.hits.Add(1)
			ts.mu.Lock()
			ts.bodies = append(ts.bodies, string(b))
			ts.mu.Unlock()
			_, _ = io.WriteString(w, "ok:"+string(b))
		}),
	}
	go func() { _ = srv.Serve(ts.listener) }()
	t.Cleanup(func() { _ = srv.Close() })
	return ts
}

func roundTrip(t *testing.T, addr, raw string) []*http.Response {
	t.Helper()
	c, err := net.DialTimeout("tcp", addr, 2*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := io.WriteString(c, raw); err != nil {
		t.Fatal(err)
	}
	br := bufio.NewReader(c)
	var out []*http.Response
	for {
		resp, err := http.ReadResponse(br, nil)
		if err != nil {
			return out
		}
		b, _ := io.ReadAll(resp.Body)
		resp.Body = io.NopCloser(strings.NewReader(string(b)))
		out = append(out, resp)
	}
}

func body(r *http.Response) string {
	b, _ := io.ReadAll(r.Body)
	return string(b)
}

func TestRejectsAmbiguousFramingWithoutReachingHandler(t *testing.T) {
	ts := startServer(t, 16)
	cases := []string{
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\nContent-Length: 4\r\n\r\nabcd",
		"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\nab",
		"GET / HTTP/1.1\r\nHost: a\r\nX-A: b\r\n folded\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\n" + strings.Repeat("X-A: b\r\n", 101) + "\r\n",
	}
	for _, raw := range cases {
		resps := roundTrip(t, ts.addr, raw)
		if len(resps) != 1 || resps[0].StatusCode != http.StatusBadRequest {
			t.Errorf("%q: got %d responses", raw, len(resps))
			continue
		}
		if !resps[0].Close {
			t.Errorf("%q: connection kept open after rejection", raw)
		}
	}
	if n := ts.hits.Load(); n != 0 {
		t.Fatalf("handler reached %d times", n)
	}
	if n := ts.rejects.Load(); n != int64(len(cases)) {
		t.Fatalf("rejects counted %d", n)
	}
}

func TestKeepAlivePipelinedBodies(t *testing.T) {
	ts := startServer(t, 16)
	raw := "POST /a HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nhello" +
		"POST /b HTTP/1.1\r\nHost: a\r\nContent-Length: 11\r\n\r\nGET / HTTP/" +
		"GET /c HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
	resps := roundTrip(t, ts.addr, raw)
	if len(resps) != 3 {
		t.Fatalf("got %d responses", len(resps))
	}
	want := []string{"ok:hello", "ok:GET / HTTP/", "ok:"}
	for i, r := range resps {
		if r.StatusCode != http.StatusOK || body(r) != want[i] {
			t.Errorf("response %d: %d", i, r.StatusCode)
		}
	}
}

func TestPipelinedRejectionAfterValidRequest(t *testing.T) {
	ts := startServer(t, 16)
	raw := "GET /a HTTP/1.1\r\nHost: a\r\n\r\n" +
		"POST /b HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
	resps := roundTrip(t, ts.addr, raw)
	if len(resps) == 0 {
		t.Fatal("no response")
	}
	last := resps[len(resps)-1]
	if last.StatusCode != http.StatusBadRequest {
		t.Fatalf("last status %d", last.StatusCode)
	}
	ts.mu.Lock()
	defer ts.mu.Unlock()
	for _, b := range ts.bodies {
		if b != "" {
			t.Fatalf("smuggled body reached handler: %q", b)
		}
	}
}

func TestChunkedRequestClosesConnection(t *testing.T) {
	ts := startServer(t, 16)
	raw := "POST /a HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n" +
		"GET /smuggled HTTP/1.1\r\nHost: a\r\n\r\n"
	resps := roundTrip(t, ts.addr, raw)
	if len(resps) != 1 || resps[0].StatusCode != http.StatusOK || body(resps[0]) != "ok:hello" {
		t.Fatalf("got %d responses", len(resps))
	}
	if ts.hits.Load() != 1 {
		t.Fatalf("handler hits %d", ts.hits.Load())
	}
}

func TestSlowHeadAcrossReads(t *testing.T) {
	ts := startServer(t, 16)
	c, err := net.Dial("tcp", ts.addr)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(5 * time.Second))
	parts := []string{"POST /x HT", "TP/1.1\r\nHost: a\r\nContent-Le", "ngth: 3\r\n\r", "\na", "bc"}
	for _, p := range parts {
		if _, err := io.WriteString(c, p); err != nil {
			t.Fatal(err)
		}
		time.Sleep(20 * time.Millisecond)
	}
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != http.StatusOK || body(resp) != "ok:abc" {
		t.Fatalf("status %d", resp.StatusCode)
	}
}

func TestConnectionCap(t *testing.T) {
	ts := startServer(t, 1)
	first, err := net.Dial("tcp", ts.addr)
	if err != nil {
		t.Fatal(err)
	}
	defer first.Close()
	_, _ = io.WriteString(first, "GET / HTTP/1.1\r\nHost: a\r\n\r\n")
	if _, err := http.ReadResponse(bufio.NewReader(first), nil); err != nil {
		t.Fatal(err)
	}
	second, err := net.Dial("tcp", ts.addr)
	if err != nil {
		t.Fatal(err)
	}
	defer second.Close()
	_ = second.SetDeadline(time.Now().Add(2 * time.Second))
	_, _ = io.WriteString(second, "GET / HTTP/1.1\r\nHost: a\r\n\r\n")
	if _, err := http.ReadResponse(bufio.NewReader(second), nil); err == nil {
		t.Fatal("second connection served beyond the cap")
	}
	if ts.overflow.Load() == 0 {
		t.Fatal("overflow not counted")
	}
	first.Close()
	deadline := time.Now().Add(2 * time.Second)
	for ts.listener.Active() != 0 && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	if ts.listener.Active() != 0 {
		t.Fatalf("slot not released: %d", ts.listener.Active())
	}
}

func TestRejectionCheckDoesNotBlockOnPendingRead(t *testing.T) {
	inner, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	l := NewListener(inner, Options{Limits: testLimits, MaxConnections: 4})
	srv := &http.Server{
		ReadHeaderTimeout: 2 * time.Second,
		ConnContext:       ConnContext,
		Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			time.Sleep(50 * time.Millisecond)
			if IsRejection(r) {
				t.Error("valid request flagged")
			}
			_, _ = io.WriteString(w, "ok")
		}),
	}
	go func() { _ = srv.Serve(l) }()
	defer srv.Close()
	c, err := net.Dial("tcp", inner.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_ = c.SetDeadline(time.Now().Add(3 * time.Second))
	_, _ = io.WriteString(c, "GET / HTTP/1.1\r\nHost: a\r\n\r\n")
	resp, err := http.ReadResponse(bufio.NewReader(c), nil)
	if err != nil {
		t.Fatalf("handler blocked: %v", err)
	}
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status %d", resp.StatusCode)
	}
}
