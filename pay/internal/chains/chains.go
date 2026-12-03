package chains

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math/big"
	"strconv"
	"sync/atomic"
	"time"

	"doxland/pay/internal/registry"
	"doxland/pay/internal/upstream"
)

const (
	A = 0
	B = 1
)

var (
	ErrNotFound    = errors.New("chains: transaction not found")
	ErrUnsupported = errors.New("chains: not supported")
	ErrProof       = errors.New("chains: proof verification failed")
	ErrDegraded    = errors.New("chains: endpoint lists disagree")
)

type Head struct {
	Height    int64
	Finalized int64
	Hash      string
}

type Observation struct {
	Asset         string
	Position      string
	To            string
	Amount        *big.Int
	Memo          *string
	Keys          []string
	Height        *int64
	BlockHash     *string
	BlockTime     *time.Time
	Final         bool
	Confirmations int
	NoBlock       bool
}

func (o Observation) Same(p Observation) bool {
	if o.Asset != p.Asset || o.Position != p.Position || o.To != p.To || o.Amount == nil || p.Amount == nil ||
		o.Amount.Cmp(p.Amount) != 0 {
		return false
	}
	if (o.Memo == nil) != (p.Memo == nil) || (o.Memo != nil && *o.Memo != *p.Memo) {
		return false
	}
	if o.NoBlock || p.NoBlock {
		return true
	}
	if (o.Height == nil) != (p.Height == nil) || (o.Height != nil && *o.Height != *p.Height) {
		return false
	}
	if (o.BlockHash == nil) != (p.BlockHash == nil) || (o.BlockHash != nil && *o.BlockHash != *p.BlockHash) {
		return false
	}
	return true
}

type Found struct {
	TxID         string
	Obs          Observation
	Unattributed bool
}

type Ref struct {
	TxID     string
	Position string
	Height   *int64
	To       string
	Amount   *big.Int
}

type Watch struct {
	Network   string
	Addresses []string
	Assets    []registry.Asset
}

type Cursors interface {
	Get(ctx context.Context, stream string) (position string, state map[string]any, ok bool, err error)
	Set(ctx context.Context, stream, position string, state map[string]any) error
}

type Chain interface {
	Network() string
	Head(ctx context.Context, list int) (Head, error)
	Scan(ctx context.Context, w Watch, cur Cursors, head Head) ([]Found, error)
	Fetch(ctx context.Context, list int, ref Ref, w Watch, head Head) ([]Observation, error)
	BlockHash(ctx context.Context, list int, height int64) (string, error)
	Rewind(ctx context.Context, w Watch, cur Cursors, from int64) error
	Lists() [2]*upstream.List
}

type rpcRequest struct {
	JSONRPC string `json:"jsonrpc"`
	ID      int64  `json:"id"`
	Method  string `json:"method"`
	Params  []any  `json:"params"`
}

type rpcResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.Number     `json:"id"`
	Result  json.RawMessage `json:"result"`
	Error   *struct {
		Code    json.Number `json:"code"`
		Message string      `json:"message"`
	} `json:"error"`
}

var rpcID atomic.Int64

type RPCError struct{ Code string }

func (e *RPCError) Error() string { return "chains: rpc error " + e.Code }

func RPC(ctx context.Context, l *upstream.List, method string, params []any, out any) error {
	id := rpcID.Add(1)
	body, err := json.Marshal(rpcRequest{JSONRPC: "2.0", ID: id, Method: method, Params: params})
	if err != nil {
		return err
	}
	var resp rpcResponse
	if err := l.PostJSON(ctx, "", body, &resp); err != nil {
		return err
	}
	if resp.JSONRPC != "2.0" || resp.ID.String() != strconv.FormatInt(id, 10) {
		return upstream.Malformed()
	}
	if resp.Error != nil {
		if resp.Error.Code.String() == "-32005" || resp.Error.Code.String() == "429" {
			return &upstream.Error{Kind: upstream.KindRateLimited}
		}
		return &RPCError{Code: resp.Error.Code.String()}
	}
	if out == nil {
		return nil
	}
	if len(resp.Result) == 0 {
		return upstream.Malformed()
	}
	return upstream.DecodeStrict(resp.Result, out)
}

func IsNull(raw json.RawMessage) bool { return string(raw) == "null" || len(raw) == 0 }

func Ptr[T any](v T) *T { return &v }

func StreamKey(prefix, addr string) string {
	sum := sha256.Sum256([]byte(addr))
	return prefix + ":" + hex.EncodeToString(sum[:])
}
