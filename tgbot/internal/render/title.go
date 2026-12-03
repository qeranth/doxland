package render

import (
	"strings"
	"unicode"
	"unicode/utf8"
)

func isBidi(r rune) bool {
	return r == 0x061C || r == 0x200E || r == 0x200F || r >= 0x202A && r <= 0x202E || r >= 0x2066 && r <= 0x2069
}

func isCleanControl(r rune) bool {
	return r <= 0x1F || r >= 0x7F && r <= 0x9F || r == 0x2028 || r == 0x2029
}

func IsMarker(r rune) bool {
	switch {
	case r >= 0x01 && r <= 0x08, r == 0x0B, r == 0x0C, r >= 0x0E && r <= 0x1F, r == 0x7F, r >= 0x80 && r <= 0x9F:
		return true
	case r == 0x0D:
		return true
	case isBidi(r):
		return true
	case r == 0x00AD, r == 0x034F, r == 0x115F, r == 0x1160, r == 0x17B4, r == 0x17B5, r >= 0x180B && r <= 0x180F,
		r >= 0x200B && r <= 0x200D, r == 0x2028, r == 0x2029, r >= 0x2060 && r <= 0x2064, r >= 0x206A && r <= 0x206F,
		r == 0x3164, r >= 0xFE00 && r <= 0xFE0F, r == 0xFEFF, r == 0xFFA0, r >= 0xFFF9 && r <= 0xFFFB,
		r >= 0x1D173 && r <= 0x1D17A, r >= 0xE0000 && r <= 0xE007F, r >= 0xE0100 && r <= 0xE01EF:
		return true
	}
	return false
}

func isSpace(r rune) bool {
	return unicode.IsSpace(r) || unicode.Is(unicode.Z, r)
}

func collapse(s string) string {
	var b strings.Builder
	runes := []rune(s)
	for i := 0; i < len(runes); {
		if !isSpace(runes[i]) {
			b.WriteRune(runes[i])
			i++
			continue
		}
		j := i
		for j < len(runes) && isSpace(runes[j]) {
			j++
		}
		if j-i >= 2 {
			b.WriteByte(' ')
		} else {
			b.WriteRune(runes[i])
		}
		i = j
	}
	return strings.TrimFunc(b.String(), isSpace)
}

func CleanTitle(raw string, limit int) string {
	s := strings.ToValidUTF8(raw, "�")
	var b strings.Builder
	for _, r := range s {
		switch {
		case isBidi(r):
		case isCleanControl(r):
			b.WriteByte(' ')
		default:
			b.WriteRune(r)
		}
	}
	s = collapse(b.String())
	b.Reset()
	for _, r := range s {
		if !IsMarker(r) {
			b.WriteRune(r)
		}
	}
	s = collapse(b.String())
	if !visible(s) {
		return ""
	}
	return Cut(s, limit)
}

func visible(s string) bool {
	for _, r := range s {
		if !isSpace(r) && !IsMarker(r) && r != 0x180E && r != 0x3164 && r != 0xFFA0 {
			return true
		}
	}
	return false
}

func Cut(s string, limit int) string {
	if utf8.RuneCountInString(s) <= limit {
		return s
	}
	runes := []rune(s)
	starts := graphemeStarts(runes)
	k := limit - 1
	for k > 0 && !starts[k] {
		k--
	}
	if k == 0 {
		k = limit - 1
	}
	return strings.TrimRightFunc(string(runes[:k]), isSpace) + "…"
}

func isExtend(r rune) bool {
	return unicode.In(r, unicode.Mn, unicode.Me, unicode.Mc) || r >= 0x1F3FB && r <= 0x1F3FF || r == 0x200C || r == 0x200D
}

func isRegional(r rune) bool {
	return r >= 0x1F1E6 && r <= 0x1F1FF
}

type hangul int

const (
	hNone hangul = iota
	hL
	hV
	hT
	hLV
	hLVT
)

func hangulKind(r rune) hangul {
	switch {
	case r >= 0x1100 && r <= 0x115F, r >= 0xA960 && r <= 0xA97C:
		return hL
	case r >= 0x1160 && r <= 0x11A7, r >= 0xD7B0 && r <= 0xD7C6:
		return hV
	case r >= 0x11A8 && r <= 0x11FF, r >= 0xD7CB && r <= 0xD7FB:
		return hT
	case r >= 0xAC00 && r <= 0xD7A3:
		if (r-0xAC00)%28 == 0 {
			return hLV
		}
		return hLVT
	}
	return hNone
}

func graphemeStarts(runes []rune) []bool {
	starts := make([]bool, len(runes)+1)
	starts[len(runes)] = true
	regionalRun := 0
	for i, r := range runes {
		if i == 0 {
			starts[i] = true
		} else {
			prev := runes[i-1]
			hp, hc := hangulKind(prev), hangulKind(r)
			switch {
			case isExtend(r):
			case isRegional(r) && isRegional(prev) && regionalRun%2 == 1:
			case hp == hL && (hc == hL || hc == hV || hc == hLV || hc == hLVT):
			case (hp == hLV || hp == hV) && (hc == hV || hc == hT):
			case (hp == hLVT || hp == hT) && hc == hT:
			default:
				starts[i] = true
			}
		}
		if isRegional(r) {
			regionalRun++
		} else {
			regionalRun = 0
		}
	}
	return starts
}
