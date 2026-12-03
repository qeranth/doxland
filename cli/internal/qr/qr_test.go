package qr

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

type vectorFile struct {
	ECC       string `json:"ecc"`
	QuietZone int    `json:"quiet_zone"`
	Cases     []struct {
		Text    string   `json:"text"`
		Version int      `json:"version"`
		Mask    int      `json:"mask"`
		Matrix  []string `json:"matrix"`
	} `json:"cases"`
}

func TestEveryVectorMatrixIsReproduced(t *testing.T) {
	data, err := os.ReadFile(filepath.Join("..", "..", "..", "docs", "vectors", "qr.json"))
	if err != nil {
		t.Fatal(err)
	}
	var v vectorFile
	if err := json.Unmarshal(data, &v); err != nil {
		t.Fatal(err)
	}
	if v.ECC != "M" || v.QuietZone != QuietZone || len(v.Cases) < 16 {
		t.Fatalf("unexpected vector file: %s %d %d", v.ECC, v.QuietZone, len(v.Cases))
	}
	versions := map[int]bool{}
	for _, c := range v.Cases {
		code, err := Encode(c.Text)
		if err != nil {
			t.Fatalf("%s: %v", c.Text, err)
		}
		if code.Version != c.Version || code.Mask != c.Mask || !slices.Equal(code.Rows(), c.Matrix) {
			t.Fatalf("%s: version %d mask %d, want %d %d", c.Text, code.Version, code.Mask, c.Version, c.Mask)
		}
		versions[c.Version] = true
	}
	for version := 1; version <= 10; version++ {
		if !versions[version] {
			t.Errorf("version %d is not covered by the vectors", version)
		}
	}
}

func TestRenderingsFollowTheWebRules(t *testing.T) {
	code, err := Encode("http://a.io")
	if err != nil {
		t.Fatal(err)
	}
	width := code.Size() + 2*QuietZone
	unicode := code.Unicode()
	if len(unicode) != (width+1)/2 {
		t.Fatalf("%d unicode lines for width %d", len(unicode), width)
	}
	for _, line := range unicode {
		if n := len([]rune(line)); n != width {
			t.Fatalf("unicode line of %d columns", n)
		}
		if strings.Trim(line, " \u2588\u2580\u2584") != "" {
			t.Fatalf("unexpected character in %q", line)
		}
	}
	if strings.TrimSpace(unicode[0]) != "" || strings.TrimSpace(unicode[len(unicode)-1]) != "" {
		t.Fatal("the quiet zone is missing")
	}
	ascii := code.ASCII()
	if len(ascii) != width || len(ascii[0]) != 2*width || ascii[QuietZone][2*QuietZone:2*QuietZone+14] != "##############" {
		t.Fatal("ascii rendering differs")
	}
	svg := code.SVG()
	if !strings.HasPrefix(svg, `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29" width="232" height="232"`) ||
		!strings.Contains(svg, `<path fill="#000" d="M4 4h7v1h-7z`) || strings.Contains(svg, "<script") {
		t.Fatalf("svg differs: %s", svg[:120])
	}
}

func TestOnlyPrintableHTTPURLsAreEncoded(t *testing.T) {
	for _, text := range []string{"", "ftp://x", "http://", "https://a b", "https://a\u00e9", "javascript:alert(1)", "https://x\n", "https://" + strings.Repeat("a", MaxTextBytes)} {
		if _, err := Encode(text); err != ErrText {
			t.Errorf("%q: %v", text, err)
		}
	}
	long, err := Encode("https://" + strings.Repeat("a", 2000))
	if err != nil || long.Version > 40 || long.Size() != long.Version*4+17 {
		t.Fatalf("long URL: %v", err)
	}
}

func FuzzEncode(f *testing.F) {
	f.Add("https://doxland.test/p/Ab3dE5gH9jK1#k2=bjXnYkXin7LPq_j1bTa-2o8xwCpD-SNoULlwDYIye2g")
	f.Add("http://a.io")
	f.Fuzz(func(t *testing.T, text string) {
		code, err := Encode(text)
		if err != nil {
			return
		}
		if code.Size() != code.Version*4+17 || code.Mask < 0 || code.Mask > 7 || len(code.Rows()) != code.Size() {
			t.Fatal("inconsistent code")
		}
		again, _ := Encode(text)
		if !slices.Equal(again.Rows(), code.Rows()) {
			t.Fatal("encoding is not deterministic")
		}
	})
}
