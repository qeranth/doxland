package fonts

import (
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

//go:embed banner-fonts.json
var embedded []byte

const (
	MaxInput   = 24
	MaxColumns = 120
)

var ErrTooLong = errors.New("fonts: banner too long")

type Font struct {
	Key    string
	Height int
	Glyphs map[rune][]string
	tight  bool
}

type Set map[string]*Font

func Embedded() (Set, error) {
	return Parse(embedded)
}

func Parse(data []byte) (Set, error) {
	var doc struct {
		Version int `json:"version"`
		Fonts   []struct {
			Key    string              `json:"key"`
			Height int                 `json:"height"`
			Glyphs map[string][]string `json:"glyphs"`
		} `json:"fonts"`
	}
	dec := json.NewDecoder(strings.NewReader(string(data)))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&doc); err != nil {
		return nil, fmt.Errorf("fonts: %w", err)
	}
	if doc.Version != 1 || len(doc.Fonts) == 0 {
		return nil, errors.New("fonts: unsupported document")
	}
	out := Set{}
	for _, f := range doc.Fonts {
		if f.Key == "" || f.Height < 1 || f.Height > 8 || out[f.Key] != nil {
			return nil, fmt.Errorf("fonts: font %q", f.Key)
		}
		font := &Font{Key: f.Key, Height: f.Height, Glyphs: map[rune][]string{}, tight: f.Key == "slab" || f.Key == "small"}
		for k, rows := range f.Glyphs {
			r := []rune(k)
			if len(r) != 1 || r[0] < ' ' || r[0] > '~' || len(rows) != f.Height {
				return nil, fmt.Errorf("fonts: %s glyph %q", f.Key, k)
			}
			width := -1
			for _, row := range rows {
				if width >= 0 && len(row) != width {
					return nil, fmt.Errorf("fonts: %s glyph %q rows differ in width", f.Key, k)
				}
				width = len(row)
				for i := 0; i < len(row); i++ {
					if row[i] < ' ' || row[i] > '~' {
						return nil, fmt.Errorf("fonts: %s glyph %q is not printable ASCII", f.Key, k)
					}
				}
			}
			font.Glyphs[r[0]] = rows
		}
		if font.Glyphs['?'] == nil || font.Glyphs[' '] == nil {
			return nil, fmt.Errorf("fonts: %s lacks ? or space", f.Key)
		}
		out[f.Key] = font
	}
	return out, nil
}

func upper(r rune) rune {
	if r >= 'a' && r <= 'z' {
		return r - 'a' + 'A'
	}
	return r
}

func (f *Font) Render(text string) ([]string, error) {
	runes := []rune(text)
	if len(runes) > MaxInput {
		return nil, ErrTooLong
	}
	rows := make([]strings.Builder, f.Height)
	for i, r := range runes {
		g, ok := f.Glyphs[upper(r)]
		if !ok {
			g = f.Glyphs['?']
		}
		for j := range rows {
			if i > 0 && !f.tight {
				rows[j].WriteByte(' ')
			}
			rows[j].WriteString(g[j])
		}
	}
	out := make([]string, f.Height)
	for j := range rows {
		out[j] = strings.TrimRight(rows[j].String(), " ")
		if len(out[j]) > MaxColumns {
			return nil, ErrTooLong
		}
	}
	return out, nil
}
