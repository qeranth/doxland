package chain

import (
	"encoding/hex"
	"encoding/json"
	"math/big"
	"net/http"
	"strconv"

	"doxland/pay/internal/base58"
)

const (
	systemProgram = "11111111111111111111111111111111"
	tokenProgram  = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
)

func base58Key(h []byte) string { return base58.Encode(h[:32]) }

func solanaSignature(seq int) string {
	a := Hash("sig", strconv.Itoa(seq))
	b := Hash("sig2", strconv.Itoa(seq))
	a[0] |= 1
	return base58.Encode(append(a, b...))
}

func TokenAccount(owner, mint string) string { return base58Key(Hash("ata", owner, mint)) }

func (f *Fake) solKeys(t *Transfer) []string {
	var keys []string
	if isToken(t) {
		mint := f.contract(t)
		keys = []string{t.From, TokenAccount(t.From, mint), TokenAccount(t.To, mint), tokenProgram}
	} else {
		keys = []string{t.From, t.To, systemProgram}
	}
	if t.Reference != "" {
		keys = append(keys, t.Reference)
	}
	return keys
}

func (c *Chain) solBefore(ep *Endpoint, t *Transfer, f *Fake) *big.Int {
	total := new(big.Int)
	for _, b := range c.Blocks {
		for _, x := range b.Txs {
			if x == t {
				return total
			}
			if ep.Hide[x.TxID] || x.To != t.To || x.Asset != t.Asset {
				continue
			}
			total.Add(total, ep.amount(x))
		}
	}
	return total
}

func num(v *big.Int) json.Number { return json.Number(v.String()) }

func (f *Fake) solTx(c *Chain, ep *Endpoint, t *Transfer, b *Block) map[string]any {
	keys := f.solKeys(t)
	var accountKeys []any
	for i, k := range keys {
		accountKeys = append(accountKeys, map[string]any{"pubkey": k, "signer": i == 0, "writable": i < 3, "source": "transaction"})
	}
	amount := ep.amount(t)
	before := c.solBefore(ep, t, f)
	big12 := new(big.Int).Exp(big.NewInt(10), big.NewInt(12), nil)
	fee := big.NewInt(5000)
	pre := []json.Number{num(big12)}
	post := []json.Number{num(new(big.Int).Sub(big12, fee))}
	meta := map[string]any{"err": nil, "fee": 5000, "loadedAddresses": map[string]any{"writable": []any{}, "readonly": []any{}}}
	if isToken(t) {
		rent := big.NewInt(2039280)
		pre = append(pre, num(rent), num(rent), json.Number("1"))
		post = append(post, num(rent), num(rent), json.Number("1"))
		a, _ := f.Reg.Pair(t.Network, t.Asset)
		src := new(big.Int).Exp(big.NewInt(10), big.NewInt(15), nil)
		tb := func(idx int, owner string, v *big.Int) map[string]any {
			return map[string]any{"accountIndex": idx, "mint": a.Canon, "owner": owner, "programId": tokenProgram,
				"uiTokenAmount": map[string]any{"amount": v.String(), "decimals": a.Decimals}}
		}
		preTB := []any{tb(1, t.From, src)}
		if before.Sign() > 0 {
			preTB = append(preTB, tb(2, t.To, before))
		}
		meta["preTokenBalances"] = preTB
		meta["postTokenBalances"] = []any{tb(1, t.From, new(big.Int).Sub(src, amount)), tb(2, t.To, new(big.Int).Add(before, amount))}
	} else {
		post[0] = num(new(big.Int).Sub(new(big.Int).Sub(big12, fee), amount))
		pre = append(pre, num(before), json.Number("1"))
		post = append(post, num(new(big.Int).Add(before, amount)), json.Number("1"))
		meta["preTokenBalances"] = []any{}
		meta["postTokenBalances"] = []any{}
	}
	if t.Reference != "" {
		pre = append(pre, json.Number("0"))
		post = append(post, json.Number("0"))
	}
	meta["preBalances"], meta["postBalances"] = pre, post
	return map[string]any{"slot": b.Height, "blockTime": b.Time.Unix(), "version": 0, "meta": meta,
		"transaction": map[string]any{"signatures": []string{t.TxID}, "message": map[string]any{"accountKeys": accountKeys,
			"recentBlockhash": base58.Encode(mustHex(b.Parent)), "instructions": []any{}}}}
}

func mustHex(s string) []byte {
	b, _ := hex.DecodeString(s)
	if len(b) != 32 {
		b = make([]byte, 32)
	}
	return b
}

func (f *Fake) serveSolana(c *Chain, ep *Endpoint, body []byte) (int, any, []byte) {
	var req rpcReq
	if err := json.Unmarshal(body, &req); err != nil || req.JSONRPC != "2.0" {
		return http.StatusOK, rpcError(nil, -32700, "parse error"), nil
	}
	param := func(i int) json.RawMessage {
		if i < len(req.Params) {
			return req.Params[i]
		}
		return nil
	}
	var opts struct {
		Commitment string `json:"commitment"`
		Limit      int    `json:"limit"`
		Until      string `json:"until"`
		Before     string `json:"before"`
		Mint       string `json:"mint"`
	}
	commitment := func(i int) int64 {
		_ = json.Unmarshal(param(i), &opts)
		if opts.Commitment == "finalized" {
			return c.Finalized(ep)
		}
		return c.visibleHead(ep)
	}
	switch req.Method {
	case "getSlot", "getBlockHeight":
		return http.StatusOK, rpcResult(req.ID, commitment(0)), nil
	case "getBlock":
		var slot int64
		_ = json.Unmarshal(param(0), &slot)
		limit := commitment(1)
		if slot < 1 || slot > limit {
			return http.StatusOK, rpcResult(req.ID, nil), nil
		}
		b := c.Blocks[slot]
		return http.StatusOK, rpcResult(req.ID, map[string]any{"blockhash": base58.Encode(mustHex(b.Hash)),
			"previousBlockhash": base58.Encode(mustHex(b.Parent)), "parentSlot": slot - 1, "blockTime": b.Time.Unix(),
			"blockHeight": slot}), nil
	case "getTransaction":
		var sig string
		_ = json.Unmarshal(param(0), &sig)
		limit := commitment(1)
		t, b := c.Find(ep, sig)
		if t == nil || b == nil || b.Height > limit {
			return http.StatusOK, rpcResult(req.ID, nil), nil
		}
		return http.StatusOK, rpcResult(req.ID, f.solTx(c, ep, t, b)), nil
	case "getSignaturesForAddress":
		var addr string
		_ = json.Unmarshal(param(0), &addr)
		limit := commitment(1)
		if opts.Limit < 1 || opts.Limit > 1000 {
			opts.Limit = 1000
		}
		var all []map[string]any
		for i := len(c.Blocks) - 1; i >= 0; i-- {
			b := c.Blocks[i]
			if b.Height > limit {
				continue
			}
			for j := len(b.Txs) - 1; j >= 0; j-- {
				t := b.Txs[j]
				if ep.Hide[t.TxID] {
					continue
				}
				for _, k := range f.solKeys(t) {
					if k == addr {
						all = append(all, map[string]any{"signature": t.TxID, "slot": b.Height, "err": nil, "memo": nil,
							"blockTime": b.Time.Unix(), "confirmationStatus": "confirmed"})
						break
					}
				}
			}
		}
		start := 0
		if opts.Before != "" {
			for i, s := range all {
				if s["signature"] == opts.Before {
					start = i + 1
				}
			}
		}
		var out []any
		for _, s := range all[start:] {
			if opts.Until != "" && s["signature"] == opts.Until {
				break
			}
			out = append(out, s)
			if len(out) == opts.Limit {
				break
			}
		}
		if out == nil {
			out = []any{}
		}
		return http.StatusOK, rpcResult(req.ID, out), nil
	case "getTokenAccountsByOwner":
		var owner string
		_ = json.Unmarshal(param(0), &owner)
		_ = json.Unmarshal(param(1), &opts)
		mint := opts.Mint
		ata := TokenAccount(owner, mint)
		return http.StatusOK, rpcResult(req.ID, map[string]any{"context": map[string]any{"slot": c.visibleHead(ep)},
			"value": []any{map[string]any{"pubkey": ata, "account": map[string]any{"lamports": 2039280, "owner": tokenProgram,
				"data": map[string]any{"program": "spl-token", "parsed": map[string]any{"type": "account", "info": map[string]any{
					"mint": mint, "owner": owner, "tokenAmount": map[string]any{"amount": "0", "decimals": 6}}}}}}}}), nil
	}
	return http.StatusOK, rpcError(req.ID, -32601, "method not found"), nil
}
