package keyd

import (
	"container/list"
	"context"
	"errors"
	"sync"
	"sync/atomic"
	"time"

	"doxland/tgbot/internal/seal"
)

type State int32

const (
	StateUnreachable State = 0
	StateSealed      State = 1
	StateUnsealed    State = 2
)

const (
	PollEvery     = 10 * time.Second
	ProbeMinGap   = time.Second
	UnreachableOK = 120 * time.Second
	CacheEntries  = 2000
	CacheTTL      = 300 * time.Second
)

var ErrNotReady = errors.New("keyd: sealed or unreachable")

type entry struct {
	id      string
	key     []byte
	expires time.Time
}

type Keys struct {
	Conn        *Conn
	Now         func() time.Time
	OnHello     func(state State, revision uint64, seconds float64)
	OnError     func(status string)
	OnTransport func(stage, kind string)

	state    atomic.Int32
	revision atomic.Uint64
	wipes    atomic.Uint64
	mu       sync.Mutex
	probeMu  sync.Once
	probe    chan struct{}
	lastOK   time.Time
	order    *list.List
	byID     map[string]*list.Element
	purposes map[uint8]PurposeKey
	tagger   *seal.Tagger
}

func (k *Keys) init() {
	if k.order == nil {
		k.order = list.New()
		k.byID = map[string]*list.Element{}
		k.purposes = map[uint8]PurposeKey{}
	}
}

func (k *Keys) State() State {
	return State(k.state.Load())
}

func (k *Keys) Revision() uint64 {
	return k.revision.Load()
}

func (k *Keys) Wipes() uint64 {
	return k.wipes.Load()
}

func (k *Keys) usable(now time.Time) bool {
	switch k.State() {
	case StateUnsealed:
		return true
	case StateUnreachable:
		k.mu.Lock()
		defer k.mu.Unlock()
		return !k.lastOK.IsZero() && now.Sub(k.lastOK) <= UnreachableOK
	}
	return false
}

func (k *Keys) Ready() bool {
	return k.usable(k.Now())
}

func (k *Keys) Wipe() {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.wipeLocked()
}

func (k *Keys) wipeLocked() {
	k.init()
	for e := k.order.Front(); e != nil; e = e.Next() {
		clear(e.Value.(*entry).key)
	}
	k.order.Init()
	clear(k.byID)
	for id, p := range k.purposes {
		clear(p.Key)
		delete(k.purposes, id)
	}
	if k.tagger != nil {
		k.tagger.Wipe()
		k.tagger = nil
	}
	k.wipes.Add(1)
}

func (k *Keys) PollOnce(ctx context.Context) State {
	start := k.Now()
	h, err := k.Conn.Hello(ctx)
	seconds := k.Now().Sub(start).Seconds()
	now := k.Now()
	var st State
	switch {
	case err != nil:
		st = StateUnreachable
		k.mu.Lock()
		expired := k.lastOK.IsZero() || now.Sub(k.lastOK) > UnreachableOK
		if expired {
			k.wipeLocked()
			k.lastOK = time.Time{}
		}
		k.mu.Unlock()
		k.fail(err)
	case !h.Unsealed:
		st = StateSealed
		k.mu.Lock()
		k.wipeLocked()
		k.lastOK = time.Time{}
		k.mu.Unlock()
	default:
		st = StateUnsealed
		k.mu.Lock()
		k.lastOK = now
		k.mu.Unlock()
		k.revision.Store(h.KeyringRevision)
	}
	k.state.Store(int32(st))
	if k.OnHello != nil {
		k.OnHello(st, k.revision.Load(), seconds)
	}
	return st
}

func (k *Keys) probes() chan struct{} {
	k.probeMu.Do(func() { k.probe = make(chan struct{}, 1) })
	return k.probe
}

func (k *Keys) Probe() {
	select {
	case k.probes() <- struct{}{}:
	default:
	}
}

func (k *Keys) Poll(ctx context.Context) {
	t := time.NewTimer(PollEvery)
	defer t.Stop()
	for {
		k.PollOnce(ctx)
		polled := time.Now()
		t.Reset(PollEvery)
		select {
		case <-ctx.Done():
			k.Wipe()
			k.Conn.Close()
			return
		case <-t.C:
		case <-k.probes():
			if wait := ProbeMinGap - time.Since(polled); wait > 0 {
				select {
				case <-ctx.Done():
				case <-time.After(wait):
				}
			}
		}
	}
}

func (k *Keys) fail(err error) {
	if k.OnError == nil {
		return
	}
	if s, ok := StatusOf(err); ok {
		k.OnError(s.String())
		return
	}
	if errors.Is(err, ErrProtocol) {
		k.OnError("protocol")
		return
	}
	k.OnError("unreachable")
	if stage, kind, ok := TransportOf(err); ok && k.OnTransport != nil {
		k.OnTransport(stage, kind)
	}
}

func (k *Keys) check(err error) error {
	if err == nil {
		return nil
	}
	k.fail(err)
	if s, ok := StatusOf(err); ok && s == StatusSealed {
		k.state.Store(int32(StateSealed))
		k.Wipe()
		k.Probe()
		return ErrNotReady
	}
	return err
}

func cacheID(domain seal.Domain, ref string, wrapped []byte) string {
	return string([]byte{byte(domain)}) + ref + "\x00" + string(wrapped)
}

func (k *Keys) cached(id string, now time.Time) []byte {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.init()
	el, ok := k.byID[id]
	if !ok {
		return nil
	}
	e := el.Value.(*entry)
	if now.After(e.expires) {
		clear(e.key)
		k.order.Remove(el)
		delete(k.byID, id)
		return nil
	}
	k.order.MoveToFront(el)
	return append([]byte(nil), e.key...)
}

func (k *Keys) remember(id string, key []byte, now time.Time) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.init()
	if el, ok := k.byID[id]; ok {
		k.order.MoveToFront(el)
		return
	}
	k.byID[id] = k.order.PushFront(&entry{id: id, key: append([]byte(nil), key...), expires: now.Add(CacheTTL)})
	for k.order.Len() > CacheEntries {
		last := k.order.Back()
		e := last.Value.(*entry)
		clear(e.key)
		k.order.Remove(last)
		delete(k.byID, e.id)
	}
}

func (k *Keys) NewDEK(ctx context.Context, domain seal.Domain, ref string) ([]byte, []byte, error) {
	if k.State() != StateUnsealed {
		return nil, nil, ErrNotReady
	}
	dek, wrapped, err := k.Conn.NewDEK(ctx, domain, ref)
	if err = k.check(err); err != nil {
		return nil, nil, err
	}
	k.remember(cacheID(domain, ref, wrapped), dek, k.Now())
	return dek, wrapped, nil
}

func (k *Keys) Unwrap(ctx context.Context, domain seal.Domain, ref string, wrapped []byte) ([]byte, error) {
	now := k.Now()
	if !k.usable(now) {
		return nil, ErrNotReady
	}
	id := cacheID(domain, ref, wrapped)
	if key := k.cached(id, now); key != nil {
		return key, nil
	}
	if k.State() != StateUnsealed {
		return nil, ErrNotReady
	}
	rs, err := k.Conn.Unwrap(ctx, []Item{{Domain: domain, Ref: ref, Wrapped: wrapped}})
	if err = k.check(err); err != nil {
		return nil, err
	}
	if rs[0].Status != StatusOK {
		k.fail(&StatusError{Status: rs[0].Status})
		return nil, &StatusError{Status: rs[0].Status}
	}
	k.remember(id, rs[0].Key, now)
	return rs[0].Key, nil
}

func (k *Keys) Rewrap(ctx context.Context, items []Item) ([]Result, error) {
	if k.State() != StateUnsealed {
		return nil, ErrNotReady
	}
	rs, err := k.Conn.Rewrap(ctx, items)
	return rs, k.check(err)
}

func (k *Keys) GenUsage(ctx context.Context, gen uint32, domain seal.Domain, rows uint64) error {
	if k.State() != StateUnsealed {
		return ErrNotReady
	}
	return k.check(k.Conn.GenUsage(ctx, gen, domain, rows))
}

func (k *Keys) CurrentGen(ctx context.Context) (uint32, error) {
	h, err := k.Conn.Hello(ctx)
	if err = k.check(err); err != nil {
		return 0, err
	}
	if !h.Unsealed {
		return 0, ErrNotReady
	}
	return h.CurrentGen, nil
}

func (k *Keys) Tagger(ctx context.Context) (*seal.Tagger, error) {
	now := k.Now()
	if !k.usable(now) {
		return nil, ErrNotReady
	}
	k.mu.Lock()
	k.init()
	if t := k.tagger; t != nil {
		if p, ok := k.purposes[PurposeTgIDs]; ok && (p.NotAfter.IsZero() || now.Before(p.NotAfter)) {
			c := t.Clone()
			k.mu.Unlock()
			return c, nil
		}
	}
	k.mu.Unlock()
	if k.State() != StateUnsealed {
		return nil, ErrNotReady
	}
	pk, err := k.Conn.PurposeKey(ctx, PurposeTgIDs, 0)
	if err = k.check(err); err != nil {
		return nil, err
	}
	t, err := seal.NewTagger(pk.Key)
	if err != nil {
		clear(pk.Key)
		return nil, err
	}
	k.mu.Lock()
	defer k.mu.Unlock()
	if old, ok := k.purposes[PurposeTgIDs]; ok {
		clear(old.Key)
	}
	if k.tagger != nil {
		k.tagger.Wipe()
	}
	k.purposes[PurposeTgIDs] = pk
	k.tagger = t
	return t.Clone(), nil
}
