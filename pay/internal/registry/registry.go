package registry

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"math/big"
	"slices"
	"strconv"
	"strings"
	"time"

	"doxland/pay/internal/address"
	"doxland/pay/internal/money"
)

type Family string

const (
	EVM    Family = "evm"
	Tron   Family = "tron"
	Solana Family = "solana"
	TON    Family = "ton"
	UTXO   Family = "utxo"
)

type Network struct {
	Code           string
	Name           string
	Family         Family
	ChainID        int64
	MinCents       int64
	ConfirmMinutes int
	DustCents      int64
	ReorgWindow    int64
	MinDepth       int64
	Confirmations  int64
	Poll           time.Duration
}

type Asset struct {
	Key      string
	Network  string
	Code     string
	Decimals int
	Contract string
	Canon    string
	Stable   bool
	Native   bool
}

var Networks = []Network{
	{Code: "bitcoin", Name: "Bitcoin", Family: UTXO, MinCents: 500, ConfirmMinutes: 30, DustCents: 100, ReorgWindow: 12, Confirmations: 2, Poll: 60 * time.Second},
	{Code: "litecoin", Name: "Litecoin", Family: UTXO, MinCents: 200, ConfirmMinutes: 20, DustCents: 10, ReorgWindow: 24, Confirmations: 6, Poll: 60 * time.Second},
	{Code: "ethereum", Name: "Ethereum", Family: EVM, ChainID: 1, MinCents: 500, ConfirmMinutes: 15, DustCents: 50, ReorgWindow: 128, Poll: 12 * time.Second},
	{Code: "bsc", Name: "BNB Smart Chain", Family: EVM, ChainID: 56, MinCents: 100, ConfirmMinutes: 2, DustCents: 10, ReorgWindow: 128, MinDepth: 15, Poll: 6 * time.Second},
	{Code: "polygon", Name: "Polygon", Family: EVM, ChainID: 137, MinCents: 100, ConfirmMinutes: 5, DustCents: 10, ReorgWindow: 256, MinDepth: 32, Poll: 6 * time.Second},
	{Code: "arbitrum", Name: "Arbitrum One", Family: EVM, ChainID: 42161, MinCents: 100, ConfirmMinutes: 20, DustCents: 10, ReorgWindow: 512, Poll: 6 * time.Second},
	{Code: "base", Name: "Base", Family: EVM, ChainID: 8453, MinCents: 100, ConfirmMinutes: 20, DustCents: 10, ReorgWindow: 512, Poll: 6 * time.Second},
	{Code: "tron", Name: "TRON", Family: Tron, MinCents: 100, ConfirmMinutes: 2, DustCents: 10, Poll: 6 * time.Second},
	{Code: "solana", Name: "Solana", Family: Solana, MinCents: 100, ConfirmMinutes: 1, DustCents: 10, Poll: 6 * time.Second},
	{Code: "ton", Name: "TON", Family: TON, MinCents: 100, ConfirmMinutes: 1, DustCents: 10, Poll: 6 * time.Second},
}

var builtin = []Asset{
	{Key: "bitcoin.BTC", Network: "bitcoin", Code: "BTC", Decimals: 8, Native: true},
	{Key: "litecoin.LTC", Network: "litecoin", Code: "LTC", Decimals: 8, Native: true},
	{Key: "ethereum.ETH", Network: "ethereum", Code: "ETH", Decimals: 18, Native: true},
	{Key: "ethereum.USDT", Network: "ethereum", Code: "USDT", Decimals: 6, Contract: "0xdAC17F958D2ee523a2206206994597C13D831ec7", Stable: true},
	{Key: "ethereum.USDC", Network: "ethereum", Code: "USDC", Decimals: 6, Contract: "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48", Stable: true},
	{Key: "bsc.BNB", Network: "bsc", Code: "BNB", Decimals: 18, Native: true},
	{Key: "bsc.USDT", Network: "bsc", Code: "USDT", Decimals: 18, Contract: "0x55d398326f99059fF775485246999027B3197955", Stable: true},
	{Key: "bsc.USDC", Network: "bsc", Code: "USDC", Decimals: 18, Contract: "0x8AC76a51cc950d9822D68b83fE1Ad97B32Cd580d", Stable: true},
	{Key: "polygon.POL", Network: "polygon", Code: "POL", Decimals: 18, Native: true},
	{Key: "polygon.USDT", Network: "polygon", Code: "USDT", Decimals: 6, Contract: "0xc2132D05D31c914a87C6611C10748AEb04B58e8F", Stable: true},
	{Key: "polygon.USDC", Network: "polygon", Code: "USDC", Decimals: 6, Contract: "0x3c499c542cEF5E3811e1192ce70d8cC03d5c3359", Stable: true},
	{Key: "arbitrum.ETH", Network: "arbitrum", Code: "ETH", Decimals: 18, Native: true},
	{Key: "arbitrum.USDT", Network: "arbitrum", Code: "USDT", Decimals: 6, Contract: "0xFd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9", Stable: true},
	{Key: "arbitrum.USDC", Network: "arbitrum", Code: "USDC", Decimals: 6, Contract: "0xaf88d065e77c8cC2239327C5EDb3A432268e5831", Stable: true},
	{Key: "base.ETH", Network: "base", Code: "ETH", Decimals: 18, Native: true},
	{Key: "base.USDT", Network: "base", Code: "USDT", Decimals: 6, Stable: true},
	{Key: "base.USDC", Network: "base", Code: "USDC", Decimals: 6, Contract: "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913", Stable: true},
	{Key: "tron.TRX", Network: "tron", Code: "TRX", Decimals: 6, Native: true},
	{Key: "tron.USDT", Network: "tron", Code: "USDT", Decimals: 6, Contract: "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t", Stable: true},
	{Key: "solana.SOL", Network: "solana", Code: "SOL", Decimals: 9, Native: true},
	{Key: "solana.USDT", Network: "solana", Code: "USDT", Decimals: 6, Contract: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", Stable: true},
	{Key: "solana.USDC", Network: "solana", Code: "USDC", Decimals: 6, Contract: "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", Stable: true},
	{Key: "ton.TON", Network: "ton", Code: "TON", Decimals: 9, Native: true},
	{Key: "ton.USDT", Network: "ton", Code: "USDT", Decimals: 6, Contract: "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs", Stable: true},
}

var AssetCodes = []string{"BTC", "LTC", "ETH", "BNB", "POL", "TRX", "SOL", "TON", "USDT", "USDC"}

func IsStableCode(code string) bool { return code == "USDT" || code == "USDC" }

type Registry struct {
	assets   []Asset
	byKey    map[string]int
	byNet    map[string]int
	extraFPs map[string]string
}

var ErrExtraToken = errors.New("registry: extra token refused")

func New(extra string) (*Registry, error) {
	r := &Registry{assets: slices.Clone(builtin), byKey: map[string]int{}, byNet: map[string]int{}, extraFPs: map[string]string{}}
	for i, a := range r.assets {
		r.byKey[a.Key] = i
		if a.Contract != "" {
			canon, err := CanonicalContract(a.Network, a.Contract)
			if err != nil {
				return nil, fmt.Errorf("registry: built-in contract of %s does not parse", a.Key)
			}
			r.assets[i].Canon = canon
		}
	}
	for i, n := range Networks {
		r.byNet[n.Code] = i
	}
	if strings.TrimSpace(extra) == "" {
		return r, nil
	}
	for item := range strings.SplitSeq(extra, ",") {
		parts := strings.Split(strings.TrimSpace(item), ":")
		if len(parts) != 3 {
			return nil, ErrExtraToken
		}
		if err := r.addToken(parts[0], parts[1], parts[2]); err != nil {
			return nil, err
		}
	}
	return r, nil
}

func (r *Registry) addToken(key, contract, decimals string) error {
	i, ok := r.byKey[key]
	if !ok || r.assets[i].Native || r.assets[i].Contract != "" {
		return ErrExtraToken
	}
	d, err := strconv.Atoi(decimals)
	if err != nil || d < 0 || d > 18 || strconv.Itoa(d) != decimals {
		return ErrExtraToken
	}
	canon, err := CanonicalContract(r.assets[i].Network, contract)
	if err != nil {
		return ErrExtraToken
	}
	if d < 6 && r.assets[i].Stable {
		return ErrExtraToken
	}
	r.assets[i].Contract = canon
	r.assets[i].Canon = canon
	r.assets[i].Decimals = d
	r.extraFPs[key] = address.Fingerprint("token", key, canon)
	return nil
}

func CanonicalContract(network, contract string) (string, error) {
	return address.Canonical(network, contract)
}

func (r *Registry) ExtraTokens() map[string]string {
	out := map[string]string{}
	for k, v := range r.extraFPs {
		out[k] = v
	}
	return out
}

func (r *Registry) Asset(key string) (Asset, bool) {
	i, ok := r.byKey[key]
	if !ok {
		return Asset{}, false
	}
	return r.assets[i], true
}

func (r *Registry) Pair(network, code string) (Asset, bool) {
	return r.Asset(network + "." + code)
}

func (r *Registry) Usable(a Asset) bool {
	return a.Native || a.Contract != ""
}

func (r *Registry) Assets() []Asset { return slices.Clone(r.assets) }

func (r *Registry) NetworkAssets(network string) []Asset {
	var out []Asset
	for _, a := range r.assets {
		if a.Network == network {
			out = append(out, a)
		}
	}
	return out
}

func (r *Registry) TokenByContract(network, contractMatching string) (Asset, bool) {
	for _, a := range r.assets {
		if a.Network == network && a.Canon != "" && address.Matching(network, a.Canon) == contractMatching {
			return a, true
		}
	}
	return Asset{}, false
}

func NetworkByCode(code string) (Network, bool) {
	for _, n := range Networks {
		if n.Code == code {
			return n, true
		}
	}
	return Network{}, false
}

func IsNetwork(code string) bool {
	_, ok := NetworkByCode(code)
	return ok
}

func IsAccountChain(network string) bool {
	n, ok := NetworkByCode(network)
	return ok && n.Family != UTXO
}

func PairKeys() []string {
	out := make([]string, 0, len(builtin))
	for _, a := range builtin {
		out = append(out, a.Key)
	}
	return out
}

func SuffixUnit(a Asset) *big.Int {
	switch {
	case a.Stable:
		return money.Pow10(a.Decimals - 6)
	case a.Code == "ETH" || a.Code == "BNB" || a.Code == "POL":
		return money.Pow10(9)
	case a.Code == "TON":
		return big.NewInt(1000)
	default:
		return big.NewInt(1)
	}
}

func Digest() string {
	h := sha256.New()
	for _, n := range Networks {
		fmt.Fprintf(h, "network|%s|%s|%s|%d|%d|%d|%d|%d|%d|%d|%d\n", n.Code, n.Name, n.Family, n.ChainID, n.MinCents,
			n.ConfirmMinutes, n.DustCents, n.ReorgWindow, n.MinDepth, n.Confirmations, n.Poll/time.Second)
	}
	for _, a := range builtin {
		fmt.Fprintf(h, "asset|%s|%s|%s|%d|%s|%t|%t\n", a.Key, a.Network, a.Code, a.Decimals, a.Contract, a.Stable, a.Native)
	}
	return hex.EncodeToString(h.Sum(nil))
}

func (r *Registry) Show() string {
	var sb strings.Builder
	for _, a := range r.assets {
		n, _ := NetworkByCode(a.Network)
		contract, fp := "-", "-"
		if a.Contract != "" {
			contract = a.Contract
			fp = address.Fingerprint("token", a.Key, a.Canon)
		}
		chain := "-"
		if n.ChainID != 0 {
			chain = strconv.FormatInt(n.ChainID, 10)
		}
		fmt.Fprintf(&sb, "%-14s decimals=%-2d chain=%-5s contract=%s fingerprint=%s\n", a.Key, a.Decimals, chain, contract, fp)
	}
	fmt.Fprintf(&sb, "digest %s\n", Digest())
	return sb.String()
}
