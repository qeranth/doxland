package draw

import (
	"context"
	"errors"
	"strings"

	"golang.org/x/image/font"
	"golang.org/x/image/font/opentype"
)

const (
	DefaultTagline = "plain text. no frills."
	BannerWord     = "DOXLAND"
	bannerSize     = 24
	bannerStep     = 30
	bannerGap      = 1
	taglineGap     = 44
)

var largeBanner = map[rune][]string{
	'D': {` _______  `, `|   __  \ `, `|  |  |  |`, `|  |  |  |`, `|  |__|  |`, `|_______/ `},
	'O': {`  ______  `, ` /  __  \ `, `|  |  |  |`, `|  |  |  |`, `|  |__|  |`, ` \______/ `},
	'X': {`___    ___`, `\  \  /  /`, ` \  \/  / `, `  >    <  `, ` /  /\  \ `, `/__/  \__\`},
	'L': {` __      `, `|  |     `, `|  |     `, `|  |     `, `|  |____ `, `|_______|`},
	'A': {`  ______  `, ` /  __  \ `, `|  |__|  |`, `|   __   |`, `|  |  |  |`, `|__|  |__|`},
	'N': {` ___   __ `, `|   \ |  |`, `|    \|  |`, `|  |\    |`, `|  | \   |`, `|__|  \__|`},
}

func LargeBanner(word string) ([]string, error) {
	var parts [][]string
	for _, ru := range word {
		glyph, ok := largeBanner[ru]
		if !ok {
			return nil, ErrInput
		}
		parts = append(parts, glyph)
	}
	if len(parts) == 0 {
		return nil, ErrInput
	}
	rows := make([]string, len(parts[0]))
	for i := range rows {
		cells := make([]string, len(parts))
		for j, glyph := range parts {
			cells[j] = glyph[i]
		}
		rows[i] = strings.TrimRight(strings.Join(cells, strings.Repeat(" ", bannerGap)), " ")
	}
	return rows, nil
}

func (r *Renderer) Default(ctx context.Context) ([]byte, error) {
	rows, err := LargeBanner(BannerWord)
	if err != nil {
		return nil, err
	}
	face, err := opentype.NewFace(r.font, &opentype.FaceOptions{Size: bannerSize, DPI: 72, Hinting: font.HintingFull})
	if err != nil {
		return nil, err
	}
	defer face.Close()
	adv, ok := face.GlyphAdvance('M')
	if !ok {
		return nil, errors.New("draw: font lacks M")
	}
	cell := adv.Round()
	columns := 0
	for _, row := range rows {
		columns = max(columns, len(row))
	}
	if columns*cell > Width-2*margin {
		return nil, ErrInput
	}
	c := r.canvas()
	height := len(rows)*bannerStep + taglineGap
	y := (Height-height)/2 + bannerStep
	left := (Width - columns*cell) / 2
	for _, row := range rows {
		c.textFace(face, cell, left, y, row, inkTitle)
		y += bannerStep
	}
	tagline := r.Clean(DefaultTagline, TitleColumns)
	c.text((Width-len([]rune(tagline))*r.cell)/2, y+taglineGap-bannerStep, tagline, inkMeta)
	return c.encode(ctx)
}
