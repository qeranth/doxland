package chain

import (
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"strconv"
	"strings"

	"doxland/pay/internal/address"
)

func tronHex(a string) string {
	h, err := address.TronHex(a)
	if err != nil {
		return ""
	}
	return h
}

func (f *Fake) tronBlockJSON(b *Block) map[string]any {
	return map[string]any{"blockID": b.Hash, "block_header": map[string]any{"raw_data": map[string]any{"number": b.Height,
		"timestamp": b.Time.UnixMilli()}}}
}

func (f *Fake) tronRaw(t *Transfer, ep *Endpoint) map[string]any {
	if isToken(t) {
		return map[string]any{"contract": []any{map[string]any{"type": "TriggerSmartContract", "parameter": map[string]any{
			"value": map[string]any{"owner_address": tronHex(t.From), "contract_address": tronHex(f.contract(t))}}}}}
	}
	return map[string]any{"contract": []any{map[string]any{"type": "TransferContract", "parameter": map[string]any{
		"value": map[string]any{"amount": json.Number(ep.amount(t).String()), "owner_address": tronHex(t.From), "to_address": tronHex(t.To)}}}}}
}

func (f *Fake) tronInfo(t *Transfer, b *Block, ep *Endpoint) map[string]any {
	info := map[string]any{"id": t.TxID, "blockNumber": b.Height, "blockTimeStamp": b.Time.UnixMilli(), "fee": 1000}
	if isToken(t) {
		contractHex := tronHex(f.contract(t))
		pad := func(a string) string { return "000000000000000000000000" + tronHex(a)[2:] }
		info["receipt"] = map[string]any{"result": "SUCCESS", "energy_usage_total": 14650}
		info["log"] = []any{map[string]any{"address": contractHex[2:], "topics": []string{strings.TrimPrefix(transferTopic, "0x"),
			pad(t.From), pad(t.To)}, "data": hex.EncodeToString(ep.amount(t).FillBytes(make([]byte, 32)))}}
		info["contract_address"] = contractHex
	} else {
		info["receipt"] = map[string]any{"net_usage": 268}
	}
	return info
}

func (f *Fake) serveTron(c *Chain, ep *Endpoint, r *http.Request, rest string, body []byte) (int, any, []byte) {
	var req struct {
		Value string `json:"value"`
		Num   int64  `json:"num"`
	}
	if len(body) > 0 {
		if err := json.Unmarshal(body, &req); err != nil {
			return http.StatusBadRequest, map[string]any{"Error": "bad json"}, nil
		}
	}
	solid := strings.HasPrefix(rest, "/walletsolidity/")
	limit := c.visibleHead(ep)
	if solid {
		limit = c.Finalized(ep)
	}
	switch {
	case strings.HasSuffix(rest, "/getnowblock"):
		return http.StatusOK, f.tronBlockJSON(c.Blocks[limit]), nil
	case strings.HasSuffix(rest, "/getblockbynum"):
		if req.Num < 0 || req.Num > limit {
			return http.StatusOK, map[string]any{}, nil
		}
		return http.StatusOK, f.tronBlockJSON(c.Blocks[req.Num]), nil
	case strings.HasSuffix(rest, "/gettransactioninfobyid"), strings.HasSuffix(rest, "/gettransactionbyid"):
		t, b := c.Find(ep, req.Value)
		if t == nil || b == nil || b.Height > limit {
			return http.StatusOK, map[string]any{}, nil
		}
		if strings.HasSuffix(rest, "/gettransactioninfobyid") {
			return http.StatusOK, f.tronInfo(t, b, ep), nil
		}
		return http.StatusOK, map[string]any{"txID": t.TxID, "raw_data": f.tronRaw(t, ep), "ret": []any{map[string]any{"contractRet": "SUCCESS"}}}, nil
	case strings.HasPrefix(rest, "/v1/accounts/"):
		return f.tronGrid(c, ep, r, strings.TrimPrefix(rest, "/v1/accounts/"))
	}
	return http.StatusNotFound, map[string]any{"Error": "not found"}, nil
}

func (f *Fake) tronGrid(c *Chain, ep *Endpoint, r *http.Request, rest string) (int, any, []byte) {
	parts := strings.Split(rest, "/")
	if len(parts) < 2 || parts[1] != "transactions" {
		return http.StatusNotFound, map[string]any{"success": false}, nil
	}
	addr := parts[0]
	trc20 := len(parts) == 3 && parts[2] == "trc20"
	q := r.URL.Query()
	minTS, _ := strconv.ParseInt(q.Get("min_timestamp"), 10, 64)
	limit, _ := strconv.Atoi(q.Get("limit"))
	if limit < 1 || limit > 200 {
		limit = 20
	}
	offset := 0
	if fp := q.Get("fingerprint"); fp != "" {
		raw, err := base64.RawURLEncoding.DecodeString(fp)
		if err != nil {
			return http.StatusBadRequest, map[string]any{"success": false}, nil
		}
		offset, _ = strconv.Atoi(string(raw))
	}
	var items []any
	for _, b := range c.Blocks {
		if b.Height > c.visibleHead(ep) || b.Time.UnixMilli() < minTS {
			continue
		}
		for _, t := range b.Txs {
			if ep.Hide[t.TxID] || t.To != addr || isToken(t) != trc20 {
				continue
			}
			if trc20 {
				a, _ := f.Reg.Pair(t.Network, t.Asset)
				if ca := q.Get("contract_address"); ca != "" && ca != a.Canon {
					continue
				}
				items = append(items, map[string]any{"transaction_id": t.TxID, "token_info": map[string]any{"symbol": t.Asset,
					"address": a.Canon, "decimals": a.Decimals, "name": "Tether USD"}, "block_timestamp": b.Time.UnixMilli(),
					"from": t.From, "to": t.To, "type": "Transfer", "value": ep.amount(t).String()})
				continue
			}
			items = append(items, map[string]any{"txID": t.TxID, "blockNumber": b.Height, "block_timestamp": b.Time.UnixMilli(),
				"raw_data": f.tronRaw(t, ep), "ret": []any{map[string]any{"contractRet": "SUCCESS"}}})
		}
	}
	if offset > len(items) {
		offset = len(items)
	}
	page := items[offset:]
	meta := map[string]any{"at": f.Now().UnixMilli(), "page_size": min(len(page), limit)}
	if len(page) > limit {
		page = page[:limit]
		meta["fingerprint"] = base64.RawURLEncoding.EncodeToString([]byte(strconv.Itoa(offset + limit)))
	}
	if page == nil {
		page = []any{}
	}
	return http.StatusOK, map[string]any{"data": page, "success": true, "meta": meta}, nil
}
