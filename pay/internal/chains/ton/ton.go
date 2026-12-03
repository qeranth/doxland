package ton

import (
	"context"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math/big"
	"net/url"
	"strconv"
	"sync"
	"time"

	"doxland/pay/internal/address"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	pageLimit     = 100
	walletRefresh = time.Hour
)

var ErrJettonWalletDisagree = chains.ErrDegraded

type Chain struct {
	nw      registry.Network
	reg     *registry.Registry
	lists   [2]*upstream.List
	now     func() time.Time
	mu      sync.Mutex
	wallets map[string]string
}

func New(nw registry.Network, reg *registry.Registry, lists [2]*upstream.List, now func() time.Time) *Chain {
	return &Chain{nw: nw, reg: reg, lists: lists, now: now, wallets: map[string]string{}}
}

func (c *Chain) Network() string          { return c.nw.Code }
func (c *Chain) Lists() [2]*upstream.List { return c.lists }

func hashHex(s string) (string, error) {
	h, err := address.ParseTONHash(s)
	if err != nil {
		return "", upstream.Malformed()
	}
	return h, nil
}

func rawAddr(s string) (string, error) {
	v, err := address.ParseTON(s)
	if err != nil {
		return "", upstream.Malformed()
	}
	return v, nil
}

func (c *Chain) Head(ctx context.Context, list int) (chains.Head, error) {
	if list == chains.A {
		var info struct {
			Last struct {
				Seqno    json.Number `json:"seqno"`
				RootHash string      `json:"root_hash"`
			} `json:"last"`
		}
		if err := c.lists[list].GetJSON(ctx, "/api/v3/masterchainInfo", nil, &info); err != nil {
			return chains.Head{}, err
		}
		n, err := info.Last.Seqno.Int64()
		if err != nil || n < 1 {
			return chains.Head{}, upstream.Malformed()
		}
		h, err := hashHex(info.Last.RootHash)
		if err != nil {
			return chains.Head{}, err
		}
		return chains.Head{Height: n, Finalized: n - 1, Hash: h}, nil
	}
	var head struct {
		Seqno    json.Number `json:"seqno"`
		RootHash string      `json:"root_hash"`
	}
	if err := c.lists[list].GetJSON(ctx, "/v2/blockchain/masterchain-head", nil, &head); err != nil {
		return chains.Head{}, err
	}
	n, err := head.Seqno.Int64()
	if err != nil || n < 1 {
		return chains.Head{}, upstream.Malformed()
	}
	h, err := hashHex(head.RootHash)
	if err != nil {
		return chains.Head{}, err
	}
	return chains.Head{Height: n, Finalized: n - 1, Hash: h}, nil
}

func (c *Chain) BlockHash(ctx context.Context, list int, seqno int64) (string, error) {
	if list == chains.A {
		var resp struct {
			Blocks []struct {
				Workchain json.Number `json:"workchain"`
				Seqno     json.Number `json:"seqno"`
				RootHash  string      `json:"root_hash"`
			} `json:"blocks"`
		}
		q := url.Values{"workchain": {"-1"}, "seqno": {strconv.FormatInt(seqno, 10)}, "limit": {"1"}}
		if err := c.lists[list].GetJSON(ctx, "/api/v3/blocks", q, &resp); err != nil {
			return "", err
		}
		if len(resp.Blocks) == 0 {
			return "", chains.ErrNotFound
		}
		if resp.Blocks[0].Seqno.String() != strconv.FormatInt(seqno, 10) || resp.Blocks[0].Workchain.String() != "-1" {
			return "", upstream.Malformed()
		}
		return hashHex(resp.Blocks[0].RootHash)
	}
	var b struct {
		RootHash string `json:"root_hash"`
	}
	if err := c.lists[list].GetJSON(ctx, "/v2/blockchain/blocks/(-1,8000000000000000,"+strconv.FormatInt(seqno, 10)+")", nil, &b); err != nil {
		return "", err
	}
	return hashHex(b.RootHash)
}

type tcMsg struct {
	Source         *string `json:"source"`
	Destination    *string `json:"destination"`
	Value          *string `json:"value"`
	Bounced        *bool   `json:"bounced"`
	MessageContent *struct {
		Body string `json:"body"`
	} `json:"message_content"`
}

type tcTx struct {
	Account      string       `json:"account"`
	Hash         string       `json:"hash"`
	Lt           string       `json:"lt"`
	Now          json.Number  `json:"now"`
	McBlockSeqno *json.Number `json:"mc_block_seqno"`
	Description  struct {
		Aborted bool `json:"aborted"`
	} `json:"description"`
	InMsg *tcMsg `json:"in_msg"`
}

func decodeBody(s string) (*Cell, error) {
	if s == "" {
		return nil, nil
	}
	raw, err := base64.StdEncoding.DecodeString(s)
	if err != nil {
		raw, err = base64.URLEncoding.DecodeString(s)
	}
	if err != nil || len(raw) > 16384 {
		return nil, upstream.Malformed()
	}
	cell, err := ParseBOC(raw)
	if err != nil {
		return nil, upstream.Malformed()
	}
	return cell, nil
}

func (c *Chain) usdt() (registry.Asset, bool) {
	a, ok := c.reg.Pair("ton", "USDT")
	return a, ok && a.Canon != ""
}

func (c *Chain) observeTC(ctx context.Context, t tcTx, w chains.Watch, head chains.Head, blocks map[int64]string) ([]chains.Observation, error) {
	if t.InMsg == nil || t.InMsg.Source == nil || t.Description.Aborted {
		return nil, nil
	}
	if t.InMsg.Bounced != nil && *t.InMsg.Bounced {
		return nil, nil
	}
	account, err := rawAddr(t.Account)
	if err != nil {
		return nil, err
	}
	var obs chains.Observation
	var body *Cell
	if t.InMsg.MessageContent != nil {
		if body, err = decodeBody(t.InMsg.MessageContent.Body); err != nil {
			return nil, err
		}
	}
	switch {
	case contains(w.Addresses, account):
		if t.InMsg.Value == nil {
			return nil, nil
		}
		v, err := money.ParseAtomic(*t.InMsg.Value)
		if err != nil {
			return nil, upstream.Malformed()
		}
		if v.Sign() == 0 {
			return nil, nil
		}
		memo, err := Comment(body)
		if err != nil {
			memo = nil
		}
		obs = chains.Observation{Asset: "TON", Position: "msg:0", To: account, Amount: v, Memo: memo}
	default:
		owner := c.ownerOfWallet(account)
		if owner == "" || body == nil {
			return nil, nil
		}
		it, err := ParseInternalTransfer(body)
		if err != nil {
			return nil, nil
		}
		if it.Amount.Sign() == 0 {
			return nil, nil
		}
		obs = chains.Observation{Asset: "USDT", Position: "jt:0", To: owner, Amount: it.Amount, Memo: it.Comment}
	}
	if t.McBlockSeqno == nil {
		return []chains.Observation{obs}, nil
	}
	seq, err := t.McBlockSeqno.Int64()
	if err != nil || seq < 1 {
		return nil, upstream.Malformed()
	}
	hash, ok := blocks[seq]
	if !ok {
		if hash, err = c.BlockHash(ctx, chains.A, seq); err != nil {
			return nil, err
		}
		blocks[seq] = hash
	}
	ts, err := t.Now.Int64()
	if err != nil {
		return nil, upstream.Malformed()
	}
	obs.Height, obs.BlockHash, obs.BlockTime = &seq, &hash, chains.Ptr(time.Unix(ts, 0).UTC())
	obs.Final = seq <= head.Height-1
	obs.Confirmations = int(max(head.Height-seq, 0))
	return []chains.Observation{obs}, nil
}

func contains(list []string, v string) bool {
	for _, x := range list {
		if x == v {
			return true
		}
	}
	return false
}

func (c *Chain) ownerOfWallet(wallet string) string {
	c.mu.Lock()
	defer c.mu.Unlock()
	for owner, w := range c.wallets {
		if w == wallet {
			return owner
		}
	}
	return ""
}

type taTx struct {
	Hash    string `json:"hash"`
	Success bool   `json:"success"`
	Aborted bool   `json:"aborted"`
	Account struct {
		Address string `json:"address"`
	} `json:"account"`
	InMsg *struct {
		MsgType       string          `json:"msg_type"`
		Value         json.Number     `json:"value"`
		Bounced       bool            `json:"bounced"`
		DecodedOpName string          `json:"decoded_op_name"`
		DecodedBody   json.RawMessage `json:"decoded_body"`
		Source        *struct {
			Address string `json:"address"`
		} `json:"source"`
	} `json:"in_msg"`
}

func (c *Chain) observeTA(t taTx) ([]chains.Observation, error) {
	if t.InMsg == nil || t.InMsg.MsgType != "int_msg" || t.InMsg.Source == nil || t.Aborted || !t.Success || t.InMsg.Bounced {
		return nil, nil
	}
	account, err := rawAddr(t.Account.Address)
	if err != nil {
		return nil, err
	}
	switch t.InMsg.DecodedOpName {
	case "jetton_internal_transfer":
		owner := c.ownerOfWallet(account)
		if owner == "" {
			return nil, nil
		}
		var body struct {
			Amount         string `json:"amount"`
			ForwardPayload *struct {
				Value *struct {
					SumType string `json:"sum_type"`
					Value   struct {
						Text *string `json:"text"`
					} `json:"value"`
				} `json:"value"`
			} `json:"forward_payload"`
		}
		if err := upstream.DecodeStrict(t.InMsg.DecodedBody, &body); err != nil {
			return nil, err
		}
		amount, err := money.ParseAtomic(body.Amount)
		if err != nil {
			return nil, upstream.Malformed()
		}
		var memo *string
		if fp := body.ForwardPayload; fp != nil && fp.Value != nil && fp.Value.SumType == "TextComment" {
			memo = fp.Value.Value.Text
		}
		return []chains.Observation{{Asset: "USDT", Position: "jt:0", To: owner, Amount: amount, Memo: memo, NoBlock: true, Final: true}}, nil
	default:
		v, err := money.ParseJSONInteger(json.RawMessage(t.InMsg.Value))
		if err != nil {
			return nil, upstream.Malformed()
		}
		if v.Sign() == 0 {
			return nil, nil
		}
		var memo *string
		if t.InMsg.DecodedOpName == "text_comment" {
			var body struct {
				Text string `json:"text"`
			}
			if err := upstream.DecodeStrict(t.InMsg.DecodedBody, &body); err != nil {
				return nil, err
			}
			memo = &body.Text
		}
		return []chains.Observation{{Asset: "TON", Position: "msg:0", To: account, Amount: v, Memo: memo, NoBlock: true, Final: true}}, nil
	}
}

func (c *Chain) Fetch(ctx context.Context, list int, ref chains.Ref, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	if list == chains.B {
		var t taTx
		err := c.lists[list].GetJSON(ctx, "/v2/blockchain/transactions/"+ref.TxID, nil, &t)
		if upstream.KindOf(err) == upstream.KindNotFound {
			return nil, chains.ErrNotFound
		}
		if err != nil {
			return nil, err
		}
		if h, err := hashHex(t.Hash); err != nil || h != ref.TxID {
			return nil, upstream.Malformed()
		}
		return c.observeTA(t)
	}
	var resp struct {
		Transactions []tcTx `json:"transactions"`
	}
	if err := c.lists[list].GetJSON(ctx, "/api/v3/transactions", url.Values{"hash": {ref.TxID}, "limit": {"1"}}, &resp); err != nil {
		return nil, err
	}
	if len(resp.Transactions) == 0 {
		return nil, chains.ErrNotFound
	}
	if h, err := hashHex(resp.Transactions[0].Hash); err != nil || h != ref.TxID {
		return nil, upstream.Malformed()
	}
	return c.observeTC(ctx, resp.Transactions[0], w, head, map[int64]string{})
}

func (c *Chain) refreshWallet(ctx context.Context, cur chains.Cursors, owner string, master string) error {
	name := "jw:" + owner
	pos, st, ok, err := cur.Get(ctx, name)
	if err != nil {
		return err
	}
	if ok && pos != "-" {
		at := int64(0)
		if n, ok := st["at"].(json.Number); ok {
			at, _ = n.Int64()
		}
		c.mu.Lock()
		c.wallets[owner] = pos
		c.mu.Unlock()
		if c.now().Sub(time.Unix(at, 0)) < walletRefresh {
			return nil
		}
	}
	var a struct {
		JettonWallets []struct {
			Address string `json:"address"`
			Owner   string `json:"owner"`
			Jetton  string `json:"jetton"`
		} `json:"jetton_wallets"`
	}
	errA := c.lists[chains.A].GetJSON(ctx, "/api/v3/jetton/wallets", url.Values{"owner_address": {owner},
		"jetton_address": {master}, "limit": {"1"}}, &a)
	var b struct {
		WalletAddress struct {
			Address string `json:"address"`
		} `json:"wallet_address"`
	}
	errB := c.lists[chains.B].GetJSON(ctx, "/v2/accounts/"+owner+"/jettons/"+master, nil, &b)
	if errA != nil || errB != nil || len(a.JettonWallets) != 1 {
		return ErrJettonWalletDisagree
	}
	wa, errWA := rawAddr(a.JettonWallets[0].Address)
	ow, errOW := rawAddr(a.JettonWallets[0].Owner)
	jm, errJM := rawAddr(a.JettonWallets[0].Jetton)
	wb, errWB := rawAddr(b.WalletAddress.Address)
	if errWA != nil || errOW != nil || errJM != nil || errWB != nil || wa != wb || ow != owner || jm != master {
		return ErrJettonWalletDisagree
	}
	c.mu.Lock()
	c.wallets[owner] = wa
	c.mu.Unlock()
	return cur.Set(ctx, name, wa, map[string]any{"at": c.now().Unix()})
}

func (c *Chain) Scan(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	var out []chains.Found
	var degraded error
	usdt, hasUSDT := c.usdt()
	blocks := map[int64]string{}
	for _, owner := range w.Addresses {
		if hasUSDT {
			if err := c.refreshWallet(ctx, cur, owner, usdt.Canon); errors.Is(err, ErrJettonWalletDisagree) {
				degraded = err
			} else if err != nil {
				return out, err
			}
		}
		found, err := c.scanNative(ctx, w, cur, head, owner, blocks)
		out = append(out, found...)
		if err != nil {
			return out, err
		}
		if hasUSDT {
			found, err := c.scanJetton(ctx, w, cur, head, owner, usdt.Canon)
			out = append(out, found...)
			if err != nil {
				return out, err
			}
		}
	}
	return out, degraded
}

func (c *Chain) scanNative(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head, owner string,
	blocks map[int64]string) ([]chains.Found, error) {
	name := "ton:" + owner
	pos, _, ok, err := cur.Get(ctx, name)
	if err != nil {
		return nil, err
	}
	if !ok {
		var resp struct {
			Transactions []tcTx `json:"transactions"`
		}
		if err := c.lists[chains.A].GetJSON(ctx, "/api/v3/transactions", url.Values{"account": {owner}, "sort": {"desc"},
			"limit": {"1"}}, &resp); err != nil {
			return nil, err
		}
		start := "0"
		if len(resp.Transactions) > 0 {
			start = resp.Transactions[0].Lt
		}
		if _, err := money.ParseAtomic(start); err != nil {
			return nil, upstream.Malformed()
		}
		return nil, cur.Set(ctx, name, start, nil)
	}
	lt, err := money.ParseAtomic(pos)
	if err != nil {
		return nil, err
	}
	var resp struct {
		Transactions []tcTx `json:"transactions"`
	}
	q := url.Values{"account": {owner}, "start_lt": {new(big.Int).Add(lt, big.NewInt(1)).String()}, "sort": {"asc"},
		"limit": {strconv.Itoa(pageLimit)}}
	if err := c.lists[chains.A].GetJSON(ctx, "/api/v3/transactions", q, &resp); err != nil {
		return nil, err
	}
	var out []chains.Found
	last := lt
	for _, t := range resp.Transactions {
		tl, err := money.ParseAtomic(t.Lt)
		if err != nil || tl.Cmp(last) < 0 {
			return out, upstream.Malformed()
		}
		last = tl
		h, err := hashHex(t.Hash)
		if err != nil {
			return out, err
		}
		obs, err := c.observeTC(ctx, t, w, head, blocks)
		if err != nil {
			return out, err
		}
		for _, o := range obs {
			out = append(out, chains.Found{TxID: h, Obs: o})
		}
	}
	return out, cur.Set(ctx, name, last.String(), nil)
}

type jettonTransfer struct {
	Destination        string `json:"destination"`
	Amount             string `json:"amount"`
	JettonMaster       string `json:"jetton_master"`
	TransactionHash    string `json:"transaction_hash"`
	TransactionLt      string `json:"transaction_lt"`
	TransactionAborted bool   `json:"transaction_aborted"`
}

func (c *Chain) scanJetton(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head, owner, master string) ([]chains.Found, error) {
	name := "jetton:" + owner
	pos, _, ok, err := cur.Get(ctx, name)
	if err != nil {
		return nil, err
	}
	query := func(extra url.Values) ([]jettonTransfer, error) {
		q := url.Values{"owner_address": {owner}, "direction": {"in"}, "jetton_master": {master}}
		for k, v := range extra {
			q[k] = v
		}
		var resp struct {
			JettonTransfers []jettonTransfer `json:"jetton_transfers"`
		}
		err := c.lists[chains.A].GetJSON(ctx, "/api/v3/jetton/transfers", q, &resp)
		return resp.JettonTransfers, err
	}
	if !ok {
		list, err := query(url.Values{"sort": {"desc"}, "limit": {"1"}})
		if err != nil {
			return nil, err
		}
		start := "0"
		if len(list) > 0 {
			start = list[0].TransactionLt
		}
		if _, err := money.ParseAtomic(start); err != nil {
			return nil, upstream.Malformed()
		}
		return nil, cur.Set(ctx, name, start, nil)
	}
	lt, err := money.ParseAtomic(pos)
	if err != nil {
		return nil, err
	}
	list, err := query(url.Values{"start_lt": {new(big.Int).Add(lt, big.NewInt(1)).String()}, "sort": {"asc"},
		"limit": {strconv.Itoa(pageLimit)}})
	if err != nil {
		return nil, err
	}
	var out []chains.Found
	last := lt
	for _, jt := range list {
		tl, err := money.ParseAtomic(jt.TransactionLt)
		if err != nil || tl.Cmp(last) < 0 {
			return out, upstream.Malformed()
		}
		last = tl
		dest, err := rawAddr(jt.Destination)
		if err != nil {
			return out, err
		}
		jm, err := rawAddr(jt.JettonMaster)
		if err != nil {
			return out, err
		}
		if dest != owner || jm != master || jt.TransactionAborted {
			continue
		}
		h, err := hashHex(jt.TransactionHash)
		if err != nil {
			return out, err
		}
		obs, err := c.Fetch(ctx, chains.A, chains.Ref{TxID: h}, w, head)
		if errors.Is(err, chains.ErrNotFound) {
			continue
		}
		if err != nil {
			return out, err
		}
		for _, o := range obs {
			if o.Asset == "USDT" {
				out = append(out, chains.Found{TxID: h, Obs: o})
			}
		}
	}
	return out, cur.Set(ctx, name, last.String(), nil)
}

func (c *Chain) Rewind(ctx context.Context, w chains.Watch, cur chains.Cursors, from int64) error {
	for _, owner := range w.Addresses {
		for _, s := range []string{"ton:", "jetton:"} {
			if err := cur.Set(ctx, s+owner, "0", nil); err != nil {
				return err
			}
		}
	}
	return nil
}

func HashBase64(h string) string {
	b, _ := hex.DecodeString(h)
	return base64.StdEncoding.EncodeToString(b)
}
