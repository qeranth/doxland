package utxo

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"math/big"
	"net/url"
	"strconv"
	"strings"
	"time"

	"golang.org/x/crypto/scrypt"

	"doxland/pay/internal/bip32"
	"doxland/pay/internal/chains"
	"doxland/pay/internal/config"
	"doxland/pay/internal/money"
	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	maxHeaders   = 500
	chainPages   = 3
	textCap      = 2 << 20
	esploraChain = 25
)

var ErrProof = chains.ErrProof

type Chain struct {
	nw      registry.Network
	reg     *registry.Registry
	lists   [2]*upstream.List
	minBits uint32
}

func New(nw registry.Network, reg *registry.Registry, lists [2]*upstream.List, minBits uint32) *Chain {
	return &Chain{nw: nw, reg: reg, lists: lists, minBits: minBits}
}

func (c *Chain) Network() string          { return c.nw.Code }
func (c *Chain) Lists() [2]*upstream.List { return c.lists }
func (c *Chain) asset() string {
	if c.nw.Code == "litecoin" {
		return "LTC"
	}
	return "BTC"
}

func DoubleSHA(b []byte) []byte {
	h1 := sha256.Sum256(b)
	h2 := sha256.Sum256(h1[:])
	return h2[:]
}

func reversed(b []byte) []byte {
	out := make([]byte, len(b))
	for i := range b {
		out[i] = b[len(b)-1-i]
	}
	return out
}

func isHash(s string) bool {
	if len(s) != 64 {
		return false
	}
	_, err := hex.DecodeString(s)
	return err == nil && s == strings.ToLower(s)
}

func (c *Chain) Head(ctx context.Context, list int) (chains.Head, error) {
	if list == chains.A {
		hs, err := c.lists[list].GetText(ctx, "/api/blocks/tip/height", 32)
		if err != nil {
			return chains.Head{}, err
		}
		h, err := strconv.ParseInt(hs, 10, 64)
		if err != nil || h < 0 {
			return chains.Head{}, upstream.Malformed()
		}
		hash, err := c.lists[list].GetText(ctx, "/api/blocks/tip/hash", 128)
		if err != nil {
			return chains.Head{}, err
		}
		if !isHash(hash) {
			return chains.Head{}, upstream.Malformed()
		}
		return chains.Head{Height: h, Finalized: h - c.nw.Confirmations + 1, Hash: hash}, nil
	}
	var st struct {
		Blockbook struct {
			BestHeight json.Number `json:"bestHeight"`
		} `json:"blockbook"`
		Backend struct {
			BestBlockHash string `json:"bestBlockHash"`
		} `json:"backend"`
	}
	if err := c.lists[list].GetJSON(ctx, "/api", nil, &st); err != nil {
		return chains.Head{}, err
	}
	h, err := st.Blockbook.BestHeight.Int64()
	if err != nil || h < 0 || !isHash(st.Backend.BestBlockHash) {
		return chains.Head{}, upstream.Malformed()
	}
	return chains.Head{Height: h, Finalized: h - c.nw.Confirmations + 1, Hash: st.Backend.BestBlockHash}, nil
}

func (c *Chain) BlockHash(ctx context.Context, list int, height int64) (string, error) {
	if list == chains.A {
		h, err := c.lists[list].GetText(ctx, "/api/block-height/"+strconv.FormatInt(height, 10), 128)
		if upstream.KindOf(err) == upstream.KindNotFound {
			return "", chains.ErrNotFound
		}
		if err != nil {
			return "", err
		}
		if !isHash(h) {
			return "", upstream.Malformed()
		}
		return h, nil
	}
	var b struct {
		Hash   string      `json:"hash"`
		Height json.Number `json:"height"`
	}
	err := c.lists[list].GetJSON(ctx, "/api/v2/block/"+strconv.FormatInt(height, 10), nil, &b)
	if upstream.KindOf(err) == upstream.KindNotFound {
		return "", chains.ErrNotFound
	}
	if err != nil {
		return "", err
	}
	if !isHash(b.Hash) || b.Height.String() != strconv.FormatInt(height, 10) {
		return "", upstream.Malformed()
	}
	return b.Hash, nil
}

type esploraTx struct {
	TxID string `json:"txid"`
	Vout []struct {
		ScriptPubKey        string      `json:"scriptpubkey"`
		ScriptPubKeyAddress *string     `json:"scriptpubkey_address"`
		Value               json.Number `json:"value"`
	} `json:"vout"`
	Status struct {
		Confirmed   bool         `json:"confirmed"`
		BlockHeight *json.Number `json:"block_height"`
		BlockHash   *string      `json:"block_hash"`
		BlockTime   *json.Number `json:"block_time"`
	} `json:"status"`
}

func (c *Chain) observeEsplora(t esploraTx, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	if !isHash(t.TxID) {
		return nil, upstream.Malformed()
	}
	var height *int64
	var hash *string
	var at *time.Time
	if t.Status.Confirmed {
		if t.Status.BlockHeight == nil || t.Status.BlockHash == nil || t.Status.BlockTime == nil || !isHash(*t.Status.BlockHash) {
			return nil, upstream.Malformed()
		}
		h, err1 := t.Status.BlockHeight.Int64()
		ts, err2 := t.Status.BlockTime.Int64()
		if err1 != nil || err2 != nil {
			return nil, upstream.Malformed()
		}
		height, hash, at = &h, t.Status.BlockHash, chains.Ptr(time.Unix(ts, 0).UTC())
	}
	var out []chains.Observation
	for n, v := range t.Vout {
		if v.ScriptPubKeyAddress == nil || !contains(w.Addresses, *v.ScriptPubKeyAddress) {
			continue
		}
		amount, err := money.ParseJSONInteger(json.RawMessage(v.Value))
		if err != nil {
			return nil, upstream.Malformed()
		}
		if amount.Sign() == 0 {
			continue
		}
		script, err := bip32.ScriptForAddress(c.nw.Code, *v.ScriptPubKeyAddress)
		if err != nil || hex.EncodeToString(script) != strings.ToLower(v.ScriptPubKey) {
			return nil, upstream.Malformed()
		}
		o := chains.Observation{Asset: c.asset(), Position: "out:" + strconv.Itoa(n), To: *v.ScriptPubKeyAddress, Amount: amount,
			Height: height, BlockHash: hash, BlockTime: at}
		if height != nil {
			o.Confirmations = int(max(head.Height-*height+1, 0))
		}
		out = append(out, o)
	}
	return out, nil
}

func contains(list []string, v string) bool {
	for _, x := range list {
		if x == v {
			return true
		}
	}
	return false
}

type blockbookTx struct {
	TxID          string      `json:"txid"`
	BlockHash     *string     `json:"blockHash"`
	BlockHeight   json.Number `json:"blockHeight"`
	Confirmations json.Number `json:"confirmations"`
	BlockTime     json.Number `json:"blockTime"`
	Vout          []struct {
		Value     string      `json:"value"`
		N         json.Number `json:"n"`
		Addresses []string    `json:"addresses"`
	} `json:"vout"`
}

func (c *Chain) Fetch(ctx context.Context, list int, ref chains.Ref, w chains.Watch, head chains.Head) ([]chains.Observation, error) {
	if list == chains.B {
		var t blockbookTx
		err := c.lists[list].GetJSON(ctx, "/api/v2/tx/"+ref.TxID, nil, &t)
		if upstream.KindOf(err) == upstream.KindNotFound {
			return nil, chains.ErrNotFound
		}
		if err != nil {
			return nil, err
		}
		if t.TxID != ref.TxID {
			return nil, upstream.Malformed()
		}
		conf, err := t.Confirmations.Int64()
		if err != nil {
			return nil, upstream.Malformed()
		}
		var height *int64
		var hash *string
		if conf > 0 {
			h, err := t.BlockHeight.Int64()
			if err != nil || t.BlockHash == nil || !isHash(*t.BlockHash) {
				return nil, upstream.Malformed()
			}
			height, hash = &h, t.BlockHash
		}
		var out []chains.Observation
		for _, v := range t.Vout {
			if len(v.Addresses) != 1 || !contains(w.Addresses, v.Addresses[0]) {
				continue
			}
			n, err := v.N.Int64()
			if err != nil {
				return nil, upstream.Malformed()
			}
			amount, err := money.ParseAtomic(v.Value)
			if err != nil {
				return nil, upstream.Malformed()
			}
			out = append(out, chains.Observation{Asset: c.asset(), Position: "out:" + strconv.FormatInt(n, 10), To: v.Addresses[0],
				Amount: amount, Height: height, BlockHash: hash, Confirmations: int(conf), Final: conf >= c.nw.Confirmations})
		}
		return out, nil
	}
	var t esploraTx
	err := c.lists[list].GetJSON(ctx, "/api/tx/"+ref.TxID, nil, &t)
	if upstream.KindOf(err) == upstream.KindNotFound {
		return nil, chains.ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	if t.TxID != ref.TxID {
		return nil, upstream.Malformed()
	}
	obs, err := c.observeEsplora(t, w, head)
	if err != nil {
		return nil, err
	}
	for i := range obs {
		if obs[i].Height == nil || int64(obs[i].Confirmations) < c.nw.Confirmations {
			continue
		}
		if ref.Position != "" && obs[i].Position != ref.Position {
			continue
		}
		vout, _ := strconv.Atoi(strings.TrimPrefix(obs[i].Position, "out:"))
		if err := c.verify(ctx, ref.TxID, *obs[i].Height, *obs[i].BlockHash, head.Height, vout, obs[i].Amount, obs[i].To); err != nil {
			return obs, err
		}
		obs[i].Final = true
	}
	return obs, nil
}

func (c *Chain) Scan(ctx context.Context, w chains.Watch, cur chains.Cursors, head chains.Head) ([]chains.Found, error) {
	var out []chains.Found
	for _, addr := range w.Addresses {
		var txs []esploraTx
		if err := c.lists[chains.A].GetJSON(ctx, "/api/address/"+addr+"/txs", nil, &txs); err != nil {
			return out, err
		}
		page := txs
		for p := 0; p < chainPages; p++ {
			confirmed := 0
			last := ""
			for _, t := range page {
				if t.Status.Confirmed {
					confirmed++
					last = t.TxID
				}
			}
			if confirmed < esploraChain || last == "" {
				break
			}
			var next []esploraTx
			if err := c.lists[chains.A].GetJSON(ctx, "/api/address/"+addr+"/txs/chain/"+url.PathEscape(last), nil, &next); err != nil {
				return out, err
			}
			txs = append(txs, next...)
			page = next
		}
		for _, t := range txs {
			obs, err := c.observeEsplora(t, chains.Watch{Network: w.Network, Addresses: []string{addr}}, head)
			if err != nil {
				return out, err
			}
			for _, o := range obs {
				out = append(out, chains.Found{TxID: t.TxID, Obs: o})
			}
		}
	}
	return out, nil
}

func (c *Chain) Rewind(context.Context, chains.Watch, chains.Cursors, int64) error { return nil }

type Output struct {
	Value  uint64
	Script []byte
}

type reader struct {
	b   []byte
	pos int
	err bool
}

func (r *reader) take(n int) []byte {
	if r.err || n < 0 || r.pos+n > len(r.b) {
		r.err = true
		return nil
	}
	out := r.b[r.pos : r.pos+n]
	r.pos += n
	return out
}

func (r *reader) varint() int {
	p := r.take(1)
	if r.err {
		return 0
	}
	switch p[0] {
	case 0xfd:
		v := r.take(2)
		if r.err {
			return 0
		}
		return int(binary.LittleEndian.Uint16(v))
	case 0xfe:
		v := r.take(4)
		if r.err {
			return 0
		}
		n := binary.LittleEndian.Uint32(v)
		if n > 1<<24 {
			r.err = true
			return 0
		}
		return int(n)
	case 0xff:
		r.err = true
		return 0
	}
	return int(p[0])
}

func ParseTx(raw []byte) (string, []Output, error) {
	r := &reader{b: raw}
	version := r.take(4)
	segwit := false
	if len(raw) > 6 && raw[4] == 0 && raw[5] == 1 {
		segwit = true
		r.take(2)
	}
	start := r.pos
	nin := r.varint()
	if nin == 0 || nin > 10000 {
		return "", nil, ErrProof
	}
	for range nin {
		r.take(36)
		r.take(r.varint())
		r.take(4)
	}
	nout := r.varint()
	if nout == 0 || nout > 10000 {
		return "", nil, ErrProof
	}
	outs := make([]Output, 0, nout)
	for range nout {
		v := r.take(8)
		script := r.take(r.varint())
		if r.err {
			return "", nil, ErrProof
		}
		outs = append(outs, Output{Value: binary.LittleEndian.Uint64(v), Script: append([]byte{}, script...)})
	}
	end := r.pos
	if segwit {
		for range nin {
			items := r.varint()
			for range items {
				r.take(r.varint())
			}
		}
	}
	locktime := r.take(4)
	if r.err || r.pos != len(raw) {
		return "", nil, ErrProof
	}
	var buf bytes.Buffer
	buf.Write(version)
	buf.Write(raw[start:end])
	buf.Write(locktime)
	return hex.EncodeToString(reversed(DoubleSHA(buf.Bytes()))), outs, nil
}

func (c *Chain) PowHash(header []byte) []byte {
	if c.nw.Code == "litecoin" {
		h, err := scrypt.Key(header, header, 1024, 1, 1, 32)
		if err != nil {
			return nil
		}
		return reversed(h)
	}
	return reversed(DoubleSHA(header))
}

func CheckHeader(header []byte, hashHex string, pow []byte, minBits uint32) error {
	if len(header) != 80 || hex.EncodeToString(reversed(DoubleSHA(header))) != hashHex || pow == nil {
		return ErrProof
	}
	bits := binary.LittleEndian.Uint32(header[72:76])
	target := config.Target(bits)
	floor := config.Target(minBits)
	if target == nil || floor == nil || target.Sign() <= 0 || target.Cmp(floor) > 0 {
		return ErrProof
	}
	if new(big.Int).SetBytes(pow).Cmp(target) > 0 {
		return ErrProof
	}
	return nil
}

func MerkleRoot(txid string, branch []string, pos int) ([]byte, error) {
	cur, err := hex.DecodeString(txid)
	if err != nil || len(cur) != 32 {
		return nil, ErrProof
	}
	cur = reversed(cur)
	for _, s := range branch {
		sib, err := hex.DecodeString(s)
		if err != nil || len(sib) != 32 {
			return nil, ErrProof
		}
		sib = reversed(sib)
		if pos&1 == 1 {
			cur = DoubleSHA(append(append([]byte{}, sib...), cur...))
		} else {
			cur = DoubleSHA(append(append([]byte{}, cur...), sib...))
		}
		pos >>= 1
	}
	if pos != 0 {
		return nil, ErrProof
	}
	return cur, nil
}

func (c *Chain) verify(ctx context.Context, txid string, height int64, blockHash string, tip int64, vout int, amount *big.Int, addr string) error {
	l := c.lists[chains.A]
	rawHex, err := l.GetText(ctx, "/api/tx/"+txid+"/hex", textCap)
	if err != nil {
		return err
	}
	raw, err := hex.DecodeString(rawHex)
	if err != nil {
		return ErrProof
	}
	got, outs, err := ParseTx(raw)
	if err != nil || got != txid || vout >= len(outs) {
		return ErrProof
	}
	script, err := bip32.ScriptForAddress(c.nw.Code, addr)
	if err != nil || !bytes.Equal(outs[vout].Script, script) || new(big.Int).SetUint64(outs[vout].Value).Cmp(amount) != 0 {
		return ErrProof
	}
	var proof struct {
		BlockHeight json.Number `json:"block_height"`
		Merkle      []string    `json:"merkle"`
		Pos         json.Number `json:"pos"`
	}
	if err := l.GetJSON(ctx, "/api/tx/"+txid+"/merkle-proof", nil, &proof); err != nil {
		return err
	}
	pos, err := proof.Pos.Int64()
	if err != nil || proof.BlockHeight.String() != strconv.FormatInt(height, 10) || len(proof.Merkle) > 32 || pos < 0 {
		return ErrProof
	}
	root, err := MerkleRoot(txid, proof.Merkle, int(pos))
	if err != nil {
		return err
	}
	prev := ""
	for h := height; h <= min(tip, height+maxHeaders-1); h++ {
		hash, err := c.BlockHash(ctx, chains.A, h)
		if err != nil {
			return err
		}
		if h == height && hash != blockHash {
			return ErrProof
		}
		hdrHex, err := l.GetText(ctx, "/api/block/"+hash+"/header", 200)
		if err != nil {
			return err
		}
		hdr, err := hex.DecodeString(hdrHex)
		if err != nil {
			return ErrProof
		}
		if err := CheckHeader(hdr, hash, c.PowHash(hdr), c.minBits); err != nil {
			return err
		}
		if h == height && !bytes.Equal(hdr[36:68], root) {
			return ErrProof
		}
		if h > height && hex.EncodeToString(reversed(hdr[4:36])) != prev {
			return ErrProof
		}
		prev = hash
	}
	return nil
}
