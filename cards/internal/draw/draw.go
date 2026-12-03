package draw

import (
	"bytes"
	"context"
	"errors"
	"image"
	"image/color"
	"image/png"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"golang.org/x/image/font"
	"golang.org/x/image/font/gofont/gomono"
	"golang.org/x/image/font/opentype"
	"golang.org/x/image/font/sfnt"
	"golang.org/x/image/math/fixed"

	"doxland/cards/internal/fonts"
)

const (
	Width          = 1200
	Height         = 630
	FontSize       = 22
	MaxLineColumns = 72
	MaxLines       = 14
	MaxTitleLines  = 2
	MaxBannerLines = 8
	TitleColumns   = 80
	MaxImageBytes  = 512 << 10

	margin    = 48
	top       = 28
	bannerRow = 22
	lineStep  = 24
	boxPad    = 16
	tabWidth  = 4
	threshold = 128
	missing   = '·'
	ellipsis  = '…'
)

const (
	inkBackground uint8 = iota
	inkText
	inkTitle
	inkMeta
	inks
)

var Palette = color.Palette{
	color.RGBA{0x00, 0x00, 0x00, 0xff},
	color.RGBA{0xc0, 0xc0, 0xc0, 0xff},
	color.RGBA{0xff, 0xff, 0xff, 0xff},
	color.RGBA{0x8a, 0x8a, 0x85, 0xff},
}

var (
	ErrTooLarge = errors.New("draw: image larger than the limit")
	ErrInput    = errors.New("draw: invalid card data")
)

type Renderer struct {
	font   *opentype.Font
	face   font.Face
	cell   int
	banner []string
	block  *fonts.Font
}

type Paste struct {
	Title   string
	Author  string
	Rank    string
	Lines   []string
	Created time.Time
}

type Profile struct {
	Username string
	Rank     string
	Banner   []string
	Joined   time.Time
}

func New(set fonts.Set) (*Renderer, error) {
	f, err := opentype.Parse(gomono.TTF)
	if err != nil {
		return nil, err
	}
	face, err := opentype.NewFace(f, &opentype.FaceOptions{Size: FontSize, DPI: 72, Hinting: font.HintingFull})
	if err != nil {
		return nil, err
	}
	adv, ok := face.GlyphAdvance('M')
	if !ok {
		return nil, errors.New("draw: font lacks M")
	}
	small, block := set["small"], set["block"]
	if small == nil || block == nil {
		return nil, errors.New("draw: the small and block banner fonts are required")
	}
	banner, err := small.Render("doxland")
	if err != nil {
		return nil, err
	}
	return &Renderer{font: f, face: face, cell: adv.Round(), banner: banner, block: block}, nil
}

type canvas struct {
	r     *Renderer
	img   *image.Paletted
	masks [inks]*image.Alpha
}

func (r *Renderer) canvas() *canvas {
	c := &canvas{r: r, img: image.NewPaletted(image.Rect(0, 0, Width, Height), Palette)}
	for i := inkText; i < inks; i++ {
		c.masks[i] = image.NewAlpha(c.img.Bounds())
	}
	return c
}

func (r *Renderer) has(ru rune) bool {
	var buf sfnt.Buffer
	i, err := r.font.GlyphIndex(&buf, ru)
	return err == nil && i != 0
}

func (r *Renderer) Clean(s string, columns int) string {
	var b strings.Builder
	n := 0
	put := func(ru rune) bool {
		if n == columns {
			return false
		}
		b.WriteRune(ru)
		n++
		return true
	}
	for _, ru := range s {
		switch {
		case ru == '\t':
			for range tabWidth - n%tabWidth {
				if !put(' ') {
					break
				}
			}
			continue
		case ru == utf8.RuneError || unicode.IsControl(ru) || unicode.Is(unicode.Cf, ru):
			continue
		case unicode.IsSpace(ru):
			ru = ' '
		case !r.has(ru):
			ru = missing
		}
		if !put(ru) {
			break
		}
	}
	return strings.TrimRight(b.String(), " ")
}

func (c *canvas) text(x, baseline int, s string, ink uint8) {
	c.textFace(c.r.face, c.r.cell, x, baseline, s, ink)
}

func (c *canvas) textFace(face font.Face, cell, x, baseline int, s string, ink uint8) {
	d := font.Drawer{Dst: c.masks[ink], Src: image.Opaque, Face: face,
		Dot: fixed.Point26_6{X: fixed.I(x), Y: fixed.I(baseline)}}
	for _, ru := range s {
		d.DrawString(string(ru))
		x += cell
		d.Dot.X = fixed.I(x)
	}
}

func (c *canvas) rect(x0, y0, x1, y1 int, ink uint8) {
	for y := y0; y < y1; y++ {
		for x := x0; x < x1; x++ {
			c.masks[ink].SetAlpha(x, y, color.Alpha{A: 0xff})
		}
	}
}

func (c *canvas) box(x0, y0, x1, y1 int) {
	c.rect(x0, y0, x1, y0+2, inkMeta)
	c.rect(x0, y1-2, x1, y1, inkMeta)
	c.rect(x0, y0, x0+2, y1, inkMeta)
	c.rect(x1-2, y0, x1, y1, inkMeta)
}

func (c *canvas) encode(ctx context.Context) ([]byte, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	for y := 0; y < Height; y++ {
		for x := 0; x < Width; x++ {
			for ink := inkText; ink < inks; ink++ {
				if c.masks[ink].AlphaAt(x, y).A >= threshold {
					c.img.SetColorIndex(x, y, ink)
				}
			}
		}
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	var buf bytes.Buffer
	if err := (&png.Encoder{CompressionLevel: png.BestCompression}).Encode(&buf, c.img); err != nil {
		return nil, err
	}
	if buf.Len() > MaxImageBytes {
		return nil, ErrTooLarge
	}
	return buf.Bytes(), nil
}

func (c *canvas) header() int {
	y := top
	for _, row := range c.r.banner {
		y += bannerRow
		c.text(margin, y, row, inkMeta)
	}
	return y
}

func (r *Renderer) wrap(s string, width, lines int) []string {
	runes := []rune(s)
	var out []string
	for len(runes) > 0 && len(out) < lines {
		if len(runes) <= width {
			out = append(out, string(runes))
			runes = nil
			break
		}
		cut := width
		for i := width; i > width/2; i-- {
			if runes[i] == ' ' {
				cut = i
				break
			}
		}
		out = append(out, strings.TrimRight(string(runes[:cut]), " "))
		runes = []rune(strings.TrimLeft(string(runes[cut:]), " "))
	}
	if len(runes) > 0 && len(out) > 0 {
		last := []rune(out[len(out)-1])
		if len(last) >= width {
			last = last[:width-1]
		}
		out[len(out)-1] = string(last) + string(ellipsis)
	}
	return out
}

func onlyMissing(s string) bool {
	for _, ru := range s {
		if ru != missing && ru != ' ' {
			return false
		}
	}
	return true
}

func (r *Renderer) Paste(ctx context.Context, p Paste) ([]byte, error) {
	if len(p.Lines) > MaxLines || p.Created.IsZero() {
		return nil, ErrInput
	}
	c := r.canvas()
	y := c.header() + 16
	title := r.Clean(p.Title, TitleColumns*MaxTitleLines)
	head := "::"
	if title != "" && !onlyMissing(title) {
		head = ":: " + title
	}
	for _, line := range r.wrap(head, TitleColumns, MaxTitleLines) {
		y += lineStep + 4
		c.text(margin, y, line, inkTitle)
	}
	var meta []string
	if p.Author != "" {
		a := "@" + r.Clean(p.Author, 24)
		if p.Rank != "" {
			a += " [" + r.Clean(p.Rank, 12) + "]"
		}
		meta = append(meta, a)
	}
	meta = append(meta, p.Created.UTC().Format(time.DateOnly))
	y += lineStep + 8
	c.text(margin, y, strings.Join(meta, " · "), inkMeta)
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if len(p.Lines) > 0 {
		boxTop := y + 16
		c.box(margin, boxTop, margin+MaxLineColumns*r.cell+2*boxPad, boxTop+len(p.Lines)*lineStep+2*boxPad-4)
		ly := boxTop + boxPad - 4
		for _, line := range p.Lines {
			ly += lineStep
			c.text(margin+boxPad, ly, r.Clean(line, MaxLineColumns), inkText)
		}
	}
	return c.encode(ctx)
}

func (r *Renderer) Profile(ctx context.Context, u Profile) ([]byte, error) {
	if len(u.Banner) > MaxBannerLines || u.Joined.IsZero() || u.Username == "" {
		return nil, ErrInput
	}
	name, err := r.block.Render(u.Username)
	if err != nil {
		return nil, ErrInput
	}
	c := r.canvas()
	y := c.header() + 24
	if len(u.Banner) > 0 {
		boxTop := y
		c.box(margin, boxTop, margin+MaxLineColumns*r.cell+2*boxPad, boxTop+len(u.Banner)*lineStep+2*boxPad-4)
		ly := boxTop + boxPad - 4
		for _, line := range u.Banner {
			ly += lineStep
			c.text(margin+boxPad, ly, r.Clean(line, MaxLineColumns), inkText)
		}
		y = boxTop + len(u.Banner)*lineStep + 2*boxPad + 8
	}
	cols := 0
	for _, row := range name {
		cols = max(cols, len(row))
	}
	cellW := min(16, (Width-2*margin)/max(cols, 1))
	cellH := cellW * 3 / 2
	for i, row := range name {
		for j := 0; j < len(row); j++ {
			if row[j] != ' ' {
				c.rect(margin+j*cellW, y+i*cellH, margin+(j+1)*cellW, y+(i+1)*cellH, inkTitle)
			}
		}
	}
	y += len(name)*cellH + lineStep + 8
	if u.Rank != "" {
		c.text(margin, y, "["+r.Clean(u.Rank, 12)+"]", inkText)
		y += lineStep + 4
	}
	c.text(margin, y, "@"+r.Clean(u.Username, 24)+" · since "+u.Joined.UTC().Format("2006-01"), inkMeta)
	return c.encode(ctx)
}
