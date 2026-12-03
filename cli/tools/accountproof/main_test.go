package main

import (
	"bytes"
	"encoding/json"
	"os"
	"strings"
	"testing"
)

type vectors struct {
	Derivations []struct {
		Name          string `json:"name"`
		Password      string `json:"password"`
		UsernameTyped string `json:"username_typed"`
		Proof         string `json:"proof"`
	} `json:"derivations"`
}

func TestProofMatchesTheAccountVectors(t *testing.T) {
	raw, err := os.ReadFile("../../../docs/vectors/account-v1.json")
	if err != nil {
		t.Fatal(err)
	}
	var v vectors
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	if len(v.Derivations) < 4 {
		t.Fatalf("only %d derivations", len(v.Derivations))
	}
	for _, d := range v.Derivations {
		got, err := proof(d.UsernameTyped, d.Password)
		if err != nil || got != d.Proof {
			t.Errorf("%s: %q %v, want %q", d.Name, got, err, d.Proof)
		}
	}
}

func TestRefusesBadInput(t *testing.T) {
	for _, c := range []struct{ user, pass string }{
		{"ab", "password one"},
		{"bad name", "password one"},
		{"ayla_dev", ""},
		{"ayla_dev", strings.Repeat("x", 4097)},
		{"ayla_dev", "\xff\xfe"},
	} {
		if _, err := proof(c.user, c.pass); err == nil {
			t.Errorf("%q with a %d-byte password was accepted", c.user, len(c.pass))
		}
	}
	var out bytes.Buffer
	if err := run(strings.NewReader(`{"username":"ayla_dev","password":"x","extra":1}`), &out); err == nil {
		t.Error("an unknown member was accepted")
	}
}
