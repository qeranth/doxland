package bech32

import (
	"errors"
	"strings"
)

const charset = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"

var (
	ErrInvalid = errors.New("bech32: invalid")
	generator  = [5]uint32{0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3}
)

func polymod(values []byte) uint32 {
	chk := uint32(1)
	for _, v := range values {
		top := chk >> 25
		chk = (chk&0x1ffffff)<<5 ^ uint32(v)
		for i := range 5 {
			if (top>>uint(i))&1 == 1 {
				chk ^= generator[i]
			}
		}
	}
	return chk
}

func hrpExpand(hrp string) []byte {
	out := make([]byte, 0, len(hrp)*2+1)
	for i := 0; i < len(hrp); i++ {
		out = append(out, hrp[i]>>5)
	}
	out = append(out, 0)
	for i := 0; i < len(hrp); i++ {
		out = append(out, hrp[i]&31)
	}
	return out
}

func checksum(hrp string, data []byte) []byte {
	values := append(hrpExpand(hrp), data...)
	values = append(values, 0, 0, 0, 0, 0, 0)
	mod := polymod(values) ^ 1
	out := make([]byte, 6)
	for i := range 6 {
		out[i] = byte(mod >> uint(5*(5-i)) & 31)
	}
	return out
}

func Encode(hrp string, data []byte) string {
	combined := append(append([]byte{}, data...), checksum(hrp, data)...)
	var sb strings.Builder
	sb.WriteString(hrp)
	sb.WriteByte('1')
	for _, d := range combined {
		sb.WriteByte(charset[d])
	}
	return sb.String()
}

func Decode(s string) (string, []byte, error) {
	if len(s) < 8 || len(s) > 90 {
		return "", nil, ErrInvalid
	}
	lower, upper := false, false
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c < 33 || c > 126 {
			return "", nil, ErrInvalid
		}
		if c >= 'a' && c <= 'z' {
			lower = true
		}
		if c >= 'A' && c <= 'Z' {
			upper = true
		}
	}
	if lower && upper {
		return "", nil, ErrInvalid
	}
	s = strings.ToLower(s)
	pos := strings.LastIndexByte(s, '1')
	if pos < 1 || pos+7 > len(s) {
		return "", nil, ErrInvalid
	}
	hrp := s[:pos]
	data := make([]byte, 0, len(s)-pos-1)
	for i := pos + 1; i < len(s); i++ {
		d := strings.IndexByte(charset, s[i])
		if d < 0 {
			return "", nil, ErrInvalid
		}
		data = append(data, byte(d))
	}
	if polymod(append(hrpExpand(hrp), data...)) != 1 {
		return "", nil, ErrInvalid
	}
	return hrp, data[:len(data)-6], nil
}

func ConvertBits(data []byte, from, to uint, pad bool) ([]byte, error) {
	acc, bits := uint32(0), uint(0)
	maxv := uint32(1<<to) - 1
	out := make([]byte, 0, len(data)*int(from)/int(to)+1)
	for _, v := range data {
		if uint32(v)>>from != 0 {
			return nil, ErrInvalid
		}
		acc = acc<<from | uint32(v)
		bits += from
		for bits >= to {
			bits -= to
			out = append(out, byte(acc>>bits&maxv))
		}
	}
	if pad {
		if bits > 0 {
			out = append(out, byte(acc<<(to-bits)&maxv))
		}
	} else if bits >= from || acc<<(to-bits)&maxv != 0 {
		return nil, ErrInvalid
	}
	return out, nil
}

func EncodeSegwit(hrp string, version byte, program []byte) (string, error) {
	if version != 0 || (len(program) != 20 && len(program) != 32) {
		return "", ErrInvalid
	}
	conv, err := ConvertBits(program, 8, 5, true)
	if err != nil {
		return "", err
	}
	return Encode(hrp, append([]byte{version}, conv...)), nil
}

func DecodeSegwit(hrp, addr string) (byte, []byte, error) {
	gotHRP, data, err := Decode(addr)
	if err != nil || gotHRP != hrp || len(data) < 1 {
		return 0, nil, ErrInvalid
	}
	if data[0] != 0 {
		return 0, nil, ErrInvalid
	}
	program, err := ConvertBits(data[1:], 5, 8, false)
	if err != nil || (len(program) != 20 && len(program) != 32) {
		return 0, nil, ErrInvalid
	}
	return data[0], program, nil
}
