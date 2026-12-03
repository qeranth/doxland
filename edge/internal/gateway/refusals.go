package gateway

import (
	"sync"
	"time"
)

const (
	refusalWindow  = 10 * time.Second
	refusalEntries = 16384
)

type refusalKey struct {
	class   string
	subject string
}

type refusalEntry struct {
	since      time.Time
	suppressed int64
}

type refusalLog struct {
	mu      sync.Mutex
	entries map[refusalKey]*refusalEntry
}

func newRefusalLog() *refusalLog {
	return &refusalLog{entries: map[refusalKey]*refusalEntry{}}
}

func (l *refusalLog) admit(class, subject string, now time.Time) (bool, int64) {
	l.mu.Lock()
	defer l.mu.Unlock()
	key := refusalKey{class: class, subject: subject}
	e, ok := l.entries[key]
	if ok && now.Sub(e.since) < refusalWindow {
		e.suppressed++
		return false, 0
	}
	var suppressed int64
	if ok {
		suppressed = e.suppressed
	}
	if !ok && len(l.entries) >= refusalEntries {
		for k, old := range l.entries {
			if now.Sub(old.since) >= refusalWindow {
				delete(l.entries, k)
			}
		}
		if len(l.entries) >= refusalEntries {
			return false, 0
		}
	}
	l.entries[key] = &refusalEntry{since: now}
	return true, suppressed
}
