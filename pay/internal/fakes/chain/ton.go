package chain

import (
	"encoding/base64"
	"encoding/hex"
	"math/big"
	"net/http"
	"sort"
	"strconv"
	"strings"

	"doxland/pay/internal/address"
	tonchain "doxland/pay/internal/chains/ton"
)

func JettonWallet(owner, master string) string {
	return "0:" + hex.EncodeToString(Hash("jw", owner, master))
}

func (f *Fake) tonMaster() string {
	a, _ := f.Reg.Pair("ton", "USDT")
	raw, _ := address.ParseTON(a.Canon)
	return raw
}

func b64hash(h string) string {
	b, _ := hex.DecodeString(h)
	return base64.StdEncoding.EncodeToString(b)
}

func upperRaw(raw string) string { return "0:" + strings.ToUpper(strings.TrimPrefix(raw, "0:")) }

func (f *Fake) tonBody(t *Transfer, ep *Endpoint) *tonchain.Cell {
	if !isToken(t) {
		if t.Memo == "" {
			return nil
		}
		return tonchain.TextCell(t.Memo)
	}
	b := (&tonchain.Builder{}).Uint(tonchain.OpInternalTransfer, 32).Uint(0, 64).Coins(ep.amount(t)).Address(t.From).Address(t.From).
		Coins(big.NewInt(1))
	if t.Memo == "" {
		b.Bit(false)
	} else {
		b.Bit(true).Ref(tonchain.TextCell(t.Memo))
	}
	return b.Cell()
}

func (f *Fake) tonAccount(t *Transfer) string {
	if isToken(t) {
		return JettonWallet(t.To, f.tonMaster())
	}
	return t.To
}

func (f *Fake) toncenterTx(c *Chain, ep *Endpoint, t *Transfer, b *Block) map[string]any {
	var mc any
	if b.Height <= c.Finalized(ep) {
		mc = b.Height
	}
	value := ep.amount(t).String()
	source := t.From
	if isToken(t) {
		value, source = "50000000", JettonWallet(t.From, f.tonMaster())
	}
	msg := map[string]any{"hash": b64hash(hex.EncodeToString(Hash("msg", t.TxID))), "source": upperRaw(source),
		"destination": upperRaw(f.tonAccount(t)), "value": value, "bounced": false, "bounce": isToken(t)}
	content := map[string]any{"hash": b64hash(hex.EncodeToString(Hash("body", t.TxID)))}
	if body := f.tonBody(t, ep); body != nil {
		content["body"] = base64.StdEncoding.EncodeToString(tonchain.Serialize(body))
		if !isToken(t) {
			content["decoded"] = map[string]any{"type": "text_comment", "comment": t.Memo}
		}
	}
	msg["message_content"] = content
	return map[string]any{"account": upperRaw(f.tonAccount(t)), "hash": b64hash(t.TxID), "lt": strconv.FormatUint(t.Lt, 10),
		"now": b.Time.Unix(), "mc_block_seqno": mc, "orig_status": "active", "end_status": "active",
		"description": map[string]any{"aborted": false, "compute_ph": map[string]any{"success": true}}, "in_msg": msg, "out_msgs": []any{}}
}

type tonEntry struct {
	t *Transfer
	b *Block
}

func (f *Fake) tonEntries(c *Chain, ep *Endpoint) []tonEntry {
	var out []tonEntry
	for _, b := range c.Blocks {
		if b.Height > c.visibleHead(ep) {
			break
		}
		for _, t := range b.Txs {
			if !ep.Hide[t.TxID] {
				out = append(out, tonEntry{t, b})
			}
		}
	}
	return out
}

func page(list []any, q map[string][]string) []any {
	limit, _ := strconv.Atoi(first(q["limit"]))
	if limit < 1 || limit > 1000 {
		limit = 10
	}
	if len(list) > limit {
		list = list[:limit]
	}
	if list == nil {
		return []any{}
	}
	return list
}

func first(v []string) string {
	if len(v) == 0 {
		return ""
	}
	return v[0]
}

func normRaw(s string) string {
	v, err := address.ParseTON(s)
	if err != nil {
		return ""
	}
	return v
}

func (f *Fake) serveToncenter(c *Chain, ep *Endpoint, r *http.Request, rest string) (int, any, []byte) {
	q := r.URL.Query()
	switch rest {
	case "/api/v3/masterchainInfo":
		head := c.Blocks[c.visibleHead(ep)]
		return http.StatusOK, map[string]any{"last": map[string]any{"workchain": -1, "shard": "8000000000000000", "seqno": head.Height,
			"root_hash": b64hash(head.Hash)}, "first": map[string]any{"workchain": -1, "seqno": 1}}, nil
	case "/api/v3/blocks":
		n, _ := strconv.ParseInt(q.Get("seqno"), 10, 64)
		if q.Get("workchain") != "-1" || n < 0 || n > c.visibleHead(ep) {
			return http.StatusOK, map[string]any{"blocks": []any{}}, nil
		}
		b := c.Blocks[n]
		return http.StatusOK, map[string]any{"blocks": []any{map[string]any{"workchain": -1, "shard": "8000000000000000",
			"seqno": b.Height, "root_hash": b64hash(b.Hash), "gen_utime": strconv.FormatInt(b.Time.Unix(), 10)}}}, nil
	case "/api/v3/transactions":
		var list []any
		entries := f.tonEntries(c, ep)
		if h := q.Get("hash"); h != "" {
			want, err := address.ParseTONHash(h)
			if err == nil {
				for _, e := range entries {
					if e.t.TxID == want {
						list = append(list, f.toncenterTx(c, ep, e.t, e.b))
					}
				}
			}
			return http.StatusOK, map[string]any{"transactions": page(list, q), "address_book": map[string]any{}}, nil
		}
		account := normRaw(q.Get("account"))
		startLt, _ := strconv.ParseUint(q.Get("start_lt"), 10, 64)
		if q.Get("sort") == "desc" {
			sort.SliceStable(entries, func(i, j int) bool { return entries[i].t.Lt > entries[j].t.Lt })
		}
		for _, e := range entries {
			if f.tonAccount(e.t) == account && e.t.Lt >= startLt {
				list = append(list, f.toncenterTx(c, ep, e.t, e.b))
			}
		}
		return http.StatusOK, map[string]any{"transactions": page(list, q), "address_book": map[string]any{}}, nil
	case "/api/v3/jetton/transfers":
		owner := normRaw(q.Get("owner_address"))
		master := normRaw(q.Get("jetton_master"))
		startLt, _ := strconv.ParseUint(q.Get("start_lt"), 10, 64)
		entries := f.tonEntries(c, ep)
		if q.Get("sort") == "desc" {
			sort.SliceStable(entries, func(i, j int) bool { return entries[i].t.Lt > entries[j].t.Lt })
		}
		var list []any
		for _, e := range entries {
			if !isToken(e.t) || e.t.To != owner || master != f.tonMaster() || e.t.Lt < startLt {
				continue
			}
			var payload any
			if body := f.tonBody(e.t, ep); body != nil && e.t.Memo != "" {
				payload = base64.StdEncoding.EncodeToString(tonchain.Serialize(tonchain.TextCell(e.t.Memo)))
			}
			list = append(list, map[string]any{"query_id": "0", "source": upperRaw(e.t.From), "destination": upperRaw(e.t.To),
				"amount": ep.amount(e.t).String(), "source_wallet": upperRaw(JettonWallet(e.t.From, master)),
				"jetton_master": upperRaw(master), "transaction_hash": b64hash(e.t.TxID), "transaction_lt": strconv.FormatUint(e.t.Lt, 10),
				"transaction_now": e.b.Time.Unix(), "transaction_aborted": false, "response_destination": upperRaw(e.t.From),
				"custom_payload": nil, "forward_ton_amount": "1", "forward_payload": payload})
		}
		return http.StatusOK, map[string]any{"jetton_transfers": page(list, q), "address_book": map[string]any{}}, nil
	case "/api/v3/jetton/wallets":
		owner := normRaw(q.Get("owner_address"))
		master := normRaw(q.Get("jetton_address"))
		if owner == "" || master != f.tonMaster() {
			return http.StatusOK, map[string]any{"jetton_wallets": []any{}}, nil
		}
		return http.StatusOK, map[string]any{"jetton_wallets": []any{map[string]any{"address": upperRaw(JettonWallet(owner, master)),
			"balance": "0", "owner": upperRaw(owner), "jetton": upperRaw(master), "last_transaction_lt": "0"}}}, nil
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}, nil
}

func (f *Fake) serveTonapi(c *Chain, ep *Endpoint, r *http.Request, rest string) (int, any, []byte) {
	switch {
	case rest == "/v2/blockchain/masterchain-head":
		head := c.Blocks[c.visibleHead(ep)]
		return http.StatusOK, map[string]any{"seqno": head.Height, "root_hash": head.Hash, "workchain_id": -1,
			"shard": "8000000000000000"}, nil
	case strings.HasPrefix(rest, "/v2/blockchain/blocks/"):
		id := strings.TrimPrefix(rest, "/v2/blockchain/blocks/")
		parts := strings.Split(strings.Trim(id, "()"), ",")
		if len(parts) != 3 || parts[0] != "-1" {
			return http.StatusNotFound, map[string]any{"error": "not found"}, nil
		}
		n, err := strconv.ParseInt(parts[2], 10, 64)
		if err != nil || n < 0 || n > c.visibleHead(ep) {
			return http.StatusNotFound, map[string]any{"error": "not found"}, nil
		}
		return http.StatusOK, map[string]any{"seqno": n, "root_hash": c.Blocks[n].Hash, "workchain_id": -1}, nil
	case strings.HasPrefix(rest, "/v2/blockchain/transactions/"):
		h := strings.TrimPrefix(rest, "/v2/blockchain/transactions/")
		for _, e := range f.tonEntries(c, ep) {
			if e.t.TxID != h {
				continue
			}
			t := e.t
			msg := map[string]any{"msg_type": "int_msg", "bounce": isToken(t), "bounced": false,
				"source": map[string]any{"address": t.From}, "destination": map[string]any{"address": f.tonAccount(t)}}
			if isToken(t) {
				msg["value"] = 50000000
				msg["decoded_op_name"] = "jetton_internal_transfer"
				body := map[string]any{"query_id": 0, "amount": ep.amount(t).String(), "from": t.From, "response_address": t.From,
					"forward_ton_amount": 1}
				if t.Memo != "" {
					body["forward_payload"] = map[string]any{"is_right": true, "value": map[string]any{"sum_type": "TextComment",
						"op_code": 0, "value": map[string]any{"text": t.Memo}}}
				}
				msg["decoded_body"] = body
			} else {
				msg["value"] = json64(ep.amount(t))
				if t.Memo != "" {
					msg["decoded_op_name"] = "text_comment"
					msg["decoded_body"] = map[string]any{"text": t.Memo}
				}
			}
			return http.StatusOK, map[string]any{"hash": t.TxID, "lt": t.Lt, "account": map[string]any{"address": f.tonAccount(t),
				"is_scam": false, "is_wallet": !isToken(t)}, "success": true, "aborted": false, "utime": e.b.Time.Unix(),
				"in_msg": msg, "block": "(0,8000000000000000," + strconv.FormatInt(e.b.Height, 10) + ")"}, nil
		}
		return http.StatusNotFound, map[string]any{"error": "entity not found"}, nil
	case strings.HasPrefix(rest, "/v2/accounts/"):
		parts := strings.Split(strings.TrimPrefix(rest, "/v2/accounts/"), "/")
		if len(parts) == 3 && parts[1] == "jettons" {
			owner, master := normRaw(parts[0]), normRaw(parts[2])
			if owner == "" || master != f.tonMaster() {
				return http.StatusNotFound, map[string]any{"error": "not found"}, nil
			}
			return http.StatusOK, map[string]any{"balance": "0", "wallet_address": map[string]any{"address": JettonWallet(owner, master),
				"is_scam": false, "is_wallet": false}, "jetton": map[string]any{"address": master, "symbol": "USD₮", "decimals": 6}}, nil
		}
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}, nil
}

func json64(v *big.Int) any {
	if v.IsInt64() && v.Int64() <= 1<<53 {
		return v.Int64()
	}
	return v.String()
}
