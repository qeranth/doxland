package gateway

import (
	"net/http"
	"testing"
)

func TestRawPathCharacterClasses(t *testing.T) {
	h := newHarness(t, harnessOpts{})
	cases := []struct {
		target string
		status int
	}{
		{"/search/a|b", http.StatusOK},
		{"/search/a^b", http.StatusOK},
		{"/search/a%7Cb", http.StatusOK},
		{"/search/caf%C3%A9", http.StatusOK},
		{"/u/caf%C3%A9", http.StatusOK},
		{"/search/a{b}", http.StatusOK},
		{"/search/caf\xc3\xa9", http.StatusBadRequest},
		{"/u/caf\xc3\xa9", http.StatusBadRequest},
		{"/search/a\\b", http.StatusBadRequest},
		{"/search/a%5Cb", http.StatusBadRequest},
		{"/search/a%00b", http.StatusBadRequest},
	}
	for _, c := range cases {
		r := h.raw(t, "GET "+c.target+" HTTP/1.1\r\nHost: paste.test\r\n\r\n")
		if r.StatusCode != c.status {
			t.Errorf("%q: %d, want %d", c.target, r.StatusCode, c.status)
		}
	}
}
