package widget

import (
	"errors"
	"strconv"
	"strings"
	"testing"
	"time"
)

const token = "123456789:QA-test-token-not-real-aaaaaaaaaaaaaa"

func signed(fields map[string]string) map[string]string {
	fields["hash"] = Sign(token, fields)
	return fields
}

func valid(now time.Time) map[string]string {
	return signed(map[string]string{"id": "4242", "first_name": "Ayla", "username": "ayla_tg", "photo_url": "https://t.me/i/x.jpg",
		"auth_date": strconv.FormatInt(now.Unix(), 10)})
}

func TestVerifyValid(t *testing.T) {
	now := time.Unix(1793426600, 0)
	v, err := Verify(valid(now), token, now)
	if err != nil || v.ID != 4242 || v.Username != "ayla_tg" || len(v.Hash) != 32 {
		t.Fatalf("%+v %v", v, err)
	}
	f := signed(map[string]string{"id": "7", "auth_date": strconv.FormatInt(now.Unix(), 10)})
	if v, err := Verify(f, token, now); err != nil || v.Username != "" {
		t.Fatalf("minimal fields: %v", err)
	}
}

func TestDataCheckString(t *testing.T) {
	got := DataCheckString(map[string]string{"username": "u", "id": "1", "hash": "h", "auth_date": "2"})
	if got != "auth_date=2\nid=1\nusername=u" {
		t.Fatalf("%q", got)
	}
}

func TestVerifyRefusals(t *testing.T) {
	now := time.Unix(1793426600, 0)
	for name, mutate := range map[string]func(map[string]string){
		"tampered id":       func(f map[string]string) { f["id"] = "4243" },
		"tampered username": func(f map[string]string) { f["username"] = "someone" },
		"tampered name":     func(f map[string]string) { f["first_name"] = "Eve" },
		"added field":       func(f map[string]string) { f["last_name"] = "x" },
		"removed field":     func(f map[string]string) { delete(f, "photo_url") },
		"uppercase hash":    func(f map[string]string) { f["hash"] = strings.ToUpper(f["hash"]) },
		"short hash":        func(f map[string]string) { f["hash"] = f["hash"][:63] },
		"missing hash":      func(f map[string]string) { delete(f, "hash") },
		"missing id":        func(f map[string]string) { delete(f, "id"); f["hash"] = Sign(token, f) },
		"missing auth_date": func(f map[string]string) { delete(f, "auth_date"); f["hash"] = Sign(token, f) },
		"other token":       func(f map[string]string) { f["hash"] = Sign(token+"x", f) },
		"old auth_date": func(f map[string]string) {
			f["auth_date"] = strconv.FormatInt(now.Unix()-301, 10)
			f["hash"] = Sign(token, f)
		},
		"future auth_date": func(f map[string]string) {
			f["auth_date"] = strconv.FormatInt(now.Unix()+31, 10)
			f["hash"] = Sign(token, f)
		},
		"zero id":            func(f map[string]string) { f["id"] = "0"; f["hash"] = Sign(token, f) },
		"huge id":            func(f map[string]string) { f["id"] = "9007199254740993"; f["hash"] = Sign(token, f) },
		"leading zero id":    func(f map[string]string) { f["id"] = "04242"; f["hash"] = Sign(token, f) },
		"bad username":       func(f map[string]string) { f["username"] = "a b"; f["hash"] = Sign(token, f) },
		"uppercase key":      func(f map[string]string) { f["Bad"] = "x"; f["hash"] = Sign(token, f) },
		"oversized value":    func(f map[string]string) { f["first_name"] = strings.Repeat("x", 513); f["hash"] = Sign(token, f) },
		"newline in value":   func(f map[string]string) { f["first_name"] = "a\nid=1"; f["hash"] = Sign(token, f) },
		"too many fields":    func(f map[string]string) { addMany(f); f["hash"] = Sign(token, f) },
		"non decimal date":   func(f map[string]string) { f["auth_date"] = "1e9"; f["hash"] = Sign(token, f) },
		"hash of other data": func(f map[string]string) { f["hash"] = Sign(token, map[string]string{"id": "1"}) },
	} {
		f := valid(now)
		mutate(f)
		if _, err := Verify(f, token, now); !errors.Is(err, ErrInvalid) {
			t.Errorf("%s: accepted", name)
		}
	}
}

func addMany(f map[string]string) {
	for i := range 6 {
		f["extra_"+string(rune('a'+i))] = "x"
	}
}

func TestAuthDateWindowEdges(t *testing.T) {
	now := time.Unix(1793426600, 0)
	for _, d := range []int64{-300, 0, 30} {
		f := signed(map[string]string{"id": "1", "auth_date": strconv.FormatInt(now.Unix()+d, 10)})
		if _, err := Verify(f, token, now); err != nil {
			t.Errorf("offset %d refused", d)
		}
	}
}
