package chain

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"math/big"
	"net/http"
	"strconv"
	"strings"

	"golang.org/x/crypto/scrypt"

	"doxland/pay/internal/bech32"
	"doxland/pay/internal/bip32"
	"doxland/pay/internal/chains/utxo"
	"doxland/pay/internal/config"
)

const fakeBits = 0x207fffff

func reverse(b []byte) []byte {
	out := make([]byte, len(b))
	for i := range b {
		out[i] = b[len(b)-1-i]
	}
	return out
}

func varint(n int) []byte {
	if n < 0xfd {
		return []byte{byte(n)}
	}
	return []byte{0xfd, byte(n), byte(n >> 8)}
}

func le32(v uint32) []byte {
	b := make([]byte, 4)
	binary.LittleEndian.PutUint32(b, v)
	return b
}

func le64(v uint64) []byte {
	b := make([]byte, 8)
	binary.LittleEndian.PutUint64(b, v)
	return b
}

func hrp(network string) string {
	if network == "litecoin" {
		return "ltc"
	}
	return "bc"
}

func changeAddress(network string, seq int) (string, []byte) {
	program := Hash("change", strconv.Itoa(seq))[:20]
	addr, _ := bech32.EncodeSegwit(hrp(network), 0, program)
	return addr, append([]byte{0x00, 0x14}, program...)
}

func buildUTXOTx(c *Chain, t *Transfer) error {
	script, err := bip32.ScriptForAddress(c.Network.Code, t.To)
	if err != nil {
		return ErrBadRequest
	}
	if !t.Amount.IsUint64() {
		return ErrBadRequest
	}
	_, change := changeAddress(c.Network.Code, t.Seq)
	var body bytes.Buffer
	body.Write(varint(1))
	body.Write(Hash("prev", strconv.Itoa(t.Seq)))
	body.Write(le32(0))
	body.Write(varint(0))
	body.Write(le32(0xffffffff))
	body.Write(varint(2))
	body.Write(le64(t.Amount.Uint64()))
	body.Write(varint(len(script)))
	body.Write(script)
	body.Write(le64(50000))
	body.Write(varint(len(change)))
	body.Write(change)
	version := le32(2)
	locktime := le32(0)
	legacy := append(append(append([]byte{}, version...), body.Bytes()...), locktime...)
	var raw bytes.Buffer
	raw.Write(version)
	raw.Write([]byte{0x00, 0x01})
	raw.Write(body.Bytes())
	raw.Write(varint(2))
	sig := append(append(Hash("sig", strconv.Itoa(t.Seq)), Hash("sig2", strconv.Itoa(t.Seq))...), Hash("sig3", strconv.Itoa(t.Seq))...)[:71]
	raw.Write(varint(len(sig)))
	raw.Write(sig)
	pub := append([]byte{0x02}, Hash("pub", strconv.Itoa(t.Seq))...)
	raw.Write(varint(len(pub)))
	raw.Write(pub)
	raw.Write(locktime)
	t.Raw = raw.Bytes()
	t.TxID = hex.EncodeToString(reverse(utxo.DoubleSHA(legacy)))
	return nil
}

func coinbase(c *Chain, height int64, salt int) (string, []byte) {
	var tx bytes.Buffer
	tx.Write(le32(1))
	tx.Write(varint(1))
	tx.Write(make([]byte, 32))
	tx.Write(le32(0xffffffff))
	tag := []byte(c.Network.Code + ":" + strconv.FormatInt(height, 10) + ":" + strconv.Itoa(salt))
	tx.Write(varint(len(tag)))
	tx.Write(tag)
	tx.Write(le32(0xffffffff))
	tx.Write(varint(1))
	tx.Write(le64(0))
	tx.Write(varint(1))
	tx.Write([]byte{0x6a})
	tx.Write(le32(0))
	return hex.EncodeToString(reverse(utxo.DoubleSHA(tx.Bytes()))), tx.Bytes()
}

func merkleLevels(leaves [][]byte) [][][]byte {
	levels := [][][]byte{leaves}
	cur := leaves
	for len(cur) > 1 {
		var next [][]byte
		for i := 0; i < len(cur); i += 2 {
			left := cur[i]
			right := left
			if i+1 < len(cur) {
				right = cur[i+1]
			}
			next = append(next, utxo.DoubleSHA(append(append([]byte{}, left...), right...)))
		}
		levels = append(levels, next)
		cur = next
	}
	return levels
}

func (b *Block) leaves() [][]byte {
	cb, _ := hex.DecodeString(b.Coinbase)
	leaves := [][]byte{reverse(cb)}
	for _, t := range b.Txs {
		id, _ := hex.DecodeString(t.TxID)
		leaves = append(leaves, reverse(id))
	}
	return leaves
}

func sealUTXO(c *Chain, b *Block) {
	b.Coinbase, _ = coinbase(c, b.Height, b.Salt)
	levels := merkleLevels(b.leaves())
	root := levels[len(levels)-1][0]
	prev := make([]byte, 32)
	if b.Height > 0 {
		p, _ := hex.DecodeString(b.Parent)
		prev = reverse(p)
	}
	header := make([]byte, 80)
	copy(header[0:4], le32(0x20000000))
	copy(header[4:36], prev)
	copy(header[36:68], root)
	copy(header[68:72], le32(uint32(b.Time.Unix())))
	copy(header[72:76], le32(fakeBits))
	target := config.Target(fakeBits)
	litecoin := c.Network.Code == "litecoin"
	for nonce := uint32(0); ; nonce++ {
		copy(header[76:80], le32(nonce))
		var h []byte
		if litecoin {
			h = scryptHash(header)
		} else {
			h = reverse(utxo.DoubleSHA(header))
		}
		if newBig(h).Cmp(target) <= 0 {
			break
		}
	}
	b.Hash = hex.EncodeToString(reverse(utxo.DoubleSHA(header)))
	b.Header = header
}

func scryptHash(header []byte) []byte {
	h, err := scrypt.Key(header, header, 1024, 1, 1, 32)
	if err != nil {
		panic(err)
	}
	return reverse(h)
}

func newBig(b []byte) *big.Int { return new(big.Int).SetBytes(b) }

func (f *Fake) blockAt(c *Chain, ep *Endpoint, height int64) *Block {
	if height < 0 || height > c.visibleHead(ep) {
		return nil
	}
	return c.Blocks[height]
}

func (f *Fake) blockByHash(c *Chain, ep *Endpoint, hash string) *Block {
	for _, b := range c.Blocks {
		if b.Height <= c.visibleHead(ep) && b.Hash == hash {
			return b
		}
	}
	return nil
}

func (f *Fake) esploraTx(c *Chain, ep *Endpoint, t *Transfer, b *Block) map[string]any {
	script, _ := bip32.ScriptForAddress(c.Network.Code, t.To)
	changeAddr, change := changeAddress(c.Network.Code, t.Seq)
	status := map[string]any{"confirmed": false}
	if b != nil {
		status = map[string]any{"confirmed": true, "block_height": b.Height, "block_hash": b.Hash, "block_time": b.Time.Unix()}
	}
	return map[string]any{"txid": t.TxID, "version": 2, "locktime": 0, "vin": []any{map[string]any{"is_coinbase": false}},
		"vout": []any{
			map[string]any{"scriptpubkey": hex.EncodeToString(script), "scriptpubkey_type": "v0_p2wpkh", "scriptpubkey_address": t.To,
				"value": json64(ep.amount(t))},
			map[string]any{"scriptpubkey": hex.EncodeToString(change), "scriptpubkey_type": "v0_p2wpkh", "scriptpubkey_address": changeAddr,
				"value": 50000},
		}, "size": len(t.Raw), "weight": len(t.Raw) * 3, "fee": 1000, "status": status}
}

func text(status int, s string) (int, any, []byte) { return status, nil, []byte(s) }

func (f *Fake) serveEsplora(c *Chain, ep *Endpoint, rest string) (int, any, []byte) {
	parts := strings.Split(strings.TrimPrefix(rest, "/api/"), "/")
	head := c.visibleHead(ep)
	switch {
	case rest == "/api/blocks/tip/height":
		return text(http.StatusOK, strconv.FormatInt(head, 10))
	case rest == "/api/blocks/tip/hash":
		return text(http.StatusOK, c.Blocks[head].Hash)
	case len(parts) == 2 && parts[0] == "block-height":
		n, err := strconv.ParseInt(parts[1], 10, 64)
		b := f.blockAt(c, ep, n)
		if err != nil || b == nil {
			return text(http.StatusNotFound, "Block not found")
		}
		return text(http.StatusOK, b.Hash)
	case len(parts) == 3 && parts[0] == "block" && parts[2] == "header":
		b := f.blockByHash(c, ep, parts[1])
		if b == nil {
			return text(http.StatusNotFound, "Block not found")
		}
		return text(http.StatusOK, hex.EncodeToString(b.Header))
	case len(parts) >= 3 && parts[0] == "address" && parts[2] == "txs":
		addr := parts[1]
		var mempool, confirmed []any
		for i := len(c.Mempool) - 1; i >= 0; i-- {
			if t := c.Mempool[i]; t.To == addr && !ep.Hide[t.TxID] {
				mempool = append(mempool, f.esploraTx(c, ep, t, nil))
			}
		}
		for i := head; i >= 0; i-- {
			b := c.Blocks[i]
			for _, t := range b.Txs {
				if t.To == addr && !ep.Hide[t.TxID] {
					confirmed = append(confirmed, f.esploraTx(c, ep, t, b))
				}
			}
		}
		if len(parts) == 5 && parts[3] == "chain" {
			for i, tx := range confirmed {
				if tx.(map[string]any)["txid"] == parts[4] {
					confirmed = confirmed[i+1:]
					break
				}
			}
			mempool = nil
		}
		if len(confirmed) > 25 {
			confirmed = confirmed[:25]
		}
		out := append(mempool, confirmed...)
		if out == nil {
			out = []any{}
		}
		return http.StatusOK, out, nil
	case len(parts) >= 2 && parts[0] == "tx":
		t, b := c.Find(ep, parts[1])
		if t == nil {
			return text(http.StatusNotFound, "Transaction not found")
		}
		if len(parts) == 2 {
			return http.StatusOK, f.esploraTx(c, ep, t, b), nil
		}
		switch parts[2] {
		case "hex":
			return text(http.StatusOK, hex.EncodeToString(t.Raw))
		case "status":
			return http.StatusOK, f.esploraTx(c, ep, t, b)["status"], nil
		case "merkle-proof":
			if b == nil {
				return text(http.StatusNotFound, "Transaction not confirmed")
			}
			pos := 0
			for i, x := range b.Txs {
				if x == t {
					pos = i + 1
				}
			}
			levels := merkleLevels(b.leaves())
			var branch []string
			idx := pos
			for _, level := range levels[:len(levels)-1] {
				sib := idx ^ 1
				if sib >= len(level) {
					sib = idx
				}
				branch = append(branch, hex.EncodeToString(reverse(level[sib])))
				idx >>= 1
			}
			if branch == nil {
				branch = []string{}
			}
			return http.StatusOK, map[string]any{"block_height": b.Height, "merkle": branch, "pos": pos}, nil
		}
	}
	return text(http.StatusNotFound, "not found")
}

func (f *Fake) blockbookTx(c *Chain, ep *Endpoint, t *Transfer, b *Block) map[string]any {
	script, _ := bip32.ScriptForAddress(c.Network.Code, t.To)
	changeAddr, change := changeAddress(c.Network.Code, t.Seq)
	out := map[string]any{"txid": t.TxID, "version": 2, "vin": []any{}, "vout": []any{
		map[string]any{"value": ep.amount(t).String(), "n": 0, "addresses": []string{t.To}, "isAddress": true, "hex": hex.EncodeToString(script)},
		map[string]any{"value": "50000", "n": 1, "addresses": []string{changeAddr}, "isAddress": true, "hex": hex.EncodeToString(change)},
	}, "blockHeight": -1, "confirmations": 0, "blockTime": f.Now().Unix(), "fees": "1000"}
	if b != nil {
		out["blockHash"] = b.Hash
		out["blockHeight"] = b.Height
		out["confirmations"] = c.visibleHead(ep) - b.Height + 1
		out["blockTime"] = b.Time.Unix()
	}
	return out
}

func (f *Fake) serveBlockbook(c *Chain, ep *Endpoint, rest string) (int, any, []byte) {
	head := c.visibleHead(ep)
	switch {
	case rest == "/api" || rest == "/api/":
		return http.StatusOK, map[string]any{"blockbook": map[string]any{"coin": c.Network.Name, "bestHeight": head, "inSync": true},
			"backend": map[string]any{"chain": "main", "blocks": head, "bestBlockHash": c.Blocks[head].Hash}}, nil
	case strings.HasPrefix(rest, "/api/v2/block/"):
		n, err := strconv.ParseInt(strings.TrimPrefix(rest, "/api/v2/block/"), 10, 64)
		b := f.blockAt(c, ep, n)
		if err != nil || b == nil {
			return http.StatusNotFound, map[string]any{"error": "Block not found"}, nil
		}
		var txs []any
		for _, t := range b.Txs {
			txs = append(txs, f.blockbookTx(c, ep, t, b))
		}
		return http.StatusOK, map[string]any{"page": 1, "totalPages": 1, "itemsOnPage": 1000, "hash": b.Hash,
			"previousBlockHash": b.Parent, "height": b.Height, "confirmations": head - b.Height + 1, "time": b.Time.Unix(),
			"txCount": len(b.Txs) + 1, "txs": txs}, nil
	case strings.HasPrefix(rest, "/api/v2/tx/"):
		t, b := c.Find(ep, strings.TrimPrefix(rest, "/api/v2/tx/"))
		if t == nil {
			return http.StatusNotFound, map[string]any{"error": "Transaction not found"}, nil
		}
		return http.StatusOK, f.blockbookTx(c, ep, t, b), nil
	case strings.HasPrefix(rest, "/api/v2/address/"):
		addr := strings.TrimPrefix(rest, "/api/v2/address/")
		var txs []any
		for i := head; i >= 0; i-- {
			for _, t := range c.Blocks[i].Txs {
				if t.To == addr && !ep.Hide[t.TxID] {
					txs = append(txs, f.blockbookTx(c, ep, t, c.Blocks[i]))
				}
			}
		}
		return http.StatusOK, map[string]any{"address": addr, "txs": len(txs), "transactions": txs}, nil
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}, nil
}
