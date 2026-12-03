package app

import (
	"fmt"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"golang.org/x/text/width"

	"doxland/cli/internal/api"
)

const (
	defaultTextWidth = 80
	minTextWidth     = 20
	maxTextWidth     = 400
	minArtRunes      = 4
	maxHangingIndent = 16
	maxFenceIndent   = 3
	minFenceLength   = 3
)

var asChoices = []string{"text", "code"}

func isMarker(r rune) bool {
	switch {
	case r >= 0x01 && r <= 0x08, r == 0x0B, r == 0x0C, r >= 0x0D && r <= 0x1F, r >= 0x7F && r <= 0x9F:
		return true
	case r == 0x061C, r == 0x200E, r == 0x200F, r >= 0x202A && r <= 0x202E, r >= 0x2066 && r <= 0x2069:
		return true
	case r == 0xAD, r == 0x34F, r == 0x115F, r == 0x1160, r == 0x17B4, r == 0x17B5, r >= 0x180B && r <= 0x180F,
		r >= 0x200B && r <= 0x200D, r == 0x2028, r == 0x2029, r >= 0x2060 && r <= 0x2064, r >= 0x206A && r <= 0x206F,
		r == 0x3164, r >= 0xFE00 && r <= 0xFE0F, r == 0xFEFF, r == 0xFFA0, r >= 0xFFF9 && r <= 0xFFFB,
		r >= 0x1D173 && r <= 0x1D17A, r >= 0xE0000 && r <= 0xE007F, r >= 0xE0100 && r <= 0xE01EF:
		return true
	default:
		return false
	}
}

func unsafeRune(r rune) bool {
	return r != '\t' && (isMarker(r) || unicode.IsControl(r) || unicode.Is(unicode.Cf, r))
}

func visibleRune(r rune) bool {
	return !unsafeRune(r) && !unicode.IsSpace(r)
}

func keptJoiner(runes []rune, i int) bool {
	switch runes[i] {
	case 0x200C, 0x200D:
		return i > 0 && i+1 < len(runes) && visibleRune(runes[i-1]) && visibleRune(runes[i+1])
	case 0xFE0E, 0xFE0F:
		return i > 0 && visibleRune(runes[i-1])
	default:
		return false
	}
}

type marking struct {
	prose bool
	caret bool
}

func (m marking) unit(runes []rune, i int) string {
	r := runes[i]
	switch {
	case !unsafeRune(r), m.prose && keptJoiner(runes, i):
		return string(r)
	case m.caret && r < 0x20:
		return "^" + string(r+0x40)
	case m.caret && r == 0x7F:
		return "^?"
	default:
		return fmt.Sprintf("[U+%04X]", r)
	}
}

func (m marking) write(b *strings.Builder, line string) {
	runes := []rune(line)
	for i := range runes {
		b.WriteString(m.unit(runes, i))
	}
}

func splitLines(content string) []string {
	ended := strings.HasSuffix(content, "\n")
	lines := strings.Split(strings.TrimSuffix(content, "\n"), "\n")
	for i, line := range lines {
		if i < len(lines)-1 || ended {
			lines[i] = strings.TrimSuffix(line, "\r")
		}
	}
	return lines
}

func terminalSafe(content string) string {
	var b strings.Builder
	b.Grow(len(content))
	segments := strings.Split(content, "\n")
	for i, segment := range segments {
		ending := ""
		if i < len(segments)-1 {
			ending = "\n"
			if strings.HasSuffix(segment, "\r") {
				segment, ending = segment[:len(segment)-1], "\r\n"
			}
		}
		marking{prose: true, caret: true}.write(&b, segment)
		b.WriteString(ending)
	}
	return b.String()
}

func cellWidth(r rune) int {
	switch {
	case r < utf8.RuneSelf:
		return 1
	case unicode.In(r, unicode.Mn, unicode.Me) || r == 0x200C || r == 0x200D:
		return 0
	}
	switch width.LookupRune(r).Kind() {
	case width.EastAsianWide, width.EastAsianFullwidth:
		return 2
	default:
		return 1
	}
}

type cell struct {
	text  string
	width int
}

func cells(token string, m marking) ([]cell, int) {
	runes := []rune(token)
	out := make([]cell, 0, len(runes))
	total := 0
	for i, r := range runes {
		text := m.unit(runes, i)
		w := len(text)
		if text == string(r) {
			w = cellWidth(r)
		}
		total += w
		if w == 0 && len(out) > 0 {
			out[len(out)-1].text += text
			continue
		}
		out = append(out, cell{text: text, width: w})
	}
	return out, total
}

func boxDrawing(r rune) bool {
	return (r >= 0x2500 && r <= 0x259F) || (r >= 0x2800 && r <= 0x28FF)
}

func alignedSpaces(line string) bool {
	line = strings.TrimRight(line, " ")
	for i := 1; i+1 < len(line); i++ {
		if line[i] != ' ' || line[i+1] != ' ' {
			continue
		}
		if line[i+2] == ' ' || !strings.ContainsRune(".!?:", rune(line[i-1])) {
			return true
		}
		i++
	}
	return false
}

func artLike(line string) bool {
	symbols, total := 0, 0
	for _, r := range line {
		if r == ' ' {
			continue
		}
		total++
		if (r < utf8.RuneSelf && unicode.IsPunct(r)) || unicode.IsSymbol(r) {
			symbols++
		}
	}
	return total >= minArtRunes && 2*symbols > total
}

func preformatted(line string) bool {
	if line == "" {
		return false
	}
	return line[0] == ' ' || line[0] == '\t' || strings.ContainsRune(line, '\t') || strings.ContainsFunc(line, boxDrawing) ||
		alignedSpaces(line) || artLike(line)
}

type fence struct {
	char   byte
	length int
	bare   bool
}

func fenceOf(line string) fence {
	trimmed := strings.TrimLeft(line, " ")
	if len(line)-len(trimmed) > maxFenceIndent || trimmed == "" || (trimmed[0] != '`' && trimmed[0] != '~') {
		return fence{}
	}
	n := 0
	for n < len(trimmed) && trimmed[n] == trimmed[0] {
		n++
	}
	if n < minFenceLength {
		return fence{}
	}
	return fence{char: trimmed[0], length: n, bare: strings.TrimRight(trimmed[n:], " ") == ""}
}

func fenceSlot(c byte) int {
	if c == '~' {
		return 1
	}
	return 0
}

func fencedLines(lines []string) []bool {
	fences := make([]fence, len(lines))
	closers := make([][2]int, len(lines)+1)
	for i := len(lines) - 1; i >= 0; i-- {
		fences[i] = fenceOf(lines[i])
		closers[i] = closers[i+1]
		if f := fences[i]; f.length > 0 && f.bare {
			slot := fenceSlot(f.char)
			closers[i][slot] = max(closers[i][slot], f.length)
		}
	}
	fenced := make([]bool, len(lines))
	var open fence
	for i, f := range fences {
		switch {
		case open.length > 0:
			fenced[i] = true
			if f.bare && f.char == open.char && f.length >= open.length {
				open = fence{}
			}
		case f.length > 0 && closers[i+1][fenceSlot(f.char)] >= f.length:
			fenced[i], open = true, f
		}
	}
	return fenced
}

func hangingIndent(line string) int {
	rest := line
	switch {
	case strings.HasPrefix(rest, "- "), strings.HasPrefix(rest, "* "), strings.HasPrefix(rest, "+ "), strings.HasPrefix(rest, "• "):
		_, size := utf8.DecodeRuneInString(rest)
		rest = rest[size+1:]
	default:
		digits := 0
		for digits < len(rest) && digits < 9 && rest[digits] >= '0' && rest[digits] <= '9' {
			digits++
		}
		if digits == 0 || digits+1 >= len(rest) || (rest[digits] != '.' && rest[digits] != ')') || rest[digits+1] != ' ' {
			return 0
		}
		rest = rest[digits+2:]
	}
	for _, box := range []string{"[ ] ", "[x] ", "[X] "} {
		if strings.HasPrefix(rest, box) {
			rest = rest[len(box):]
			break
		}
	}
	indent := 0
	for _, r := range line[:len(line)-len(rest)] {
		indent += cellWidth(r)
	}
	return min(indent, maxHangingIndent)
}

func wrapLine(b *strings.Builder, line string, limit int) {
	indent := hangingIndent(line)
	pad := strings.Repeat(" ", indent)
	used, start := 0, true
	newline := func() {
		b.WriteString("\n" + pad)
		used, start = indent, true
	}
	for t, token := range strings.Split(line, " ") {
		units, size := cells(token, marking{prose: true})
		if t > 0 && !start {
			if used+1 >= limit || (used+1+size > limit && size <= limit-indent) {
				newline()
			} else {
				b.WriteByte(' ')
				used++
			}
		}
		for _, u := range units {
			if used+u.width > limit && !start {
				newline()
			}
			b.WriteString(u.text)
			used += u.width
			start = false
		}
	}
	b.WriteByte('\n')
}

func renderText(content string, limit int) string {
	var b strings.Builder
	b.Grow(len(content) + len(content)/8)
	lines := splitLines(content)
	fenced := fencedLines(lines)
	for i, line := range lines {
		if fenced[i] || preformatted(line) {
			marking{}.write(&b, line)
			b.WriteByte('\n')
			continue
		}
		wrapLine(&b, line, limit)
	}
	return b.String()
}

func renderCode(content string, color bool) string {
	lines := splitLines(content)
	digits := len(strconv.Itoa(len(lines)))
	var b strings.Builder
	b.Grow(len(content) + len(lines)*(digits+3))
	for i, line := range lines {
		gutter := fmt.Sprintf("%*d |", digits, i+1)
		if color {
			gutter = ansiDim + gutter + ansiReset
		}
		b.WriteString(gutter)
		if line != "" {
			b.WriteByte(' ')
		}
		marking{}.write(&b, line)
		b.WriteByte('\n')
	}
	return b.String()
}

var clusterScripts = []*unicode.RangeTable{unicode.Thai, unicode.Lao, unicode.Khmer, unicode.Myanmar}

func cjkRune(r rune) bool {
	return unicode.In(r, unicode.Han, unicode.Hiragana, unicode.Katakana)
}

func clusterRune(r rune) bool {
	return unicode.In(r, clusterScripts...) && (unicode.IsLetter(r) || unicode.In(r, unicode.Mn, unicode.Mc))
}

func wordRune(r rune) bool {
	return !cjkRune(r) && !clusterRune(r) && (unicode.IsLetter(r) || unicode.IsNumber(r) || unicode.Is(unicode.Other_Alphabetic, r))
}

func wordJoiner(r rune) bool {
	return r == '\'' || r == 0x2019 || r == '-' || r == 0x200C || r == 0x200D
}

func countStats(content string) api.Stats {
	s := api.Stats{Bytes: int64(len(content)), Chars: int64(utf8.RuneCountInString(content)), Lines: int64(strings.Count(content, "\n"))}
	if content != "" && !strings.HasSuffix(content, "\n") {
		s.Lines++
	}
	runes := []rune(content)
	for i := 0; i < len(runes); {
		switch r := runes[i]; {
		case cjkRune(r):
			s.Words++
			s.CJKChars++
			i++
		case clusterRune(r):
			n := 0
			for i < len(runes) && clusterRune(runes[i]) {
				n++
				i++
			}
			s.Words += int64((n + 4) / 5)
		case wordRune(r):
			s.Words++
			i++
			for i < len(runes) && (wordRune(runes[i]) || unicode.In(runes[i], unicode.Mn, unicode.Mc, unicode.Me) ||
				wordJoiner(runes[i]) && i+1 < len(runes) && wordRune(runes[i+1])) {
				i++
			}
		default:
			i++
		}
	}
	if s.Words > 0 {
		s.ReadingSeconds = (60*(s.Words-s.CJKChars)*500 + 60*s.CJKChars*230 + 114_999) / 115_000
	}
	return s
}
