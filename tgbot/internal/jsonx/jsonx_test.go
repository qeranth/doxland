package jsonx

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

type sample struct {
	Name   string  `json:"name"`
	Hidden bool    `json:"hidden"`
	Reason *string `json:"reason"`
}

func fieldsOf(t *testing.T, err error) map[string][]string {
	t.Helper()
	var fe *FieldError
	if !errors.As(err, &fe) {
		t.Fatalf("not a field error: %v", err)
	}
	return fe.Fields
}

func TestDecodeStrict(t *testing.T) {
	var s sample
	if err := DecodeStrict([]byte(`{"name":"a","hidden":true,"reason":null}`), &s); err != nil || s.Name != "a" || !s.Hidden || s.Reason != nil {
		t.Fatalf("%+v %v", s, err)
	}
	if f := fieldsOf(t, DecodeStrict([]byte(`{"name":"a","hidden":true,"reason":null,"extra":1}`), &s)); f["extra"][0] != "unknown" {
		t.Fatalf("%v", f)
	}
	if f := fieldsOf(t, DecodeStrict([]byte(`{"name":"a","hidden":true,"reason":null,"<script>":1}`), &s)); f["unknown"][0] != "unknown" {
		t.Fatalf("attacker key reflected: %v", f)
	}
	if f := fieldsOf(t, DecodeStrict([]byte(`{"name":"a","hidden":true}`), &s)); f["reason"][0] != "required" {
		t.Fatalf("%v", f)
	}
	if f := fieldsOf(t, DecodeStrict([]byte(`{"name":1,"hidden":true,"reason":null}`), &s)); f["name"][0] != "invalid" {
		t.Fatalf("%v", f)
	}
	if err := DecodeStrict([]byte(`{"name":"a","name":"b","hidden":true,"reason":null}`), &s); !errors.Is(err, ErrDuplicate) {
		t.Fatalf("duplicate: %v", err)
	}
	if err := DecodeStrict([]byte(`[1]`), &s); !errors.Is(err, ErrNotObject) {
		t.Fatalf("array: %v", err)
	}
	if err := DecodeStrict([]byte(`{"name":"a"`), &s); !errors.Is(err, ErrSyntax) {
		t.Fatalf("syntax: %v", err)
	}
	if err := DecodeStrict([]byte(`{"name":"a","hidden":true,"reason":null} {}`), &s); !errors.Is(err, ErrSyntax) {
		t.Fatalf("trailing: %v", err)
	}
	if err := DecodeStrict([]byte("{\"name\":\"\xff\"}"), &s); !errors.Is(err, ErrSyntax) {
		t.Fatalf("invalid utf-8: %v", err)
	}
}

func TestScanLimits(t *testing.T) {
	deep := strings.Repeat(`{"a":`, MaxDepth) + "1" + strings.Repeat("}", MaxDepth)
	if _, err := Scan([]byte(deep)); err != nil {
		t.Fatalf("depth %d refused: %v", MaxDepth, err)
	}
	deeper := strings.Repeat(`{"a":`, MaxDepth+1) + "1" + strings.Repeat("}", MaxDepth+1)
	if _, err := Scan([]byte(deeper)); !errors.Is(err, ErrLimits) {
		t.Fatalf("depth: %v", err)
	}
	arr := `{"a":[` + strings.Repeat("1,", MaxValues) + `1]}`
	if _, err := Scan([]byte(arr)); !errors.Is(err, ErrLimits) {
		t.Fatalf("values: %v", err)
	}
	long := `{"` + strings.Repeat("k", MaxKey+1) + `":1}`
	if _, err := Scan([]byte(long)); !errors.Is(err, ErrLimits) {
		t.Fatalf("key length: %v", err)
	}
	if _, err := Scan([]byte(`{"a":{"b":1,"b":2}}`)); !errors.Is(err, ErrDuplicate) {
		t.Fatalf("nested duplicate: %v", err)
	}
}

func TestCanonical(t *testing.T) {
	v := map[string]any{"b": 1, "a": []any{"x\"y", "\\", "\n\t\x01", true, nil}, "c": map[string]any{"z": json.Number("5"), "y": "<&>/é\u2028"}}
	got, err := Canonical(v)
	if err != nil {
		t.Fatal(err)
	}
	want := `{"a":["x\"y","\\","\n\t\u0001",true,null],"b":1,"c":{"y":"<&>/é` + "\u2028" + `","z":5}}`
	if string(got) != want {
		t.Fatalf("got  %s\nwant %s", got, want)
	}
	for _, bad := range []any{1.5, map[string]any{"a": "x\x00"}, json.Number("1.5"), "\xff"} {
		if _, err := Canonical(bad); err == nil {
			t.Errorf("%v accepted", bad)
		}
	}
}

func TestMarshalKeepsHTML(t *testing.T) {
	if got := string(Marshal(map[string]string{"a": "<&>"})); got != `{"a":"<&>"}` {
		t.Fatal(got)
	}
	if ReportedName("ok_name") != "ok_name" || ReportedName("Bad") != "unknown" || ReportedName(strings.Repeat("a", 40)) != "unknown" {
		t.Fatal("reported names")
	}
}
