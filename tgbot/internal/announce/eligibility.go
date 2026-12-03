package announce

import (
	"bytes"
	"time"
)

const (
	StateTracking   = "tracking"
	StateQueued     = "queued"
	StateLive       = "live"
	StateRetracting = "retracting"
	StateRetracted  = "retracted"
	StateSkipped    = "skipped"
	StateDropped    = "dropped"

	ActionNone     = "none"
	ActionDrop     = "drop"
	ActionSkip     = "skip"
	ActionWait     = "wait"
	ActionHold     = "hold"
	ActionSend     = "send"
	ActionAnnounce = "announce"
	ActionRetract  = "retract"
	ActionKeep     = "keep"
	ActionEdit     = "edit"

	ReasonGone        = "gone"
	ReasonProtected   = "protected"
	ReasonSuppressed  = "suppressed"
	ReasonStale       = "stale"
	ReasonModerated   = "moderated"
	ReasonNotPublic   = "not_public"
	ReasonExpiring    = "expiring"
	ReasonAuthor      = "author"
	ReasonFlagged     = "flagged"
	ReasonReported    = "reported"
	ReasonHolding     = "holding"
	ReasonScan        = "scan"
	ReasonCapped      = "capped"
	ReasonExpired     = "expired"
	ReasonScanPending = "scan_pending"
)

type Facts struct {
	Exists           bool
	Status           string
	Visibility       string
	Encrypted        bool
	HasPassword      bool
	BurnAfterRead    bool
	MaxViews         bool
	Purpose          bool
	CreatedAt        time.Time
	ExpiresAt        *time.Time
	AuthorBanned     bool
	AuthorRestricted bool
	Verdict          string
	BlockingFlags    int
	OpenReports      int
	SevereReports    int
	Suppressed       bool
}

type State struct {
	State            string
	PostedAt         *time.Time
	ScanPendingSince *time.Time
	RenderedHash     []byte
	FreshHash        []byte
	CapsExceeded     bool
	IdentityChanged  bool
}

type Config struct {
	Hold        time.Duration
	Window      time.Duration
	MinTTL      time.Duration
	RescanGrace time.Duration
	EditWindow  time.Duration
}

func DefaultConfig(hold, window time.Duration) Config {
	return Config{Hold: hold, Window: window, MinTTL: time.Hour, RescanGrace: 600 * time.Second, EditWindow: 7 * 24 * time.Hour}
}

type Decision struct {
	Action           string
	State            string
	Reason           string
	DueAt            *time.Time
	CountNow         bool
	ScanPendingSince *time.Time
	UpdateHash       bool
}

func (d Decision) Final() bool {
	return Final(d.State)
}

func Final(state string) bool {
	return state == StateRetracted || state == StateSkipped || state == StateDropped
}

type Conditions struct {
	G, M, V, P, X, E, A, S, F, Ra, Rs, Vc, Vi, Vp, H, W, K, L, Q, D, O, T, I bool
}

func Evaluate(f Facts, s State, now time.Time, c Config) Conditions {
	var k Conditions
	k.G = !f.Exists || f.Status == "deleted"
	k.M = f.Status == "hidden" || f.Status == "removed"
	k.V = f.Visibility == "unlisted" || f.Visibility == "private"
	k.P = f.Encrypted || f.HasPassword || f.BurnAfterRead || f.MaxViews || f.Purpose
	if f.ExpiresAt != nil {
		k.X = f.ExpiresAt.Sub(now) < c.MinTTL
		k.E = !f.ExpiresAt.After(now)
	}
	k.A = f.AuthorBanned || f.AuthorRestricted
	k.S = f.Suppressed
	k.F = f.BlockingFlags > 0 || f.Verdict == "flagged"
	k.Ra = f.OpenReports > 0 || f.SevereReports > 0
	k.Rs = f.SevereReports > 0
	if !k.F {
		switch f.Verdict {
		case "clean":
			k.Vc = true
		case "incomplete":
			k.Vi = true
		default:
			k.Vp = true
		}
	}
	k.H = now.Before(f.CreatedAt.Add(c.Hold))
	k.W = !now.Before(f.CreatedAt.Add(c.Window))
	k.K = s.CapsExceeded
	k.L = s.State == StateLive
	k.Q = s.State == StateQueued
	k.D = !bytes.Equal(s.FreshHash, s.RenderedHash)
	k.O = s.PostedAt != nil && now.Sub(*s.PostedAt) > c.EditWindow
	k.T = s.ScanPendingSince != nil && !now.Before(s.ScanPendingSince.Add(c.RescanGrace))
	k.I = s.IdentityChanged
	return k
}

func Decide(f Facts, s State, now time.Time, c Config) Decision {
	switch s.State {
	case StateTracking, StateQueued:
		return decideNotLive(Evaluate(f, s, now, c), f, c)
	case StateLive:
		return decideLive(Evaluate(f, s, now, c), f, s, now, c)
	}
	return Decision{Action: ActionNone, State: s.State}
}

func at(t time.Time) *time.Time {
	return &t
}

func waitReason(k Conditions) string {
	switch {
	case k.M:
		return ReasonModerated
	case k.V:
		return ReasonNotPublic
	case k.X:
		return ReasonExpiring
	case k.A:
		return ReasonAuthor
	case k.F:
		return ReasonFlagged
	case k.Ra:
		return ReasonReported
	case k.H:
		return ReasonHolding
	case k.Vp || k.Vi:
		return ReasonScan
	}
	return ""
}

func decideNotLive(k Conditions, f Facts, c Config) Decision {
	window := f.CreatedAt.Add(c.Window)
	switch {
	case k.G:
		return Decision{Action: ActionDrop, State: StateDropped, Reason: ReasonGone}
	case k.P:
		return Decision{Action: ActionSkip, State: StateSkipped, Reason: ReasonProtected}
	case k.S:
		return Decision{Action: ActionSkip, State: StateSkipped, Reason: ReasonSuppressed}
	case k.W && !k.Q:
		reason := waitReason(k)
		if reason == "" {
			reason = ReasonStale
		}
		return Decision{Action: ActionSkip, State: StateSkipped, Reason: reason}
	case k.M, k.V, k.X, k.A, k.F, k.Ra:
		return Decision{Action: ActionWait, State: StateTracking, Reason: waitReason(k), DueAt: at(window)}
	case k.H:
		return Decision{Action: ActionHold, State: StateTracking, Reason: ReasonHolding, DueAt: at(f.CreatedAt.Add(c.Hold))}
	case k.Vp || k.Vi:
		return Decision{Action: ActionWait, State: StateTracking, Reason: ReasonScan, DueAt: at(window)}
	case k.Q:
		return Decision{Action: ActionSend, State: StateQueued}
	case k.K:
		return Decision{Action: ActionSkip, State: StateSkipped, Reason: ReasonCapped}
	}
	return Decision{Action: ActionAnnounce, State: StateQueued, CountNow: true}
}

func decideLive(k Conditions, f Facts, s State, now time.Time, c Config) Decision {
	retract := func(reason string) Decision {
		return Decision{Action: ActionRetract, State: StateRetracting, Reason: reason}
	}
	switch {
	case k.G:
		return retract(ReasonGone)
	case k.M:
		return retract(ReasonModerated)
	case k.V:
		return retract(ReasonNotPublic)
	case k.P:
		return retract(ReasonProtected)
	case k.E:
		return retract(ReasonExpired)
	case k.A:
		return retract(ReasonAuthor)
	case k.S:
		return retract(ReasonSuppressed)
	case k.F:
		return retract(ReasonFlagged)
	case k.Rs:
		return retract(ReasonReported)
	case (k.Vp || k.Vi) && k.T:
		return retract(ReasonScan)
	case k.Vp || k.Vi:
		since := now
		if s.ScanPendingSince != nil {
			since = *s.ScanPendingSince
		}
		return Decision{Action: ActionKeep, State: StateLive, Reason: ReasonScanPending, ScanPendingSince: at(since),
			DueAt: at(since.Add(c.RescanGrace))}
	}
	var due *time.Time
	if f.ExpiresAt != nil {
		due = at(*f.ExpiresAt)
	}
	if k.D && (!k.O || k.I) {
		return Decision{Action: ActionEdit, State: StateLive, UpdateHash: true, DueAt: due}
	}
	return Decision{Action: ActionKeep, State: StateLive, DueAt: due}
}
