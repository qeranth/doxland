package e2e

import "bytes"

type Sealed struct {
	Armored    string
	Fragment   string
	EnvelopeID ID
	Manifest   string
}

func SealNew(mode Mode, passphrase *Passphrase, params ArgonParams, in PasteInput, now uint64) (*Sealed, error) {
	return SealNewWithPhotos(mode, passphrase, params, in, now, nil)
}

func SealNewWithPhotos(mode Mode, passphrase *Passphrase, params ArgonParams, in PasteInput, now uint64, photos *PhotoSet) (*Sealed, error) {
	if len(in.Content) > SiteContentMaxBytes {
		return nil, ErrContent
	}
	if mode != ModeKey && params == (ArgonParams{}) {
		params, _ = DefaultParams(mode)
	}
	protection := Protection{Mode: mode, Passphrase: passphrase, Params: params}
	if mode != ModePassphrase {
		key, err := RandomMasterKey()
		if err != nil {
			return nil, err
		}
		defer key.Wipe()
		protection.Key = key
	}
	salt, err := RandomPasteSalt()
	if err != nil {
		return nil, err
	}
	key, err := CreatePasteKey(protection, salt)
	if err != nil {
		return nil, err
	}
	defer key.Wipe()
	fragment := PassphraseFragment(key.Anchor(), nil)
	if protection.Key != nil {
		fragment = KeyFragment(protection.Key, nil)
	}
	envelope, err := sealChecked(key, in, nil, now)
	if err != nil {
		return nil, err
	}
	parsed, err := ParseFragment(fragment)
	if err != nil {
		return nil, err
	}
	defer parsed.Wipe()
	armored := Armor(envelope)
	check, opened, _, err := OpenWithKey(armored, parsed, passphrase, now)
	if err != nil {
		return nil, err
	}
	defer check.Wipe()
	if opened.Content != in.Content {
		return nil, ErrDecrypt
	}
	out := &Sealed{Armored: armored, Fragment: fragment, EnvelopeID: EnvelopeID(envelope)}
	if photos != nil {
		manifest, err := sealManifestChecked(key, check, out.EnvelopeID, photos)
		if err != nil {
			return nil, err
		}
		out.Manifest = Armor(manifest)
	}
	return out, nil
}

func sealManifestChecked(key, reader *PasteKey, envelopeID ID, photos *PhotoSet) ([]byte, error) {
	random, err := NewManifestRandom()
	if err != nil {
		return nil, err
	}
	manifest, err := key.SealManifest(envelopeID, photos, random)
	if err != nil {
		return nil, err
	}
	opened, err := reader.OpenManifest(manifest, envelopeID)
	if err != nil {
		return nil, err
	}
	want, err := photos.Encode(PhotoMaxCount)
	if err != nil {
		return nil, err
	}
	got, err := opened.Encode(PhotoMaxCount)
	if err != nil || !bytes.Equal(want, got) {
		return nil, ErrDecrypt
	}
	return manifest, nil
}

func SealNext(key *PasteKey, previous []byte, in PasteInput, now uint64) (*Sealed, error) {
	if len(in.Content) > SiteContentMaxBytes {
		return nil, ErrContent
	}
	envelope, err := sealChecked(key, in, previous, now)
	if err != nil {
		return nil, err
	}
	next, err := ParsePaste(envelope)
	if err != nil {
		return nil, err
	}
	prev, err := ParsePaste(previous)
	if err != nil {
		return nil, err
	}
	if !next.Follows(prev) {
		return nil, ErrHistory
	}
	return &Sealed{Armored: Armor(envelope), EnvelopeID: next.ID()}, nil
}

func sealChecked(key *PasteKey, in PasteInput, previous []byte, now uint64) ([]byte, error) {
	random, err := NewEnvelopeRandom()
	if err != nil {
		return nil, err
	}
	envelope, err := key.Seal(in, previous, random)
	if err != nil {
		return nil, err
	}
	if _, err := ValidateEnvelope(envelope); err != nil {
		return nil, err
	}
	opened, err := key.Open(envelope, now)
	if err != nil {
		return nil, err
	}
	if opened.Content != in.Content || opened.Syntax != in.Syntax || opened.ExpiresAt != in.ExpiresAt || opened.BurnAfterRead != in.BurnAfterRead {
		return nil, ErrDecrypt
	}
	return envelope, nil
}
