package chain

import (
	"encoding/hex"
	"encoding/json"
	"math/big"
	"net/http"
	"strconv"
	"strings"

	"doxland/pay/internal/address"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
)

const transferTopic = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"

func defaultSender(f registry.Family, seq int) string {
	h := Hash("sender", strconv.Itoa(seq))
	switch f {
	case registry.EVM:
		return address.EVMFromBytes(h[:20])
	case registry.Tron:
		v, _ := address.TronFromHex("41" + hex.EncodeToString(h[:20]))
		return v
	case registry.Solana:
		return base58Key(h)
	case registry.TON:
		return "0:" + hex.EncodeToString(h)
	}
	return ""
}

func hexQ(v int64) string { return "0x" + strconv.FormatInt(v, 16) }

func hexBig(v *big.Int) string { return "0x" + v.Text(16) }

type rpcReq struct {
	JSONRPC string            `json:"jsonrpc"`
	ID      json.RawMessage   `json:"id"`
	Method  string            `json:"method"`
	Params  []json.RawMessage `json:"params"`
}

func rpcResult(id json.RawMessage, result any) map[string]any {
	return map[string]any{"jsonrpc": "2.0", "id": id, "result": result}
}

func rpcError(id json.RawMessage, code int, msg string) map[string]any {
	return map[string]any{"jsonrpc": "2.0", "id": id, "error": map[string]any{"code": code, "message": msg}}
}

func isToken(t *Transfer) bool { return t.Asset == "USDT" || t.Asset == "USDC" }

func (f *Fake) contract(t *Transfer) string {
	a, _ := f.Reg.Pair(t.Network, t.Asset)
	return a.Canon
}

func lower(s string) string { return strings.ToLower(s) }

func (f *Fake) evmTx(c *Chain, ep *Endpoint, t *Transfer, b *Block) map[string]any {
	to := lower(t.To)
	value := ep.amount(t)
	if isToken(t) {
		to, value = lower(f.contract(t)), big.NewInt(0)
	} else if t.Internal {
		to, value = "0x"+hex.EncodeToString(Hash("router", t.TxID)[:20]), ep.amount(t)
	}
	return map[string]any{"hash": t.TxID, "from": lower(t.From), "to": to, "value": hexBig(value), "blockNumber": hexQ(b.Height),
		"blockHash": "0x" + b.Hash, "transactionIndex": "0x0", "input": "0x", "nonce": "0x0", "gas": "0x5208"}
}

func (f *Fake) evmLog(ep *Endpoint, t *Transfer, b *Block) map[string]any {
	pad := func(a string) string { return "0x000000000000000000000000" + strings.TrimPrefix(lower(a), "0x") }
	data := ep.amount(t).FillBytes(make([]byte, 32))
	return map[string]any{"address": lower(f.contract(t)), "topics": []string{transferTopic, pad(t.From), pad(t.To)},
		"data": "0x" + hex.EncodeToString(data), "blockNumber": hexQ(b.Height), "blockHash": "0x" + b.Hash,
		"transactionHash": t.TxID, "transactionIndex": "0x0", "logIndex": "0x0", "removed": false}
}

func (f *Fake) evmBlockJSON(c *Chain, ep *Endpoint, b *Block, full bool) map[string]any {
	txs := []any{}
	for _, t := range b.Txs {
		if ep.Hide[t.TxID] {
			continue
		}
		if full {
			txs = append(txs, f.evmTx(c, ep, t, b))
		} else {
			txs = append(txs, t.TxID)
		}
	}
	return map[string]any{"number": hexQ(b.Height), "hash": "0x" + b.Hash, "parentHash": "0x" + b.Parent,
		"timestamp": hexQ(b.Time.Unix()), "transactions": txs}
}

func (c *Chain) blockByTag(ep *Endpoint, raw json.RawMessage) (*Block, bool) {
	var tag string
	if err := json.Unmarshal(raw, &tag); err != nil {
		return nil, false
	}
	head := c.visibleHead(ep)
	var n int64
	switch tag {
	case "latest", "pending":
		n = head
	case "safe", "finalized":
		n = c.Finalized(ep)
	case "earliest":
		n = 0
	default:
		v, err := money.ParseHexInt64(tag)
		if err != nil {
			return nil, false
		}
		n = v
	}
	if n < 0 || n > head {
		return nil, true
	}
	return c.Blocks[n], true
}

func (c *Chain) balance(ep *Endpoint, addr string, height int64) *big.Int {
	total := new(big.Int)
	for _, b := range c.Blocks {
		if b.Height > height {
			break
		}
		for _, t := range b.Txs {
			if isToken(t) || ep.Hide[t.TxID] {
				continue
			}
			if lower(t.To) == lower(addr) {
				total.Add(total, ep.amount(t))
			}
			if lower(t.From) == lower(addr) {
				total.Sub(total, ep.amount(t))
			}
		}
	}
	return total
}

func (c *Chain) nonce(addr string, height int64) int64 {
	n := int64(0)
	for _, b := range c.Blocks {
		if b.Height > height {
			break
		}
		for _, t := range b.Txs {
			if lower(t.From) == lower(addr) {
				n++
			}
		}
	}
	return n
}

func (f *Fake) serveEVM(c *Chain, ep *Endpoint, body []byte) (int, any, []byte) {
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
	str := func(i int) string {
		var s string
		_ = json.Unmarshal(param(i), &s)
		return s
	}
	switch req.Method {
	case "eth_chainId":
		return http.StatusOK, rpcResult(req.ID, hexQ(c.Network.ChainID)), nil
	case "eth_blockNumber":
		return http.StatusOK, rpcResult(req.ID, hexQ(c.visibleHead(ep))), nil
	case "eth_getBlockByNumber":
		b, ok := c.blockByTag(ep, param(0))
		if !ok {
			return http.StatusOK, rpcError(req.ID, -32602, "invalid params"), nil
		}
		if b == nil {
			return http.StatusOK, rpcResult(req.ID, nil), nil
		}
		var full bool
		_ = json.Unmarshal(param(1), &full)
		return http.StatusOK, rpcResult(req.ID, f.evmBlockJSON(c, ep, b, full)), nil
	case "eth_getBalance", "eth_getTransactionCount":
		b, ok := c.blockByTag(ep, param(1))
		if !ok || b == nil {
			return http.StatusOK, rpcError(req.ID, -32000, "header not found"), nil
		}
		if c.visibleHead(ep)-b.Height > 128 {
			return http.StatusOK, rpcError(req.ID, -32000, "missing trie node"), nil
		}
		if req.Method == "eth_getBalance" {
			return http.StatusOK, rpcResult(req.ID, hexBig(c.balance(ep, str(0), b.Height))), nil
		}
		return http.StatusOK, rpcResult(req.ID, hexQ(c.nonce(str(0), b.Height))), nil
	case "eth_getTransactionByHash":
		t, b := c.Find(ep, str(0))
		if t == nil || b == nil {
			return http.StatusOK, rpcResult(req.ID, nil), nil
		}
		return http.StatusOK, rpcResult(req.ID, f.evmTx(c, ep, t, b)), nil
	case "eth_getTransactionReceipt":
		t, b := c.Find(ep, str(0))
		if t == nil || b == nil {
			return http.StatusOK, rpcResult(req.ID, nil), nil
		}
		logs := []any{}
		if isToken(t) {
			logs = append(logs, f.evmLog(ep, t, b))
		}
		return http.StatusOK, rpcResult(req.ID, map[string]any{"transactionHash": t.TxID, "blockNumber": hexQ(b.Height),
			"blockHash": "0x" + b.Hash, "status": "0x1", "logs": logs, "from": lower(t.From)}), nil
	case "eth_getLogs":
		var filter struct {
			FromBlock string            `json:"fromBlock"`
			ToBlock   string            `json:"toBlock"`
			Address   json.RawMessage   `json:"address"`
			Topics    []json.RawMessage `json:"topics"`
		}
		if err := json.Unmarshal(param(0), &filter); err != nil {
			return http.StatusOK, rpcError(req.ID, -32602, "invalid params"), nil
		}
		from, err1 := money.ParseHexInt64(filter.FromBlock)
		to, err2 := money.ParseHexInt64(filter.ToBlock)
		if err1 != nil || err2 != nil || to < from || to-from > 10000 {
			return http.StatusOK, rpcError(req.ID, -32602, "invalid block range"), nil
		}
		addrs := stringSet(filter.Address)
		var targets map[string]bool
		if len(filter.Topics) > 2 {
			targets = stringSet(filter.Topics[2])
		}
		logs := []any{}
		for _, b := range c.Blocks {
			if b.Height < from || b.Height > to || b.Height > c.visibleHead(ep) {
				continue
			}
			for _, t := range b.Txs {
				if !isToken(t) || ep.Hide[t.TxID] {
					continue
				}
				l := f.evmLog(ep, t, b)
				topics := l["topics"].([]string)
				if len(addrs) > 0 && !addrs[l["address"].(string)] {
					continue
				}
				if targets != nil && !targets[topics[2]] {
					continue
				}
				logs = append(logs, l)
			}
		}
		return http.StatusOK, rpcResult(req.ID, logs), nil
	}
	return http.StatusOK, rpcError(req.ID, -32601, "method not found"), nil
}

func stringSet(raw json.RawMessage) map[string]bool {
	out := map[string]bool{}
	var one string
	if json.Unmarshal(raw, &one) == nil {
		out[lower(one)] = true
		return out
	}
	var many []string
	if json.Unmarshal(raw, &many) == nil {
		for _, s := range many {
			out[lower(s)] = true
		}
	}
	return out
}
