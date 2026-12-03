package e2e

import (
	"bufio"
	"crypto/hkdf"
	"crypto/hmac"
	"crypto/sha256"
	"crypto/subtle"
	"os"
	"strconv"
	"strings"
	"unicode/utf8"

	"golang.org/x/crypto/argon2"
	"golang.org/x/text/unicode/norm"
)

type MasterKey struct{ b [KeyLen]byte }

func NewMasterKey(b [KeyLen]byte) *MasterKey { return &MasterKey{b: b} }

func ParseMasterKey(text string) (*MasterKey, error) {
	raw, ok := decodeExact(text, KeyLen)
	if !ok {
		return nil, ErrLink
	}
	key := &MasterKey{}
	copy(key.b[:], raw)
	wipe(raw)
	return key, nil
}

func (k *MasterKey) Encode() string { return encode(k.b[:]) }

func (k *MasterKey) Wipe() { wipe(k.b[:]) }

func (k *MasterKey) String() string { return "MasterKey(..)" }

type Passphrase struct {
	b     []byte
	chars int
}

func NewPassphrase(text string) (*Passphrase, error) {
	if text == "" || len(text) > PassphraseMaxBytes*4 || !utf8.ValidString(text) {
		return nil, ErrPassphrase
	}
	normalized := norm.NFC.Bytes([]byte(text))
	if len(normalized) > PassphraseMaxBytes {
		wipe(normalized)
		return nil, ErrPassphrase
	}
	return &Passphrase{b: normalized, chars: utf8.RuneCount(normalized)}, nil
}

func (p *Passphrase) Chars() int { return p.chars }

func (p *Passphrase) Wipe() { wipe(p.b) }

func (p *Passphrase) String() string { return "Passphrase(..)" }

const argonHeadroomKiB = 64 * 1024

var meminfoPath = "/proc/meminfo"

func availableKiB() (uint64, bool) {
	f, err := os.Open(meminfoPath)
	if err != nil {
		return 0, false
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		rest, ok := strings.CutPrefix(scanner.Text(), "MemAvailable:")
		if !ok {
			continue
		}
		value, unit, _ := strings.Cut(strings.TrimSpace(rest), " ")
		kib, err := strconv.ParseUint(value, 10, 64)
		if err != nil || unit != "kB" {
			return 0, false
		}
		return kib, true
	}
	return 0, false
}

func affordable(mKiB uint32) bool {
	available, known := availableKiB()
	return !known || uint64(mKiB)+argonHeadroomKiB <= available
}

func stretch(passphrase *Passphrase, salt []byte, params ArgonParams) ([]byte, error) {
	if passphrase == nil || len(passphrase.b) == 0 || len(passphrase.b) > PassphraseMaxBytes {
		return nil, ErrPassphrase
	}
	if !affordable(params.MKiB) {
		return nil, ErrMemory
	}
	return argon2.IDKey(passphrase.b, salt, params.T, params.MKiB, ArgonP, KeyLen), nil
}

func subkey(ikm, salt []byte, label string, context []byte) ([]byte, error) {
	key, err := hkdf.Key(sha256.New, ikm, salt, label+string(context), KeyLen)
	if err != nil {
		return nil, ErrDecrypt
	}
	return key, nil
}

func mac(key []byte, parts ...[]byte) []byte {
	m := hmac.New(sha256.New, key)
	for _, part := range parts {
		m.Write(part)
	}
	return m.Sum(nil)
}

func ctEqual(a, b []byte) bool { return subtle.ConstantTimeCompare(a, b) == 1 }
