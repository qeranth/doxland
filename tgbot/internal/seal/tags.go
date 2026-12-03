package seal

import (
	"crypto/hkdf"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/binary"
	"strings"
)

const PurposeTgIDs = "tg.ids"

func Subkey(purposeKey []byte, purpose, label string) ([]byte, error) {
	if len(purposeKey) != KeySize || allZero(purposeKey) {
		return nil, ErrInput
	}
	return hkdf.Key(sha256.New, purposeKey, nil, "doxland-"+purpose+"-v1 "+label+"\x00", KeySize)
}

type Tagger struct {
	user     []byte
	rendered []byte
	username []byte
}

func NewTagger(tgIDs []byte) (*Tagger, error) {
	t := &Tagger{}
	var err error
	if t.user, err = Subkey(tgIDs, PurposeTgIDs, "user"); err != nil {
		return nil, err
	}
	if t.rendered, err = Subkey(tgIDs, PurposeTgIDs, "rendered"); err != nil {
		return nil, err
	}
	if t.username, err = Subkey(tgIDs, PurposeTgIDs, "username"); err != nil {
		return nil, err
	}
	return t, nil
}

func (t *Tagger) Clone() *Tagger {
	return &Tagger{user: clone(t.user), rendered: clone(t.rendered), username: clone(t.username)}
}

func clone(b []byte) []byte {
	return append([]byte(nil), b...)
}

func (t *Tagger) Wipe() {
	clear(t.user)
	clear(t.rendered)
	clear(t.username)
}

func mac(key, data []byte) []byte {
	m := hmac.New(sha256.New, key)
	m.Write(data)
	return m.Sum(nil)
}

func (t *Tagger) User(tgUserID int64) []byte {
	return mac(t.user, binary.BigEndian.AppendUint64(nil, uint64(tgUserID)))
}

func (t *Tagger) Rendered(text string) []byte {
	return mac(t.rendered, []byte(text))
}

func (t *Tagger) Username(handle string) []byte {
	return mac(t.username, []byte(strings.ToLower(handle)))
}

func UserIDRecord(tgUserID int64) []byte {
	return binary.BigEndian.AppendUint64(nil, uint64(tgUserID))
}

func UserIDFromRecord(b []byte) (int64, bool) {
	if len(b) != 8 {
		return 0, false
	}
	v := int64(binary.BigEndian.Uint64(b))
	return v, v > 0
}
