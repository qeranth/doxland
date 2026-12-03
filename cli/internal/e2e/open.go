package e2e

import "strings"

type Opened struct {
	V1 *string
	V2 *OpenedPaste
}

func checkLink(kind SecretKind, mode Mode, hasPassphrase bool) error {
	switch {
	case kind == SecretNone:
		return ErrKeyMissing
	case kind == SecretKey && mode == ModeKey,
		kind == SecretKey && mode == ModeKeyPassphrase && hasPassphrase,
		kind == SecretPassphrase && mode == ModePassphrase && hasPassphrase:
		return nil
	case kind == SecretKey && mode == ModeKeyPassphrase, kind == SecretPassphrase && mode == ModePassphrase:
		return ErrPassphraseRequired
	default:
		return ErrDecrypt
	}
}

func OpenText(text string, f *Fragment, passphrase *Passphrase, now uint64) (*Opened, error) {
	if IsV1(text) {
		switch f.Kind {
		case SecretNone:
			return nil, ErrKeyMissing
		case SecretV1:
			plain, err := OpenV1(text, f.Key, passphrase)
			if err != nil {
				return nil, err
			}
			return &Opened{V1: &plain}, nil
		default:
			return nil, ErrDecrypt
		}
	}
	key, opened, _, err := OpenWithKey(text, f, passphrase, now)
	if err != nil {
		return nil, err
	}
	key.Wipe()
	return &Opened{V2: opened}, nil
}

func OpenWithKey(text string, f *Fragment, passphrase *Passphrase, now uint64) (*PasteKey, *OpenedPaste, []byte, error) {
	if IsV1(text) {
		return nil, nil, nil, ErrDecrypt
	}
	raw, err := Dearmor(text)
	if err != nil {
		return nil, nil, nil, err
	}
	env, err := ParsePaste(raw)
	if err != nil {
		return nil, nil, nil, err
	}
	if err := checkLink(f.Kind, env.Header.Mode, passphrase != nil); err != nil {
		return nil, nil, nil, err
	}
	if f.Pin != nil && *f.Pin != env.ID() {
		return nil, nil, nil, ErrHistory
	}
	key, err := DerivePasteKey(&env.Header, secretFor(f, passphrase, env.Header.Mode))
	if err != nil {
		return nil, nil, nil, err
	}
	opened, err := key.Open(raw, now)
	if err != nil {
		key.Wipe()
		return nil, nil, nil, err
	}
	return key, opened, raw, nil
}

func NeedsPassphrase(text string) (bool, error) {
	if IsV1(text) {
		return V1NeedsPassphrase(text)
	}
	raw, err := Dearmor(text)
	if err != nil {
		return false, err
	}
	env, err := ParsePaste(raw)
	if err != nil {
		return false, err
	}
	return env.Header.Mode != ModeKey, nil
}

func secretFor(f *Fragment, passphrase *Passphrase, mode Mode) Secret {
	switch {
	case f.Kind == SecretKey && mode == ModeKeyPassphrase:
		return Secret{Key: f.Key, Passphrase: passphrase}
	case f.Kind == SecretKey:
		return Secret{Key: f.Key}
	case f.Kind == SecretPassphrase:
		return Secret{Passphrase: passphrase, Anchor: f.Anchor}
	default:
		return Secret{}
	}
}

func IsV1(text string) bool { return strings.HasPrefix(text, "{") }
