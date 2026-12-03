package audit

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
)

func TestCanonical(t *testing.T) {
	v := map[string]any{"b": "é\n\"\\\x01", "a": []any{int64(1), true, nil, map[string]any{"z": json.Number("-3"), "y": "<&>"}}}
	got, err := Canonical(v)
	if err != nil {
		t.Fatal(err)
	}
	want := `{"a":[1,true,null,{"y":"<&>","z":-3}],"b":"é\n\"\\\u0001"}`
	if string(got) != want {
		t.Fatalf("%s", got)
	}
	for _, bad := range []any{1.5, "nul\x00", "\xff", json.Number("1.5"), map[string]any{"x": float32(1)}} {
		if _, err := Canonical(bad); err == nil {
			t.Errorf("%v accepted", bad)
		}
	}
}

type detailsRow string

func (d detailsRow) Scan(dest ...any) error {
	if len(dest) != 13 {
		return errors.New("unexpected columns")
	}
	*dest[10].(*string) = string(d)
	return nil
}

func TestScanRowNamesWhatFailed(t *testing.T) {
	if _, err := scanRow(detailsRow(`{"amount":1}`)); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{"", "{", `{"a":}`, "[1"} {
		if _, err := scanRow(detailsRow(bad)); err == nil || !strings.HasPrefix(err.Error(), "audit: decode the details of a row: ") {
			t.Errorf("%q: %v", bad, err)
		}
	}
	if _, err := scanRow(failingRow{}); err == nil || !strings.HasPrefix(err.Error(), "audit: scan a row: ") {
		t.Fatalf("scan failure: %v", err)
	}
}

type failingRow struct{}

func (failingRow) Scan(...any) error { return errors.New("connection reset") }
