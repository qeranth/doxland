package solana

import (
	"context"
	"encoding/json"
	"errors"
	"math/big"
	"slices"
	"strconv"
	"time"

	"doxland/pay/internal/address"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	sigLimit      = 1000
	sigPages      = 5
	tokenRefresh  = time.Hour
	maxPerAccount = 200
)

var ErrTokenSetDisagree = chains.ErrDegraded

type Chain struct {
	nw    registry.Network
	reg   *registry.Registry
	lists [2]*upstream.List
	now   func() time.Time
}

func New(nw registry.Network, reg *registry.Registry, lists [2]*upstream.List, now func() time.Time) *Chain {
	return &Chain{nw: nw, reg: reg, lists: lists, now: now}
}

func (c *Chain) Network() string          { return c.nw.Code }
func (c *Chain) Lists() [2]*upstream.List { return c.lists }

func (c *Chain) rpc(ctx context.Context, list int, m string, p []any, out any) error {
	return chains.RPC(ctx, c.lists[list], m, p, out)
}

func (c *Chain) slot(ctx context.Context, list int, commitment string) (int64, error) {
	var raw json.RawMessage
	if err := c.rpc(ctx, list, "getSlot", []any{map[string]any{"commitment": commitment}}, &raw); err != nil {
		return 0, err
	}
	v, err := money.ParseJSONInt64(raw)
	if err != nil {
		return 0, upstream.Malformed()
	}
	return v, nil
}

func (c *Chain) Head(ctx context.Context, list int) (chains.Head, error) {
	h, err := c.slot(ctx, list, "confirmed")
	if err != nil {
		return chains.Head{}, err
	}
	f, err := c.slot(ctx, list, "finalized")
	if err != nil {
		return chains.Head{}, err
	}
	if f > h {
		f = h
	}
	return chains.Head{Height: h, Finalized: f}, nil
}

type blockInfo struct {
	Blockhash string          `json:"blockhash"`
	BlockTime json.RawMessage `json:"blockTime"`
}

func (c *Chain) BlockHash(ctx context.Context, list int, slot int64) (string, error) {
	var raw json.RawMessage
	err := c.rpc(ctx, list, "getBlock", []any{slot, map[string]any{"transactionDetails": "none", "rewards": false,
		"commitment": "confirmed", "maxSupportedTransactionVersion": 0}}, &raw)
	if err != nil {
		return "", err
	}
	if chains.IsNull(raw) {
		return "", chains.ErrNotFound
	}
	var b blockInfo
	if err := upstream.DecodeStrict(raw, &b); err != nil {
		return "", err
	}
	if _, err := address.ParseSolana(b.Blockhash); err != nil {
		return "", upstream.Malformed()
	}
	return b.Blockhash, nil
}

type signatureInfo struct {
	Signature string          `json:"signature"`
	Slot      json.RawMessage `json:"slot"`
	Err       json.RawMessage `json:"err"`
}

type tokenBalance struct {
	AccountIndex  json.Number `json:"accountIndex"`
	Mint          string      `json:"mint"`
	Owner         string      `json:"owner"`
	UITokenAmount struct {
		Amount string `json:"amount"`
	} `json:"uiTokenAmount"`
}

type txResult struct {
	Slot      json.RawMessage `json:"slot"`
	BlockTime json.RawMessage `json:"blockTime"`
	Meta      *struct {
		Err               json.RawMessage `json:"err"`
		PreBalances       []json.Number   `json:"preBalances"`
		PostBalances      []json.Number   `json:"postBalances"`
		PreTokenBalances  []tokenBalance  `json:"preTokenBalances"`
		PostTokenBalances []tokenBalance  `json:"postTokenBalances"`
		LoadedAddresses   *struct {
			Writable []string `json:"writable"`
			Readonly []string `json:"readonly"`
		} `json:"loadedAddresses"`
	} `json:"meta"`
	Transaction struct {
		Signatures []string `json:"signatures"`
		Message    struct {
			AccountKeys []struct {
				Pubkey string `json:"pubkey"`
			} `json:"accountKeys"`
		} `json:"message"`
	} `json:"transaction"`
}

func (c *Chain) transaction(ctx context.Context, list int, sig, commitment string) (*txResult, error) {
	var raw json.RawMessage
	err := c.rpc(ctx, list, "getTransaction", []any{sig, map[string]any{"encoding": "jsonParsed",
		"maxSupportedTransactionVersion": 0, "commitment": commitment}}, &raw)
	if err != nil {
		return nil, err
	}
	if chains.IsNull(raw) {
		return nil, chains.ErrNotFound
	}
	var t txResult
	if err := upstream.DecodeStrict(raw, &t); err != nil {
		return nil, err
	}
	if t.Meta == nil || len(t.Transaction.Signatures) == 0 || t.Transaction.Signatures[0] != sig {
		return nil, upstream.Malformed()
	}
	return &t, nil
}

func amountAt(list []json.Number, i int) (*big.Int, error) {
	if i < 0 || i >= len(list) {
		return nil, upstream.Malformed()
	}
	v, err := money.ParseJSONInteger(json.RawMessage(list[i]))
	if err != nil {
		return nil, upstream.Malformed()
	}
	return v, nil
}

func (c *Chain) observe(t *txResult, w chains.Watch) ([]chains.Observation, []string, error) {
	if !chains.IsNull(t.Meta.Err) {
		return nil, nil, nil
	}
	var keys []string
	for _, k := range t.Transaction.Message.AccountKeys {
		keys = append(keys, k.Pubkey)
	}
	if la := t.Meta.LoadedAddresses; la != nil {
		keys = append(keys, la.Writable...)
		keys = append(keys, la.Readonly...)
	}
	if len(t.Meta.PreBalances) != len(t.Meta.PostBalances) || len(t.Meta.PreBalances) > len(keys) {
		return nil, nil, upstream.Malformed()
	}
	var out []chains.Observation
	for i, k := range keys {
		if i >= len(t.Meta.PreBalances) || !slices.Contains(w.Addresses, k) {
			continue
		}
		pre, err := amountAt(t.Meta.PreBalances, i)
		if err != nil {
			return nil, nil, err
		}
		post, err := amountAt(t.Meta.PostBalances, i)
		if err != nil {
			return nil, nil, err
		}
		if d := new(big.Int).Sub(post, pre); d.Sign() > 0 {
			out = append(out, chains.Observation{Asset: "SOL", Position: "acct:" + strconv.Itoa(i), To: k, Amount: d})
		}
	}
	type key struct {
		idx  int64
		mint string
	}
	pre := map[key]*big.Int{}
	for _, b := range t.Meta.PreTokenBalances {
		idx, err := b.AccountIndex.Int64()
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		v, err := money.ParseAtomic(b.UITokenAmount.Amount)
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		pre[key{idx, b.Mint}] = v
	}
	for _, b := range t.Meta.PostTokenBalances {
		idx, err := b.AccountIndex.Int64()
		if err != nil || idx < 0 || int(idx) >= len(keys) {
			return nil, nil, upstream.Malformed()
		}
		asset, ok := c.reg.TokenByContract(c.nw.Code, b.Mint)
		if !ok || !slices.Contains(w.Addresses, b.Owner) {
			continue
		}
		post, err := money.ParseAtomic(b.UITokenAmount.Amount)
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		before := pre[key{idx, b.Mint}]
		if before == nil {
			before = new(big.Int)
		}
		if d := new(big.Int).Sub(post, before); d.Sign() > 0 {
			out = append(out, chains.Observation{Asset: asset.Code, Position: "acct:" + strconv.FormatInt(idx, 10), To: b.Owner, Amount: d})
		}
	}
	return out, keys, nil
}

func (c *Chain) place(ctx context.Context, list int, obs []chains.Observation, t *txResult, keys []string, final bool,
	head chains.Head) ([]chains.Observation, error) {
	slot, err := money.ParseJSONInt64(t.Slot)
	if err != nil {
		return nil, upstream.Malformed()
	}
	hash, err := c.BlockHash(ctx, list, slot)
	if err != nil {
		return nil, err
	}
	var at *time.Time
	if !chains.IsNull(t.BlockTime) {
		ts, err := money.ParseJSONInt64(t.BlockTime)
		if err != nil {
			return nil, upstream.Malformed()
		}
		at = chains.Ptr(time.Unix(ts, 0).UTC())
	}
	for i := range obs {
		s := slot
		obs[i].Height, obs[i].BlockHash, obs[i].BlockTime, obs[i].Keys = &s, chains.Ptr(hash), at, keys
		obs[i].Final = final
		obs[i].Confirmations = int(max(head.Height-slot+1, 0))
	}
	return obs, nil
}

func (c *Chain) Fetch(ctx context.Context, list int, ref chains.Ref, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	t, err := c.transaction(ctx, list, ref.TxID, "finalized")
	final := err == nil
	if errors.Is(err, chains.ErrNotFound) {
		t, err = c.transaction(ctx, list, ref.TxID, "confirmed")
	}
	if err != nil {
		return nil, err
	}
	obs, keys, err := c.observe(t, w)
	if err != nil || len(obs) == 0 {
		return nil, err
	}
	return c.place(ctx, list, obs, t, keys, final, head)
}

func (c *Chain) tokenAccounts(ctx context.Context, list int, owner string, mints []string) ([]string, error) {
	var out []string
	for _, mint := range mints {
		var resp struct {
			Value []struct {
				Pubkey  string `json:"pubkey"`
				Account struct {
					Data struct {
						Parsed struct {
							Info struct {
								Mint  string `json:"mint"`
								Owner string `json:"owner"`
							} `json:"info"`
						} `json:"parsed"`
					} `json:"data"`
				} `json:"account"`
			} `json:"value"`
		}
		err := c.rpc(ctx, list, "getTokenAccountsByOwner", []any{owner, map[string]any{"mint": mint},
			map[string]any{"encoding": "jsonParsed", "commitment": "confirmed"}}, &resp)
		if err != nil {
			return nil, err
		}
		for _, v := range resp.Value {
			info := v.Account.Data.Parsed.Info
			if info.Mint != mint || info.Owner != owner {
				return nil, upstream.Malformed()
			}
			if _, err := address.ParseSolana(v.Pubkey); err != nil {
				return nil, upstream.Malformed()
			}
			out = append(out, v.Pubkey)
		}
	}
	slices.Sort(out)
	return slices.Compact(out), nil
}

func (c *Chain) refreshTokens(ctx context.Context, w chains.Watch, cur chains.Cursors, owner string) ([]string, error) {
	name := chains.StreamKey("tokens", owner)
	_, st, ok, err := cur.Get(ctx, name)
	if err != nil {
		return nil, err
	}
	var known []string
	at := int64(0)
	if ok {
		if list, ok := st["accounts"].([]any); ok {
			for _, x := range list {
				if s, ok := x.(string); ok {
					known = append(known, s)
				}
			}
		}
		if n, ok := st["at"].(json.Number); ok {
			at, _ = n.Int64()
		}
	}
	if ok && c.now().Sub(time.Unix(at, 0)) < tokenRefresh {
		return known, nil
	}
	var mints []string
	for _, a := range w.Assets {
		if !a.Native && a.Canon != "" {
			mints = append(mints, a.Canon)
		}
	}
	setA, errA := c.tokenAccounts(ctx, chains.A, owner, mints)
	setB, errB := c.tokenAccounts(ctx, chains.B, owner, mints)
	if errA != nil || errB != nil || !slices.Equal(setA, setB) {
		return known, ErrTokenSetDisagree
	}
	items := make([]any, len(setA))
	for i, s := range setA {
		items[i] = s
	}
	return setA, cur.Set(ctx, name, strconv.Itoa(len(setA)), map[string]any{"accounts": items, "at": c.now().Unix()})
}

func (c *Chain) Scan(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	var out []chains.Found
	var degraded error
	for _, owner := range w.Addresses {
		accounts, err := c.refreshTokens(ctx, w, cur, owner)
		if errors.Is(err, ErrTokenSetDisagree) {
			degraded = err
		} else if err != nil {
			return out, err
		}
		for _, acct := range append([]string{owner}, accounts...) {
			found, err := c.scanAccount(ctx, w, cur, head, acct)
			out = append(out, found...)
			if err != nil {
				return out, err
			}
		}
	}
	return out, degraded
}

func (c *Chain) signatures(ctx context.Context, acct, until, before string) ([]signatureInfo, error) {
	opts := map[string]any{"limit": sigLimit, "commitment": "confirmed"}
	if until != "" {
		opts["until"] = until
	}
	if before != "" {
		opts["before"] = before
	}
	var sigs []signatureInfo
	if err := c.rpc(ctx, chains.A, "getSignaturesForAddress", []any{acct, opts}, &sigs); err != nil {
		return nil, err
	}
	for _, s := range sigs {
		if _, err := address.ParseTxID("solana", s.Signature); err != nil {
			return nil, upstream.Malformed()
		}
	}
	return sigs, nil
}

func (c *Chain) scanAccount(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head, acct string) ([]chains.Found, error) {
	name := chains.StreamKey("sig", acct)
	pos, st, ok, err := cur.Get(ctx, name)
	if err != nil {
		return nil, err
	}
	if !ok {
		sigs, err := c.signatures(ctx, acct, "", "")
		if err != nil {
			return nil, err
		}
		first := "-"
		if len(sigs) > 0 {
			first = sigs[0].Signature
		}
		return nil, cur.Set(ctx, name, first, nil)
	}
	until := pos
	floor := int64(-1)
	if pos == "-" {
		until = ""
		if n, ok := st["rescan_from"].(json.Number); ok {
			floor, _ = n.Int64()
		}
	}
	var collected []signatureInfo
	before, newest := "", ""
	for p := 0; p < sigPages; p++ {
		sigs, err := c.signatures(ctx, acct, until, before)
		if err != nil {
			return nil, err
		}
		if p == 0 && len(sigs) > 0 {
			newest = sigs[0].Signature
		}
		stop := false
		for _, s := range sigs {
			slot, err := money.ParseJSONInt64(s.Slot)
			if err != nil {
				return nil, upstream.Malformed()
			}
			if floor >= 0 && slot < floor {
				stop = true
				break
			}
			collected = append(collected, s)
		}
		if stop || len(sigs) < sigLimit || len(collected) >= maxPerAccount*sigPages {
			break
		}
		before = sigs[len(sigs)-1].Signature
	}
	if newest == "" {
		return nil, nil
	}
	var out []chains.Found
	for i := len(collected) - 1; i >= 0; i-- {
		s := collected[i]
		if !chains.IsNull(s.Err) {
			continue
		}
		obs, err := c.Fetch(ctx, chains.A, chains.Ref{TxID: s.Signature}, w, head)
		if errors.Is(err, chains.ErrNotFound) {
			continue
		}
		if err != nil {
			return out, err
		}
		for _, o := range obs {
			out = append(out, chains.Found{TxID: s.Signature, Obs: o})
		}
	}
	return out, cur.Set(ctx, name, newest, nil)
}

func (c *Chain) Rewind(ctx context.Context, w chains.Watch, cur chains.Cursors, from int64) error {
	for _, owner := range w.Addresses {
		accounts := []string{owner}
		_, st, ok, err := cur.Get(ctx, chains.StreamKey("tokens", owner))
		if err != nil {
			return err
		}
		if ok {
			if list, ok := st["accounts"].([]any); ok {
				for _, x := range list {
					if s, ok := x.(string); ok {
						accounts = append(accounts, s)
					}
				}
			}
		}
		for _, a := range accounts {
			if err := cur.Set(ctx, chains.StreamKey("sig", a), "-", map[string]any{"rescan_from": from}); err != nil {
				return err
			}
		}
	}
	return nil
}
