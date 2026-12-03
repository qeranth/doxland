package jsonx

import (
	"strings"
	"testing"
)

func TestCheck(t *testing.T) {
	cases := map[string]error{
		`{"a":1,"b":{"c":[1,2,{"d":null}]}}`:    nil,
		`{"a":1,"a":2}`:                         ErrDuplicate,
		`{"a":{"x":1,"x":1}}`:                   ErrDuplicate,
		`[{"k":1},{"k":2}]`:                     nil,
		`{"a":1} {"b":2}`:                       ErrSyntax,
		`{"a":`:                                 ErrSyntax,
		``:                                      ErrSyntax,
		"{\"a\":\"\xff\"}":                      ErrSyntax,
		`{"` + strings.Repeat("k", 65) + `":1}`: ErrKeyLong,
		strings.Repeat("[", 17) + strings.Repeat("]", 17): ErrTooDeep,
		"[" + strings.Repeat("1,", 1024) + "1]":           ErrTooMany,
	}
	for in, want := range cases {
		if got := Check([]byte(in), Request); got != want {
			t.Errorf("%.40q: %v want %v", in, got, want)
		}
	}
	if err := Check([]byte(strings.Repeat("[", 16)+strings.Repeat("]", 16)), Request); err != nil {
		t.Errorf("depth 16 refused: %v", err)
	}
}

func TestObject(t *testing.T) {
	if _, err := Object([]byte(`[1]`), Request); err == nil {
		t.Fatal("array accepted as object")
	}
	m, err := Object([]byte(` {"a":null} `), Request)
	if err != nil || !IsNull(m["a"]) {
		t.Fatal(err)
	}
}
