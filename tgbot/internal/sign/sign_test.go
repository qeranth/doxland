package sign

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

func vectors(t *testing.T, name string) []byte {
	t.Helper()
	_, file, _, _ := runtime.Caller(0)
	b, err := os.ReadFile(filepath.Join(filepath.Dir(file), "..", "..", "..", "docs", "vectors", name))
	if err != nil {
		t.Fatalf("vectors %s: %v", name, err)
	}
	return b
}

type vector struct {
	Name           string `json:"name"`
	KeyID          string `json:"key_id"`
	Method         string `json:"method"`
	Path           string `json:"path"`
	Query          string `json:"query"`
	Timestamp      string `json:"timestamp"`
	Nonce          string `json:"nonce"`
	Actor          string `json:"actor"`
	ActorName      string `json:"actor_name"`
	ClientIP       string `json:"client_ip"`
	Body           string `json:"body"`
	KeyHex         string `json:"key_hex"`
	CanonicalQuery string `json:"canonical_query"`
	BodySHA256     string `json:"body_sha256"`
	Canonical      string `json:"canonical"`
	Signature      string `json:"signature"`
	Prefix         string `json:"prefix"`
}

func check(t *testing.T, v vector, prefix string) {
	t.Helper()
	cq, err := CanonicalQuery(v.Query)
	if err != nil || cq != v.CanonicalQuery {
		t.Fatalf("%s: canonical query %q %v", v.Name, cq, err)
	}
	if BodyHash([]byte(v.Body)) != v.BodySHA256 {
		t.Fatalf("%s: body hash", v.Name)
	}
	f := Fields{Prefix: prefix, Method: v.Method, Path: v.Path, Query: cq, Timestamp: v.Timestamp, Nonce: v.Nonce, KeyID: v.KeyID,
		Actor: v.Actor, ActorName: v.ActorName, ClientIP: v.ClientIP, BodyHash: v.BodySHA256}
	if f.Canonical() != v.Canonical {
		t.Fatalf("%s: canonical\n got %q\nwant %q", v.Name, f.Canonical(), v.Canonical)
	}
	key, _ := hex.DecodeString(v.KeyHex)
	if hex.EncodeToString(MAC(key, v.Canonical)) != v.Signature || !Equal(key, v.Canonical, v.Signature) {
		t.Fatalf("%s: signature", v.Name)
	}
}

func TestCoreVectors(t *testing.T) {
	var doc struct {
		Requests []vector `json:"requests"`
	}
	if err := json.Unmarshal(vectors(t, "hmac.json"), &doc); err != nil {
		t.Fatal(err)
	}
	if len(doc.Requests) == 0 {
		t.Fatal("no vectors")
	}
	for _, v := range doc.Requests {
		check(t, v, PrefixCore)
	}
}

func TestInternalHMACv2Vectors(t *testing.T) {
	_, file, _, _ := runtime.Caller(0)
	path := filepath.Join(filepath.Dir(file), "..", "..", "..", "docs", "vectors", "internal-hmac-v2.json")
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		t.Skip("docs/vectors/internal-hmac-v2.json is not published yet (pay builder)")
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(vectors(t, "internal-hmac-v2.json"), &doc); err != nil {
		t.Fatal(err)
	}
	var reqs []vector
	if err := json.Unmarshal(doc["requests"], &reqs); err != nil {
		t.Fatal(err)
	}
	seen := 0
	for _, v := range reqs {
		prefix := v.Prefix
		if prefix == "" {
			prefix = strings.SplitN(v.Canonical, "\n", 2)[0]
		}
		switch prefix {
		case PrefixCore, PrefixPay, PrefixTg:
		default:
			t.Fatalf("%s: unknown prefix %q", v.Name, prefix)
		}
		check(t, v, prefix)
		seen++
	}
	if seen == 0 {
		t.Fatal("no v2 vectors")
	}
}

func TestPrefixesSeparateServers(t *testing.T) {
	key := []byte("0123456789abcdef0123456789abcdef")
	f := Fields{Method: "POST", Path: "/internal/v1/notify", Timestamp: "1793426600", Nonce: "EBESExQVFhcYGRobHB0eHw", KeyID: "pay-1",
		Actor: "service:pay", ActorName: "-", ClientIP: "-", BodyHash: BodyHash(nil)}
	sigs := map[string]bool{}
	for _, p := range []string{PrefixCore, PrefixPay, PrefixTg} {
		f.Prefix = p
		sig := hex.EncodeToString(MAC(key, f.Canonical()))
		if sigs[sig] {
			t.Fatal("two servers share a signature")
		}
		sigs[sig] = true
	}
}

func TestCanonicalQuery(t *testing.T) {
	cases := map[string]string{
		"":                       "",
		"b=2&a=1":                "a=1&b=2",
		"a=1&&b":                 "a=1&b=",
		"q=a+b":                  "q=a%2Bb",
		"q=%C5%9F%20x":           "q=%C5%9F%20x",
		"limit=50&after=AbC-_x~": "after=AbC-_x~&limit=50",
		"k=%7e":                  "k=~",
	}
	for in, want := range cases {
		got, err := CanonicalQuery(in)
		if err != nil || got != want {
			t.Errorf("%q: %q %v", in, got, err)
		}
	}
	for _, bad := range []string{"a=%", "a=%zz", "a=%FF", "a=%C5"} {
		if _, err := CanonicalQuery(bad); !errors.Is(err, ErrQuery) {
			t.Errorf("%q accepted", bad)
		}
	}
	if _, err := CanonicalQuery("a=1&a=2"); !errors.Is(err, ErrDuplicate) {
		t.Fatal("duplicate key accepted")
	}
}

func TestPathOK(t *testing.T) {
	for _, ok := range []string{"/internal/v1/links/tokens", "/internal/v1/links/0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"} {
		if !PathOK(ok) {
			t.Errorf("%s refused", ok)
		}
	}
	for _, bad := range []string{"internal", "/a//b", "/a/./b", "/a/../b", "/a%2fb", "/a%2Fb", "/a%5cb", "/a%00b", "/a/..", "/a/."} {
		if PathOK(bad) {
			t.Errorf("%s accepted", bad)
		}
	}
}

func TestSignerHeaders(t *testing.T) {
	s := Signer{Prefix: PrefixPay, KeyID: "tgbot-1", Key: []byte("0123456789abcdef0123456789abcdef"), Actor: "service:tgbot", ActorName: "-"}
	h := http.Header{}
	now := time.Unix(1793426600, 0)
	if err := s.Apply(h, "post", "/internal/v1/stars/payments", "", []byte(`{}`), now, now.Add(5*time.Second)); err != nil {
		t.Fatal(err)
	}
	f := Fields{Prefix: PrefixPay, Method: "POST", Path: "/internal/v1/stars/payments", Timestamp: h.Get(HeaderTimestamp),
		Nonce: h.Get(HeaderNonce), KeyID: "tgbot-1", Actor: "service:tgbot", ActorName: "-", ClientIP: "-", BodyHash: BodyHash([]byte(`{}`))}
	if !Equal(s.Key, f.Canonical(), h.Get(HeaderSignature)) {
		t.Fatal("signature does not verify")
	}
	if h.Get(HeaderClientIP) != "-" || h.Get(HeaderDeadline) != "1793426605000" || len(h.Get(HeaderNonce)) != 22 {
		t.Fatal("headers")
	}
	if Equal(s.Key, f.Canonical(), strings.ToUpper(h.Get(HeaderSignature))) || Equal(s.Key, f.Canonical(), "00") {
		t.Fatal("non-canonical signature accepted")
	}
	if first, second := Nonce(), Nonce(); first == second {
		t.Fatal("nonces repeat")
	}
}
