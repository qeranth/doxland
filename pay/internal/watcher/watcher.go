package watcher

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"math/big"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/db"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	pollDeadline   = 20 * time.Second
	missingWindow  = 10 * time.Minute
	disputeWindow  = 6 * time.Hour
	recheckEvery   = 15 * time.Minute
	finalWatch     = 24 * time.Hour
	downAfter      = 5 * time.Minute
	finalityBatch  = 200
	postFinalBatch = 50
	keepBlocks     = 2000
	reorgSample    = 64
	maxRescan      = 1000000
)

type Hooks struct {
	State     func(network, state string, head, lag int64, lastOK time.Time)
	Error     func(network, endpoint, kind string)
	Reorg     func(network string)
	Disputed  func(network string, n int64)
	Integrity func(network string, ok bool)
	GapRatio  func(network string, ratio float64)
}

type Watcher struct {
	Network registry.Network
	Chain   chains.Chain
	Svc     *payments.Service
	Pool    *pgxpool.Pool
	Clock   clock.Clock
	Log     *slog.Logger
	Hooks   Hooks

	mu          sync.Mutex
	lastOK      time.Time
	failures    int
	state       string
	lastError   string
	degradedWhy string
	headA       chains.Head
	headB       *chains.Head
}

type cursors struct {
	pool    *pgxpool.Pool
	network string
	now     func() time.Time
}

func (c cursors) Get(ctx context.Context, stream string) (string, map[string]any, bool, error) {
	var pos, state string
	err := c.pool.QueryRow(ctx, `SELECT position, state::text FROM chain_cursors WHERE network = $1 AND stream = $2`,
		c.network, stream).Scan(&pos, &state)
	if errors.Is(err, pgx.ErrNoRows) {
		return "", nil, false, nil
	}
	if err != nil {
		return "", nil, false, err
	}
	dec := json.NewDecoder(strings.NewReader(state))
	dec.UseNumber()
	m := map[string]any{}
	if err := dec.Decode(&m); err != nil {
		return "", nil, false, err
	}
	return pos, m, true, nil
}

func (c cursors) Set(ctx context.Context, stream, position string, state map[string]any) error {
	if state == nil {
		state = map[string]any{}
	}
	body, err := json.Marshal(state)
	if err != nil {
		return db.Op("watcher: encode a cursor", err)
	}
	_, err = c.pool.Exec(ctx, `INSERT INTO chain_cursors (network, stream, position, state, updated_at) VALUES ($1, $2, $3, $4::jsonb, $5)
        ON CONFLICT (network, stream) DO UPDATE SET position = EXCLUDED.position, state = EXCLUDED.state, updated_at = EXCLUDED.updated_at`,
		c.network, stream, position, string(body), c.now())
	return db.Op("watcher: store a cursor", err)
}

func (w *Watcher) cursors() cursors {
	return cursors{pool: w.Pool, network: w.Network.Code, now: w.Clock.Now}
}

type pendingCursor struct {
	position string
	state    []byte
}

type deferredCursors struct {
	base    cursors
	mu      sync.Mutex
	pending map[string]pendingCursor
	order   []string
}

func (w *Watcher) deferredCursors() *deferredCursors {
	return &deferredCursors{base: w.cursors(), pending: map[string]pendingCursor{}}
}

func (d *deferredCursors) Get(ctx context.Context, stream string) (string, map[string]any, bool, error) {
	d.mu.Lock()
	p, ok := d.pending[stream]
	d.mu.Unlock()
	if !ok {
		return d.base.Get(ctx, stream)
	}
	dec := json.NewDecoder(strings.NewReader(string(p.state)))
	dec.UseNumber()
	m := map[string]any{}
	if err := dec.Decode(&m); err != nil {
		return "", nil, false, db.Op("watcher: decode a deferred cursor", err)
	}
	return p.position, m, true, nil
}

func (d *deferredCursors) Set(_ context.Context, stream, position string, state map[string]any) error {
	if state == nil {
		state = map[string]any{}
	}
	body, err := json.Marshal(state)
	if err != nil {
		return err
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	if _, ok := d.pending[stream]; !ok {
		d.order = append(d.order, stream)
	}
	d.pending[stream] = pendingCursor{position: position, state: body}
	return nil
}

func (d *deferredCursors) commit(ctx context.Context) error {
	d.mu.Lock()
	order := append([]string(nil), d.order...)
	pending := make(map[string]pendingCursor, len(d.pending))
	for k, v := range d.pending {
		pending[k] = v
	}
	d.mu.Unlock()
	if len(order) == 0 {
		return nil
	}
	return db.Tx(ctx, d.base.pool, func(tx pgx.Tx) error {
		for _, stream := range order {
			p := pending[stream]
			if _, err := tx.Exec(ctx, `INSERT INTO chain_cursors (network, stream, position, state, updated_at) VALUES ($1, $2, $3, $4::jsonb, $5)
                ON CONFLICT (network, stream) DO UPDATE SET position = EXCLUDED.position, state = EXCLUDED.state, updated_at = EXCLUDED.updated_at`,
				d.base.network, stream, p.position, string(p.state), d.base.now()); err != nil {
				return err
			}
		}
		return nil
	})
}

func (w *Watcher) Watch(ctx context.Context) (chains.Watch, error) {
	now := w.Clock.Now()
	watch := chains.Watch{Network: w.Network.Code}
	for _, a := range w.Svc.Reg.NetworkAssets(w.Network.Code) {
		if w.Svc.Reg.Usable(a) {
			watch.Assets = append(watch.Assets, a)
		}
	}
	var q string
	if w.Network.Family == registry.UTXO {
		q = `SELECT address FROM derived_addresses WHERE network = $1 AND watch_until > $2 ORDER BY assigned_at DESC LIMIT 5000`
	} else {
		q = `SELECT address FROM receiving_addresses WHERE network = $1 AND (state = 'active' OR (state = 'retired' AND watch_until > $2))
            ORDER BY created_at DESC`
	}
	rows, err := w.Pool.Query(ctx, q, w.Network.Code, now)
	if err != nil {
		return watch, err
	}
	watch.Addresses, err = pgx.CollectRows(rows, pgx.RowTo[string])
	return watch, err
}

func (w *Watcher) Run(ctx context.Context) {
	timer := time.NewTimer(0)
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-timer.C:
		}
		pollCtx, cancel := context.WithTimeout(ctx, pollDeadline)
		w.Poll(pollCtx)
		cancel()
		timer.Reset(w.Network.Poll)
	}
}

func (w *Watcher) record(kind string, endpoint string) {
	if w.Hooks.Error != nil {
		w.Hooks.Error(w.Network.Code, endpoint, kind)
	}
}

func (w *Watcher) Poll(ctx context.Context) {
	err := w.poll(ctx)
	now := w.Clock.Now()
	w.mu.Lock()
	if err == nil {
		w.lastOK, w.failures = now, 0
	} else {
		w.failures++
		w.lastError = errorCode(err)
		w.record(w.lastError, w.Network.Code+":a")
		w.Log.Warn("watcher_poll_failed", "network", w.Network.Code, "kind", w.lastError)
	}
	w.mu.Unlock()
	w.publish(ctx)
}

func errorCode(err error) string {
	var rpc *chains.RPCError
	switch {
	case errors.Is(err, errReorgTooDeep):
		return "reorg_too_deep"
	case errors.As(err, &rpc):
		return "rpc_error"
	case errors.Is(err, context.DeadlineExceeded):
		return "timeout"
	}
	var ue *upstream.Error
	if errors.As(err, &ue) {
		return string(ue.Kind)
	}
	return "internal"
}

var errReorgTooDeep = errors.New("watcher: reorganisation deeper than the window")

var errAmount = errors.New("watcher: a stored transfer amount is not a non-negative integer")

func (w *Watcher) poll(ctx context.Context) error {
	headA, err := w.Chain.Head(ctx, chains.A)
	if err != nil {
		return err
	}
	degraded := ""
	headB, errB := w.Chain.Head(ctx, chains.B)
	w.mu.Lock()
	w.headA = headA
	if errB == nil {
		w.headB = &headB
	} else {
		w.headB = nil
		degraded = "b_unreachable"
	}
	w.mu.Unlock()
	if err := w.checkReorg(ctx, headA); err != nil {
		return err
	}
	watch, err := w.Watch(ctx)
	if err != nil {
		return err
	}
	if len(watch.Addresses) > 0 {
		cur := w.deferredCursors()
		found, scanErr := w.Chain.Scan(ctx, watch, cur, headA)
		for _, f := range found {
			if err := w.recordFound(ctx, f); err != nil {
				return err
			}
		}
		if err := cur.commit(ctx); err != nil {
			return err
		}
		if scanErr != nil {
			var ue *upstream.Error
			var rpc *chains.RPCError
			if errors.As(scanErr, &ue) || errors.As(scanErr, &rpc) || errors.Is(scanErr, context.DeadlineExceeded) {
				return scanErr
			}
			if !errors.Is(scanErr, chains.ErrDegraded) {
				return scanErr
			}
			degraded = "token_set_disagree"
		}
	}
	if err := w.finality(ctx, watch, headA); err != nil {
		return err
	}
	if err := w.postFinal(ctx, watch, headA); err != nil {
		return err
	}
	if hash, err := w.Chain.BlockHash(ctx, chains.A, headA.Height); err == nil {
		if err := w.storeBlock(ctx, headA.Height, hash); err != nil {
			return err
		}
	} else if !errors.Is(err, chains.ErrNotFound) {
		return err
	}
	if _, err := w.Pool.Exec(ctx, `DELETE FROM chain_blocks WHERE network = $1 AND height < $2`, w.Network.Code, headA.Height-keepBlocks); err != nil {
		return err
	}
	w.mu.Lock()
	w.degradedWhy = degraded
	w.mu.Unlock()
	return nil
}

func (w *Watcher) recordFound(ctx context.Context, f chains.Found) error {
	if f.Obs.Amount == nil || f.Obs.Amount.Sign() <= 0 {
		return nil
	}
	_, err := w.Svc.Record(ctx, payments.Observed{Network: w.Network.Code, Asset: f.Obs.Asset, TxID: f.TxID, Position: f.Obs.Position,
		To: f.Obs.To, Amount: f.Obs.Amount, Memo: f.Obs.Memo, Keys: f.Obs.Keys, Height: f.Obs.Height, BlockHash: f.Obs.BlockHash,
		BlockTime: f.Obs.BlockTime, Unattributed: f.Unattributed})
	if err != nil {
		return err
	}
	if f.Obs.Height != nil && f.Obs.BlockHash != nil {
		return w.storeBlock(ctx, *f.Obs.Height, *f.Obs.BlockHash)
	}
	return nil
}

func (w *Watcher) storeBlock(ctx context.Context, height int64, hash string) error {
	_, err := w.Pool.Exec(ctx, `INSERT INTO chain_blocks (network, height, hash, seen_at) VALUES ($1, $2, $3, $4)
        ON CONFLICT (network, height) DO UPDATE SET hash = EXCLUDED.hash, seen_at = EXCLUDED.seen_at`,
		w.Network.Code, height, hash, w.Clock.Now())
	return db.Op("watcher: store a block", err)
}

func (w *Watcher) checkReorg(ctx context.Context, head chains.Head) error {
	window := w.Network.ReorgWindow
	if window == 0 {
		window = 64
	}
	var top *int64
	if err := w.Pool.QueryRow(ctx, `SELECT max(height) FROM chain_blocks WHERE network = $1`, w.Network.Code).Scan(&top); err != nil {
		return err
	}
	if top != nil && *top-head.Height > window {
		w.mu.Lock()
		w.state = "down"
		w.mu.Unlock()
		w.Log.Error("watcher_reorg_too_deep", "network", w.Network.Code)
		return errReorgTooDeep
	}
	rows, err := w.Pool.Query(ctx, `SELECT height, hash FROM chain_blocks WHERE network = $1 AND height <= $2
        ORDER BY height DESC LIMIT $3`, w.Network.Code, head.Height, reorgSample)
	if err != nil {
		return err
	}
	type blk struct {
		h    int64
		hash string
	}
	stored, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (blk, error) {
		var b blk
		err := r.Scan(&b.h, &b.hash)
		return b, err
	})
	if err != nil || len(stored) == 0 {
		return err
	}
	mismatch := false
	ancestor := int64(-1)
	for _, b := range stored {
		cur, err := w.Chain.BlockHash(ctx, chains.A, b.h)
		if errors.Is(err, chains.ErrUnsupported) {
			return nil
		}
		if err != nil && !errors.Is(err, chains.ErrNotFound) {
			return err
		}
		if err == nil && cur == b.hash {
			ancestor = b.h
			break
		}
		mismatch = true
	}
	if !mismatch {
		return nil
	}
	if ancestor < 0 || head.Height-ancestor > window {
		w.mu.Lock()
		w.state = "down"
		w.mu.Unlock()
		w.Log.Error("watcher_reorg_too_deep", "network", w.Network.Code)
		return errReorgTooDeep
	}
	w.Log.Warn("watcher_reorg", "network", w.Network.Code, "ancestor", ancestor)
	if w.Hooks.Reorg != nil {
		w.Hooks.Reorg(w.Network.Code)
	}
	watch, err := w.Watch(ctx)
	if err != nil {
		return err
	}
	if err := w.Chain.Rewind(ctx, watch, w.cursors(), ancestor+1); err != nil {
		return err
	}
	if _, err := w.Pool.Exec(ctx, `DELETE FROM chain_blocks WHERE network = $1 AND height > $2`, w.Network.Code, ancestor); err != nil {
		return err
	}
	_, err = w.Pool.Exec(ctx, `UPDATE transfers SET recheck_at = NULL WHERE network = $1 AND state = 'seen' AND block_height > $2`,
		w.Network.Code, ancestor)
	return err
}

type pending struct {
	id        string
	txid      string
	position  string
	height    *int64
	hash      *string
	to        string
	amount    *big.Int
	asset     string
	finalized *time.Time
}

func (w *Watcher) loadTransfers(ctx context.Context, q string, args ...any) ([]pending, error) {
	rows, err := w.Pool.Query(ctx, q, args...)
	if err != nil {
		return nil, db.Op("watcher: load transfers", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (pending, error) {
		var p pending
		var amount string
		if err := r.Scan(&p.id, &p.txid, &p.position, &p.height, &p.hash, &p.to, &amount, &p.asset, &p.finalized); err != nil {
			return p, err
		}
		var ok bool
		if p.amount, ok = new(big.Int).SetString(amount, 10); !ok || p.amount.Sign() < 0 {
			return p, errAmount
		}
		return p, nil
	})
	return list, db.Op("watcher: load transfers", err)
}

const transferSelect = `SELECT id, txid, position, block_height, block_hash, to_address, amount_atomic::text, asset, finalized_at FROM transfers`

func pick(obs []chains.Observation, p pending) (chains.Observation, bool) {
	for _, o := range obs {
		if o.Position == p.position && o.To == p.to && o.Asset == p.asset {
			return o, true
		}
	}
	return chains.Observation{}, false
}

func (p pending) ref() chains.Ref {
	return chains.Ref{TxID: p.txid, Position: p.position, Height: p.height, To: p.to, Amount: p.amount}
}

func (w *Watcher) finality(ctx context.Context, watch chains.Watch, head chains.Head) error {
	now := w.Clock.Now()
	list, err := w.loadTransfers(ctx, transferSelect+` WHERE network = $1 AND state = 'seen' AND (recheck_at IS NULL OR recheck_at <= $2)
        ORDER BY first_seen_at, id LIMIT $3`, w.Network.Code, now, finalityBatch)
	if err != nil {
		return err
	}
	var disputed int64
	for _, p := range list {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		obsA, err := w.Chain.Fetch(ctx, chains.A, p.ref(), watch, head)
		o, found := pick(obsA, p)
		if err != nil && !errors.Is(err, chains.ErrNotFound) {
			if errors.Is(err, chains.ErrProof) {
				w.Log.Error("watcher_proof_failed", "network", w.Network.Code)
				if err := w.dispute(ctx, p); err != nil {
					return err
				}
				continue
			}
			return err
		}
		if !found {
			if err := w.missing(ctx, p, watch, head); err != nil {
				return err
			}
			continue
		}
		if err := w.observed(ctx, p, o); err != nil {
			return err
		}
		if !o.Final {
			continue
		}
		w.mu.Lock()
		headB := w.headB
		w.mu.Unlock()
		if headB == nil {
			continue
		}
		obsB, errB := w.Chain.Fetch(ctx, chains.B, p.ref(), watch, *headB)
		if errB != nil && !errors.Is(errB, chains.ErrNotFound) {
			w.record(errorCode(errB), w.Network.Code+":b")
			continue
		}
		ob, okB := pick(obsB, p)
		if okB && o.Same(ob) && (ob.Final || ob.NoBlock) {
			if err := w.Svc.Finalize(ctx, payments.FinalizeInput{TransferID: p.id, Confirmations: o.Confirmations}); err != nil {
				return err
			}
			continue
		}
		disputed++
		if err := w.dispute(ctx, p); err != nil {
			return err
		}
	}
	if w.Hooks.Disputed != nil {
		var n int64
		if err := w.Pool.QueryRow(ctx, `SELECT count(*) FROM transfer_watch tw JOIN transfers t ON t.id = tw.transfer_id
            WHERE t.network = $1 AND t.state = 'seen' AND tw.disputed_since IS NOT NULL`, w.Network.Code).Scan(&n); err == nil {
			w.Hooks.Disputed(w.Network.Code, n)
		}
	}
	return nil
}

func (w *Watcher) observed(ctx context.Context, p pending, o chains.Observation) error {
	_, err := w.Pool.Exec(ctx, `UPDATE transfer_watch SET missing_since = NULL, updated_at = $2 WHERE transfer_id = $1 AND missing_since IS NOT NULL`,
		p.id, w.Clock.Now())
	if err != nil {
		return err
	}
	if o.Height != nil && o.BlockHash != nil && !o.NoBlock && (p.height == nil || *p.height != *o.Height || p.hash == nil || *p.hash != *o.BlockHash) {
		if _, err := w.Pool.Exec(ctx, `UPDATE transfers SET block_height = $2, block_hash = $3, block_time = COALESCE($4, block_time)
            WHERE id = $1 AND state = 'seen'`, p.id, o.Height, o.BlockHash, o.BlockTime); err != nil {
			return err
		}
		if err := w.storeBlock(ctx, *o.Height, *o.BlockHash); err != nil {
			return err
		}
	}
	_, err = w.Pool.Exec(ctx, `UPDATE transfers SET confirmations = $2 WHERE id = $1 AND state = 'seen'`, p.id, max(o.Confirmations, 0))
	return err
}

func (w *Watcher) missing(ctx context.Context, p pending, watch chains.Watch, head chains.Head) error {
	now := w.Clock.Now()
	var since time.Time
	err := w.Pool.QueryRow(ctx, `INSERT INTO transfer_watch (transfer_id, missing_since, updated_at) VALUES ($1, $2, $2)
        ON CONFLICT (transfer_id) DO UPDATE SET missing_since = COALESCE(transfer_watch.missing_since, EXCLUDED.missing_since),
        updated_at = EXCLUDED.updated_at RETURNING missing_since`, p.id, now).Scan(&since)
	if err != nil {
		return err
	}
	if now.Sub(since) < missingWindow {
		return nil
	}
	w.mu.Lock()
	headB := w.headB
	w.mu.Unlock()
	if headB == nil {
		return nil
	}
	obsB, errB := w.Chain.Fetch(ctx, chains.B, p.ref(), watch, *headB)
	if errB != nil && !errors.Is(errB, chains.ErrNotFound) {
		return nil
	}
	if _, ok := pick(obsB, p); ok {
		return nil
	}
	return w.Svc.Orphan(ctx, p.id)
}

func (w *Watcher) dispute(ctx context.Context, p pending) error {
	now := w.Clock.Now()
	var since time.Time
	var checks int
	err := w.Pool.QueryRow(ctx, `INSERT INTO transfer_watch (transfer_id, disputed_since, checks, updated_at) VALUES ($1, $2, 1, $2)
        ON CONFLICT (transfer_id) DO UPDATE SET disputed_since = COALESCE(transfer_watch.disputed_since, EXCLUDED.disputed_since),
        checks = LEAST(transfer_watch.checks + 1, 1000000), updated_at = EXCLUDED.updated_at RETURNING disputed_since, checks`,
		p.id, now).Scan(&since, &checks)
	if err != nil {
		return err
	}
	backoff := 30 * time.Second
	for i := 1; i < checks && backoff < 30*time.Minute; i++ {
		backoff *= 2
	}
	backoff = min(backoff, 30*time.Minute)
	if _, err := w.Pool.Exec(ctx, `UPDATE transfers SET recheck_at = $2 WHERE id = $1 AND state = 'seen'`, p.id, now.Add(backoff)); err != nil {
		return err
	}
	if now.Sub(since) >= disputeWindow {
		return w.Svc.OpenDisputed(ctx, p.id)
	}
	return nil
}

func matches(recorded pending, o chains.Observation) bool {
	if o.Amount == nil || o.Amount.Cmp(recorded.amount) != 0 || o.Asset != recorded.asset || o.To != recorded.to {
		return false
	}
	if o.NoBlock {
		return true
	}
	if recorded.height == nil || o.Height == nil || *recorded.height != *o.Height {
		return false
	}
	return recorded.hash != nil && o.BlockHash != nil && *recorded.hash == *o.BlockHash
}

func relocated(recorded pending, o chains.Observation, found bool) bool {
	return found && !o.NoBlock && o.Height != nil && o.BlockHash != nil && o.Amount != nil && o.Amount.Cmp(recorded.amount) == 0 &&
		o.Asset == recorded.asset && o.To == recorded.to
}

func (w *Watcher) relocate(ctx context.Context, p pending, oa, ob chains.Observation, now time.Time) error {
	if !oa.Final || !ob.Final {
		w.Log.Warn("watcher_post_final_moved_pending", "network", w.Network.Code)
		_, err := w.Pool.Exec(ctx, `UPDATE transfers SET recheck_at = $2 WHERE id = $1 AND state = 'final'`, p.id, now.Add(5*time.Minute))
		return db.Op("watcher: schedule a recheck of a moved transfer", err)
	}
	w.Log.Warn("watcher_post_final_moved", "network", w.Network.Code)
	if _, err := w.Pool.Exec(ctx, `UPDATE transfers SET block_height = $2, block_hash = $3, block_time = COALESCE($4, block_time),
        confirmations = $5, finalized_at = $6, recheck_at = $7 WHERE id = $1 AND state = 'final'`, p.id, oa.Height, oa.BlockHash,
		oa.BlockTime, max(oa.Confirmations, 0), now, now.Add(recheckEvery)); err != nil {
		return db.Op("watcher: relocate a final transfer", err)
	}
	return w.storeBlock(ctx, *oa.Height, *oa.BlockHash)
}

func (w *Watcher) postFinal(ctx context.Context, watch chains.Watch, head chains.Head) error {
	now := w.Clock.Now()
	list, err := w.loadTransfers(ctx, transferSelect+` WHERE network = $1 AND state = 'final' AND recheck_at IS NOT NULL AND recheck_at <= $2
        ORDER BY recheck_at LIMIT $3`, w.Network.Code, now, postFinalBatch)
	if err != nil {
		return err
	}
	w.mu.Lock()
	headB := w.headB
	w.mu.Unlock()
	if headB == nil {
		return nil
	}
	for _, p := range list {
		obsA, errA := w.Chain.Fetch(ctx, chains.A, chains.Ref{TxID: p.txid, Position: p.position, Height: p.height, To: p.to,
			Amount: p.amount}, watch, head)
		obsB, errB := w.Chain.Fetch(ctx, chains.B, p.ref(), watch, *headB)
		if (errA != nil && !errors.Is(errA, chains.ErrNotFound)) || (errB != nil && !errors.Is(errB, chains.ErrNotFound)) {
			continue
		}
		oa, okA := pick(obsA, p)
		ob, okB := pick(obsB, p)
		goneA := !okA || !matches(p, oa)
		goneB := !okB || !matches(p, ob)
		movedA := goneA && relocated(p, oa, okA)
		movedB := goneB && relocated(p, ob, okB) || !goneB && ob.NoBlock
		switch {
		case movedA && movedB && oa.Same(ob):
			if err := w.relocate(ctx, p, oa, ob, now); err != nil {
				return err
			}
			continue
		case goneA && goneB:
			w.Log.Error("watcher_post_final_reorg", "network", w.Network.Code)
			if err := w.Svc.Reverse(ctx, p.id, "post_final_reorg"); err != nil {
				return err
			}
			continue
		case goneA != goneB:
			w.Log.Warn("watcher_post_final_disagreement", "network", w.Network.Code)
			if _, err := w.Pool.Exec(ctx, `UPDATE transfers SET recheck_at = $2 WHERE id = $1`, p.id, now.Add(5*time.Minute)); err != nil {
				return err
			}
			continue
		}
		var next *time.Time
		if p.finalized != nil {
			end := p.finalized.Add(finalWatch)
			switch {
			case now.Before(end):
				t := min64(now.Add(recheckEvery), end)
				next = &t
			}
		}
		if _, err := w.Pool.Exec(ctx, `UPDATE transfers SET recheck_at = $2 WHERE id = $1`, p.id, next); err != nil {
			return err
		}
	}
	return nil
}

func min64(a, b time.Time) time.Time {
	if a.Before(b) {
		return a
	}
	return b
}

func (w *Watcher) publish(ctx context.Context) {
	now := w.Clock.Now()
	w.mu.Lock()
	state := "ok"
	lastErr := ""
	switch {
	case w.state == "down" && w.lastError == "reorg_too_deep" && w.failures > 0:
		state = "down"
		lastErr = w.lastError
	case w.lastOK.IsZero() || now.Sub(w.lastOK) > downAfter:
		state = "down"
		lastErr = w.lastError
	case w.failures >= 2 || w.degradedWhy != "":
		state = "degraded"
		lastErr = w.lastError
		if w.degradedWhy != "" {
			lastErr = w.degradedWhy
		}
	case now.Sub(w.lastOK) > 3*w.Network.Poll:
		state = "lagging"
	}
	w.state = state
	head, fin := w.headA.Height, max(w.headA.Finalized, 0)
	lastOK := w.lastOK
	w.mu.Unlock()
	var eps []map[string]any
	for i, l := range w.Chain.Lists() {
		statuses := l.Status()
		for _, s := range statuses {
			name := []string{"a", "b"}[i]
			if len(statuses) > 1 {
				name += ":" + s.Name[strings.LastIndexByte(s.Name, ':')+1:]
			}
			var le any
			if s.LastError != "" {
				le = s.LastError
			}
			eps = append(eps, map[string]any{"name": name, "state": s.State, "last_error": le})
		}
	}
	body, _ := json.Marshal(eps)
	var lastErrArg *string
	if lastErr != "" {
		lastErrArg = &lastErr
	}
	var lastOKArg *time.Time
	if !lastOK.IsZero() {
		lastOKArg = &lastOK
	}
	var headArg, finArg *int64
	if head > 0 {
		headArg, finArg = &head, &fin
	}
	writeCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
	defer cancel()
	if _, err := w.Pool.Exec(writeCtx, `INSERT INTO watcher_state (network, state, head, finalized, last_ok_at, last_error, endpoints, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8) ON CONFLICT (network) DO UPDATE SET state = EXCLUDED.state, head = EXCLUDED.head,
        finalized = EXCLUDED.finalized, last_ok_at = EXCLUDED.last_ok_at, last_error = EXCLUDED.last_error,
        endpoints = EXCLUDED.endpoints, updated_at = EXCLUDED.updated_at`, w.Network.Code, state, headArg, finArg, lastOKArg,
		lastErrArg, string(body), now); err != nil {
		w.Log.Warn("watcher_state_write_failed", "network", w.Network.Code, "kind", db.Code(err))
	}
	if w.Hooks.State != nil {
		w.Hooks.State(w.Network.Code, state, head, max(head-fin, 0), lastOK)
	}
}

func (w *Watcher) State() string {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.state
}

func (w *Watcher) Rescan(ctx context.Context, from int64, reason string, actor audit.Actor) error {
	head, err := w.Chain.Head(ctx, chains.A)
	if err != nil {
		return err
	}
	if from < 1 || from > head.Height {
		return &payments.Error{Status: 422, Code: "validation_failed", Fields: map[string][]string{"from": {"invalid"}}}
	}
	if head.Height-from > maxRescan {
		return &payments.Error{Status: 422, Code: "validation_failed", Fields: map[string][]string{"from": {"too_far"}}}
	}
	if !w.Svc.Keys.Ready() {
		return payments.ErrKeysUnavailable
	}
	watch, err := w.Watch(ctx)
	if err != nil {
		return err
	}
	if err := w.Chain.Rewind(ctx, watch, w.cursors(), from); err != nil {
		return err
	}
	if _, err := w.Pool.Exec(ctx, `DELETE FROM chain_blocks WHERE network = $1`, w.Network.Code); err != nil {
		return err
	}
	w.mu.Lock()
	w.state, w.lastError, w.failures = "", "", 0
	w.mu.Unlock()
	return db.Tx(ctx, w.Pool, func(tx pgx.Tx) error {
		return audit.Append(ctx, tx, w.Clock.Now(), actor, audit.Entry{Action: "watcher.rescan", TargetType: "watcher",
			TargetID: w.Network.Code, Reason: reason, Details: map[string]any{"from": from, "head": head.Height}}, w.Svc.Keys.AuditSealer())
	})
}

func (w *Watcher) CheckClaims(ctx context.Context) error {
	rows, err := w.Pool.Query(ctx, `SELECT c.id, c.order_id, c.txid, c.created_at FROM claims c WHERE c.network = $1 AND c.checked_at IS NULL
        ORDER BY c.created_at LIMIT 20`, w.Network.Code)
	if err != nil {
		return err
	}
	type claim struct {
		id, order, txid string
		created         time.Time
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (claim, error) {
		var c claim
		err := r.Scan(&c.id, &c.order, &c.txid, &c.created)
		return c, err
	})
	if err != nil || len(list) == 0 {
		return err
	}
	w.mu.Lock()
	head := w.headA
	w.mu.Unlock()
	watch, err := w.Watch(ctx)
	if err != nil {
		return err
	}
	if w.Network.Family == registry.UTXO {
		rows, err := w.Pool.Query(ctx, `SELECT d.address FROM derived_addresses d JOIN invoices i ON i.id = d.invoice_id
            JOIN claims c ON c.order_id = i.order_id WHERE c.network = $1 AND c.checked_at IS NULL`, w.Network.Code)
		if err != nil {
			return err
		}
		extra, err := pgx.CollectRows(rows, pgx.RowTo[string])
		if err != nil {
			return err
		}
		watch.Addresses = append(watch.Addresses, extra...)
	}
	now := w.Clock.Now()
	for _, c := range list {
		var obs []chains.Observation
		notFound := true
		for _, pos := range positionsFor(w.Network.Family) {
			got, err := w.Chain.Fetch(ctx, chains.A, chains.Ref{TxID: c.txid, Position: pos}, watch, head)
			if errors.Is(err, chains.ErrNotFound) {
				continue
			}
			if err != nil {
				return err
			}
			notFound = false
			obs = append(obs, got...)
		}
		outcome := ""
		switch {
		case notFound:
			if now.Sub(c.created) < missingWindow {
				continue
			}
			outcome = "not_found"
		case len(obs) == 0:
			outcome = "not_ours"
		default:
			outcome = "pending"
			for _, o := range obs {
				res, err := w.Svc.Record(ctx, payments.Observed{Network: w.Network.Code, Asset: o.Asset, TxID: c.txid, Position: o.Position,
					To: o.To, Amount: o.Amount, Memo: o.Memo, Keys: o.Keys, Height: o.Height, BlockHash: o.BlockHash, BlockTime: o.BlockTime})
				if err != nil {
					return err
				}
				out, err := w.Svc.ClaimOutcome(ctx, c.id, c.order, res.TransferID)
				if err != nil {
					return err
				}
				outcome = rankOutcome(outcome, out)
			}
		}
		if _, err := w.Pool.Exec(ctx, `UPDATE claims SET checked_at = $2, outcome = $3 WHERE id = $1`, c.id, now, outcome); err != nil {
			return err
		}
	}
	return nil
}

func rankOutcome(a, b string) string {
	order := map[string]int{"pending": 0, "review": 1, "matched": 2}
	if order[b] > order[a] {
		return b
	}
	return a
}

func positionsFor(f registry.Family) []string {
	switch f {
	case registry.EVM:
		return []string{"log:", "tx:0"}
	case registry.Tron:
		return []string{"ev:", "tx:0"}
	}
	return []string{""}
}
