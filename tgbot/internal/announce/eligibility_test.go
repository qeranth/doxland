package announce

import (
	"testing"
	"time"
)

type assignment struct {
	g, m, v, p, x, e, a, s, f, ra, rs, h, w, k, d, o, i bool
	verdict                                             string
	state                                               string
	scan                                                int
}

type outcome struct {
	action, state, reason string
}

func independent(c assignment) outcome {
	gate := []struct {
		on     bool
		reason string
	}{
		{c.m, ReasonModerated}, {c.v, ReasonNotPublic}, {c.x, ReasonExpiring}, {c.a, ReasonAuthor}, {c.f, ReasonFlagged},
		{c.ra, ReasonReported}, {c.h, ReasonHolding}, {!c.f && c.verdict != "clean", ReasonScan},
	}
	pending := !c.f && (c.verdict == "pending" || c.verdict == "incomplete")
	t := c.scan == 2
	if c.state == StateLive {
		retract := []struct {
			on     bool
			reason string
		}{
			{c.g, ReasonGone}, {c.m, ReasonModerated}, {c.v, ReasonNotPublic}, {c.p, ReasonProtected}, {c.e, ReasonExpired},
			{c.a, ReasonAuthor}, {c.s, ReasonSuppressed}, {c.f, ReasonFlagged}, {c.rs, ReasonReported}, {pending && t, ReasonScan},
		}
		for _, r := range retract {
			if r.on {
				return outcome{ActionRetract, StateRetracting, r.reason}
			}
		}
		if pending {
			return outcome{ActionKeep, StateLive, ReasonScanPending}
		}
		if c.d && (!c.o || c.i) {
			return outcome{ActionEdit, StateLive, ""}
		}
		return outcome{ActionKeep, StateLive, ""}
	}
	queued := c.state == StateQueued
	if c.g {
		return outcome{ActionDrop, StateDropped, ReasonGone}
	}
	if c.p {
		return outcome{ActionSkip, StateSkipped, ReasonProtected}
	}
	if c.s {
		return outcome{ActionSkip, StateSkipped, ReasonSuppressed}
	}
	if c.w && !queued {
		for _, r := range gate {
			if r.on {
				return outcome{ActionSkip, StateSkipped, r.reason}
			}
		}
		return outcome{ActionSkip, StateSkipped, ReasonStale}
	}
	for i, r := range gate {
		if !r.on {
			continue
		}
		switch i {
		case 6:
			return outcome{ActionHold, StateTracking, r.reason}
		default:
			return outcome{ActionWait, StateTracking, r.reason}
		}
	}
	if queued {
		return outcome{ActionSend, StateQueued, ""}
	}
	if c.k {
		return outcome{ActionSkip, StateSkipped, ReasonCapped}
	}
	return outcome{ActionAnnounce, StateQueued, ""}
}

var cfg = DefaultConfig(120*time.Second, 6*time.Hour)

func build(c assignment, now time.Time) (Facts, State) {
	f := Facts{Exists: true, Status: "active", Visibility: "public", Verdict: c.verdict}
	switch {
	case c.g:
		f.Status = "deleted"
	case c.m:
		f.Status = "hidden"
	}
	if c.v {
		f.Visibility = "unlisted"
	}
	f.Encrypted = c.p
	switch {
	case c.e:
		t := now.Add(-time.Minute)
		f.ExpiresAt = &t
	case c.x:
		t := now.Add(30 * time.Minute)
		f.ExpiresAt = &t
	}
	f.AuthorBanned = c.a
	f.Suppressed = c.s
	if c.f {
		f.BlockingFlags = 1
	}
	if c.ra {
		f.OpenReports = 1
	}
	if c.rs {
		f.OpenReports, f.SevereReports = 1, 1
	}
	switch {
	case c.h:
		f.CreatedAt = now.Add(-time.Minute)
	case c.w:
		f.CreatedAt = now.Add(-7 * time.Hour)
	default:
		f.CreatedAt = now.Add(-time.Hour)
	}
	s := State{State: c.state, CapsExceeded: c.k, RenderedHash: []byte{1}, FreshHash: []byte{1}, IdentityChanged: c.i}
	if c.d {
		s.FreshHash = []byte{2}
	}
	posted := now.Add(-time.Hour)
	if c.o {
		posted = now.Add(-8 * 24 * time.Hour)
	}
	s.PostedAt = &posted
	switch c.scan {
	case 1:
		t := now.Add(-time.Minute)
		s.ScanPendingSince = &t
	case 2:
		t := now.Add(-11 * time.Minute)
		s.ScanPendingSince = &t
	}
	return f, s
}

func feasible(c assignment) bool {
	if c.e && !c.x || c.rs && !c.ra || c.h && c.w {
		return false
	}
	if c.g && c.m {
		return false
	}
	if c.f && c.verdict != "clean" {
		return false
	}
	return true
}

func TestDecideMatchesIndependentTable(t *testing.T) {
	now := time.Date(2026, 11, 3, 12, 0, 0, 0, time.UTC)
	checked := 0
	for bits := 0; bits < 1<<17; bits++ {
		b := func(i int) bool { return bits&(1<<i) != 0 }
		for _, verdict := range []string{"clean", "incomplete", "pending"} {
			for _, state := range []string{StateTracking, StateQueued, StateLive} {
				for scan := 0; scan < 3; scan++ {
					c := assignment{g: b(0), m: b(1), v: b(2), p: b(3), x: b(4), e: b(5), a: b(6), s: b(7), f: b(8), ra: b(9), rs: b(10),
						h: b(11), w: b(12), k: b(13), d: b(14), o: b(15), i: b(16), verdict: verdict, state: state, scan: scan}
					if !feasible(c) || state != StateLive && (scan != 0 || c.d || c.o || c.i) || state == StateLive && c.k {
						continue
					}
					f, s := build(c, now)
					got := Decide(f, s, now, cfg)
					want := independent(c)
					if got.Action != want.action || got.State != want.state || got.Reason != want.reason {
						t.Fatalf("%+v: got %s/%s/%s, want %s/%s/%s", c, got.Action, got.State, got.Reason, want.action, want.state, want.reason)
					}
					if got.Final() != (want.state == StateDropped || want.state == StateSkipped || want.state == StateRetracted) {
						t.Fatalf("%+v: final mismatch", c)
					}
					checked++
				}
			}
		}
	}
	t.Logf("checked %d combinations", checked)
	if checked < 10000 {
		t.Fatalf("only %d combinations checked", checked)
	}
}

func TestDecideSideEffects(t *testing.T) {
	now := time.Date(2026, 11, 3, 12, 0, 0, 0, time.UTC)
	created := now.Add(-time.Minute)
	f := Facts{Exists: true, Status: "active", Visibility: "public", Verdict: "pending", CreatedAt: created}
	d := Decide(f, State{State: StateTracking}, now, cfg)
	if d.Action != ActionHold || !d.DueAt.Equal(created.Add(cfg.Hold)) {
		t.Fatalf("hold: %+v", d)
	}
	f.CreatedAt = now.Add(-time.Hour)
	d = Decide(f, State{State: StateTracking}, now, cfg)
	if d.Action != ActionWait || d.Reason != ReasonScan || !d.DueAt.Equal(f.CreatedAt.Add(cfg.Window)) {
		t.Fatalf("scan wait: %+v", d)
	}
	f.Verdict = "clean"
	d = Decide(f, State{State: StateTracking}, now, cfg)
	if d.Action != ActionAnnounce || !d.CountNow || d.State != StateQueued {
		t.Fatalf("announce: %+v", d)
	}
	f.Verdict = "incomplete"
	d = Decide(f, State{State: StateLive, RenderedHash: []byte{1}, FreshHash: []byte{1}}, now, cfg)
	if d.Action != ActionKeep || d.ScanPendingSince == nil || !d.ScanPendingSince.Equal(now) || !d.DueAt.Equal(now.Add(cfg.RescanGrace)) {
		t.Fatalf("scan pending: %+v", d)
	}
	expires := now.Add(3 * time.Hour)
	f.Verdict, f.ExpiresAt = "clean", &expires
	d = Decide(f, State{State: StateLive, RenderedHash: []byte{1}, FreshHash: []byte{1}}, now, cfg)
	if d.Action != ActionKeep || d.DueAt == nil || !d.DueAt.Equal(expires) || d.ScanPendingSince != nil {
		t.Fatalf("keep with expiry: %+v", d)
	}
	for _, st := range []string{StateRetracting, StateRetracted, StateSkipped, StateDropped} {
		if d := Decide(f, State{State: st}, now, cfg); d.Action != ActionNone || d.State != st {
			t.Fatalf("%s decided again: %+v", st, d)
		}
	}
	if d := Decide(Facts{Exists: false}, State{State: StateLive}, now, cfg); d.Action != ActionRetract || d.Reason != ReasonGone {
		t.Fatalf("missing paste: %+v", d)
	}
	if d := Decide(Facts{Exists: false}, State{State: StateTracking}, now, cfg); d.Action != ActionDrop {
		t.Fatalf("missing paste tracking: %+v", d)
	}
}

func TestDecideIsDeterministic(t *testing.T) {
	now := time.Date(2026, 11, 3, 12, 0, 0, 0, time.UTC)
	f := Facts{Exists: true, Status: "active", Visibility: "public", Verdict: "clean", CreatedAt: now.Add(-time.Hour)}
	first := Decide(f, State{State: StateTracking}, now, cfg)
	for range 100 {
		if d := Decide(f, State{State: StateTracking}, now, cfg); d.Action != first.Action || d.State != first.State {
			t.Fatal("Decide is not deterministic")
		}
	}
}

func TestIdentityChangeEditsPostsOfAnyAge(t *testing.T) {
	now := time.Date(2026, 11, 3, 12, 0, 0, 0, time.UTC)
	posted := now.Add(-90 * 24 * time.Hour)
	f := Facts{Exists: true, Status: "active", Visibility: "public", Verdict: "clean", CreatedAt: posted}
	s := State{State: StateLive, PostedAt: &posted, RenderedHash: []byte{1}, FreshHash: []byte{2}}
	if d := Decide(f, s, now, cfg); d.Action != ActionKeep {
		t.Fatalf("old post edited without an identity change: %+v", d)
	}
	s.IdentityChanged = true
	if d := Decide(f, s, now, cfg); d.Action != ActionEdit || !d.UpdateHash || d.State != StateLive {
		t.Fatalf("withdrawn handle left on an old post: %+v", d)
	}
	s.FreshHash = []byte{1}
	if d := Decide(f, s, now, cfg); d.Action != ActionKeep {
		t.Fatalf("identity change without a new rendering edited: %+v", d)
	}
}
