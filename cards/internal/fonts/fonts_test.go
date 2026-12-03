package fonts

import (
	"bytes"
	"os"
	"strings"
	"testing"
)

func TestCopyMatchesTheClientFile(t *testing.T) {
	source, err := os.ReadFile("../../../web/resources/data/banner-fonts.json")
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(source, embedded) {
		t.Fatal("cards/internal/fonts/banner-fonts.json differs from web/resources/data/banner-fonts.json (make cards-fonts)")
	}
}

func TestEmbeddedFontsCoverTheSet(t *testing.T) {
	set, err := Embedded()
	if err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"slab", "small", "block", "thin"} {
		f := set[key]
		if f == nil {
			t.Fatalf("font %s missing", key)
		}
		for _, r := range "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 !?.,:;'\"-_+=/\\()[]#@&*<>" {
			if f.Glyphs[r] == nil {
				t.Errorf("%s lacks %q", key, r)
			}
		}
	}
}

func TestRender(t *testing.T) {
	set, _ := Embedded()
	block := set["block"]
	rows, err := block.Render("dox")
	if err != nil || len(rows) != block.Height {
		t.Fatal(err)
	}
	upper, _ := block.Render("DOX")
	if strings.Join(rows, "\n") != strings.Join(upper, "\n") {
		t.Fatal("lowercase must render as uppercase")
	}
	odd, _ := block.Render("é")
	q, _ := block.Render("?")
	if strings.Join(odd, "\n") != strings.Join(q, "\n") {
		t.Fatal("unknown characters render as the font's ?")
	}
	for _, row := range rows {
		if strings.HasSuffix(row, " ") {
			t.Fatal("rows must be right-trimmed")
		}
	}
	if _, err := block.Render(strings.Repeat("W", MaxInput+1)); err != ErrTooLong {
		t.Fatal("input beyond 24 characters accepted")
	}
	if rows, err := set["thin"].Render(strings.Repeat("W", MaxInput)); err != nil && err != ErrTooLong || err == nil && len(rows[0]) > MaxColumns {
		t.Fatal("column limit")
	}
}

func TestParseRefusesBadDocuments(t *testing.T) {
	for _, doc := range []string{
		`{"version":2,"fonts":[]}`,
		`{"version":1,"fonts":[]}`,
		`{"version":1,"fonts":[{"key":"a","height":1,"glyphs":{"?":["x"]}}]}`,
		`{"version":1,"fonts":[{"key":"a","height":1,"glyphs":{"?":["x"]," ":["xx","y"]}}]}`,
		`{"version":1,"fonts":[{"key":"a","height":2,"glyphs":{"?":["x","yy"]," ":["  ","  "]}}]}`,
		`{"version":1,"fonts":[{"key":"a","height":1,"glyphs":{"?":["é"]," ":[" "]}}]}`,
		`{"version":1,"fonts":[{"key":"a","height":1,"glyphs":{"?":["x"]," ":[" "]},"extra":1}]}`,
	} {
		if _, err := Parse([]byte(doc)); err == nil {
			t.Errorf("accepted %s", doc)
		}
	}
}
