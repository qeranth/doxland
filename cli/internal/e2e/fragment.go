package e2e

import "strings"

type SecretKind int

const (
	SecretNone SecretKind = iota
	SecretV1
	SecretKey
	SecretPassphrase
)

type Fragment struct {
	Kind   SecretKind
	Key    *MasterKey
	Anchor *[AnchorLen]byte
	Pin    *ID
}

func (f *Fragment) Wipe() {
	if f.Key != nil {
		f.Key.Wipe()
	}
}

func ParseFragment(raw string) (*Fragment, error) {
	text := strings.TrimPrefix(raw, "#")
	if len(text) > FragmentMaxBytes {
		return nil, ErrLink
	}
	f := &Fragment{}
	for _, item := range strings.Split(text, "&") {
		name, value, _ := strings.Cut(item, "=")
		var kind SecretKind
		switch name {
		case "k", "k2":
			key, err := ParseMasterKey(value)
			if err != nil {
				f.Wipe()
				return nil, err
			}
			if f.Kind != SecretNone {
				key.Wipe()
				f.Wipe()
				return nil, ErrLink
			}
			kind = SecretKey
			if name == "k" {
				kind = SecretV1
			}
			f.Key = key
		case "p2":
			raw, ok := decodeExact(value, AnchorLen)
			if !ok || f.Kind != SecretNone {
				f.Wipe()
				return nil, ErrLink
			}
			var anchor [AnchorLen]byte
			copy(anchor[:], raw)
			f.Anchor = &anchor
			kind = SecretPassphrase
		case "h2":
			raw, ok := decodeExact(value, IDLen)
			if !ok || f.Pin != nil {
				f.Wipe()
				return nil, ErrLink
			}
			var pin ID
			copy(pin[:], raw)
			f.Pin = &pin
			continue
		default:
			continue
		}
		f.Kind = kind
	}
	if f.Pin != nil && (f.Kind == SecretNone || f.Kind == SecretV1) {
		f.Wipe()
		return nil, ErrLink
	}
	return f, nil
}

func KeyFragment(key *MasterKey, pin *ID) string {
	var b strings.Builder
	b.WriteString("k2=")
	b.WriteString(key.Encode())
	if pin != nil {
		b.WriteString("&h2=")
		b.WriteString(encode(pin[:]))
	}
	return b.String()
}

func PassphraseFragment(anchor [AnchorLen]byte, pin *ID) string {
	var b strings.Builder
	b.WriteString("p2=")
	b.WriteString(encode(anchor[:]))
	if pin != nil {
		b.WriteString("&h2=")
		b.WriteString(encode(pin[:]))
	}
	return b.String()
}

func EncodeID(id ID) string { return encode(id[:]) }

func ParseID(text string) (ID, bool) {
	var id ID
	raw, ok := decodeExact(text, IDLen)
	if ok {
		copy(id[:], raw)
	}
	return id, ok
}
