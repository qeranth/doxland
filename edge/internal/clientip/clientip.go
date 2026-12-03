package clientip

import (
	"bufio"
	"bytes"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/netip"
	"os"
	"slices"
	"strings"
	"sync"
	"time"
)

const (
	maxForwardedEntries = 64
	maxRangesFileBytes  = 1 << 20
	maxRanges           = 4096
	minV4Bits           = 8
	minV6Bits           = 20
	pepperBytes         = 32
)

type Pepper struct {
	Now  func() time.Time
	Rand io.Reader

	mu  sync.Mutex
	day int64
	key []byte
}

func (p *Pepper) currentLocked() []byte {
	day := p.Now().UTC().Unix() / 86400
	if p.key == nil || day != p.day {
		next := make([]byte, pepperBytes)
		if _, err := io.ReadFull(p.Rand, next); err != nil {
			panic("clientip: random source failed")
		}
		clear(p.key)
		p.key, p.day = next, day
	}
	return p.key
}

type Resolver struct {
	trusted []netip.Prefix
	outer   []netip.Prefix
	pepper  *Pepper
}

func NewResolver(trusted, outer []netip.Prefix, pepper *Pepper) *Resolver {
	return &Resolver{trusted: slices.Clone(trusted), outer: slices.Clone(outer), pepper: pepper}
}

func ParseCIDRList(list string) ([]netip.Prefix, error) {
	var out []netip.Prefix
	for item := range strings.SplitSeq(list, ",") {
		item = strings.TrimSpace(item)
		if item == "" {
			continue
		}
		p, err := parseCIDR(item)
		if err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, nil
}

var ErrRangesTooLarge = errors.New("trusted proxy ranges file is larger than 1 MiB or has too many entries")

func ParseCIDRFile(path string) ([]netip.Prefix, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, fmt.Errorf("open trusted proxy ranges: %w", err)
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, fmt.Errorf("stat trusted proxy ranges: %w", err)
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("trusted proxy ranges must be a regular file")
	}
	data, err := io.ReadAll(io.LimitReader(f, maxRangesFileBytes+1))
	if err != nil {
		return nil, fmt.Errorf("read trusted proxy ranges: %w", err)
	}
	if len(data) > maxRangesFileBytes {
		return nil, ErrRangesTooLarge
	}
	return ParseCIDRLines(bytes.NewReader(data))
}

func ParseCIDRLines(r io.Reader) ([]netip.Prefix, error) {
	var out []netip.Prefix
	sc := bufio.NewScanner(r)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		p, err := parseCIDR(line)
		if err != nil {
			return nil, err
		}
		if len(out) >= maxRanges {
			return nil, ErrRangesTooLarge
		}
		out = append(out, p)
	}
	if err := sc.Err(); err != nil {
		return nil, fmt.Errorf("read trusted proxy ranges: %w", err)
	}
	return out, nil
}

func parseCIDR(s string) (netip.Prefix, error) {
	p, err := netip.ParsePrefix(s)
	if err != nil {
		return netip.Prefix{}, errors.New("invalid CIDR")
	}
	if p.Addr().Zone() != "" || p.Masked() != p {
		return netip.Prefix{}, errors.New("invalid CIDR")
	}
	if p.Addr().Is4In6() {
		return netip.Prefix{}, errors.New("invalid CIDR")
	}
	if (p.Addr().Is4() && p.Bits() < minV4Bits) || (p.Addr().Is6() && p.Bits() < minV6Bits) {
		return netip.Prefix{}, errors.New("CIDR too broad to trust")
	}
	return p, nil
}

func Peer(remoteAddr string) (netip.Addr, bool) {
	ap, err := netip.ParseAddrPort(remoteAddr)
	if err != nil {
		return netip.Addr{}, false
	}
	a := ap.Addr()
	if a.Zone() != "" {
		return netip.Addr{}, false
	}
	return a.Unmap(), true
}

func containsAddr(prefixes []netip.Prefix, a netip.Addr) bool {
	for _, p := range prefixes {
		if p.Contains(a) {
			return true
		}
	}
	return false
}

func (r *Resolver) Trusted(a netip.Addr) bool {
	if !a.IsValid() {
		return false
	}
	a = a.Unmap()
	return containsAddr(r.trusted, a) || containsAddr(r.outer, a)
}

func (r *Resolver) InnerTrusted(a netip.Addr) bool {
	if !a.IsValid() {
		return false
	}
	return containsAddr(r.trusted, a.Unmap())
}

func ParseForwardedItem(item string) (netip.Addr, bool) {
	a, err := netip.ParseAddr(strings.Trim(item, " \t"))
	if err != nil || a.Zone() != "" {
		return netip.Addr{}, false
	}
	return a.Unmap(), true
}

func (r *Resolver) Resolve(peer netip.Addr, forwardedFor []string) netip.Addr {
	peer = peer.Unmap()
	if !r.Trusted(peer) {
		return peer
	}
	outerSeen := !containsAddr(r.trusted, peer)
	client := peer
	examined := 0
	for i := len(forwardedFor) - 1; i >= 0; i-- {
		rest := forwardedFor[i]
		for {
			cut := strings.LastIndexByte(rest, ',')
			a, ok := ParseForwardedItem(rest[cut+1:])
			examined++
			if !ok || examined > maxForwardedEntries {
				return client
			}
			switch {
			case containsAddr(r.trusted, a):
			case !outerSeen && containsAddr(r.outer, a):
				outerSeen = true
			default:
				return a
			}
			client = a
			if cut < 0 {
				break
			}
			rest = rest[:cut]
		}
	}
	return client
}

func Canonical(a netip.Addr) string {
	return a.Unmap().String()
}

var circuitRange = netip.MustParsePrefix("fc00:dead:beef:4dad::/96")

func Circuit(a netip.Addr) bool {
	return circuitRange.Contains(a)
}

func Subject(a netip.Addr) string {
	a = a.Unmap().WithZone("")
	if a.Is4() || Circuit(a) {
		return a.String()
	}
	return netip.PrefixFrom(a, 64).Masked().Addr().String()
}

func (r *Resolver) Hash(a netip.Addr) string {
	r.pepper.mu.Lock()
	defer r.pepper.mu.Unlock()
	return hash(r.pepper.currentLocked(), a)
}

func hash(key []byte, a netip.Addr) string {
	m := hmac.New(sha256.New, key)
	m.Write([]byte(Subject(a)))
	return hex.EncodeToString(m.Sum(nil)[:16])
}
