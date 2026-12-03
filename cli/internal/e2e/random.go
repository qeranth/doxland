package e2e

import "crypto/rand"

func fill(b []byte) error {
	if _, err := rand.Read(b); err != nil || isZero(b) {
		return ErrEntropy
	}
	return nil
}

func RandomMasterKey() (*MasterKey, error) {
	key := &MasterKey{}
	if err := fill(key.b[:]); err != nil {
		return nil, err
	}
	return key, nil
}

func RandomPasteSalt() ([SaltLen]byte, error) {
	var salt [SaltLen]byte
	return salt, fill(salt[:])
}

func NewEnvelopeRandom() (EnvelopeRandom, error) {
	var r EnvelopeRandom
	if err := fill(r.EnvelopeSalt[:]); err != nil {
		return r, err
	}
	return r, fill(r.NoncePrefix[:])
}

func RandomCommentNonce() ([NonceLen]byte, error) {
	var nonce [NonceLen]byte
	return nonce, fill(nonce[:])
}
