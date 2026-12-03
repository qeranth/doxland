package money

import (
	"encoding/json"
	"errors"
	"math/big"
	"strings"
)

var ErrMalformed = errors.New("malformed")

const maxDigits = 78

var (
	maxUint256   = new(big.Int).Sub(new(big.Int).Lsh(big.NewInt(1), 256), big.NewInt(1))
	maxSafeJSON  = big.NewInt(1 << 53)
	tenThousand  = big.NewInt(10000)
	maxNumeric78 = new(big.Int).Sub(new(big.Int).Exp(big.NewInt(10), big.NewInt(78), nil), big.NewInt(1))
)

func Pow10(n int) *big.Int {
	return new(big.Int).Exp(big.NewInt(10), big.NewInt(int64(n)), nil)
}

func isDigits(s string) bool {
	if s == "" {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

func ParseAtomic(s string) (*big.Int, error) {
	if !isDigits(s) || len(s) > maxDigits || (len(s) > 1 && s[0] == '0') {
		return nil, ErrMalformed
	}
	v, ok := new(big.Int).SetString(s, 10)
	if !ok {
		return nil, ErrMalformed
	}
	return v, nil
}

func ParseHexQuantity(s string) (*big.Int, error) {
	if !strings.HasPrefix(s, "0x") || len(s) < 3 || len(s) > 66 {
		return nil, ErrMalformed
	}
	digits := s[2:]
	if len(digits) > 1 && digits[0] == '0' {
		return nil, ErrMalformed
	}
	for i := 0; i < len(digits); i++ {
		c := digits[i]
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') {
			return nil, ErrMalformed
		}
	}
	v, ok := new(big.Int).SetString(digits, 16)
	if !ok {
		return nil, ErrMalformed
	}
	return v, nil
}

func ParseHexInt64(s string) (int64, error) {
	v, err := ParseHexQuantity(s)
	if err != nil {
		return 0, err
	}
	if !v.IsInt64() {
		return 0, ErrMalformed
	}
	return v.Int64(), nil
}

func ParseUint256Word(s string) (*big.Int, error) {
	s = strings.TrimPrefix(s, "0x")
	if len(s) != 64 {
		return nil, ErrMalformed
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') {
			return nil, ErrMalformed
		}
	}
	v, ok := new(big.Int).SetString(s, 16)
	if !ok {
		return nil, ErrMalformed
	}
	return v, nil
}

func ParseJSONInteger(raw json.RawMessage) (*big.Int, error) {
	t := strings.TrimSpace(string(raw))
	if len(t) >= 2 && t[0] == '"' && t[len(t)-1] == '"' {
		return ParseAtomic(t[1 : len(t)-1])
	}
	v, err := ParseAtomic(t)
	if err != nil {
		return nil, err
	}
	if v.Cmp(maxSafeJSON) > 0 {
		return nil, ErrMalformed
	}
	return v, nil
}

func ParseJSONInt64(raw json.RawMessage) (int64, error) {
	v, err := ParseJSONInteger(raw)
	if err != nil {
		return 0, err
	}
	if !v.IsInt64() {
		return 0, ErrMalformed
	}
	return v.Int64(), nil
}

func InRange(v *big.Int) bool {
	return v.Sign() >= 0 && v.Cmp(maxNumeric78) <= 0
}

func FitsUint256(v *big.Int) bool {
	return v.Sign() >= 0 && v.Cmp(maxUint256) <= 0
}

func FormatDecimal(amount *big.Int, decimals int) string {
	s := amount.String()
	if decimals == 0 {
		return s
	}
	if len(s) <= decimals {
		s = strings.Repeat("0", decimals-len(s)+1) + s
	}
	intPart := s[:len(s)-decimals]
	frac := strings.TrimRight(s[len(s)-decimals:], "0")
	if frac == "" {
		return intPart
	}
	return intPart + "." + frac
}

func ParseDecimal(s string, decimals int) (*big.Int, error) {
	if s == "" || len(s) > maxDigits+1 {
		return nil, ErrMalformed
	}
	intPart, frac, hasDot := strings.Cut(s, ".")
	if !isDigits(intPart) || (len(intPart) > 1 && intPart[0] == '0') {
		return nil, ErrMalformed
	}
	if hasDot && (!isDigits(frac) || len(frac) > decimals || frac[len(frac)-1] == '0') {
		return nil, ErrMalformed
	}
	digits := intPart + frac + strings.Repeat("0", decimals-len(frac))
	v, ok := new(big.Int).SetString(digits, 10)
	if !ok || !InRange(v) {
		return nil, ErrMalformed
	}
	return v, nil
}

const MaxRateE8 = 100000000000000000

func ParsePriceE8(s string) (int64, error) {
	if s == "" || len(s) > 64 {
		return 0, ErrMalformed
	}
	intPart, frac, hasDot := strings.Cut(s, ".")
	if !isDigits(intPart) {
		return 0, ErrMalformed
	}
	if hasDot && (!isDigits(frac) || len(frac) > 18) {
		return 0, ErrMalformed
	}
	if len(frac) > 8 {
		frac = frac[:8]
	}
	digits := intPart + frac + strings.Repeat("0", 8-len(frac))
	v, ok := new(big.Int).SetString(digits, 10)
	if !ok || v.Sign() <= 0 || v.Cmp(big.NewInt(MaxRateE8)) > 0 {
		return 0, ErrMalformed
	}
	return v.Int64(), nil
}

func QuoteRate(rateE8 int64, spreadBps int) *big.Int {
	r := new(big.Int).Mul(big.NewInt(rateE8), big.NewInt(int64(10000-spreadBps)))
	return r.Quo(r, tenThousand)
}

func ceilDiv(a, b *big.Int) *big.Int {
	q, m := new(big.Int).QuoRem(a, b, new(big.Int))
	if m.Sign() > 0 {
		q.Add(q, big.NewInt(1))
	}
	return q
}

func BaseAmount(dueCents int64, decimals int, quoteRate *big.Int, unit *big.Int) *big.Int {
	num := new(big.Int).Mul(big.NewInt(dueCents), Pow10(decimals+6))
	base := ceilDiv(num, quoteRate)
	return new(big.Int).Mul(ceilDiv(base, unit), unit)
}

func RequestedAmount(base *big.Int, unit *big.Int, slot int64) *big.Int {
	return new(big.Int).Add(base, new(big.Int).Mul(unit, big.NewInt(slot)))
}

func Slots(decimals int, unit *big.Int, quoteRate *big.Int) int64 {
	num := new(big.Int).Mul(big.NewInt(10), Pow10(decimals+6))
	den := new(big.Int).Mul(unit, quoteRate)
	s := new(big.Int).Quo(num, den)
	if s.Cmp(big.NewInt(9999)) > 0 {
		return 9999
	}
	return s.Int64()
}

func ValueAt(amount *big.Int, decimals int, quoteRate *big.Int) int64 {
	v := new(big.Int).Mul(amount, quoteRate)
	v.Quo(v, Pow10(decimals+6))
	if !v.IsInt64() {
		return -1
	}
	return v.Int64()
}

func InvoiceValue(received, requested *big.Int, dueCents int64, decimals int, quoteRate *big.Int) int64 {
	switch received.Cmp(requested) {
	case 0:
		return dueCents
	case 1:
		extra := ValueAt(new(big.Int).Sub(received, requested), decimals, quoteRate)
		if extra < 0 {
			return -1
		}
		return dueCents + extra
	default:
		return ValueAt(received, decimals, quoteRate)
	}
}

func StarsPrice(usdCents int64, starsPerUSD int64) int64 {
	n := usdCents * starsPerUSD
	q := n / 100
	if n%100 != 0 {
		q++
	}
	return q
}
