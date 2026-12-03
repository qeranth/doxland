package draw

import (
	"bytes"
	"context"
	"flag"
	"image/png"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

var update = flag.Bool("update", false, "write the edge's copy of the default card")

var (
	edgeCopy   = filepath.Join("..", "..", "..", "edge", "internal", "gateway", "og-default.png")
	bannerPHP  = filepath.Join("..", "..", "..", "web", "app", "View", "Banner.php")
	commonLang = filepath.Join("..", "..", "..", "web", "lang", "en", "common.php")
)

func TestDefaultCardIsDeterministicAndCentred(t *testing.T) {
	r := renderer(t)
	a, err := r.Default(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	b, err := r.Default(context.Background())
	if err != nil || !bytes.Equal(a, b) {
		t.Fatal("default card is not deterministic")
	}
	img, err := png.Decode(bytes.NewReader(a))
	if err != nil {
		t.Fatal(err)
	}
	if img.Bounds().Dx() != Width || img.Bounds().Dy() != Height || len(a) > MaxImageBytes {
		t.Fatalf("size %v, %d bytes", img.Bounds(), len(a))
	}
	left, right, topRow, bottom := Width, 0, Height, 0
	for y := range Height {
		for x := range Width {
			if r, g, bl, _ := img.At(x, y).RGBA(); r|g|bl != 0 {
				left, right, topRow, bottom = min(left, x), max(right, x), min(topRow, y), max(bottom, y)
			}
		}
	}
	if d := (left + right) - (Width - 1); d < -30 || d > 30 {
		t.Errorf("not centred horizontally: %d..%d", left, right)
	}
	if d := (topRow + bottom) - (Height - 1); d < -60 || d > 60 {
		t.Errorf("not centred vertically: %d..%d", topRow, bottom)
	}
	if *update {
		if err := os.WriteFile(edgeCopy, a, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	stored, err := os.ReadFile(edgeCopy)
	if err != nil || !bytes.Equal(stored, a) {
		t.Fatal("edge/internal/gateway/og-default.png differs from the rendered default card (go test ./internal/draw -run TestDefaultCard -update)")
	}
}

func TestLargeBannerMatchesTheSite(t *testing.T) {
	src, err := os.ReadFile(bannerPHP)
	if err != nil {
		t.Fatal(err)
	}
	block := regexp.MustCompile(`(?s)private const LARGE = \[(.*?)\n    \];`).FindSubmatch(src)
	if block == nil {
		t.Fatal("LARGE glyphs not found in Banner.php")
	}
	glyphs := regexp.MustCompile(`(?s)'([A-Z])' => \[(.*?)\]`).FindAllSubmatch(block[1], -1)
	if len(glyphs) != len(largeBanner) {
		t.Fatalf("%d glyphs in Banner.php, %d here", len(glyphs), len(largeBanner))
	}
	row := regexp.MustCompile(`'((?:[^'\\]|\\.)*)'`)
	for _, g := range glyphs {
		var rows []string
		for _, m := range row.FindAllSubmatch(g[2], -1) {
			rows = append(rows, strings.ReplaceAll(strings.ReplaceAll(string(m[1]), `\\`, `\`), `\'`, `'`))
		}
		want := largeBanner[rune(g[1][0])]
		if strings.Join(rows, "\n") != strings.Join(want, "\n") {
			t.Errorf("glyph %s differs from Banner.php", g[1])
		}
	}
	rows, err := LargeBanner(BannerWord)
	if err != nil || len(rows) != 6 || len(rows[0]) > 76 {
		t.Fatalf("banner %v %v", rows, err)
	}
	if _, err := LargeBanner("doxland"); err == nil {
		t.Fatal("lowercase letters have no glyph")
	}
	if _, err := LargeBanner(""); err == nil {
		t.Fatal("an empty word was accepted")
	}
}

func TestTaglineMatchesTheEnglishLangFile(t *testing.T) {
	src, err := os.ReadFile(commonLang)
	if err != nil {
		t.Fatal(err)
	}
	m := regexp.MustCompile(`'tagline' => '([^']*)'`).FindSubmatch(src)
	if m == nil || string(m[1]) != DefaultTagline {
		t.Fatalf("the tagline in web/lang/en/common.php is %q", m)
	}
}
