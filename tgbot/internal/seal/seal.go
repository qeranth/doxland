package seal

import (
	"bytes"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"math/bits"
	"unicode/utf8"

	"golang.org/x/crypto/chacha20poly1305"
)

const (
	MagicSealed  = "DXS1"
	MagicWrapped = "DXW1"
	Version      = 0x01
	KeySize      = 32
	NonceSize    = chacha20poly1305.NonceSizeX
	TagSize      = chacha20poly1305.Overhead
	HeaderSize   = 4 + 1 + 2 + NonceSize
	WrappedSize  = 4 + 1 + 4 + NonceSize + KeySize + TagSize
	MaxRecord    = 2097152 + 4

	minPadded  = 64
	sealSalt   = "doxland-seal-v1"
	sealPrefix = "doxland-seal-v1 "
)

var (
	ErrAuth  = errors.New("seal: authentication failed")
	ErrInput = errors.New("seal: invalid input")
)

type Pad uint8

const (
	PadExact Pad = iota
	PadPadme
)

type Purpose struct {
	ID    uint16
	Label string
	Pad   Pad
	Text  bool
	Limit int
}

type Domain uint8

const (
	DomainTgDay  Domain = 0x40
	DomainTgUser Domain = 0x41
)

var (
	UpdatePayload    = Purpose{ID: 0x4001, Label: "update_payload", Pad: PadPadme, Text: true, Limit: 262144}
	OpPayload        = Purpose{ID: 0x4002, Label: "op_payload", Pad: PadPadme, Text: true, Limit: 262144}
	PayReportPayload = Purpose{ID: 0x4003, Label: "pay_report_payload", Pad: PadPadme, Text: true, Limit: 65536}
	TgUserID         = Purpose{ID: 0x4101, Label: "tg_user_id", Pad: PadExact, Limit: 8}
	TgUsername       = Purpose{ID: 0x4102, Label: "tg_username", Pad: PadPadme, Text: true, Limit: 128}
	Purposes         = []Purpose{UpdatePayload, OpPayload, PayReportPayload, TgUserID, TgUsername}
)

type Binding struct {
	Table   string
	Column  string
	Row     string
	Version uint32
}

func (b Binding) valid() bool {
	return len(b.Table) > 0 && len(b.Table) <= 255 && len(b.Column) > 0 && len(b.Column) <= 255 &&
		len(b.Row) > 0 && len(b.Row) <= 255
}

func Padme(n int) int {
	if n < 2 {
		return n
	}
	e := bits.Len(uint(n)) - 1
	s := bits.Len(uint(e))
	z := e - s
	if z <= 0 {
		return n
	}
	mask := (1 << z) - 1
	return (n + mask) &^ mask
}

func recordSize(p Purpose, n int) int {
	if p.Pad == PadPadme {
		return Padme(max(n+4, minPadded))
	}
	return n + 4
}

func PurposeKey(dek []byte, p Purpose) ([]byte, error) {
	if len(dek) != KeySize || allZero(dek) {
		return nil, ErrInput
	}
	return hkdf.Key(sha256.New, dek, []byte(sealSalt), sealPrefix+p.Label+"\x00", KeySize)
}

func aad(header []byte, b Binding) []byte {
	out := make([]byte, 0, len(header)+3+len(b.Table)+len(b.Column)+len(b.Row)+4)
	out = append(out, header...)
	out = append(out, byte(len(b.Table)))
	out = append(out, b.Table...)
	out = append(out, byte(len(b.Column)))
	out = append(out, b.Column...)
	out = append(out, byte(len(b.Row)))
	out = append(out, b.Row...)
	return binary.BigEndian.AppendUint32(out, b.Version)
}

func Seal(dek []byte, p Purpose, b Binding, data []byte) ([]byte, error) {
	var nonce [NonceSize]byte
	if _, err := rand.Read(nonce[:]); err != nil {
		return nil, err
	}
	return SealWithNonce(dek, p, b, data, nonce[:])
}

func SealWithNonce(dek []byte, p Purpose, b Binding, data, nonce []byte) ([]byte, error) {
	if !b.valid() || len(nonce) != NonceSize || allZero(nonce) || len(data) > p.Limit || len(data)+4 > MaxRecord {
		return nil, ErrInput
	}
	if p.Text && !utf8.Valid(data) {
		return nil, ErrInput
	}
	key, err := PurposeKey(dek, p)
	if err != nil {
		return nil, err
	}
	defer clear(key)
	aead, err := chacha20poly1305.NewX(key)
	if err != nil {
		return nil, err
	}
	record := make([]byte, recordSize(p, len(data)))
	defer clear(record)
	binary.BigEndian.PutUint32(record, uint32(len(data)))
	copy(record[4:], data)
	header := make([]byte, HeaderSize, HeaderSize+len(record)+TagSize)
	copy(header, MagicSealed)
	header[4] = Version
	binary.BigEndian.PutUint16(header[5:], p.ID)
	copy(header[7:], nonce)
	return aead.Seal(header, nonce, record, aad(header[:HeaderSize], b)), nil
}

func Open(dek []byte, p Purpose, b Binding, sealed []byte) ([]byte, error) {
	if !b.valid() || len(sealed) < HeaderSize+4+TagSize || len(sealed) > HeaderSize+recordSize(p, p.Limit)+TagSize {
		return nil, ErrAuth
	}
	if string(sealed[:4]) != MagicSealed || sealed[4] != Version || binary.BigEndian.Uint16(sealed[5:]) != p.ID {
		return nil, ErrAuth
	}
	nonce := sealed[7:HeaderSize]
	if allZero(nonce) {
		return nil, ErrAuth
	}
	key, err := PurposeKey(dek, p)
	if err != nil {
		return nil, ErrAuth
	}
	defer clear(key)
	aead, err := chacha20poly1305.NewX(key)
	if err != nil {
		return nil, ErrAuth
	}
	record, err := aead.Open(nil, nonce, sealed[HeaderSize:], aad(sealed[:HeaderSize], b))
	if err != nil {
		return nil, ErrAuth
	}
	defer clear(record)
	n := binary.BigEndian.Uint32(record)
	if uint64(n)+4 > uint64(len(record)) || int(n) > p.Limit || len(record) != recordSize(p, int(n)) || !allZero(record[4+n:]) {
		return nil, ErrAuth
	}
	data := bytes.Clone(record[4 : 4+n])
	if p.Text && !utf8.Valid(data) {
		clear(data)
		return nil, ErrAuth
	}
	return data, nil
}

func PurposeOf(sealed []byte) (uint16, bool) {
	if len(sealed) < HeaderSize || string(sealed[:4]) != MagicSealed || sealed[4] != Version {
		return 0, false
	}
	return binary.BigEndian.Uint16(sealed[5:]), true
}

func WrappedGeneration(wrapped []byte) (uint32, error) {
	if len(wrapped) != WrappedSize || string(wrapped[:4]) != MagicWrapped || wrapped[4] != Version {
		return 0, ErrInput
	}
	g := binary.BigEndian.Uint32(wrapped[5:9])
	if g == 0 || allZero(wrapped[9:9+NonceSize]) {
		return 0, ErrInput
	}
	return g, nil
}

func allZero(b []byte) bool {
	var acc byte
	for _, c := range b {
		acc |= c
	}
	return acc == 0
}
