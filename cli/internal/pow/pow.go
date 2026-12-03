package pow

import (
	"context"
	"crypto/sha256"
	"encoding"
	"errors"
	"math/bits"
	"regexp"
	"runtime"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

type Challenge struct {
	Raw   string
	Scope string
	Bits  int
	Exp   int64
}

var (
	ErrMalformed = errors.New("pow: malformed challenge")
	ErrExhausted = errors.New("pow: no solution within the attempt budget")
	pattern      = regexp.MustCompile(`^v1\.(paste|report|register)\.(1[6-9]|2[0-4])\.([1-9][0-9]{9})\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}$`)
	noncePattern = regexp.MustCompile(`^(0|[1-9][0-9]{0,19})$`)
)

const MaxAttempts uint64 = 1 << 36

func Parse(raw string) (Challenge, error) {
	m := pattern.FindStringSubmatch(raw)
	if m == nil {
		return Challenge{}, ErrMalformed
	}
	b, err := strconv.Atoi(m[2])
	if err != nil {
		return Challenge{}, ErrMalformed
	}
	exp, err := strconv.ParseInt(m[3], 10, 64)
	if err != nil {
		return Challenge{}, ErrMalformed
	}
	return Challenge{Raw: raw, Scope: m[1], Bits: b, Exp: exp}, nil
}

func LeadingZeroBits(digest []byte) int {
	n := 0
	for _, b := range digest {
		if b == 0 {
			n += 8
			continue
		}
		return n + bits.LeadingZeros8(b)
	}
	return n
}

func ValidNonce(nonce string) bool {
	if !noncePattern.MatchString(nonce) {
		return false
	}
	_, err := strconv.ParseUint(nonce, 10, 64)
	return err == nil
}

func Check(challenge, nonce string, need int) bool {
	if !ValidNonce(nonce) {
		return false
	}
	sum := sha256.Sum256([]byte(challenge + ":" + nonce))
	return LeadingZeroBits(sum[:]) >= need
}

type midstate struct {
	state []byte
}

func newMidstate(prefix []byte) (midstate, error) {
	h := sha256.New()
	h.Write(prefix)
	m, ok := h.(encoding.BinaryMarshaler)
	if !ok {
		return midstate{}, errors.New("pow: hash state not exportable")
	}
	state, err := m.MarshalBinary()
	if err != nil {
		return midstate{}, err
	}
	return midstate{state: state}, nil
}

type Options struct {
	Workers     int
	MaxAttempts uint64
	Progress    func(hashes uint64)
}

func Solve(ctx context.Context, c Challenge, opts Options) (string, error) {
	workers := opts.Workers
	if workers <= 0 {
		workers = runtime.GOMAXPROCS(0)
	}
	budget := opts.MaxAttempts
	if budget == 0 {
		budget = MaxAttempts
	}
	prefix := []byte(c.Raw + ":")
	mid, err := newMidstate(prefix)
	if err != nil {
		return "", err
	}
	parent := ctx
	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	var (
		hashes atomic.Uint64
		once   sync.Once
		found  string
		wg     sync.WaitGroup
	)
	for w := range workers {
		wg.Add(1)
		go func(start uint64) {
			defer wg.Done()
			h := sha256.New()
			u, ok := h.(encoding.BinaryUnmarshaler)
			if !ok {
				return
			}
			buf := make([]byte, 0, 24)
			sum := make([]byte, 0, sha256.Size)
			var local uint64
			for n := start; n < budget; n += uint64(workers) {
				if err := u.UnmarshalBinary(mid.state); err != nil {
					return
				}
				buf = strconv.AppendUint(buf[:0], n, 10)
				h.Write(buf)
				sum = h.Sum(sum[:0])
				local++
				if LeadingZeroBits(sum) >= c.Bits {
					once.Do(func() {
						found = string(buf)
						cancel()
					})
					hashes.Add(local)
					return
				}
				if local&4095 == 0 {
					hashes.Add(4096)
					local = 0
					if ctx.Err() != nil {
						return
					}
				}
			}
			hashes.Add(local)
		}(uint64(w))
	}
	done := make(chan struct{})
	go func() {
		wg.Wait()
		close(done)
	}()
	var reporter sync.WaitGroup
	if opts.Progress != nil {
		reporter.Add(1)
		go func() {
			defer reporter.Done()
			reportProgress(done, &hashes, opts.Progress)
		}()
	}
	<-done
	reporter.Wait()
	if found != "" {
		return found, nil
	}
	if err := parent.Err(); err != nil {
		return "", err
	}
	return "", ErrExhausted
}

func reportProgress(done <-chan struct{}, hashes *atomic.Uint64, report func(uint64)) {
	ticker := time.NewTicker(250 * time.Millisecond)
	defer ticker.Stop()
	for {
		select {
		case <-done:
			return
		case <-ticker.C:
			select {
			case <-done:
				return
			default:
				report(hashes.Load())
			}
		}
	}
}
