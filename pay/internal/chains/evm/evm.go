package evm

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"doxland/pay/internal/chains"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	TransferTopic = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"
	logChunk      = 500
	logChunks     = 4
	stateWindow   = 120
	fullReadLimit = 200
)

type Chain struct {
	nw       registry.Network
	reg      *registry.Registry
	lists    [2]*upstream.List
	mu       sync.Mutex
	verified [2]bool
}

func New(nw registry.Network, reg *registry.Registry, lists [2]*upstream.List) *Chain {
	return &Chain{nw: nw, reg: reg, lists: lists}
}

func (c *Chain) Network() string          { return c.nw.Code }
func (c *Chain) Lists() [2]*upstream.List { return c.lists }
func hexNum(n int64) string               { return "0x" + strconv.FormatInt(n, 16) }
func (c *Chain) rpc(ctx context.Context, list int, m string, p []any, out any) error {
	return chains.RPC(ctx, c.lists[list], m, p, out)
}

func (c *Chain) checkChainID(ctx context.Context, list int) error {
	c.mu.Lock()
	ok := c.verified[list]
	c.mu.Unlock()
	if ok {
		return nil
	}
	var id string
	if err := c.rpc(ctx, list, "eth_chainId", []any{}, &id); err != nil {
		return err
	}
	v, err := money.ParseHexInt64(id)
	if err != nil || v != c.nw.ChainID {
		return upstream.Malformed()
	}
	c.mu.Lock()
	c.verified[list] = true
	c.mu.Unlock()
	return nil
}

type block struct {
	Number       string            `json:"number"`
	Hash         string            `json:"hash"`
	ParentHash   string            `json:"parentHash"`
	Timestamp    string            `json:"timestamp"`
	Transactions []json.RawMessage `json:"transactions"`
}

type tx struct {
	Hash        string  `json:"hash"`
	From        string  `json:"from"`
	To          *string `json:"to"`
	Value       string  `json:"value"`
	BlockNumber *string `json:"blockNumber"`
	BlockHash   *string `json:"blockHash"`
}

type logEntry struct {
	Address         string   `json:"address"`
	Topics          []string `json:"topics"`
	Data            string   `json:"data"`
	BlockNumber     string   `json:"blockNumber"`
	BlockHash       string   `json:"blockHash"`
	TransactionHash string   `json:"transactionHash"`
	LogIndex        string   `json:"logIndex"`
	Removed         bool     `json:"removed"`
}

type receipt struct {
	TransactionHash string     `json:"transactionHash"`
	BlockNumber     string     `json:"blockNumber"`
	BlockHash       string     `json:"blockHash"`
	Status          string     `json:"status"`
	Logs            []logEntry `json:"logs"`
}

func (c *Chain) getBlock(ctx context.Context, list int, tag string, full bool) (*block, error) {
	var raw json.RawMessage
	if err := c.rpc(ctx, list, "eth_getBlockByNumber", []any{tag, full}, &raw); err != nil {
		return nil, err
	}
	if chains.IsNull(raw) {
		return nil, chains.ErrNotFound
	}
	var b block
	if err := upstream.DecodeStrict(raw, &b); err != nil {
		return nil, err
	}
	if !isHash(b.Hash) {
		return nil, upstream.Malformed()
	}
	return &b, nil
}

func isHash(s string) bool {
	if len(s) != 66 || !strings.HasPrefix(s, "0x") {
		return false
	}
	for _, ch := range s[2:] {
		if !(ch >= '0' && ch <= '9' || ch >= 'a' && ch <= 'f' || ch >= 'A' && ch <= 'F') {
			return false
		}
	}
	return true
}

func (c *Chain) Head(ctx context.Context, list int) (chains.Head, error) {
	if err := c.checkChainID(ctx, list); err != nil {
		return chains.Head{}, err
	}
	var num string
	if err := c.rpc(ctx, list, "eth_blockNumber", []any{}, &num); err != nil {
		return chains.Head{}, err
	}
	h, err := money.ParseHexInt64(num)
	if err != nil {
		return chains.Head{}, upstream.Malformed()
	}
	fin, err := c.getBlock(ctx, list, "finalized", false)
	if err != nil {
		return chains.Head{}, err
	}
	f, err := money.ParseHexInt64(fin.Number)
	if err != nil || f > h {
		return chains.Head{}, upstream.Malformed()
	}
	if c.nw.MinDepth > 0 {
		f = min(f, h-c.nw.MinDepth+1)
	}
	return chains.Head{Height: h, Finalized: f}, nil
}

func (c *Chain) BlockHash(ctx context.Context, list int, height int64) (string, error) {
	b, err := c.getBlock(ctx, list, hexNum(height), false)
	if err != nil {
		return "", err
	}
	return strings.ToLower(b.Hash), nil
}

func padded(addr string) string {
	return "0x000000000000000000000000" + strings.TrimPrefix(strings.ToLower(addr), "0x")
}

func (c *Chain) tokens(w chains.Watch) []registry.Asset {
	var out []registry.Asset
	for _, a := range w.Assets {
		if !a.Native && a.Canon != "" {
			out = append(out, a)
		}
	}
	return out
}

func (c *Chain) blockTime(ctx context.Context, cache map[int64]*block, list int, n int64) (*block, error) {
	if b, ok := cache[n]; ok {
		return b, nil
	}
	b, err := c.getBlock(ctx, list, hexNum(n), false)
	if err != nil {
		return nil, err
	}
	cache[n] = b
	return b, nil
}

func unixHex(s string) (*time.Time, error) {
	v, err := money.ParseHexInt64(s)
	if err != nil {
		return nil, err
	}
	t := time.Unix(v, 0).UTC()
	return &t, nil
}

func (c *Chain) Scan(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	var out []chains.Found
	if len(w.Addresses) == 0 {
		return nil, nil
	}
	found, err := c.scanLogs(ctx, w, cur, head)
	if err != nil {
		return out, err
	}
	out = append(out, found...)
	for _, addr := range w.Addresses {
		found, err := c.scanNative(ctx, addr, cur, head)
		out = append(out, found...)
		if err != nil {
			return out, err
		}
	}
	return out, nil
}

func (c *Chain) scanLogs(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	tokens := c.tokens(w)
	pos, _, ok, err := cur.Get(ctx, "logs")
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, cur.Set(ctx, "logs", strconv.FormatInt(head.Height, 10), nil)
	}
	from, err := strconv.ParseInt(pos, 10, 64)
	if err != nil {
		return nil, err
	}
	if len(tokens) == 0 {
		return nil, cur.Set(ctx, "logs", strconv.FormatInt(head.Height, 10), nil)
	}
	contracts := make([]string, 0, len(tokens))
	for _, t := range tokens {
		contracts = append(contracts, strings.ToLower(t.Canon))
	}
	targets := make([]string, 0, len(w.Addresses))
	for _, a := range w.Addresses {
		targets = append(targets, padded(a))
	}
	var out []chains.Found
	cache := map[int64]*block{}
	for i := 0; i < logChunks && from < head.Height; i++ {
		to := min(head.Height, from+logChunk)
		var logs []logEntry
		filter := map[string]any{"fromBlock": hexNum(from + 1), "toBlock": hexNum(to), "address": contracts,
			"topics": []any{TransferTopic, nil, targets}}
		if err := c.rpc(ctx, chains.A, "eth_getLogs", []any{filter}, &logs); err != nil {
			return out, err
		}
		for _, l := range logs {
			if l.Removed {
				continue
			}
			obs, ok, err := c.logObservation(l, w)
			if err != nil {
				return out, err
			}
			if !ok {
				continue
			}
			b, err := c.blockTime(ctx, cache, chains.A, *obs.Height)
			if err != nil {
				return out, err
			}
			if strings.ToLower(b.Hash) != *obs.BlockHash {
				return out, upstream.Malformed()
			}
			if obs.BlockTime, err = unixHex(b.Timestamp); err != nil {
				return out, upstream.Malformed()
			}
			out = append(out, chains.Found{TxID: strings.ToLower(l.TransactionHash), Obs: obs})
		}
		from = to
		if err := cur.Set(ctx, "logs", strconv.FormatInt(from, 10), nil); err != nil {
			return out, err
		}
	}
	return out, nil
}

func (c *Chain) logObservation(l logEntry, w chains.Watch) (chains.Observation, bool, error) {
	if len(l.Topics) != 3 || strings.ToLower(l.Topics[0]) != TransferTopic {
		return chains.Observation{}, false, nil
	}
	asset, ok := c.reg.TokenByContract(c.nw.Code, strings.ToLower(l.Address))
	if !ok || !slices.ContainsFunc(w.Assets, func(a registry.Asset) bool { return a.Key == asset.Key }) {
		return chains.Observation{}, false, nil
	}
	topic := strings.ToLower(l.Topics[2])
	if len(topic) != 66 || !strings.HasPrefix(topic, "0x000000000000000000000000") {
		return chains.Observation{}, false, upstream.Malformed()
	}
	to := ""
	for _, a := range w.Addresses {
		if padded(a) == topic {
			to = a
		}
	}
	if to == "" {
		return chains.Observation{}, false, nil
	}
	amount, err := money.ParseUint256Word(l.Data)
	if err != nil {
		return chains.Observation{}, false, upstream.Malformed()
	}
	if amount.Sign() == 0 {
		return chains.Observation{}, false, nil
	}
	n, err := money.ParseHexInt64(l.BlockNumber)
	if err != nil || !isHash(l.BlockHash) || !isHash(l.TransactionHash) {
		return chains.Observation{}, false, upstream.Malformed()
	}
	idx, err := money.ParseHexInt64(l.LogIndex)
	if err != nil {
		return chains.Observation{}, false, upstream.Malformed()
	}
	hash := strings.ToLower(l.BlockHash)
	return chains.Observation{Asset: asset.Code, Position: "log:" + strconv.FormatInt(idx, 10), To: to, Amount: amount,
		Height: &n, BlockHash: &hash}, true, nil
}

type nativeState struct {
	H0       int64
	Nonce0   int64
	Balance0 *big.Int
	Known    bool
}

func readState(st map[string]any) (nativeState, bool) {
	h, ok1 := st["h0"].(json.Number)
	n, ok2 := st["nonce0"].(json.Number)
	b, ok3 := st["balance0"].(string)
	if !ok1 {
		return nativeState{}, false
	}
	s := nativeState{}
	var err error
	if s.H0, err = h.Int64(); err != nil {
		return nativeState{}, false
	}
	if ok2 && ok3 {
		if s.Nonce0, err = n.Int64(); err != nil {
			return nativeState{}, false
		}
		v, okb := new(big.Int).SetString(b, 10)
		if !okb {
			return nativeState{}, false
		}
		s.Balance0, s.Known = v, true
	}
	return s, true
}

func (s nativeState) encode() map[string]any {
	m := map[string]any{"h0": s.H0}
	if s.Known {
		m["nonce0"] = s.Nonce0
		m["balance0"] = s.Balance0.String()
	}
	return m
}

func (c *Chain) balance(ctx context.Context, addr string, n int64) (*big.Int, error) {
	var v string
	if err := c.rpc(ctx, chains.A, "eth_getBalance", []any{strings.ToLower(addr), hexNum(n)}, &v); err != nil {
		return nil, err
	}
	b, err := money.ParseHexQuantity(v)
	if err != nil {
		return nil, upstream.Malformed()
	}
	return b, nil
}

func (c *Chain) nonce(ctx context.Context, addr string, n int64) (int64, error) {
	var v string
	if err := c.rpc(ctx, chains.A, "eth_getTransactionCount", []any{strings.ToLower(addr), hexNum(n)}, &v); err != nil {
		return 0, err
	}
	x, err := money.ParseHexInt64(v)
	if err != nil {
		return 0, upstream.Malformed()
	}
	return x, nil
}

func stream(addr string) string { return "native:" + strings.ToLower(addr) }

func (c *Chain) scanNative(ctx context.Context, addr string, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	if _, ok := c.reg.Pair(c.nw.Code, nativeCode(c.nw.Code)); !ok {
		return nil, nil
	}
	_, raw, ok, err := cur.Get(ctx, stream(addr))
	if err != nil {
		return nil, err
	}
	st, valid := readState(raw)
	if !ok || !valid {
		st = nativeState{H0: head.Height}
	}
	save := func(s nativeState) error {
		return cur.Set(ctx, stream(addr), strconv.FormatInt(s.H0, 10), s.encode())
	}
	H := head.Height
	if H <= st.H0 && st.Known {
		return nil, nil
	}
	if H-st.H0 > stateWindow {
		end := min(st.H0+fullReadLimit, H-stateWindow/2)
		found, _, err := c.readBlocks(ctx, addr, st.H0+1, end)
		if err != nil {
			return found, err
		}
		return found, save(nativeState{H0: end})
	}
	if !st.Known {
		bal, err := c.balance(ctx, addr, st.H0)
		if err != nil {
			return nil, err
		}
		n, err := c.nonce(ctx, addr, st.H0)
		if err != nil {
			return nil, err
		}
		st = nativeState{H0: st.H0, Nonce0: n, Balance0: bal, Known: true}
		if err := save(st); err != nil {
			return nil, err
		}
		if H <= st.H0 {
			return nil, nil
		}
	}
	n1, err := c.nonce(ctx, addr, H)
	if err != nil {
		return nil, err
	}
	b1, err := c.balance(ctx, addr, H)
	if err != nil {
		return nil, err
	}
	if n1 == st.Nonce0 && b1.Cmp(st.Balance0) >= 0 {
		var out []chains.Found
		if b1.Cmp(st.Balance0) > 0 {
			rises, err := c.bisect(ctx, addr, st.H0, H, st.Balance0, b1)
			if err != nil {
				return nil, err
			}
			for _, r := range rises {
				found, attributed, err := c.readBlocks(ctx, addr, r.height, r.height)
				if err != nil {
					return out, err
				}
				out = append(out, found...)
				if attributed.Cmp(r.delta) < 0 {
					u, err := c.unattributed(ctx, addr, r.height, new(big.Int).Sub(r.delta, attributed))
					if err != nil {
						return out, err
					}
					out = append(out, u)
				}
			}
		}
		return out, save(nativeState{H0: H, Nonce0: n1, Balance0: b1, Known: true})
	}
	end := min(st.H0+fullReadLimit, H)
	found, _, err := c.readBlocks(ctx, addr, st.H0+1, end)
	if err != nil {
		return found, err
	}
	next := nativeState{H0: end}
	if next.Balance0, err = c.balance(ctx, addr, end); err != nil {
		return found, err
	}
	if next.Nonce0, err = c.nonce(ctx, addr, end); err != nil {
		return found, err
	}
	next.Known = true
	return found, save(next)
}

func nativeCode(network string) string {
	switch network {
	case "bsc":
		return "BNB"
	case "polygon":
		return "POL"
	}
	return "ETH"
}

type rise struct {
	height int64
	delta  *big.Int
}

func (c *Chain) bisect(ctx context.Context, addr string, lo, hi int64, blo, bhi *big.Int) ([]rise, error) {
	if bhi.Cmp(blo) <= 0 {
		return nil, nil
	}
	if hi == lo+1 {
		return []rise{{height: hi, delta: new(big.Int).Sub(bhi, blo)}}, nil
	}
	mid := lo + (hi-lo)/2
	bmid, err := c.balance(ctx, addr, mid)
	if err != nil {
		return nil, err
	}
	if bmid.Cmp(blo) < 0 || bmid.Cmp(bhi) > 0 {
		return nil, upstream.Malformed()
	}
	left, err := c.bisect(ctx, addr, lo, mid, blo, bmid)
	if err != nil {
		return nil, err
	}
	right, err := c.bisect(ctx, addr, mid, hi, bmid, bhi)
	if err != nil {
		return nil, err
	}
	return append(left, right...), nil
}

func (c *Chain) readBlocks(ctx context.Context, addr string, from, to int64) ([]chains.Found, *big.Int, error) {
	var out []chains.Found
	total := new(big.Int)
	target := strings.ToLower(addr)
	for n := from; n <= to; n++ {
		b, err := c.getBlock(ctx, chains.A, hexNum(n), true)
		if err != nil {
			return out, total, err
		}
		at, err := unixHex(b.Timestamp)
		if err != nil {
			return out, total, upstream.Malformed()
		}
		hash := strings.ToLower(b.Hash)
		for _, raw := range b.Transactions {
			var t tx
			if err := upstream.DecodeStrict(raw, &t); err != nil {
				return out, total, err
			}
			if t.To == nil || strings.ToLower(*t.To) != target {
				continue
			}
			v, err := money.ParseHexQuantity(t.Value)
			if err != nil {
				return out, total, upstream.Malformed()
			}
			if v.Sign() == 0 {
				continue
			}
			var r receipt
			if err := c.rpc(ctx, chains.A, "eth_getTransactionReceipt", []any{t.Hash}, &r); err != nil {
				return out, total, err
			}
			if r.Status != "0x1" {
				continue
			}
			total.Add(total, v)
			height := n
			out = append(out, chains.Found{TxID: strings.ToLower(t.Hash), Obs: chains.Observation{Asset: nativeCode(c.nw.Code),
				Position: "tx:0", To: addr, Amount: v, Height: &height, BlockHash: &hash, BlockTime: at}})
		}
	}
	return out, total, nil
}

func (c *Chain) unattributed(ctx context.Context, addr string, height int64, delta *big.Int) (chains.Found, error) {
	b, err := c.getBlock(ctx, chains.A, hexNum(height), false)
	if err != nil {
		return chains.Found{}, err
	}
	at, err := unixHex(b.Timestamp)
	if err != nil {
		return chains.Found{}, upstream.Malformed()
	}
	hash := strings.ToLower(b.Hash)
	return chains.Found{TxID: hash, Unattributed: true, Obs: chains.Observation{Asset: nativeCode(c.nw.Code), Position: "blk:0",
		To: addr, Amount: delta, Height: &height, BlockHash: &hash, BlockTime: at}}, nil
}

func (c *Chain) Fetch(ctx context.Context, list int, ref chains.Ref, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	var out []chains.Observation
	switch {
	case strings.HasPrefix(ref.Position, "blk:"):
		if ref.Height == nil {
			return nil, chains.ErrNotFound
		}
		b, err := c.getBlock(ctx, list, hexNum(*ref.Height), false)
		if err != nil {
			return nil, err
		}
		if strings.ToLower(b.Hash) != ref.TxID {
			return nil, chains.ErrNotFound
		}
		o := chains.Observation{Asset: nativeCode(c.nw.Code), Position: ref.Position, To: ref.To, Amount: ref.Amount,
			Height: ref.Height, BlockHash: &ref.TxID}
		out = append(out, c.finish(o, head))
		return out, nil
	case strings.HasPrefix(ref.Position, "log:"):
		var raw json.RawMessage
		if err := c.rpc(ctx, list, "eth_getTransactionReceipt", []any{ref.TxID}, &raw); err != nil {
			return nil, err
		}
		if chains.IsNull(raw) {
			return nil, chains.ErrNotFound
		}
		var r receipt
		if err := upstream.DecodeStrict(raw, &r); err != nil {
			return nil, err
		}
		if r.Status != "0x1" || strings.ToLower(r.TransactionHash) != ref.TxID {
			return nil, chains.ErrNotFound
		}
		for _, l := range r.Logs {
			if l.Removed {
				continue
			}
			obs, ok, err := c.logObservation(l, w)
			if err != nil {
				return nil, err
			}
			if ok {
				out = append(out, c.finish(obs, head))
			}
		}
		return out, nil
	default:
		var raw json.RawMessage
		if err := c.rpc(ctx, list, "eth_getTransactionByHash", []any{ref.TxID}, &raw); err != nil {
			return nil, err
		}
		if chains.IsNull(raw) {
			return nil, chains.ErrNotFound
		}
		var t tx
		if err := upstream.DecodeStrict(raw, &t); err != nil {
			return nil, err
		}
		if t.BlockNumber == nil || t.BlockHash == nil || t.To == nil {
			return nil, chains.ErrNotFound
		}
		var r receipt
		if err := c.rpc(ctx, list, "eth_getTransactionReceipt", []any{ref.TxID}, &r); err != nil {
			return nil, err
		}
		if r.Status != "0x1" || !strings.EqualFold(r.BlockHash, *t.BlockHash) {
			return nil, chains.ErrNotFound
		}
		n, err := money.ParseHexInt64(*t.BlockNumber)
		if err != nil {
			return nil, upstream.Malformed()
		}
		v, err := money.ParseHexQuantity(t.Value)
		if err != nil {
			return nil, upstream.Malformed()
		}
		to := ""
		for _, a := range w.Addresses {
			if strings.EqualFold(a, *t.To) {
				to = a
			}
		}
		if to == "" || v.Sign() == 0 {
			return nil, nil
		}
		hash := strings.ToLower(*t.BlockHash)
		out = append(out, c.finish(chains.Observation{Asset: nativeCode(c.nw.Code), Position: "tx:0", To: to, Amount: v,
			Height: &n, BlockHash: &hash}, head))
		return out, nil
	}
}

func (c *Chain) finish(o chains.Observation, head chains.Head) chains.Observation {
	if o.Height != nil {
		o.Confirmations = int(max(head.Height-*o.Height+1, 0))
		o.Final = *o.Height <= head.Finalized
	}
	return o
}

func (c *Chain) Rewind(ctx context.Context, w chains.Watch, cur chains.Cursors, from int64) error {
	if from < 1 {
		return errors.New("evm: rewind below genesis")
	}
	if err := cur.Set(ctx, "logs", strconv.FormatInt(from-1, 10), nil); err != nil {
		return fmt.Errorf("evm: rewind the log cursor: %w", err)
	}
	for _, a := range w.Addresses {
		if err := cur.Set(ctx, stream(a), strconv.FormatInt(from-1, 10), nativeState{H0: from - 1}.encode()); err != nil {
			return fmt.Errorf("evm: rewind an address cursor: %w", err)
		}
	}
	return nil
}
