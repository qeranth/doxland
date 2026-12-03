package qr

import (
	"errors"
	"math"
	"strconv"
	"strings"
)

const (
	QuietZone    = 4
	MaxTextBytes = 2048
	maxVersion   = 40
)

var ErrText = errors.New("the QR text must be a printable ASCII http(s) URL of at most 2048 bytes")

var eccCodewordsPerBlock = [maxVersion + 1]int{
	-1, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26,
	26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
}

var eccBlocks = [maxVersion + 1]int{
	-1, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16,
	17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
}

type Code struct {
	Version  int
	Mask     int
	size     int
	modules  [][]bool
	function [][]bool
}

func validText(text string) bool {
	if len(text) > MaxTextBytes {
		return false
	}
	rest, ok := strings.CutPrefix(text, "https://")
	if !ok {
		rest, ok = strings.CutPrefix(text, "http://")
	}
	if !ok || rest == "" {
		return false
	}
	for i := 0; i < len(rest); i++ {
		if rest[i] < 0x21 || rest[i] > 0x7E {
			return false
		}
	}
	return true
}

func rawDataModules(version int) int {
	result := (16*version+128)*version + 64
	if version >= 2 {
		align := version/7 + 2
		result -= (25*align-10)*align - 55
		if version >= 7 {
			result -= 36
		}
	}
	return result
}

func dataCodewords(version int) int {
	return rawDataModules(version)/8 - eccCodewordsPerBlock[version]*eccBlocks[version]
}

func countBits(version int) int {
	if version <= 9 {
		return 8
	}
	return 16
}

func chooseVersion(bits int) (int, bool) {
	for version := 1; version <= maxVersion; version++ {
		if dataCodewords(version) >= (bits+8)/8 {
			return version, true
		}
	}
	return 0, false
}

type bitBuffer []bool

func (b *bitBuffer) append(value, length int) {
	for i := length - 1; i >= 0; i-- {
		*b = append(*b, (value>>i)&1 == 1)
	}
}

func Encode(text string) (*Code, error) {
	if !validText(text) {
		return nil, ErrText
	}
	payload := 8 * len(text)
	provisional, ok := chooseVersion(4 + countBits(1) + payload)
	if !ok {
		return nil, ErrText
	}
	version, ok := chooseVersion(4 + countBits(provisional) + payload)
	if !ok {
		return nil, ErrText
	}
	var bits bitBuffer
	bits.append(0b0100, 4)
	bits.append(len(text), countBits(version))
	for i := 0; i < len(text); i++ {
		bits.append(int(text[i]), 8)
	}
	capacity := dataCodewords(version) * 8
	for i := 0; i < 4 && len(bits) < capacity; i++ {
		bits = append(bits, false)
	}
	for len(bits)%8 != 0 {
		bits = append(bits, false)
	}
	for pad := 0xEC; len(bits) < capacity; pad ^= 0xEC ^ 0x11 {
		bits.append(pad, 8)
	}
	data := make([]byte, capacity/8)
	for i, bit := range bits {
		if bit {
			data[i>>3] |= 1 << (7 - i&7)
		}
	}
	codewords := interleave(version, data)
	best, bestPenalty := (*Code)(nil), math.MaxInt
	for mask := range 8 {
		code := newCode(version)
		code.drawFunctionPatterns()
		code.drawCodewords(codewords)
		code.applyMask(mask)
		code.drawFormatBits(mask)
		code.Mask = mask
		if penalty := code.penalty(); penalty < bestPenalty {
			best, bestPenalty = code, penalty
		}
	}
	return best, nil
}

func newCode(version int) *Code {
	size := version*4 + 17
	c := &Code{Version: version, size: size, modules: make([][]bool, size), function: make([][]bool, size)}
	for y := range size {
		c.modules[y] = make([]bool, size)
		c.function[y] = make([]bool, size)
	}
	return c
}

func (c *Code) Size() int { return c.size }

func (c *Code) Dark(x, y int) bool { return c.modules[y][x] }

func (c *Code) set(x, y int, dark bool) {
	c.modules[y][x] = dark
	c.function[y][x] = true
}

func alignmentPositions(version int) []int {
	if version == 1 {
		return nil
	}
	count := version/7 + 2
	step := (version*8 + count*3 + 5) / (count*4 - 4) * 2
	out := make([]int, count)
	out[0] = 6
	for i, pos := count-1, version*4+17-7; i >= 1; i, pos = i-1, pos-step {
		out[i] = pos
	}
	return out
}

func (c *Code) drawFunctionPatterns() {
	for i := range c.size {
		c.set(6, i, i%2 == 0)
		c.set(i, 6, i%2 == 0)
	}
	c.drawFinder(3, 3)
	c.drawFinder(c.size-4, 3)
	c.drawFinder(3, c.size-4)
	positions := alignmentPositions(c.Version)
	last := len(positions) - 1
	for i, x := range positions {
		for j, y := range positions {
			if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
				continue
			}
			c.drawAlignment(x, y)
		}
	}
	c.drawFormatBits(0)
	c.drawVersion()
}

func (c *Code) drawFinder(x, y int) {
	for dy := -4; dy <= 4; dy++ {
		for dx := -4; dx <= 4; dx++ {
			xx, yy := x+dx, y+dy
			if xx < 0 || xx >= c.size || yy < 0 || yy >= c.size {
				continue
			}
			distance := max(abs(dx), abs(dy))
			c.set(xx, yy, distance != 2 && distance != 4)
		}
	}
}

func (c *Code) drawAlignment(x, y int) {
	for dy := -2; dy <= 2; dy++ {
		for dx := -2; dx <= 2; dx++ {
			c.set(x+dx, y+dy, max(abs(dx), abs(dy)) != 1)
		}
	}
}

func abs(v int) int {
	if v < 0 {
		return -v
	}
	return v
}

func (c *Code) drawFormatBits(mask int) {
	data := mask
	rem := data
	for range 10 {
		rem = rem<<1 ^ (rem>>9)*0x537
	}
	bits := (data<<10 | rem) ^ 0x5412
	bit := func(i int) bool { return bits>>i&1 == 1 }
	for i := range 6 {
		c.set(8, i, bit(i))
	}
	c.set(8, 7, bit(6))
	c.set(8, 8, bit(7))
	c.set(7, 8, bit(8))
	for i := 9; i < 15; i++ {
		c.set(14-i, 8, bit(i))
	}
	for i := range 8 {
		c.set(c.size-1-i, 8, bit(i))
	}
	for i := 8; i < 15; i++ {
		c.set(8, c.size-15+i, bit(i))
	}
	c.set(8, c.size-8, true)
}

func (c *Code) drawVersion() {
	if c.Version < 7 {
		return
	}
	rem := c.Version
	for range 12 {
		rem = rem<<1 ^ (rem>>11)*0x1F25
	}
	bits := c.Version<<12 | rem
	for i := range 18 {
		dark := bits>>i&1 == 1
		a, b := c.size-11+i%3, i/3
		c.set(a, b, dark)
		c.set(b, a, dark)
	}
}

func interleave(version int, data []byte) []byte {
	blocks := eccBlocks[version]
	eccLen := eccCodewordsPerBlock[version]
	raw := rawDataModules(version) / 8
	shortBlocks := blocks - raw%blocks
	shortLen := raw / blocks
	divisor := rsDivisor(eccLen)
	parts := make([][]byte, blocks)
	k := 0
	for i := range blocks {
		n := shortLen - eccLen
		if i >= shortBlocks {
			n++
		}
		block := append([]byte(nil), data[k:k+n]...)
		k += n
		ecc := rsRemainder(block, divisor)
		if i < shortBlocks {
			block = append(block, 0)
		}
		parts[i] = append(block, ecc...)
	}
	out := make([]byte, 0, raw)
	for i := range parts[0] {
		for j, block := range parts {
			if i != shortLen-eccLen || j >= shortBlocks {
				out = append(out, block[i])
			}
		}
	}
	return out
}

func rsMultiply(x, y byte) byte {
	var z byte
	for i := 7; i >= 0; i-- {
		z = z<<1 ^ byte(int(z>>7)*0x1D)
		if y>>i&1 == 1 {
			z ^= x
		}
	}
	return z
}

func rsDivisor(degree int) []byte {
	result := make([]byte, degree)
	result[degree-1] = 1
	root := byte(1)
	for range degree {
		for j := range degree {
			result[j] = rsMultiply(result[j], root)
			if j+1 < degree {
				result[j] ^= result[j+1]
			}
		}
		root = rsMultiply(root, 2)
	}
	return result
}

func rsRemainder(data, divisor []byte) []byte {
	result := make([]byte, len(divisor))
	for _, b := range data {
		factor := b ^ result[0]
		copy(result, result[1:])
		result[len(result)-1] = 0
		for i := range result {
			result[i] ^= rsMultiply(divisor[i], factor)
		}
	}
	return result
}

func (c *Code) drawCodewords(data []byte) {
	i := 0
	for right := c.size - 1; right >= 1; right -= 2 {
		if right == 6 {
			right = 5
		}
		for vert := range c.size {
			for j := range 2 {
				x := right - j
				y := vert
				if (right+1)&2 == 0 {
					y = c.size - 1 - vert
				}
				if !c.function[y][x] && i < len(data)*8 {
					c.modules[y][x] = data[i>>3]>>(7-i&7)&1 == 1
					i++
				}
			}
		}
	}
}

func maskBit(mask, x, y int) bool {
	switch mask {
	case 0:
		return (x+y)%2 == 0
	case 1:
		return y%2 == 0
	case 2:
		return x%3 == 0
	case 3:
		return (x+y)%3 == 0
	case 4:
		return (y/2+x/3)%2 == 0
	case 5:
		return x*y%2+x*y%3 == 0
	case 6:
		return (x*y%2+x*y%3)%2 == 0
	default:
		return ((x+y)%2+x*y%3)%2 == 0
	}
}

func (c *Code) applyMask(mask int) {
	for y := range c.size {
		for x := range c.size {
			if !c.function[y][x] && maskBit(mask, x, y) {
				c.modules[y][x] = !c.modules[y][x]
			}
		}
	}
}

func (c *Code) at(x, y int, vertical bool) bool {
	if vertical {
		return c.modules[x][y]
	}
	return c.modules[y][x]
}

func (c *Code) penalty() int {
	total := 0
	for _, vertical := range []bool{false, true} {
		for i := range c.size {
			run, previous := 0, false
			for j := range c.size {
				bit := c.at(j, i, vertical)
				if j > 0 && bit == previous {
					run++
					continue
				}
				if run >= 5 {
					total += 3 + run - 5
				}
				run, previous = 1, bit
			}
			if run >= 5 {
				total += 3 + run - 5
			}
		}
	}
	for y := 0; y+1 < c.size; y++ {
		for x := 0; x+1 < c.size; x++ {
			v := c.modules[y][x]
			if v == c.modules[y][x+1] && v == c.modules[y+1][x] && v == c.modules[y+1][x+1] {
				total += 3
			}
		}
	}
	finder := [7]bool{true, false, true, true, true, false, true}
	for y := range c.size {
		for x := range c.size {
			for _, vertical := range []bool{false, true} {
				if c.finderLike(x, y, vertical, finder) {
					total += 40
				}
			}
		}
	}
	dark := 0
	for y := range c.size {
		for x := range c.size {
			if c.modules[y][x] {
				dark++
			}
		}
	}
	cells := c.size * c.size
	return total + int(math.Floor(math.Abs(float64(dark)/float64(cells)-0.5)*20))*10
}

func (c *Code) finderLike(x, y int, vertical bool, pattern [7]bool) bool {
	along, across := x, y
	if vertical {
		along, across = y, x
	}
	if along+6 >= c.size {
		return false
	}
	get := func(i int) bool { return c.at(i, across, vertical) }
	for i, want := range pattern {
		if get(along+i) != want {
			return false
		}
	}
	light := func(from, to int) bool {
		for i := from; i < to; i++ {
			if get(i) {
				return false
			}
		}
		return true
	}
	return (along+10 < c.size && light(along+7, along+11)) || (along-4 >= 0 && light(along-4, along))
}

func (c *Code) dark(x, y int) bool {
	x -= QuietZone
	y -= QuietZone
	return x >= 0 && y >= 0 && x < c.size && y < c.size && c.modules[y][x]
}

func (c *Code) Width() int { return c.size + 2*QuietZone }

func (c *Code) Unicode() []string {
	width := c.Width()
	lines := make([]string, 0, (width+1)/2)
	for y := 0; y < width; y += 2 {
		var b strings.Builder
		for x := range width {
			top, bottom := c.dark(x, y), c.dark(x, y+1)
			switch {
			case top && bottom:
				b.WriteString("\u2588")
			case top:
				b.WriteString("\u2580")
			case bottom:
				b.WriteString("\u2584")
			default:
				b.WriteByte(' ')
			}
		}
		lines = append(lines, b.String())
	}
	return lines
}

func (c *Code) ASCII() []string {
	width := c.Width()
	lines := make([]string, 0, width)
	for y := range width {
		var b strings.Builder
		for x := range width {
			if c.dark(x, y) {
				b.WriteString("##")
			} else {
				b.WriteString("  ")
			}
		}
		lines = append(lines, b.String())
	}
	return lines
}

func (c *Code) Rows() []string {
	rows := make([]string, c.size)
	for y := range c.size {
		var b strings.Builder
		for x := range c.size {
			if c.modules[y][x] {
				b.WriteByte('1')
			} else {
				b.WriteByte('0')
			}
		}
		rows[y] = b.String()
	}
	return rows
}

func (c *Code) SVG() string {
	width := c.Width()
	var path strings.Builder
	for y := range width {
		for x := 0; x < width; {
			if !c.dark(x, y) {
				x++
				continue
			}
			start := x
			for x < width && c.dark(x, y) {
				x++
			}
			run := strconv.Itoa(x - start)
			path.WriteString("M" + strconv.Itoa(start) + " " + strconv.Itoa(y) + "h" + run + "v1h-" + run + "z")
		}
	}
	w := strconv.Itoa(width)
	pixels := strconv.Itoa(8 * width)
	return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ` + w + ` ` + w + `" width="` + pixels + `" height="` + pixels +
		`" shape-rendering="crispEdges"><rect width="` + w + `" height="` + w + `" fill="#fff"/><path fill="#000" d="` + path.String() + `"/></svg>`
}
