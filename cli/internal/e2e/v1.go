package e2e

import (
	"crypto/hkdf"
	"crypto/pbkdf2"
	"crypto/sha256"
	"strings"
	"unicode/utf8"
)

const (
	KDFNone      = "none"
	KDFPBKDF2    = "pbkdf2-sha256-600000"
	pbkdf2Rounds = 600_000
	v1SaltLen    = 16
	v1Info       = "doxland-e2e-v1:aes-256-gcm"
	v1AADPrefix  = "doxland-e2e:v1:"
)

type v1Envelope struct {
	kdf  string
	salt []byte
	iv   [NonceLen]byte
	ct   []byte
}

func splitAt(text string, n int) (string, string, bool) {
	if len(text) < n || (len(text) > n && !utf8.RuneStart(text[n])) {
		return "", "", false
	}
	return text[:n], text[n:], true
}

func parseV1(text string) (*v1Envelope, error) {
	if len(text) > V1EnvelopeMaxBytes {
		return nil, ErrTooLarge
	}
	rest, ok := strings.CutPrefix(text, `{"v":1,"kdf":"`)
	if !ok {
		return nil, ErrMagic
	}
	var kdf string
	switch {
	case strings.HasPrefix(rest, KDFPBKDF2):
		kdf = KDFPBKDF2
	case strings.HasPrefix(rest, KDFNone):
		kdf = KDFNone
	default:
		return nil, ErrKDF
	}
	if rest, ok = strings.CutPrefix(rest[len(kdf):], `","salt":"`); !ok {
		return nil, ErrField
	}
	salt, rest, ok := splitAt(rest, ArmoredLen(v1SaltLen))
	if !ok {
		return nil, ErrTruncated
	}
	if rest, ok = strings.CutPrefix(rest, `","iv":"`); !ok {
		return nil, ErrField
	}
	iv, rest, ok := splitAt(rest, ArmoredLen(NonceLen))
	if !ok {
		return nil, ErrTruncated
	}
	if rest, ok = strings.CutPrefix(rest, `","ct":"`); !ok {
		return nil, ErrField
	}
	ct, ok := strings.CutSuffix(rest, `"}`)
	if !ok {
		return nil, ErrField
	}
	env := &v1Envelope{kdf: kdf}
	if env.salt, ok = decodeExact(salt, v1SaltLen); !ok {
		return nil, ErrEncoding
	}
	ivBytes, ok := decodeExact(iv, NonceLen)
	if !ok {
		return nil, ErrEncoding
	}
	copy(env.iv[:], ivBytes)
	if env.ct, ok = decodeBounded(ct, V1EnvelopeMaxBytes); !ok {
		return nil, ErrEncoding
	}
	if len(env.ct) < TagLen {
		return nil, ErrSize
	}
	return env, nil
}

func ValidateV1(text string) error {
	_, err := parseV1(text)
	return err
}

func V1NeedsPassphrase(text string) (bool, error) {
	env, err := parseV1(text)
	if err != nil {
		return false, err
	}
	return env.kdf == KDFPBKDF2, nil
}

func OpenV1(text string, key *MasterKey, passphrase *Passphrase) (string, error) {
	env, err := parseV1(text)
	if err != nil {
		return "", err
	}
	ikm := make([]byte, 0, 2*KeyLen)
	ikm = append(ikm, key.b[:]...)
	defer wipe(ikm)
	if env.kdf == KDFPBKDF2 {
		if passphrase == nil {
			return "", ErrPassphraseRequired
		}
		stretched, err := pbkdf2.Key(sha256.New, string(passphrase.b), env.salt, pbkdf2Rounds, KeyLen)
		if err != nil {
			return "", ErrDecrypt
		}
		ikm = append(ikm, stretched...)
		wipe(stretched)
	}
	aesKey, err := hkdf.Key(sha256.New, ikm, env.salt, v1Info, KeyLen)
	if err != nil {
		return "", ErrDecrypt
	}
	defer wipe(aesKey)
	plain, err := openRecord(aesKey, env.iv, []byte(v1AADPrefix+env.kdf), env.ct)
	if err != nil {
		return "", err
	}
	defer wipe(plain)
	if !utf8.Valid(plain) {
		return "", ErrDecrypt
	}
	return string(plain), nil
}
