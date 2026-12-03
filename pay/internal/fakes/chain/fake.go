package chain

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math/big"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"doxland/pay/internal/jsonx"
	"doxland/pay/internal/registry"
)

type Transfer struct {
	TxID      string
	Network   string
	Asset     string
	From      string
	To        string
	Amount    *big.Int
	Memo      string
	Reference string
	Internal  bool
	Mempool   bool
	Height    int64
	Lt        uint64
	Raw       []byte
	Wtxid     []byte
	Seq       int
}

type Block struct {
	Height   int64
	Hash     string
	Parent   string
	Time     time.Time
	Txs      []*Transfer
	Header   []byte
	Coinbase string
	Salt     int
}

type Endpoint struct {
	Mode       string
	Lag        int64
	Hide       map[string]bool
	Alter      map[string]*big.Int
	RetryAfter int
	Calls      int
}

type Call struct {
	Network  string `json:"network"`
	Endpoint string `json:"endpoint"`
	Method   string `json:"method"`
	Params   string `json:"params"`
	Status   int    `json:"status"`
}

type Chain struct {
	Network     registry.Network
	Blocks      []*Block
	Mempool     []*Transfer
	FinalityLag int64
	Endpoints   map[string]*Endpoint
	ltCounter   uint64
	salt        int
}

type Fake struct {
	mu     sync.Mutex
	Reg    *registry.Registry
	Now    func() time.Time
	chains map[string]*Chain
	calls  []Call
	seq    int
}

func New(reg *registry.Registry, now func() time.Time) *Fake {
	f := &Fake{Reg: reg, Now: now}
	f.reset()
	return f
}

func (f *Fake) reset() {
	f.chains = map[string]*Chain{}
	f.calls = nil
	for _, nw := range registry.Networks {
		c := &Chain{Network: nw, Endpoints: map[string]*Endpoint{"a": {Mode: "ok"}, "b": {Mode: "ok"}}, ltCounter: 1000000}
		f.chains[nw.Code] = c
		for range 3 {
			f.mine(c)
		}
	}
}

func (f *Fake) Reset() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.reset()
}

func (f *Fake) nextSeq() int {
	f.seq++
	return f.seq
}

func (f *Fake) StartSequenceAfter(n int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.seq = max(f.seq, n)
}

func Hash(parts ...string) []byte {
	h := sha256.New()
	for _, p := range parts {
		h.Write([]byte(p))
		h.Write([]byte{0})
	}
	return h.Sum(nil)
}

func (f *Fake) mine(c *Chain) *Block {
	height := int64(len(c.Blocks))
	parent := strings.Repeat("0", 64)
	if height > 0 {
		parent = c.Blocks[height-1].Hash
	}
	b := &Block{Height: height, Parent: parent, Time: f.Now().UTC().Truncate(time.Second), Salt: c.salt}
	if len(c.Mempool) > 0 && c.Network.Family == registry.UTXO {
		b.Txs, c.Mempool = c.Mempool, nil
		for _, t := range b.Txs {
			t.Mempool, t.Height = false, height
		}
	}
	f.seal(c, b)
	c.Blocks = append(c.Blocks, b)
	return b
}

func (f *Fake) seal(c *Chain, b *Block) {
	if c.Network.Family == registry.UTXO {
		sealUTXO(c, b)
		return
	}
	var ids []string
	for _, t := range b.Txs {
		ids = append(ids, t.TxID)
	}
	h := Hash(c.Network.Code, "block", strconv.FormatInt(b.Height, 10), b.Parent, strconv.Itoa(b.Salt), strings.Join(ids, ","))
	b.Hash = hex.EncodeToString(h)
}

func (c *Chain) Head() int64 { return int64(len(c.Blocks)) - 1 }

func (c *Chain) visibleHead(ep *Endpoint) int64 {
	h := c.Head()
	if ep.Mode == "lag" {
		h -= ep.Lag
	}
	return max(h, 0)
}

func (c *Chain) Finalized(ep *Endpoint) int64 { return max(c.visibleHead(ep)-c.FinalityLag, 0) }

func (c *Chain) Find(ep *Endpoint, txid string) (*Transfer, *Block) {
	if ep.Hide[txid] {
		return nil, nil
	}
	head := c.visibleHead(ep)
	for _, b := range c.Blocks {
		if b.Height > head {
			break
		}
		for _, t := range b.Txs {
			if t.TxID == txid {
				return t, b
			}
		}
	}
	for _, t := range c.Mempool {
		if t.TxID == txid {
			return t, nil
		}
	}
	return nil, nil
}

func (ep *Endpoint) amount(t *Transfer) *big.Int {
	if a, ok := ep.Alter[t.TxID]; ok {
		return a
	}
	return t.Amount
}

type TransferRequest struct {
	To        string  `json:"to"`
	Asset     string  `json:"asset"`
	Amount    string  `json:"amount"`
	From      *string `json:"from"`
	Memo      *string `json:"memo"`
	Reference *string `json:"reference"`
	Internal  bool    `json:"internal"`
	Mempool   bool    `json:"mempool"`
}

var ErrBadRequest = errors.New("fake: bad request")

func (f *Fake) AddTransfer(network string, req TransferRequest) (*Transfer, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok {
		return nil, ErrBadRequest
	}
	asset, ok := f.Reg.Pair(network, req.Asset)
	if !ok || !f.Reg.Usable(asset) {
		return nil, ErrBadRequest
	}
	amount, ok := new(big.Int).SetString(req.Amount, 10)
	if !ok || amount.Sign() <= 0 {
		return nil, ErrBadRequest
	}
	t := &Transfer{Network: network, Asset: req.Asset, To: req.To, Amount: amount, Internal: req.Internal, Seq: f.nextSeq()}
	if req.From != nil {
		t.From = *req.From
	} else {
		t.From = defaultSender(c.Network.Family, t.Seq)
	}
	if req.Memo != nil {
		t.Memo = *req.Memo
	}
	if req.Reference != nil {
		t.Reference = *req.Reference
	}
	switch c.Network.Family {
	case registry.UTXO:
		if err := buildUTXOTx(c, t); err != nil {
			return nil, err
		}
	case registry.EVM:
		t.TxID = "0x" + hex.EncodeToString(Hash(network, "tx", strconv.Itoa(t.Seq)))
	case registry.Solana:
		t.TxID = solanaSignature(t.Seq)
	default:
		t.TxID = hex.EncodeToString(Hash(network, "tx", strconv.Itoa(t.Seq)))
	}
	c.ltCounter += 1000
	t.Lt = c.ltCounter
	if req.Mempool && c.Network.Family == registry.UTXO {
		t.Mempool = true
		c.Mempool = append(c.Mempool, t)
		return t, nil
	}
	height := int64(len(c.Blocks))
	parent := c.Blocks[height-1].Hash
	t.Height = height
	b := &Block{Height: height, Parent: parent, Time: f.Now().UTC().Truncate(time.Second), Txs: []*Transfer{t}, Salt: c.salt}
	if c.Network.Family == registry.UTXO && len(c.Mempool) > 0 {
		b.Txs = append(c.Mempool, t)
		for _, m := range c.Mempool {
			m.Mempool, m.Height = false, height
		}
		c.Mempool = nil
	}
	f.seal(c, b)
	c.Blocks = append(c.Blocks, b)
	return t, nil
}

func (f *Fake) Mine(network string, n int) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok || n < 1 || n > 10000 {
		return ErrBadRequest
	}
	for range n {
		f.mine(c)
	}
	return nil
}

func (f *Fake) Reorg(network string, depth int, drop, move []string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok || depth < 1 || depth >= len(c.Blocks) {
		return ErrBadRequest
	}
	keep := c.Blocks[:len(c.Blocks)-depth]
	removed := c.Blocks[len(c.Blocks)-depth:]
	c.Blocks = slices.Clone(keep)
	c.salt++
	var moved []*Transfer
	for i, old := range removed {
		var txs []*Transfer
		for _, t := range old.Txs {
			switch {
			case slices.Contains(drop, t.TxID):
			case slices.Contains(move, t.TxID):
				moved = append(moved, t)
			default:
				txs = append(txs, t)
			}
		}
		if i == len(removed)-1 {
			txs = append(txs, moved...)
		}
		height := int64(len(c.Blocks))
		for _, t := range txs {
			t.Height = height
		}
		b := &Block{Height: height, Parent: c.Blocks[height-1].Hash, Time: old.Time, Txs: txs, Salt: c.salt}
		f.seal(c, b)
		c.Blocks = append(c.Blocks, b)
	}
	return nil
}

type EndpointRequest struct {
	Mode  string   `json:"mode"`
	Lag   int64    `json:"lag"`
	Hide  []string `json:"hide"`
	Alter []struct {
		TxID   string `json:"txid"`
		Amount string `json:"amount"`
	} `json:"alter"`
	RetryAfter int `json:"retry_after"`
}

func (f *Fake) SetEndpoint(network, name string, req EndpointRequest) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok || (name != "a" && name != "b") {
		return ErrBadRequest
	}
	switch req.Mode {
	case "ok", "down", "slow", "rate_limit", "error", "lag":
	default:
		return ErrBadRequest
	}
	ep := &Endpoint{Mode: req.Mode, Lag: req.Lag, Hide: map[string]bool{}, Alter: map[string]*big.Int{}, RetryAfter: req.RetryAfter}
	for _, h := range req.Hide {
		ep.Hide[h] = true
	}
	for _, a := range req.Alter {
		v, ok := new(big.Int).SetString(a.Amount, 10)
		if !ok {
			return ErrBadRequest
		}
		ep.Alter[a.TxID] = v
	}
	c.Endpoints[name] = ep
	return nil
}

func (f *Fake) SetFinality(network string, lag int64) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok || lag < 0 || lag > 1000 {
		return ErrBadRequest
	}
	c.FinalityLag = lag
	return nil
}

func (f *Fake) Calls() []Call {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Clone(f.calls)
}

func (f *Fake) record(network, endpoint, method, params string, status int) {
	if len(f.calls) >= 10000 {
		f.calls = f.calls[1:]
	}
	if len(params) > 200 {
		params = params[:200]
	}
	f.calls = append(f.calls, Call{Network: network, Endpoint: endpoint, Method: method, Params: params, Status: status})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	data, _ := json.Marshal(v)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_, _ = w.Write(data)
}

func (f *Fake) DataHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		parts := strings.SplitN(strings.TrimPrefix(r.URL.Path, "/"), "/", 3)
		if len(parts) < 2 {
			http.NotFound(w, r)
			return
		}
		network, epName := parts[0], parts[1]
		rest := "/"
		if len(parts) == 3 {
			rest += parts[2]
		}
		f.mu.Lock()
		c, ok := f.chains[network]
		if !ok || (epName != "a" && epName != "b") {
			f.mu.Unlock()
			http.NotFound(w, r)
			return
		}
		ep := c.Endpoints[epName]
		ep.Calls++
		mode, retry := ep.Mode, ep.RetryAfter
		f.mu.Unlock()
		switch mode {
		case "down":
			f.mu.Lock()
			f.record(network, epName, r.Method+" "+rest, "", 0)
			f.mu.Unlock()
			if hj, ok := w.(http.Hijacker); ok {
				if conn, _, err := hj.Hijack(); err == nil {
					_ = conn.Close()
					return
				}
			}
			w.WriteHeader(http.StatusBadGateway)
			return
		case "slow":
			select {
			case <-r.Context().Done():
			case <-time.After(30 * time.Second):
			}
			return
		case "rate_limit":
			f.mu.Lock()
			f.record(network, epName, r.Method+" "+rest, "", 429)
			f.mu.Unlock()
			if retry > 0 {
				w.Header().Set("Retry-After", strconv.Itoa(retry))
			}
			writeJSON(w, http.StatusTooManyRequests, map[string]any{"error": "rate limited"})
			return
		case "error":
			f.mu.Lock()
			f.record(network, epName, r.Method+" "+rest, "", 500)
			f.mu.Unlock()
			writeJSON(w, http.StatusInternalServerError, map[string]any{"error": "internal"})
			return
		}
		body := []byte{}
		if r.Body != nil {
			buf := make([]byte, 1<<20)
			n, _ := readFull(r, buf)
			body = buf[:n]
		}
		f.mu.Lock()
		defer f.mu.Unlock()
		status, out, raw := f.serveProtocol(c, ep, epName, r, rest, body)
		f.record(network, epName, r.Method+" "+rest, string(body), status)
		if raw != nil {
			w.Header().Set("Content-Type", "text/plain")
			w.WriteHeader(status)
			_, _ = w.Write(raw)
			return
		}
		writeJSON(w, status, out)
	})
}

func readFull(r *http.Request, buf []byte) (int, error) {
	n := 0
	for n < len(buf) {
		m, err := r.Body.Read(buf[n:])
		n += m
		if err != nil {
			return n, err
		}
	}
	return n, nil
}

func (f *Fake) serveProtocol(c *Chain, ep *Endpoint, name string, r *http.Request, rest string, body []byte) (int, any, []byte) {
	switch c.Network.Family {
	case registry.EVM:
		return f.serveEVM(c, ep, body)
	case registry.Tron:
		return f.serveTron(c, ep, r, rest, body)
	case registry.Solana:
		return f.serveSolana(c, ep, body)
	case registry.TON:
		if name == "a" {
			return f.serveToncenter(c, ep, r, rest)
		}
		return f.serveTonapi(c, ep, r, rest)
	case registry.UTXO:
		if name == "a" {
			return f.serveEsplora(c, ep, rest)
		}
		return f.serveBlockbook(c, ep, rest)
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}, nil
}

func (f *Fake) ControlHandler(token string) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !authorized(r, token) {
			http.NotFound(w, r)
			return
		}
		path := strings.Trim(r.URL.Path, "/")
		parts := strings.Split(path, "/")
		body := make([]byte, 1<<16)
		n, _ := readFull(r, body)
		body = body[:n]
		decode := func(v any) bool {
			if len(body) == 0 {
				body = []byte("{}")
			}
			if err := jsonx.Decode(body, jsonx.Request, v); err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return false
			}
			return true
		}
		switch {
		case r.Method == http.MethodPost && path == "reset":
			f.Reset()
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		case r.Method == http.MethodGet && path == "calls":
			writeJSON(w, http.StatusOK, map[string]any{"calls": f.Calls()})
		case len(parts) == 2 && r.Method == http.MethodPost && parts[1] == "mine":
			var req struct {
				Blocks int `json:"blocks"`
			}
			if !decode(&req) {
				return
			}
			if err := f.Mine(parts[0], req.Blocks); err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"head": f.Head(parts[0])})
		case len(parts) == 2 && r.Method == http.MethodPost && parts[1] == "transfers":
			var req TransferRequest
			if !decode(&req) {
				return
			}
			t, err := f.AddTransfer(parts[0], req)
			if err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"txid": t.TxID, "position": f.Position(parts[0], t), "height": t.Height})
		case len(parts) == 2 && r.Method == http.MethodPost && parts[1] == "reorg":
			var req struct {
				Depth int      `json:"depth"`
				Drop  []string `json:"drop"`
				Move  []string `json:"move"`
			}
			if !decode(&req) {
				return
			}
			if err := f.Reorg(parts[0], req.Depth, req.Drop, req.Move); err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"head": f.Head(parts[0])})
		case len(parts) == 2 && r.Method == http.MethodPost && parts[1] == "finality":
			var req struct {
				Lag int64 `json:"lag"`
			}
			if !decode(&req) {
				return
			}
			if err := f.SetFinality(parts[0], req.Lag); err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		case len(parts) == 3 && r.Method == http.MethodPost && parts[1] == "endpoints":
			var req EndpointRequest
			if !decode(&req) {
				return
			}
			if err := f.SetEndpoint(parts[0], parts[2], req); err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]any{"error": "bad request"})
				return
			}
			writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		case len(parts) == 2 && r.Method == http.MethodGet && parts[1] == "state":
			st, ok := f.State(parts[0])
			if !ok {
				http.NotFound(w, r)
				return
			}
			writeJSON(w, http.StatusOK, st)
		default:
			http.NotFound(w, r)
		}
	})
}

func authorized(r *http.Request, token string) bool {
	got := r.Header.Get("Authorization")
	want := "Bearer " + token
	if len(got) != len(want) || token == "" {
		return false
	}
	v := byte(0)
	for i := range got {
		v |= got[i] ^ want[i]
	}
	return v == 0
}

func (f *Fake) Head(network string) int64 {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.chains[network].Head()
}

func (f *Fake) Position(network string, t *Transfer) string {
	switch f.chains[network].Network.Family {
	case registry.EVM:
		if t.Asset == "USDT" || t.Asset == "USDC" {
			return "log:0"
		}
		return "tx:0"
	case registry.Tron:
		if t.Asset == "USDT" {
			return "ev:0"
		}
		return "tx:0"
	case registry.Solana:
		if t.Asset == "SOL" {
			return "acct:1"
		}
		return "acct:2"
	case registry.TON:
		if t.Asset == "USDT" {
			return "jt:0"
		}
		return "msg:0"
	}
	return "out:0"
}

func (f *Fake) State(network string) (map[string]any, bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	c, ok := f.chains[network]
	if !ok {
		return nil, false
	}
	var transfers []map[string]any
	for _, b := range c.Blocks {
		for _, t := range b.Txs {
			transfers = append(transfers, map[string]any{"txid": t.TxID, "asset": t.Asset, "to": t.To, "amount": t.Amount.String(),
				"height": b.Height})
		}
	}
	for _, t := range c.Mempool {
		transfers = append(transfers, map[string]any{"txid": t.TxID, "asset": t.Asset, "to": t.To, "amount": t.Amount.String(),
			"height": nil})
	}
	return map[string]any{"head": c.Head(), "finality_lag": c.FinalityLag, "transfers": transfers,
		"calls": map[string]int{"a": c.Endpoints["a"].Calls, "b": c.Endpoints["b"].Calls}}, true
}
