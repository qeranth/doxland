package stars

import (
	"errors"
	"strings"
	"testing"
	"time"
)

var key = []byte("0123456789abcdef0123456789abcdef")

const (
	order = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b"
	user  = "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c"
)

func TestPayloadRoundTrip(t *testing.T) {
	exp := time.Unix(1793428400, 0)
	p, err := Payload(key, 777, order, user, 1000, exp)
	if err != nil {
		t.Fatal(err)
	}
	if len(p) != 59 || !strings.HasPrefix(p, "s1.") || !payloadPattern.MatchString(p) {
		t.Fatalf("%q", p)
	}
	parsed, err := Parse(p)
	if err != nil || parsed.OrderID != order || !parsed.Expires.Equal(exp) {
		t.Fatalf("%+v %v", parsed, err)
	}
	if !parsed.Verify(key, 777, user, 1000) {
		t.Fatal("own payload does not verify")
	}
	for name, ok := range map[string]bool{
		"other bot":   parsed.Verify(key, 778, user, 1000),
		"other user":  parsed.Verify(key, 777, order, 1000),
		"other stars": parsed.Verify(key, 777, user, 1001),
		"other key":   parsed.Verify([]byte("fedcba9876543210fedcba9876543210"), 777, user, 1000),
	} {
		if ok {
			t.Errorf("%s verifies", name)
		}
	}
	other, _ := Payload(key, 777, order, user, 1000, exp.Add(time.Second))
	if other == p {
		t.Fatal("expiry not bound")
	}
	op, _ := Parse(other)
	op.Expires = exp
	if op.Verify(key, 777, user, 1000) {
		t.Fatal("expiry swap verifies")
	}
}

func TestPayloadTamper(t *testing.T) {
	p, _ := Payload(key, 777, order, user, 1000, time.Unix(1793428400, 0))
	for i := 3; i < len(p); i++ {
		if p[i] == '.' {
			continue
		}
		b := []byte(p)
		if b[i] == 'A' {
			b[i] = 'B'
		} else {
			b[i] = 'A'
		}
		parsed, err := Parse(string(b))
		if err == nil && parsed.Verify(key, 777, user, 1000) {
			t.Fatalf("tamper at %d verifies", i)
		}
	}
	for _, bad := range []string{"", "s1.", "s2" + p[2:], p + "x", strings.Replace(p, ".", "_", 1), "s1." + strings.Repeat("A", 22) + ".12345.x"} {
		if _, err := Parse(bad); !errors.Is(err, ErrPayload) {
			t.Errorf("%q parsed", bad)
		}
	}
	if _, err := Payload(key, 777, "not-a-uuid", user, 1, time.Unix(1793428400, 0)); err == nil {
		t.Fatal("bad order id accepted")
	}
	if _, err := Payload(key, 777, order, user, 1, time.Unix(99, 0)); err == nil {
		t.Fatal("short expiry accepted")
	}
}

func TestIdempotencyKey(t *testing.T) {
	a, b := IdempotencyKey("cb1"), IdempotencyKey("cb2")
	if a == b || len(a) != 37 || !strings.HasPrefix(a, "tgcb-") || IdempotencyKey("cb1") != a {
		t.Fatalf("%q %q", a, b)
	}
	for _, c := range a[5:] {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-' || c == '_') {
			t.Fatalf("%q", a)
		}
	}
}

func TestValidProduct(t *testing.T) {
	ok := map[[2]string]bool{{"rich", "rich"}: true, {"elite", "elite"}: true, {"upgrade", "elite"}: true}
	for _, p := range []string{"rich", "elite", "upgrade", "x"} {
		for _, r := range []string{"rich", "elite", "none"} {
			if ValidProduct(p, r) != ok[[2]string{p, r}] {
				t.Errorf("%s %s", p, r)
			}
		}
	}
}

func TestBackoff(t *testing.T) {
	for attempts := 1; attempts < 40; attempts++ {
		d := Backoff(attempts, 600*time.Second)
		full := min(600*time.Second, time.Duration(1<<min(attempts-1, 30))*time.Second)
		if d < full/2 || d > full {
			t.Fatalf("attempt %d: %v", attempts, d)
		}
	}
}

func TestRefundResult(t *testing.T) {
	if r := RefundResult(nil); !r.Done || r.Outcome != "refunded" {
		t.Fatal("success")
	}
}
