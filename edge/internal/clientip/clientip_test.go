package clientip

import (
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

type ipVector struct {
	IP      string `json:"ip"`
	Subject string `json:"subject"`
	IPHash  string `json:"ip_hash"`
}

type hmacVectors struct {
	IPPepperHex string     `json:"ip_pepper_hex"`
	IPHashes    []ipVector `json:"ip_hashes"`
}

func loadVectors(t *testing.T) hmacVectors {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("..", "..", "..", "docs", "vectors", "hmac.json"))
	if err != nil {
		t.Fatalf("read vectors: %v", err)
	}
	var v hmacVectors
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatalf("decode vectors: %v", err)
	}
	if len(v.IPHashes) == 0 {
		t.Fatal("no ip hash vectors")
	}
	return v
}

func mustResolver(t *testing.T, cidrs string) *Resolver {
	t.Helper()
	return mustLayeredResolver(t, cidrs, "")
}

func mustLayeredResolver(t *testing.T, cidrs, outerLines string) *Resolver {
	t.Helper()
	trusted, err := ParseCIDRList(cidrs)
	if err != nil {
		t.Fatalf("parse cidrs: %v", err)
	}
	outer, err := ParseCIDRLines(strings.NewReader(outerLines))
	if err != nil {
		t.Fatalf("parse outer ranges: %v", err)
	}
	return NewResolver(trusted, outer, testPepper(bytes.Repeat([]byte{0xab}, 32), time.Now))
}

func testPepper(first []byte, now func() time.Time) *Pepper {
	return &Pepper{Now: now, Rand: io.MultiReader(bytes.NewReader(first), rand.Reader)}
}

func TestHashVectors(t *testing.T) {
	v := loadVectors(t)
	key, err := hex.DecodeString(v.IPPepperHex)
	if err != nil {
		t.Fatal(err)
	}
	r := NewResolver(nil, nil, testPepper(key, time.Now))
	for _, c := range v.IPHashes {
		a, err := netip.ParseAddr(c.IP)
		if err != nil {
			t.Fatalf("parse %s: %v", c.IP, err)
		}
		if got := Subject(a); got != c.Subject {
			t.Errorf("subject(%s) = %s, want %s", c.IP, got, c.Subject)
		}
		if got := r.Hash(a); got != c.IPHash {
			t.Errorf("hash(%s) = %s, want %s", c.IP, got, c.IPHash)
		}
	}
}

func TestCanonical(t *testing.T) {
	cases := map[string]string{
		"::ffff:192.0.2.1":        "192.0.2.1",
		"2001:DB8:0:0:0:0:0:1":    "2001:db8::1",
		"2001:db8:0:1:1:1:1:1":    "2001:db8:0:1:1:1:1:1",
		"2001:0:0:1:0:0:0:1":      "2001:0:0:1::1",
		"198.51.100.200":          "198.51.100.200",
		"fe80:0000:0000:0000::0a": "fe80::a",
	}
	for in, want := range cases {
		a := netip.MustParseAddr(in)
		if got := Canonical(a); got != want {
			t.Errorf("canonical(%s) = %s, want %s", in, got, want)
		}
	}
}

func TestCircuitAddressesAreTheirOwnSubject(t *testing.T) {
	circuits := map[string]string{
		"fc00:dead:beef:4dad::12:3456":            "fc00:dead:beef:4dad::12:3456",
		"fc00:dead:beef:4dad::ffff:fffe":          "fc00:dead:beef:4dad::ffff:fffe",
		"FC00:DEAD:BEEF:4DAD:0000:0000:0000:0001": "fc00:dead:beef:4dad::1",
		"fc00:dead:beef:4dad::":                   "fc00:dead:beef:4dad::",
		"fc00:dead:beef:4dad:0:0:ffff:ffff":       "fc00:dead:beef:4dad::ffff:ffff",
	}
	for in, want := range circuits {
		a := netip.MustParseAddr(in)
		if !Circuit(a) || Subject(a) != want {
			t.Errorf("%s: circuit %v subject %s", in, Circuit(a), Subject(a))
		}
	}
	others := map[string]string{
		"fc00:dead:beef:4dad:0:1:2:3":      "fc00:dead:beef:4dad::",
		"fc00:dead:beef:4dad:1::":          "fc00:dead:beef:4dad::",
		"fc00:dead:beef:4dac::12:3456":     "fc00:dead:beef:4dac::",
		"fd00:dead:beef:4dad::1":           "fd00:dead:beef:4dad::",
		"::ffff:203.0.113.7":               "203.0.113.7",
		"2001:db8:1:2:aaaa:bbbb:cccc:dddd": "2001:db8:1:2::",
		"203.0.113.7":                      "203.0.113.7",
	}
	for in, want := range others {
		a := netip.MustParseAddr(in)
		if Circuit(a) || Subject(a) != want {
			t.Errorf("%s: circuit %v subject %s", in, Circuit(a), Subject(a))
		}
	}
	if Circuit(netip.MustParseAddr("fc00:dead:beef:4dad::1%eth0")) || Circuit(netip.Addr{}) {
		t.Error("a zoned or invalid address counted as a circuit")
	}
	r := mustResolver(t, "")
	one, two := netip.MustParseAddr("fc00:dead:beef:4dad::1:1"), netip.MustParseAddr("fc00:dead:beef:4dad::1:2")
	if r.Hash(one) == r.Hash(two) {
		t.Error("two circuits share one hash")
	}
}

func TestPepperIsRandomPerProcessAndChangesEveryUTCDay(t *testing.T) {
	day := time.Date(2026, 11, 4, 23, 59, 59, 0, time.UTC)
	now := day
	a := NewResolver(nil, nil, &Pepper{Now: func() time.Time { return now }, Rand: rand.Reader})
	b := NewResolver(nil, nil, &Pepper{Now: func() time.Time { return now }, Rand: rand.Reader})
	ip := netip.MustParseAddr("198.51.100.7")
	first := a.Hash(ip)
	if a.Hash(ip) != first || b.Hash(ip) == first {
		t.Fatal("hashes must be stable within a process and differ between processes")
	}
	if a.Hash(netip.MustParseAddr("198.51.100.8")) == first {
		t.Fatal("different addresses must hash differently")
	}
	now = day.Add(2 * time.Second)
	if a.Hash(ip) == first {
		t.Fatal("the pepper must change at midnight UTC")
	}
	old := a.pepper.key
	now = now.Add(24 * time.Hour)
	_ = a.Hash(ip)
	for _, c := range old {
		if c != 0 {
			t.Fatal("the previous day's pepper must be wiped")
		}
	}
}

func TestParseCIDRList(t *testing.T) {
	got, err := ParseCIDRList(" 127.0.0.1/32 , ,10.0.0.0/8,2001:db8::/32 ")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if len(got) != 3 {
		t.Fatalf("got %d prefixes", len(got))
	}
	empty, err := ParseCIDRList("")
	if err != nil || len(empty) != 0 {
		t.Fatalf("empty list: %v %v", empty, err)
	}
	for _, bad := range []string{"10.0.0.1/8", "10.0.0.0", "nonsense", "10.0.0.0/33", "fe80::/64%eth0", "::ffff:10.0.0.0/104"} {
		if _, err := ParseCIDRList(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestParseCIDRLines(t *testing.T) {
	got, err := ParseCIDRLines(strings.NewReader("173.245.48.0/20\n\n2400:cb00::/32\r\n"))
	if err != nil || len(got) != 2 {
		t.Fatalf("got %v %v", got, err)
	}
	if _, err := ParseCIDRLines(strings.NewReader("173.245.48.0/20\n# comment\n")); err == nil {
		t.Fatal("garbage line accepted")
	}
}

func TestPeer(t *testing.T) {
	a, ok := Peer("127.0.0.1:5000")
	if !ok || a.String() != "127.0.0.1" {
		t.Fatalf("peer v4: %v %v", a, ok)
	}
	a, ok = Peer("[::ffff:10.1.2.3]:80")
	if !ok || a.String() != "10.1.2.3" {
		t.Fatalf("peer mapped: %v %v", a, ok)
	}
	for _, bad := range []string{"", "127.0.0.1", "[fe80::1%eth0]:80", "example.com:80"} {
		if _, ok := Peer(bad); ok {
			t.Errorf("peer %q accepted", bad)
		}
	}
}

func TestResolveUntrustedPeerIgnoresForwarded(t *testing.T) {
	r := mustResolver(t, "")
	peer := netip.MustParseAddr("127.0.0.1")
	got := r.Resolve(peer, []string{"203.0.113.9"})
	if got != peer {
		t.Fatalf("got %v, want peer", got)
	}
}

func TestResolveTrustedChain(t *testing.T) {
	r := mustResolver(t, "127.0.0.1/32,173.245.48.0/20")
	peer := netip.MustParseAddr("127.0.0.1")
	cases := []struct {
		xff  []string
		want string
	}{
		{[]string{"198.51.100.1, 203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{[]string{"198.51.100.1", "203.0.113.5"}, "203.0.113.5"},
		{[]string{"203.0.113.5,173.245.48.1,173.245.48.2"}, "203.0.113.5"},
		{[]string{"::ffff:203.0.113.77"}, "203.0.113.77"},
		{[]string{"173.245.48.1, 173.245.48.2"}, "173.245.48.1"},
		{nil, "127.0.0.1"},
		{[]string{""}, "127.0.0.1"},
		{[]string{"203.0.113.5,"}, "127.0.0.1"},
		{[]string{"203.0.113.5:443"}, "127.0.0.1"},
		{[]string{"unknown"}, "127.0.0.1"},
		{[]string{"fe80::1%eth0"}, "127.0.0.1"},
		{[]string{"[2001:db8::1]"}, "127.0.0.1"},
		{[]string{"2001:db8::7"}, "2001:db8::7"},
	}
	for _, c := range cases {
		if got := r.Resolve(peer, c.xff); got.String() != c.want {
			t.Errorf("resolve(%q) = %v, want %s", c.xff, got, c.want)
		}
	}
}

func TestResolveBoundsTrustedHops(t *testing.T) {
	r := mustResolver(t, "127.0.0.1/32,10.0.0.0/8")
	peer := netip.MustParseAddr("127.0.0.1")
	chain := func(trustedHops int) []string {
		parts := []string{"203.0.113.1"}
		for range trustedHops {
			parts = append(parts, "10.0.0.1")
		}
		return []string{strings.Join(parts, ",")}
	}
	if got := r.Resolve(peer, chain(maxForwardedEntries)); got.String() != "10.0.0.1" {
		t.Fatalf("entry beyond the hop budget used: %v", got)
	}
	if got := r.Resolve(peer, chain(maxForwardedEntries-1)); got.String() != "203.0.113.1" {
		t.Fatalf("client within the hop budget not found: %v", got)
	}
}

func TestResolveOuterRangesCountOnce(t *testing.T) {
	r := mustLayeredResolver(t, "127.0.0.1/32", "173.245.48.0/20\n2a06:98c0::/29\n")
	apache := netip.MustParseAddr("127.0.0.1")
	cases := []struct {
		peer netip.Addr
		xff  []string
		want string
	}{
		{apache, []string{"198.51.100.1, 203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{apache, []string{"198.51.100.66, 2a06:98c0:3600::103, 173.245.48.10"}, "2a06:98c0:3600::103"},
		{apache, []string{"198.51.100.66, 173.245.48.20, 173.245.48.10"}, "173.245.48.20"},
		{apache, []string{"198.51.100.66", "173.245.48.20", "173.245.48.10"}, "173.245.48.20"},
		{netip.MustParseAddr("173.245.48.10"), []string{"198.51.100.66, 2a06:98c0:3600::103"}, "2a06:98c0:3600::103"},
		{netip.MustParseAddr("173.245.48.10"), []string{"198.51.100.66, 203.0.113.5"}, "203.0.113.5"},
	}
	for _, c := range cases {
		if got := r.Resolve(c.peer, c.xff); got.String() != c.want {
			t.Errorf("resolve(%v, %q) = %v, want %s", c.peer, c.xff, got, c.want)
		}
	}
}

func TestResolveIgnoresClientInputLeftOfTrustedHops(t *testing.T) {
	r := mustLayeredResolver(t, "127.0.0.1/32", "173.245.48.0/20\n")
	peer := netip.MustParseAddr("127.0.0.1")
	junk := strings.Repeat("198.51.100.9,", 2*maxForwardedEntries)
	cases := []struct {
		xff  []string
		want string
	}{
		{[]string{"garbage, 203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{[]string{"garbage", "203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{[]string{",,unknown,[::1]:80, 203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{[]string{junk + "203.0.113.5, 173.245.48.10"}, "203.0.113.5"},
		{[]string{"203.0.113.5, garbage, 173.245.48.10"}, "173.245.48.10"},
		{[]string{"203.0.113.5, 173.245.48.10, garbage"}, "127.0.0.1"},
	}
	for _, c := range cases {
		if got := r.Resolve(peer, c.xff); got.String() != c.want {
			t.Errorf("resolve(%.60q) = %v, want %s", c.xff, got, c.want)
		}
	}
}

func FuzzResolve(f *testing.F) {
	f.Add("127.0.0.1:1", "203.0.113.1, 173.245.48.1")
	f.Add("10.0.0.1:9", "::ffff:1.2.3.4")
	f.Add("[2001:db8::1]:80", "2001:db8::2,,")
	f.Add("127.0.0.1:1", "fe80::1%25eth0")
	f.Add("127.0.0.1:1", "198.51.100.1, 2a06:98c0:3600::103, 173.245.48.1")
	trusted, err := ParseCIDRList("127.0.0.1/32,2001:db8::/48")
	if err != nil {
		f.Fatal(err)
	}
	outer, err := ParseCIDRLines(strings.NewReader("173.245.48.0/20\n2a06:98c0::/29\n"))
	if err != nil {
		f.Fatal(err)
	}
	r := NewResolver(trusted, outer, testPepper(bytes.Repeat([]byte{0x01}, 32), time.Now))
	f.Fuzz(func(t *testing.T, remote, xff string) {
		peer, ok := Peer(remote)
		if !ok {
			return
		}
		got := r.Resolve(peer, []string{xff})
		if !got.IsValid() || got.Zone() != "" || got.Is4In6() {
			t.Fatalf("invalid result %v", got)
		}
		if !r.Trusted(peer) && got != peer {
			t.Fatalf("untrusted peer %v produced %v", peer, got)
		}
		if got != peer {
			found := false
			for item := range strings.SplitSeq(xff, ",") {
				if e, ok := ParseForwardedItem(item); ok && e == got {
					found = true
				}
			}
			if !found {
				t.Fatalf("result %v not in header", got)
			}
		}
		h := r.Hash(got)
		if len(h) != 32 || strings.ToLower(h) != h {
			t.Fatalf("bad hash %q", h)
		}
	})
}

func TestInnerTrustedExcludesOuterLayer(t *testing.T) {
	r := mustLayeredResolver(t, "127.0.0.1/32", "173.245.48.0/20\n2a06:98c0::/29\n")
	cases := map[string][2]bool{
		"127.0.0.1":           {true, true},
		"::ffff:127.0.0.1":    {true, true},
		"173.245.48.10":       {false, true},
		"2a06:98c0:3600::103": {false, true},
		"127.0.0.2":           {false, false},
		"203.0.113.5":         {false, false},
	}
	for ip, want := range cases {
		a := netip.MustParseAddr(ip)
		if got := [2]bool{r.InnerTrusted(a), r.Trusted(a)}; got != want {
			t.Errorf("%s: inner/any = %v, want %v", ip, got, want)
		}
	}
	if r.InnerTrusted(netip.Addr{}) {
		t.Fatal("invalid address trusted")
	}
}

func TestTrustedRangesRefuseBroadPrefixes(t *testing.T) {
	for _, bad := range []string{"0.0.0.0/0", "0.0.0.0/7", "::/0", "2000::/3", "2400::/19"} {
		if _, err := ParseCIDRList(bad); err == nil {
			t.Errorf("%q trusted", bad)
		}
		if _, err := ParseCIDRLines(strings.NewReader(bad + "\n")); err == nil {
			t.Errorf("%q trusted from a file", bad)
		}
	}
	for _, ok := range []string{"10.0.0.0/8", "2400:cb00::/32", "2a06:98c0::/29", "2400::/20"} {
		if _, err := ParseCIDRList(ok); err != nil {
			t.Errorf("%q refused: %v", ok, err)
		}
	}
}

func TestRangesFileLimits(t *testing.T) {
	dir := t.TempDir()
	write := func(name, content string) string {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
		return p
	}
	big := strings.Repeat("173.245.48.0/20\n", maxRangesFileBytes/16) + "2400:cb00::/32\n"
	if _, err := ParseCIDRFile(write("big", big)); !errors.Is(err, ErrRangesTooLarge) {
		t.Fatalf("oversized file: %v", err)
	}
	var many strings.Builder
	for i := range maxRanges + 1 {
		fmt.Fprintf(&many, "10.%d.%d.0/24\n", i/256, i%256)
	}
	if _, err := ParseCIDRFile(write("many", many.String())); !errors.Is(err, ErrRangesTooLarge) {
		t.Fatalf("too many entries: %v", err)
	}
	if got, err := ParseCIDRFile(write("ok", "173.245.48.0/20\n2400:cb00::/32\n")); err != nil || len(got) != 2 {
		t.Fatalf("valid file: %v %v", got, err)
	}
	if _, err := ParseCIDRFile(dir); err == nil {
		t.Fatal("a directory was accepted as a ranges file")
	}
	if _, err := ParseCIDRFile(filepath.Join(dir, "missing")); err == nil {
		t.Fatal("a missing file was accepted")
	}
}
