package pow

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

type powVectors struct {
	Valid []struct {
		Scope                   string `json:"scope"`
		Bits                    int    `json:"bits"`
		Exp                     int64  `json:"exp"`
		Challenge               string `json:"challenge"`
		SolutionNonce           string `json:"solution_nonce"`
		SolutionDigestHex       string `json:"solution_digest_hex"`
		SolutionLeadingZeroBits int    `json:"solution_leading_zero_bits"`
	} `json:"valid"`
	Invalid []struct {
		Reason          string `json:"reason"`
		Challenge       string `json:"challenge"`
		Nonce           string `json:"nonce"`
		DigestHex       string `json:"digest_hex"`
		LeadingZeroBits int    `json:"leading_zero_bits"`
	} `json:"invalid"`
}

func load(t *testing.T) powVectors {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "..", "docs", "vectors", "pow.json"))
	if err != nil {
		t.Fatal(err)
	}
	var v powVectors
	if err := json.Unmarshal(data, &v); err != nil {
		t.Fatal(err)
	}
	return v
}

func TestParseVectors(t *testing.T) {
	for _, v := range load(t).Valid {
		c, err := Parse(v.Challenge)
		if err != nil {
			t.Fatalf("parse %s: %v", v.Challenge, err)
		}
		if c.Scope != v.Scope || c.Bits != v.Bits || c.Exp != v.Exp || c.Raw != v.Challenge {
			t.Fatalf("parsed %+v", c)
		}
	}
}

func TestParseRejects(t *testing.T) {
	good := load(t).Valid[0].Challenge
	parts := strings.Split(good, ".")
	bad := []string{
		"",
		strings.Replace(good, "v1.", "v2.", 1),
		strings.Replace(good, ".paste.", ".comment.", 1),
		strings.Replace(good, ".16.", ".15.", 1),
		strings.Replace(good, ".16.", ".25.", 1),
		strings.Replace(good, ".16.", ".016.", 1),
		strings.Join(append(append([]string{}, parts[:3]...), "0793427200", parts[4], parts[5]), "."),
		good + ".x",
		good + "\n",
		" " + good,
		strings.Join(append(append([]string{}, parts[:5]...), parts[5][:len(parts[5])-1]+"/"), "."),
		strings.Join(append(append([]string{}, parts[:4]...), parts[4][:len(parts[4])-1]+"+", parts[5]), "."),
	}
	for _, raw := range bad {
		if _, err := Parse(raw); !errors.Is(err, ErrMalformed) {
			t.Fatalf("accepted %q", raw)
		}
	}
}

func TestVectorDigests(t *testing.T) {
	v := load(t)
	for _, item := range v.Valid {
		sum := sha256.Sum256([]byte(item.Challenge + ":" + item.SolutionNonce))
		if hex.EncodeToString(sum[:]) != item.SolutionDigestHex || LeadingZeroBits(sum[:]) != item.SolutionLeadingZeroBits {
			t.Fatalf("digest mismatch for %s", item.Challenge)
		}
		if !Check(item.Challenge, item.SolutionNonce, item.Bits) {
			t.Fatal("check failed")
		}
	}
	for _, item := range v.Invalid {
		if item.Reason != "insufficient_work" {
			continue
		}
		sum := sha256.Sum256([]byte(item.Challenge + ":" + item.Nonce))
		if hex.EncodeToString(sum[:]) != item.DigestHex || LeadingZeroBits(sum[:]) != item.LeadingZeroBits {
			t.Fatal("insufficient work digest mismatch")
		}
		if Check(item.Challenge, item.Nonce, 16) {
			t.Fatal("insufficient work accepted")
		}
	}
}

func TestSolveFindsFirstNonceSingleWorker(t *testing.T) {
	for _, item := range load(t).Valid {
		c, err := Parse(item.Challenge)
		if err != nil {
			t.Fatal(err)
		}
		nonce, err := Solve(context.Background(), c, Options{Workers: 1})
		if err != nil {
			t.Fatal(err)
		}
		if nonce != item.SolutionNonce {
			t.Fatalf("got %s want %s", nonce, item.SolutionNonce)
		}
	}
}

func TestSolveParallel(t *testing.T) {
	for _, item := range load(t).Valid {
		c, err := Parse(item.Challenge)
		if err != nil {
			t.Fatal(err)
		}
		var calls atomic.Int32
		nonce, err := Solve(context.Background(), c, Options{Workers: 4, Progress: func(uint64) { calls.Add(1) }})
		if err != nil {
			t.Fatal(err)
		}
		if !ValidNonce(nonce) || !Check(item.Challenge, nonce, item.Bits) {
			t.Fatalf("invalid parallel solution %s", nonce)
		}
	}
}

func TestSolveBudgetAndCancel(t *testing.T) {
	c := Challenge{Raw: "v1.paste.24.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg", Scope: "paste", Bits: 64}
	if _, err := Solve(context.Background(), c, Options{Workers: 2, MaxAttempts: 10_000}); !errors.Is(err, ErrExhausted) {
		t.Fatalf("budget: %v", err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	var reports atomic.Int32
	start := time.Now()
	_, err := Solve(ctx, c, Options{Workers: 2, Progress: func(uint64) { reports.Add(1) }})
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("cancel: %v", err)
	}
	if time.Since(start) > 5*time.Second {
		t.Fatal("cancellation was slow")
	}
}

func TestValidNonce(t *testing.T) {
	for _, ok := range []string{"0", "1", "11376", "18446744073709551615"} {
		if !ValidNonce(ok) {
			t.Fatalf("rejected %s", ok)
		}
	}
	for _, bad := range []string{"", "01", "-1", "+1", "1.0", "18446744073709551616", "99999999999999999999", " 1", "1a"} {
		if ValidNonce(bad) {
			t.Fatalf("accepted %s", bad)
		}
	}
}

func TestProgressReported(t *testing.T) {
	c := Challenge{Raw: "v1.paste.24.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg", Scope: "paste", Bits: 64}
	var last atomic.Uint64
	ctx, cancel := context.WithTimeout(context.Background(), 600*time.Millisecond)
	defer cancel()
	_, _ = Solve(ctx, c, Options{Workers: 1, Progress: func(h uint64) { last.Store(h) }})
	if last.Load() == 0 {
		t.Fatal("no progress reported")
	}
}

func FuzzParse(f *testing.F) {
	f.Add("v1.paste.16.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg")
	f.Add("v1.report.24.9999999999.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg")
	f.Fuzz(func(t *testing.T, in string) {
		c, err := Parse(in)
		if err != nil {
			return
		}
		if c.Raw != in || c.Bits < 16 || c.Bits > 24 || c.Exp < 1_000_000_000 {
			t.Fatalf("parsed %q into %+v", in, c)
		}
		switch c.Scope {
		case "paste", "report", "register":
		default:
			t.Fatalf("scope %q", c.Scope)
		}
	})
}
