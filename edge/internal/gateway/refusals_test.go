package gateway

import (
	"net/http"
	"strings"
	"testing"
	"time"
)

func TestRefusalLogAdmitsOneLinePerWindow(t *testing.T) {
	l := newRefusalLog()
	now := time.Date(2026, 11, 11, 12, 0, 0, 0, time.UTC)
	if ok, n := l.admit("all", "a", now); !ok || n != 0 {
		t.Fatal("the first refusal must be logged")
	}
	for i := range 5 {
		if ok, _ := l.admit("all", "a", now.Add(time.Duration(i)*time.Second)); ok {
			t.Fatal("a refusal inside the window was logged")
		}
	}
	if ok, _ := l.admit("write", "a", now); !ok {
		t.Fatal("another class has its own window")
	}
	if ok, _ := l.admit("all", "b", now); !ok {
		t.Fatal("another address has its own window")
	}
	if ok, n := l.admit("all", "a", now.Add(refusalWindow)); !ok || n != 5 {
		t.Fatalf("after the window: %v with %d suppressed, want 5", ok, n)
	}
}

func TestRefusalFloodWritesFewLogLines(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	refused := 0
	for range 400 {
		if r := h.do(t, "POST", "/new", strings.NewReader("a=b"), map[string]string{"Content-Type": "application/x-www-form-urlencoded", "Connection": "close"}); r.StatusCode == http.StatusTooManyRequests {
			refused++
		}
	}
	h.settle(t)
	lines := strings.Count(h.logs.String(), `"status":429`)
	if refused < 50 || lines != 1 {
		t.Fatalf("%d refusals wrote %d log lines, want 1", refused, lines)
	}
	if !strings.Contains(h.logs.String(), `"limit_class":"write"`) {
		t.Fatal("the refusal line must name the class")
	}
}
