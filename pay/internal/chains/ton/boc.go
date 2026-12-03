package ton

import (
	"encoding/binary"
	"encoding/hex"
	"errors"
	"hash/crc32"
	"math/big"
	"strings"
	"unicode/utf8"
)

var ErrBOC = errors.New("ton: invalid boc")

const (
	bocMagic = 0xb5ee9c72
	maxCells = 256
	maxDepth = 16
)

type Cell struct {
	data []byte
	bits int
	refs []*Cell
}

var castagnoli = crc32.MakeTable(crc32.Castagnoli)

func ParseBOC(b []byte) (*Cell, error) {
	if len(b) < 6 || binary.BigEndian.Uint32(b) != bocMagic {
		return nil, ErrBOC
	}
	flags := b[4]
	hasIdx, hasCRC := flags&0x80 != 0, flags&0x40 != 0
	size := int(flags & 0x07)
	if size < 1 || size > 4 {
		return nil, ErrBOC
	}
	offBytes := int(b[5])
	if offBytes < 1 || offBytes > 8 {
		return nil, ErrBOC
	}
	p := 6
	read := func(n int) (uint64, error) {
		if p+n > len(b) {
			return 0, ErrBOC
		}
		var v uint64
		for i := 0; i < n; i++ {
			v = v<<8 | uint64(b[p+i])
		}
		p += n
		return v, nil
	}
	cells, err := read(size)
	if err != nil || cells == 0 || cells > maxCells {
		return nil, ErrBOC
	}
	roots, err := read(size)
	if err != nil || roots != 1 {
		return nil, ErrBOC
	}
	if _, err := read(size); err != nil {
		return nil, ErrBOC
	}
	total, err := read(offBytes)
	if err != nil {
		return nil, ErrBOC
	}
	root, err := read(size)
	if err != nil || root >= cells {
		return nil, ErrBOC
	}
	if hasIdx {
		p += int(cells) * offBytes
	}
	end := p + int(total)
	if total > uint64(len(b)) || end > len(b) {
		return nil, ErrBOC
	}
	if hasCRC {
		if end+4 != len(b) || crc32.Checksum(b[:end], castagnoli) != binary.LittleEndian.Uint32(b[end:]) {
			return nil, ErrBOC
		}
	} else if end != len(b) {
		return nil, ErrBOC
	}
	type raw struct {
		data []byte
		bits int
		refs []int
	}
	parsed := make([]raw, cells)
	for i := range parsed {
		if p+2 > end {
			return nil, ErrBOC
		}
		d1, d2 := b[p], b[p+1]
		p += 2
		refCount := int(d1 & 7)
		if d1&8 != 0 || refCount > 4 || d1>>5 != 0 {
			return nil, ErrBOC
		}
		dataLen := int(d2+1) / 2
		if p+dataLen > end {
			return nil, ErrBOC
		}
		data := append([]byte{}, b[p:p+dataLen]...)
		p += dataLen
		bits := dataLen * 8
		if d2%2 == 1 {
			last := data[dataLen-1]
			if last == 0 {
				return nil, ErrBOC
			}
			trailing := 0
			for last&1 == 0 {
				last >>= 1
				trailing++
			}
			bits -= trailing + 1
			data[dataLen-1] &^= byte(1<<(trailing+1)) - 1
		}
		r := raw{data: data, bits: bits}
		for j := 0; j < refCount; j++ {
			idx, err := read(size)
			if err != nil || idx <= uint64(i) || idx >= cells {
				return nil, ErrBOC
			}
			r.refs = append(r.refs, int(idx))
		}
		parsed[i] = r
	}
	if p != end {
		return nil, ErrBOC
	}
	built := make([]*Cell, cells)
	for i := int(cells) - 1; i >= 0; i-- {
		c := &Cell{data: parsed[i].data, bits: parsed[i].bits}
		for _, r := range parsed[i].refs {
			c.refs = append(c.refs, built[r])
		}
		built[i] = c
	}
	if depth(built[root], 0) > maxDepth {
		return nil, ErrBOC
	}
	return built[root], nil
}

func depth(c *Cell, d int) int {
	if d > maxDepth {
		return d
	}
	best := d
	for _, r := range c.refs {
		best = max(best, depth(r, d+1))
	}
	return best
}

type Reader struct {
	c   *Cell
	pos int
	ref int
}

func (c *Cell) Reader() *Reader { return &Reader{c: c} }

func (r *Reader) Remaining() int { return r.c.bits - r.pos }

func (r *Reader) Bit() (bool, error) {
	if r.pos >= r.c.bits {
		return false, ErrBOC
	}
	v := r.c.data[r.pos/8]>>(7-uint(r.pos%8))&1 == 1
	r.pos++
	return v, nil
}

func (r *Reader) Uint(n int) (uint64, error) {
	if n > 64 || r.Remaining() < n {
		return 0, ErrBOC
	}
	var v uint64
	for i := 0; i < n; i++ {
		b, _ := r.Bit()
		v <<= 1
		if b {
			v |= 1
		}
	}
	return v, nil
}

func (r *Reader) Big(n int) (*big.Int, error) {
	if r.Remaining() < n {
		return nil, ErrBOC
	}
	v := new(big.Int)
	for i := 0; i < n; i++ {
		b, _ := r.Bit()
		v.Lsh(v, 1)
		if b {
			v.SetBit(v, 0, 1)
		}
	}
	return v, nil
}

func (r *Reader) Coins() (*big.Int, error) {
	l, err := r.Uint(4)
	if err != nil {
		return nil, err
	}
	return r.Big(int(l) * 8)
}

func (r *Reader) Address() (string, error) {
	tag, err := r.Uint(2)
	if err != nil {
		return "", err
	}
	switch tag {
	case 0:
		return "", nil
	case 2:
		anycast, err := r.Bit()
		if err != nil || anycast {
			return "", ErrBOC
		}
		wc, err := r.Uint(8)
		if err != nil {
			return "", err
		}
		h, err := r.Big(256)
		if err != nil {
			return "", err
		}
		buf := make([]byte, 32)
		h.FillBytes(buf)
		prefix := "0:"
		if wc == 0xff {
			prefix = "-1:"
		} else if wc != 0 {
			return "", ErrBOC
		}
		return prefix + hex.EncodeToString(buf), nil
	}
	return "", ErrBOC
}

func (r *Reader) Ref() (*Cell, error) {
	if r.ref >= len(r.c.refs) {
		return nil, ErrBOC
	}
	c := r.c.refs[r.ref]
	r.ref++
	return c, nil
}

func (r *Reader) bytesRest() ([]byte, error) {
	if r.Remaining()%8 != 0 {
		return nil, ErrBOC
	}
	out := make([]byte, 0, r.Remaining()/8)
	for r.Remaining() > 0 {
		v, _ := r.Uint(8)
		out = append(out, byte(v))
	}
	return out, nil
}

func snakeText(r *Reader) (string, error) {
	var sb strings.Builder
	for depth := 0; depth <= maxDepth; depth++ {
		b, err := r.bytesRest()
		if err != nil {
			return "", err
		}
		sb.Write(b)
		if sb.Len() > 1024 {
			return "", ErrBOC
		}
		next, err := r.Ref()
		if err != nil {
			break
		}
		r = next.Reader()
	}
	s := sb.String()
	if !utf8.ValidString(s) {
		return "", ErrBOC
	}
	return s, nil
}

func Comment(c *Cell) (*string, error) {
	if c == nil {
		return nil, nil
	}
	r := c.Reader()
	if r.Remaining() == 0 && len(c.refs) == 0 {
		return nil, nil
	}
	op, err := r.Uint(32)
	if err != nil {
		return nil, nil
	}
	if op != 0 {
		return nil, nil
	}
	s, err := snakeText(r)
	if err != nil {
		return nil, err
	}
	return &s, nil
}

const OpInternalTransfer = 0x178d4519

type InternalTransfer struct {
	Amount  *big.Int
	From    string
	Comment *string
}

func ParseInternalTransfer(c *Cell) (*InternalTransfer, error) {
	r := c.Reader()
	op, err := r.Uint(32)
	if err != nil || op != OpInternalTransfer {
		return nil, ErrBOC
	}
	if _, err := r.Uint(64); err != nil {
		return nil, err
	}
	amount, err := r.Coins()
	if err != nil {
		return nil, err
	}
	from, err := r.Address()
	if err != nil {
		return nil, err
	}
	if _, err := r.Address(); err != nil {
		return nil, err
	}
	if _, err := r.Coins(); err != nil {
		return nil, err
	}
	out := &InternalTransfer{Amount: amount, From: from}
	inRef, err := r.Bit()
	if err != nil {
		return out, nil
	}
	if inRef {
		ref, err := r.Ref()
		if err != nil {
			return nil, err
		}
		out.Comment, err = Comment(ref)
		return out, err
	}
	if r.Remaining() < 32 {
		return out, nil
	}
	if r.Remaining()%8 != 0 {
		return nil, ErrBOC
	}
	payload := &Cell{bits: r.Remaining()}
	for r.Remaining() > 0 {
		v, _ := r.Uint(8)
		payload.data = append(payload.data, byte(v))
	}
	for {
		ref, err := r.Ref()
		if err != nil {
			break
		}
		payload.refs = append(payload.refs, ref)
	}
	out.Comment, err = Comment(payload)
	return out, err
}

type Builder struct {
	data []byte
	bits int
	refs []*Cell
}

func (b *Builder) Bit(v bool) *Builder {
	if b.bits%8 == 0 {
		b.data = append(b.data, 0)
	}
	if v {
		b.data[b.bits/8] |= 1 << (7 - uint(b.bits%8))
	}
	b.bits++
	return b
}

func (b *Builder) Uint(v uint64, n int) *Builder {
	for i := n - 1; i >= 0; i-- {
		b.Bit(v>>uint(i)&1 == 1)
	}
	return b
}

func (b *Builder) Big(v *big.Int, n int) *Builder {
	for i := n - 1; i >= 0; i-- {
		b.Bit(v.Bit(i) == 1)
	}
	return b
}

func (b *Builder) Coins(v *big.Int) *Builder {
	l := (v.BitLen() + 7) / 8
	b.Uint(uint64(l), 4)
	return b.Big(v, l*8)
}

func (b *Builder) Address(raw string) *Builder {
	if raw == "" {
		return b.Uint(0, 2)
	}
	h, _ := hex.DecodeString(strings.TrimPrefix(raw, "0:"))
	b.Uint(2, 2).Bit(false).Uint(0, 8)
	return b.Big(new(big.Int).SetBytes(h), 256)
}

func (b *Builder) Bytes(p []byte) *Builder {
	for _, c := range p {
		b.Uint(uint64(c), 8)
	}
	return b
}

func (b *Builder) Ref(c *Cell) *Builder {
	b.refs = append(b.refs, c)
	return b
}

func (b *Builder) Cell() *Cell { return &Cell{data: b.data, bits: b.bits, refs: b.refs} }

func TextCell(text string) *Cell {
	head := (&Builder{}).Uint(0, 32)
	data := []byte(text)
	first := min(len(data), 123)
	head.Bytes(data[:first])
	rest := data[first:]
	var chain []*Builder
	for len(rest) > 0 {
		n := min(len(rest), 127)
		chain = append(chain, (&Builder{}).Bytes(rest[:n]))
		rest = rest[n:]
	}
	var next *Cell
	for i := len(chain) - 1; i >= 0; i-- {
		if next != nil {
			chain[i].Ref(next)
		}
		next = chain[i].Cell()
	}
	if next != nil {
		head.Ref(next)
	}
	return head.Cell()
}

func Serialize(root *Cell) []byte {
	var order []*Cell
	index := map[*Cell]int{}
	var visit func(c *Cell)
	visit = func(c *Cell) {
		if _, ok := index[c]; ok {
			return
		}
		index[c] = len(order)
		order = append(order, c)
		for _, r := range c.refs {
			visit(r)
		}
	}
	visit(root)
	var body []byte
	for _, c := range order {
		full := c.bits / 8
		d2 := byte(full*2 + boolInt(c.bits%8 != 0))
		body = append(body, byte(len(c.refs)), d2)
		data := append([]byte{}, c.data[:(c.bits+7)/8]...)
		if c.bits%8 != 0 {
			data[len(data)-1] |= 1 << (7 - uint(c.bits%8))
		}
		body = append(body, data...)
		for _, r := range c.refs {
			body = append(body, byte(index[r]))
		}
	}
	out := binary.BigEndian.AppendUint32(nil, bocMagic)
	out = append(out, 0x40|1, 2, byte(len(order)), 1, 0)
	out = binary.BigEndian.AppendUint16(out, uint16(len(body)))
	out = append(out, 0)
	out = append(out, body...)
	return binary.LittleEndian.AppendUint32(out, crc32.Checksum(out, castagnoli))
}

func boolInt(b bool) int {
	if b {
		return 1
	}
	return 0
}
