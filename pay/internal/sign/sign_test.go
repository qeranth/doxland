package sign

import (
	"encoding/hex"
	"encoding/json"
	"os"
	"strings"
	"testing"
)

func TestCoreVectorsStillVerify(t *testing.T) {
	data, err := os.ReadFile("../../../docs/vectors/hmac.json")
	if err != nil {
		t.Skip("core vectors not present")
	}
	var doc struct {
		Requests []struct {
			Name, Method, Path, Query, Timestamp, Nonce, Actor, Body, Canonical, Signature string
			KeyID                                                                          string `json:"key_id"`
			ActorName                                                                      string `json:"actor_name"`
			ClientIP                                                                       string `json:"client_ip"`
			KeyHex                                                                         string `json:"key_hex"`
		} `json:"requests"`
	}
	if err := json.Unmarshal(data, &doc); err != nil {
		t.Fatal(err)
	}
	for _, v := range doc.Requests {
		c, err := Canonical(Request{Prefix: PrefixCore, Method: v.Method, Path: v.Path, RawQuery: v.Query, Timestamp: v.Timestamp,
			Nonce: v.Nonce, KeyID: v.KeyID, Actor: v.Actor, ActorName: v.ActorName, ClientIP: v.ClientIP, Body: []byte(v.Body)})
		if err != nil || c != v.Canonical {
			t.Fatalf("%s: canonical differs from core's vector", v.Name)
		}
		key, _ := hex.DecodeString(v.KeyHex)
		if Sign(key, c) != v.Signature || !Verify(key, c, v.Signature) {
			t.Fatalf("%s: signature", v.Name)
		}
	}
}

func TestVectorFileIsCurrent(t *testing.T) {
	want, err := Vectors()
	if err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile("../../../docs/vectors/internal-hmac-v2.json")
	if err != nil {
		t.Fatal("docs/vectors/internal-hmac-v2.json missing; run doxland-pay vectors")
	}
	if string(got) != string(want) {
		t.Fatal("docs/vectors/internal-hmac-v2.json is stale; run doxland-pay vectors")
	}
	var doc VectorFile
	if err := json.Unmarshal(got, &doc); err != nil {
		t.Fatal(err)
	}
	prefixes := map[string]bool{}
	for _, v := range doc.Requests {
		prefixes[v.Prefix] = true
		if !strings.HasPrefix(v.Canonical, v.Prefix+"\n") {
			t.Fatalf("%s: prefix", v.Name)
		}
		key, _ := hex.DecodeString(v.KeyHex)
		for _, other := range []string{PrefixCore, PrefixPay, PrefixTg} {
			if other == v.Prefix {
				continue
			}
			swapped := other + strings.TrimPrefix(v.Canonical, v.Prefix)
			if Verify(key, swapped, v.Signature) {
				t.Fatalf("%s: a signature for one server verifies at another", v.Name)
			}
		}
	}
	if len(prefixes) != 3 {
		t.Fatal("vectors must cover core, pay and tgbot")
	}
}

func TestCanonicalQuery(t *testing.T) {
	_, q, err := ParseQuery("b=2&a=%7e&a2=x+y&&c")
	if err != nil || q != "a=~&a2=x%2By&b=2&c=" {
		t.Fatalf("%q %v", q, err)
	}
	for _, bad := range []string{"a=%zz", "a=%e2%28%a1", "a=%4"} {
		if _, _, err := ParseQuery(bad); err != ErrQuery {
			t.Errorf("%q: %v", bad, err)
		}
	}
	if _, _, err := ParseQuery("a=1&a=2"); err != ErrDuplicateQuery {
		t.Error("duplicate keys accepted")
	}
}

func TestPathChecks(t *testing.T) {
	for _, bad := range []string{"/internal/v1/a%2Fb", "/internal/v1//x", "/internal/v1/./x", "/internal/v1/../x", "/a%00", "/a%5c", "x"} {
		if CheckPath(bad) == nil {
			t.Errorf("%s accepted", bad)
		}
	}
	if CheckPath("/internal/v1/orders/abcd") != nil {
		t.Error("plain path refused")
	}
}

func TestVerifyRefusesUppercaseAndShort(t *testing.T) {
	key := make([]byte, 32)
	sig := Sign(key, "x")
	if !Verify(key, "x", sig) || Verify(key, "x", strings.ToUpper(sig)) || Verify(key, "x", sig[:62]) || Verify(key, "y", sig) {
		t.Fatal("verify")
	}
}
