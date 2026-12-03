package tron

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"net/url"
	"strconv"
	"strings"
	"time"

	"doxland/pay/internal/address"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	transferTopic = "ddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"
	pageLimit     = 200
	maxPages      = 5
)

type Chain struct {
	nw    registry.Network
	reg   *registry.Registry
	lists [2]*upstream.List
}

func New(nw registry.Network, reg *registry.Registry, lists [2]*upstream.List) *Chain {
	return &Chain{nw: nw, reg: reg, lists: lists}
}

func (c *Chain) Network() string          { return c.nw.Code }
func (c *Chain) Lists() [2]*upstream.List { return c.lists }

type nowBlock struct {
	BlockID     string `json:"blockID"`
	BlockHeader struct {
		RawData struct {
			Number    json.Number `json:"number"`
			Timestamp json.Number `json:"timestamp"`
		} `json:"raw_data"`
	} `json:"block_header"`
}

func (c *Chain) post(ctx context.Context, list int, path string, body any, out any) error {
	data, err := json.Marshal(body)
	if err != nil {
		return err
	}
	return c.lists[list].PostJSON(ctx, path, data, out)
}

func (c *Chain) nowBlock(ctx context.Context, list int, path string) (int64, string, time.Time, error) {
	var b nowBlock
	if err := c.post(ctx, list, path, map[string]any{}, &b); err != nil {
		return 0, "", time.Time{}, err
	}
	n, err1 := b.BlockHeader.RawData.Number.Int64()
	ts, err2 := b.BlockHeader.RawData.Timestamp.Int64()
	if err1 != nil || err2 != nil || n < 0 || !isHex64(b.BlockID) {
		return 0, "", time.Time{}, upstream.Malformed()
	}
	return n, strings.ToLower(b.BlockID), time.UnixMilli(ts).UTC(), nil
}

func isHex64(s string) bool {
	if len(s) != 64 {
		return false
	}
	for _, ch := range s {
		if !(ch >= '0' && ch <= '9' || ch >= 'a' && ch <= 'f' || ch >= 'A' && ch <= 'F') {
			return false
		}
	}
	return true
}

func (c *Chain) Head(ctx context.Context, list int) (chains.Head, error) {
	h, hash, _, err := c.nowBlock(ctx, list, "/wallet/getnowblock")
	if err != nil {
		return chains.Head{}, err
	}
	f, _, _, err := c.nowBlock(ctx, list, "/walletsolidity/getnowblock")
	if err != nil {
		return chains.Head{}, err
	}
	if f > h {
		return chains.Head{}, upstream.Malformed()
	}
	return chains.Head{Height: h, Finalized: f, Hash: hash}, nil
}

func (c *Chain) block(ctx context.Context, list int, n int64, solid bool) (string, time.Time, error) {
	path := "/wallet/getblockbynum"
	if solid {
		path = "/walletsolidity/getblockbynum"
	}
	var b nowBlock
	if err := c.post(ctx, list, path, map[string]any{"num": n}, &b); err != nil {
		return "", time.Time{}, err
	}
	if b.BlockID == "" {
		return "", time.Time{}, chains.ErrNotFound
	}
	num, err1 := b.BlockHeader.RawData.Number.Int64()
	ts, err2 := b.BlockHeader.RawData.Timestamp.Int64()
	if err1 != nil || err2 != nil || num != n || !isHex64(b.BlockID) {
		return "", time.Time{}, upstream.Malformed()
	}
	return strings.ToLower(b.BlockID), time.UnixMilli(ts).UTC(), nil
}

func (c *Chain) BlockHash(ctx context.Context, list int, height int64) (string, error) {
	h, _, err := c.block(ctx, list, height, false)
	return h, err
}

type txInfo struct {
	ID             string      `json:"id"`
	BlockNumber    json.Number `json:"blockNumber"`
	BlockTimeStamp json.Number `json:"blockTimeStamp"`
	Receipt        struct {
		Result string `json:"result"`
	} `json:"receipt"`
	Log []struct {
		Address string   `json:"address"`
		Topics  []string `json:"topics"`
		Data    string   `json:"data"`
	} `json:"log"`
}

func (c *Chain) info(ctx context.Context, list int, txid string) (*txInfo, bool, error) {
	for _, solid := range []bool{true, false} {
		path := "/wallet/gettransactioninfobyid"
		if solid {
			path = "/walletsolidity/gettransactioninfobyid"
		}
		var ti txInfo
		if err := c.post(ctx, list, path, map[string]any{"value": txid}, &ti); err != nil {
			return nil, false, err
		}
		if ti.ID == "" {
			continue
		}
		if !strings.EqualFold(ti.ID, txid) {
			return nil, false, upstream.Malformed()
		}
		return &ti, solid, nil
	}
	return nil, false, chains.ErrNotFound
}

type rawTx struct {
	TxID    string `json:"txID"`
	RawData struct {
		Contract []struct {
			Type      string `json:"type"`
			Parameter struct {
				Value struct {
					Amount       json.Number `json:"amount"`
					OwnerAddress string      `json:"owner_address"`
					ToAddress    string      `json:"to_address"`
				} `json:"value"`
			} `json:"parameter"`
		} `json:"contract"`
	} `json:"raw_data"`
	Ret []struct {
		ContractRet string `json:"contractRet"`
	} `json:"ret"`
	BlockNumber    json.Number `json:"blockNumber"`
	BlockTimestamp json.Number `json:"block_timestamp"`
}

func (c *Chain) trxObservation(t rawTx, w chains.Watch) (chains.Observation, bool, error) {
	if len(t.RawData.Contract) != 1 || t.RawData.Contract[0].Type != "TransferContract" {
		return chains.Observation{}, false, nil
	}
	if len(t.Ret) < 1 || t.Ret[0].ContractRet != "SUCCESS" {
		return chains.Observation{}, false, nil
	}
	v := t.RawData.Contract[0].Parameter.Value
	to, err := address.TronFromHex(strings.ToLower(v.ToAddress))
	if err != nil {
		return chains.Observation{}, false, upstream.Malformed()
	}
	if !contains(w.Addresses, to) {
		return chains.Observation{}, false, nil
	}
	amount, err := money.ParseJSONInteger(json.RawMessage(v.Amount))
	if err != nil {
		return chains.Observation{}, false, upstream.Malformed()
	}
	if amount.Sign() == 0 {
		return chains.Observation{}, false, nil
	}
	return chains.Observation{Asset: "TRX", Position: "tx:0", To: to, Amount: amount}, true, nil
}

func contains(list []string, v string) bool {
	for _, x := range list {
		if x == v {
			return true
		}
	}
	return false
}

func (c *Chain) trc20Observations(ti *txInfo, w chains.Watch) ([]chains.Observation, *big.Int, error) {
	var out []chains.Observation
	total := new(big.Int)
	if ti.Receipt.Result != "SUCCESS" {
		return nil, total, nil
	}
	for i, l := range ti.Log {
		if len(l.Topics) != 3 || strings.ToLower(l.Topics[0]) != transferTopic {
			continue
		}
		contract, err := address.TronFromHex("41" + strings.ToLower(l.Address))
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		asset, ok := c.reg.TokenByContract(c.nw.Code, contract)
		if !ok {
			continue
		}
		topic := strings.ToLower(l.Topics[2])
		if len(topic) != 64 || !strings.HasPrefix(topic, "000000000000000000000000") {
			return nil, nil, upstream.Malformed()
		}
		to, err := address.TronFromHex("41" + topic[24:])
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		if !contains(w.Addresses, to) {
			continue
		}
		amount, err := money.ParseUint256Word(l.Data)
		if err != nil {
			return nil, nil, upstream.Malformed()
		}
		if amount.Sign() == 0 {
			continue
		}
		total.Add(total, amount)
		out = append(out, chains.Observation{Asset: asset.Code, Position: "ev:" + strconv.Itoa(i), To: to, Amount: amount})
	}
	return out, total, nil
}

func (c *Chain) place(ctx context.Context, list int, obs []chains.Observation, ti *txInfo, solid bool, head chains.Head) ([]chains.Observation, error) {
	n, err := ti.BlockNumber.Int64()
	if err != nil || n <= 0 {
		return nil, upstream.Malformed()
	}
	hash, at, err := c.block(ctx, list, n, false)
	if err != nil {
		return nil, err
	}
	for i := range obs {
		height := n
		obs[i].Height, obs[i].BlockHash, obs[i].BlockTime = &height, chains.Ptr(hash), chains.Ptr(at)
		obs[i].Final = solid
		obs[i].Confirmations = int(max(head.Height-n+1, 0))
	}
	return obs, nil
}

type page struct {
	Data    []json.RawMessage `json:"data"`
	Success bool              `json:"success"`
	Meta    struct {
		Fingerprint string `json:"fingerprint"`
	} `json:"meta"`
}

type trc20Item struct {
	TransactionID  string      `json:"transaction_id"`
	BlockTimestamp json.Number `json:"block_timestamp"`
	To             string      `json:"to"`
	Value          string      `json:"value"`
	TokenInfo      struct {
		Address string `json:"address"`
	} `json:"token_info"`
}

func (c *Chain) Scan(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	var out []chains.Found
	_, _, nowTime, err := c.nowBlock(ctx, chains.A, "/wallet/getnowblock")
	if err != nil {
		return nil, err
	}
	for _, addr := range w.Addresses {
		for _, kind := range []string{"trc20", "trx"} {
			found, err := c.scanStream(ctx, w, cur, head, addr, kind, nowTime)
			out = append(out, found...)
			if err != nil {
				return out, err
			}
		}
	}
	return out, nil
}

func (c *Chain) scanStream(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head, addr, kind string,
	now time.Time) ([]chains.Found, error) {
	name := chains.StreamKey(kind, addr)
	pos, _, ok, err := cur.Get(ctx, name)
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, cur.Set(ctx, name, strconv.FormatInt(now.UnixMilli(), 10), nil)
	}
	minTS, err := strconv.ParseInt(pos, 10, 64)
	if err != nil {
		return nil, err
	}
	var usdt registry.Asset
	for _, a := range w.Assets {
		if !a.Native && a.Canon != "" {
			usdt = a
		}
	}
	if kind == "trc20" && usdt.Canon == "" {
		return nil, nil
	}
	path := "/v1/accounts/" + addr + "/transactions"
	q := url.Values{"only_to": {"true"}, "min_timestamp": {strconv.FormatInt(minTS, 10)},
		"order_by": {"block_timestamp,asc"}, "limit": {strconv.Itoa(pageLimit)}}
	if kind == "trc20" {
		path += "/trc20"
		q.Set("contract_address", usdt.Canon)
	}
	var out []chains.Found
	maxTS := minTS
	seen := map[string]bool{}
	for p := 0; p < maxPages; p++ {
		var pg page
		if err := c.lists[chains.A].GetJSON(ctx, path, q, &pg); err != nil {
			return out, err
		}
		if !pg.Success {
			return out, upstream.Malformed()
		}
		for _, raw := range pg.Data {
			txid, ts, err := c.itemKey(raw, kind, addr, usdt)
			if err != nil {
				return out, err
			}
			if ts > maxTS {
				maxTS = ts
			}
			if txid == "" || seen[txid] {
				continue
			}
			seen[txid] = true
			obs, err := c.Fetch(ctx, chains.A, chains.Ref{TxID: txid, Position: map[string]string{"trc20": "ev:", "trx": "tx:0"}[kind]}, w, head)
			if err == chains.ErrNotFound {
				continue
			}
			if err != nil {
				return out, err
			}
			for _, o := range obs {
				if (kind == "trx") == (o.Asset == "TRX") {
					out = append(out, chains.Found{TxID: txid, Obs: o})
				}
			}
		}
		if pg.Meta.Fingerprint == "" || len(pg.Data) < pageLimit {
			break
		}
		q.Set("fingerprint", pg.Meta.Fingerprint)
	}
	return out, cur.Set(ctx, name, strconv.FormatInt(maxTS, 10), nil)
}

func (c *Chain) itemKey(raw json.RawMessage, kind, addr string, usdt registry.Asset) (string, int64, error) {
	if kind == "trc20" {
		var it trc20Item
		if err := upstream.DecodeStrict(raw, &it); err != nil {
			return "", 0, err
		}
		ts, err := it.BlockTimestamp.Int64()
		if err != nil || !isHex64(it.TransactionID) {
			return "", 0, upstream.Malformed()
		}
		if it.To != addr || it.TokenInfo.Address != usdt.Canon {
			return "", ts, nil
		}
		return strings.ToLower(it.TransactionID), ts, nil
	}
	var t rawTx
	if err := upstream.DecodeStrict(raw, &t); err != nil {
		return "", 0, err
	}
	ts, err := t.BlockTimestamp.Int64()
	if err != nil || !isHex64(t.TxID) {
		return "", 0, upstream.Malformed()
	}
	return strings.ToLower(t.TxID), ts, nil
}

func (c *Chain) Fetch(ctx context.Context, list int, ref chains.Ref, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	ti, solid, err := c.info(ctx, list, ref.TxID)
	if err != nil {
		return nil, err
	}
	if strings.HasPrefix(ref.Position, "ev:") {
		obs, _, err := c.trc20Observations(ti, w)
		if err != nil || len(obs) == 0 {
			return nil, err
		}
		return c.place(ctx, list, obs, ti, solid, head)
	}
	var t rawTx
	path := "/wallet/gettransactionbyid"
	if solid {
		path = "/walletsolidity/gettransactionbyid"
	}
	if err := c.post(ctx, list, path, map[string]any{"value": ref.TxID}, &t); err != nil {
		return nil, err
	}
	if t.TxID == "" {
		return nil, chains.ErrNotFound
	}
	if !strings.EqualFold(t.TxID, ref.TxID) {
		return nil, upstream.Malformed()
	}
	o, ok, err := c.trxObservation(t, w)
	if err != nil || !ok {
		return nil, err
	}
	return c.place(ctx, list, []chains.Observation{o}, ti, solid, head)
}

func (c *Chain) Rewind(ctx context.Context, w chains.Watch, cur chains.Cursors, from int64) error {
	if from < 1 {
		return errors.New("tron: rewind below genesis")
	}
	_, at, err := c.block(ctx, chains.A, from, false)
	if err != nil {
		return fmt.Errorf("tron: rewind: read the block: %w", err)
	}
	for _, addr := range w.Addresses {
		for _, kind := range []string{"trc20", "trx"} {
			if err := cur.Set(ctx, chains.StreamKey(kind, addr), strconv.FormatInt(at.UnixMilli(), 10), nil); err != nil {
				return fmt.Errorf("tron: rewind an address cursor: %w", err)
			}
		}
	}
	return nil
}
