package e2e

import (
	"crypto/rand"
	"encoding/binary"
	"math/big"
	"slices"
	"strings"
	"unicode/utf8"
)

const (
	VariantThumb   byte = 0
	VariantDisplay byte = 1
	VariantFull    byte = 2
	VariantMedium  byte = 3

	ContentJPEG byte = 1
	ContentWebP byte = 2

	TagManifest byte = 6

	AttIDLen          = 16
	PhotoRootLen      = 32
	PhotoHeaderLen    = 65
	PhotoFixedLen     = 107
	PhotoBodyMinLen   = 4096
	PhotoEnvelopeMax  = 12_586_091
	PhotoMaxCount     = 32
	MessagePhotoMax   = 4
	ManifestHeaderLen = 85
	ManifestFixedLen  = 143
	ManifestBodyMin   = 256
	ManifestBodyMax   = 38_912
	ManifestMin       = 399
	ManifestMax       = 39_055
	PhotoEntryMin     = 64
	PhotoEntryMax     = 1208
	AltMaxChars       = 280
	AltMaxBytes       = 1024
	PhotoMaxDimension = 16_384
	VariantMaxEdge    = 4096
	ReviewPhotoLen    = 5 + IDLen + KeyLen

	variantMaskDisplay = 1 << VariantDisplay
	variantMaskAll     = 0x0F
	photoEntryFixed    = AttIDLen + 1 + 2 + 2 + 1 + 2
	variantEntryLen    = 2 + 2 + 4 + IDLen
)

const (
	labelPhoto          = "doxland-e2e-v2 photo\x00"
	labelPhotoHeader    = "doxland-e2e-v2 photo-header\x00"
	labelPhotoCommit    = "doxland-e2e-v2 photo-commit\x00"
	labelPhotoID        = "doxland-e2e-v2 photo-id\x00"
	labelManifest       = "doxland-e2e-v2 manifest\x00"
	labelManifestHeader = "doxland-e2e-v2 manifest-header\x00"
	labelManifestCommit = "doxland-e2e-v2 manifest-commit\x00"
)

var (
	PhotoMagic    = [4]byte{'D', 'X', 'P', '1'}
	ManifestMagic = [4]byte{'D', 'X', 'M', '1'}

	PasteBuckets   = []int{1, 2, 4, 8, 16, 24, 32}
	MessageBuckets = []int{1, 2, 4}

	VariantEdge = map[byte]int{VariantThumb: 320, VariantMedium: 800, VariantDisplay: 1600, VariantFull: VariantMaxEdge}
	VariantMax  = map[byte]int{VariantThumb: 262_144, VariantMedium: 1_048_576, VariantDisplay: 4_194_304, VariantFull: 12_582_912}

	ErrVariant  = failure("variant")
	ErrPhoto    = badInput("photo", "the media module refused the photo")
	ErrManifest = badInput("manifest", "a photo description is longer than 280 characters or 1024 bytes, or contains a control or direction character")
)

type PhotoID [IDLen]byte

type PhotoHeader struct {
	AttID       [AttIDLen]byte
	Variant     byte
	AttSalt     [SaltLen]byte
	NoncePrefix [NoncePrefixLen]byte
	BodyLen     uint32
}

func (h *PhotoHeader) Bytes() []byte {
	out := make([]byte, 0, PhotoHeaderLen)
	out = append(out, PhotoMagic[:]...)
	out = append(out, 1)
	out = append(out, h.AttID[:]...)
	out = append(out, h.Variant)
	out = append(out, h.AttSalt[:]...)
	out = append(out, h.NoncePrefix[:]...)
	return binary.BigEndian.AppendUint32(out, h.BodyLen)
}

type PhotoEnvelope struct {
	Header PhotoHeader
	raw    []byte
	commit []byte
	body   []byte
}

func (e *PhotoEnvelope) HeaderBytes() []byte { return e.raw[:PhotoHeaderLen] }

func (e *PhotoEnvelope) ID() PhotoID { return PhotoEnvelopeID(e.raw) }

func PhotoEnvelopeID(envelope []byte) PhotoID {
	return PhotoID(taggedHash(labelPhotoID, envelope))
}

func validVariant(v byte) bool { return v <= VariantMedium }

func photoBodyLen(variant byte, n uint32) bool {
	limit, ok := VariantMax[variant]
	return ok && n >= PhotoBodyMinLen && int(n) <= limit && Padme(int(n)) == int(n)
}

func prefixError(raw []byte, magic [4]byte) error {
	n := min(len(raw), 4)
	if string(raw[:n]) != string(magic[:n]) {
		return ErrMagic
	}
	if len(raw) < 5 {
		return ErrTruncated
	}
	if raw[4] != 1 {
		return ErrVersion
	}
	return nil
}

func ValidatePhoto(raw []byte) (*PhotoEnvelope, error) {
	if len(raw) > PhotoEnvelopeMax {
		return nil, ErrTooLarge
	}
	if err := prefixError(raw, PhotoMagic); err != nil {
		return nil, err
	}
	if len(raw) < PhotoHeaderLen {
		return nil, ErrTruncated
	}
	var h PhotoHeader
	copy(h.AttID[:], raw[5:21])
	h.Variant = raw[21]
	copy(h.AttSalt[:], raw[22:54])
	copy(h.NoncePrefix[:], raw[54:61])
	h.BodyLen = binary.BigEndian.Uint32(raw[61:65])
	if isZero(h.AttID[:]) || isZero(h.AttSalt[:]) || isZero(h.NoncePrefix[:]) {
		return nil, ErrRandom
	}
	if !validVariant(h.Variant) {
		return nil, ErrVariant
	}
	if !photoBodyLen(h.Variant, h.BodyLen) {
		return nil, ErrSize
	}
	commit, rest, err := field(raw[PhotoHeaderLen:], TagCommit, CommitLen)
	if err != nil {
		return nil, err
	}
	body, rest, err := field(rest, TagBody, BodyCiphertextLen(int(h.BodyLen)))
	if err != nil {
		return nil, err
	}
	if len(rest) != 0 {
		return nil, ErrTrailing
	}
	return &PhotoEnvelope{Header: h, raw: raw, commit: commit, body: body}, nil
}

func field(raw []byte, tag byte, length int) ([]byte, []byte, error) {
	if len(raw) < FieldHeadLen {
		return nil, nil, ErrTruncated
	}
	if raw[0] != tag || binary.BigEndian.Uint32(raw[1:FieldHeadLen]) != uint32(length) {
		return nil, nil, ErrField
	}
	if len(raw) < FieldHeadLen+length {
		return nil, nil, ErrTruncated
	}
	return raw[FieldHeadLen : FieldHeadLen+length], raw[FieldHeadLen+length:], nil
}

type PhotoRoot struct {
	b [PhotoRootLen]byte
}

func NewPhotoRoot(b [PhotoRootLen]byte) (*PhotoRoot, error) {
	if isZero(b[:]) {
		return nil, ErrRandom
	}
	return &PhotoRoot{b: b}, nil
}

func RandomPhotoRoot() (*PhotoRoot, error) {
	var b [PhotoRootLen]byte
	if err := fill(b[:]); err != nil {
		return nil, err
	}
	return NewPhotoRoot(b)
}

func (r *PhotoRoot) Bytes() [PhotoRootLen]byte { return r.b }

func (r *PhotoRoot) Wipe() { wipe(r.b[:]) }

func (r *PhotoRoot) String() string { return "PhotoRoot(..)" }

func (r *PhotoRoot) photoKeys(header []byte, salt [SaltLen]byte) (key, commit []byte, err error) {
	digest := taggedHash(labelPhotoHeader, header)
	if key, err = subkey(r.b[:], salt[:], labelPhoto, digest[:]); err != nil {
		return nil, nil, err
	}
	if commit, err = subkey(r.b[:], salt[:], labelPhotoCommit, digest[:]); err != nil {
		wipe(key)
		return nil, nil, err
	}
	return key, commit, nil
}

type PhotoRandom struct {
	AttSalt     [SaltLen]byte
	NoncePrefix [NoncePrefixLen]byte
}

func NewPhotoRandom() (PhotoRandom, error) {
	var r PhotoRandom
	if err := fill(r.AttSalt[:]); err != nil {
		return r, err
	}
	return r, fill(r.NoncePrefix[:])
}

func photoBody(image []byte, variant byte) ([]byte, error) {
	limit, ok := VariantMax[variant]
	if !ok {
		return nil, ErrVariant
	}
	n := Padme(max(len(image)+4, PhotoBodyMinLen))
	if len(image) == 0 || n > limit {
		return nil, ErrPhoto
	}
	body := make([]byte, n)
	binary.BigEndian.PutUint32(body, uint32(len(image)))
	copy(body[4:], image)
	return body, nil
}

func (r *PhotoRoot) SealPhoto(attID [AttIDLen]byte, variant byte, image []byte, random PhotoRandom) ([]byte, PhotoID, error) {
	if isZero(attID[:]) || isZero(random.AttSalt[:]) || isZero(random.NoncePrefix[:]) {
		return nil, PhotoID{}, ErrRandom
	}
	body, err := photoBody(image, variant)
	if err != nil {
		return nil, PhotoID{}, err
	}
	defer wipe(body)
	h := PhotoHeader{AttID: attID, Variant: variant, AttSalt: random.AttSalt, NoncePrefix: random.NoncePrefix, BodyLen: uint32(len(body))}
	header := h.Bytes()
	key, commitKey, err := r.photoKeys(header, h.AttSalt)
	if err != nil {
		return nil, PhotoID{}, err
	}
	defer wipe(key)
	commitment := mac(commitKey, []byte(labelPhotoCommit), header)
	wipe(commitKey)
	ciphertext, err := sealPhotoBody(key, header, h.NoncePrefix, body)
	if err != nil {
		return nil, PhotoID{}, err
	}
	out := make([]byte, 0, PhotoFixedLen+len(ciphertext))
	out = append(out, header...)
	out = appendField(out, TagCommit, commitment)
	out = appendField(out, TagBody, ciphertext)
	return out, PhotoEnvelopeID(out), nil
}

func photoAAD(header []byte, index uint32) []byte {
	return binary.BigEndian.AppendUint32(recordAAD(labelPhoto, header), index)
}

func sealPhotoBody(key, header []byte, prefix [NoncePrefixLen]byte, body []byte) ([]byte, error) {
	gcm, err := newGCM(key)
	if err != nil {
		return nil, err
	}
	chunks := ChunkCount(len(body))
	out := make([]byte, 0, BodyCiphertextLen(len(body)))
	for index := range chunks {
		start := index * ChunkLen
		end := min(start+ChunkLen, len(body))
		nonce := chunkNonce(prefix, uint32(index), index+1 == chunks)
		out = gcm.Seal(out, nonce[:], body[start:end], photoAAD(header, uint32(index)))
	}
	return out, nil
}

func (r *PhotoRoot) OpenPhoto(raw []byte, expected PhotoID) (*PhotoEnvelope, []byte, error) {
	env, err := ValidatePhoto(raw)
	if err != nil {
		return nil, nil, err
	}
	id := env.ID()
	if !ctEqual(id[:], expected[:]) {
		return nil, nil, ErrDecrypt
	}
	header := env.HeaderBytes()
	key, commitKey, err := r.photoKeys(header, env.Header.AttSalt)
	if err != nil {
		return nil, nil, err
	}
	defer wipe(key)
	want := mac(commitKey, []byte(labelPhotoCommit), header)
	wipe(commitKey)
	if !ctEqual(want, env.commit) {
		return nil, nil, ErrDecrypt
	}
	image, err := openPhotoBody(key, header, env.Header.NoncePrefix, env.body, int(env.Header.BodyLen))
	if err != nil {
		return nil, nil, err
	}
	return env, image, nil
}

func openPhotoBody(key, header []byte, prefix [NoncePrefixLen]byte, ciphertext []byte, bodyLen int) ([]byte, error) {
	gcm, err := newGCM(key)
	if err != nil {
		return nil, err
	}
	chunks := ChunkCount(bodyLen)
	body := make([]byte, 0, bodyLen)
	offset := 0
	for index := range chunks {
		plainLen := min(ChunkLen, bodyLen-index*ChunkLen)
		piece := ciphertext[offset : offset+plainLen+TagLen]
		offset += plainLen + TagLen
		nonce := chunkNonce(prefix, uint32(index), index+1 == chunks)
		opened, err := gcm.Open(body, nonce[:], piece, photoAAD(header, uint32(index)))
		if err != nil {
			wipe(body[:cap(body)])
			return nil, ErrDecrypt
		}
		body = opened
	}
	image, err := PhotoImage(body)
	wipe(body)
	return image, err
}

func PhotoImage(body []byte) ([]byte, error) {
	if len(body) < 4 {
		return nil, ErrDecrypt
	}
	n := binary.BigEndian.Uint32(body)
	if n == 0 || uint64(n) > uint64(len(body)-4) || !isZero(body[4+n:]) {
		return nil, ErrDecrypt
	}
	return append([]byte(nil), body[4:4+n]...), nil
}

func (r *PhotoRoot) PhotoReviewToken(raw []byte, expected PhotoID) (*ReviewToken, error) {
	env, image, err := r.OpenPhoto(raw, expected)
	if err != nil {
		return nil, err
	}
	wipe(image)
	if env.Header.Variant != VariantDisplay {
		return nil, ErrVariant
	}
	key, commitKey, err := r.photoKeys(env.HeaderBytes(), env.Header.AttSalt)
	if err != nil {
		return nil, err
	}
	wipe(commitKey)
	defer wipe(key)
	return buildReviewToken(KindPhoto, ID(env.ID()), key), nil
}

func ReviewPhoto(token *ReviewToken, raw []byte) ([]byte, error) {
	if token.Kind() != KindPhoto {
		return nil, ErrLink
	}
	env, err := ValidatePhoto(raw)
	if err != nil {
		return nil, err
	}
	id, target := env.ID(), token.Target()
	if !ctEqual(id[:], target[:]) {
		return nil, ErrDecrypt
	}
	key := token.key(0)
	defer wipe(key)
	return openPhotoBody(key, env.HeaderBytes(), env.Header.NoncePrefix, env.body, int(env.Header.BodyLen))
}

type VariantEntry struct {
	Variant    byte
	Width      uint16
	Height     uint16
	BodyLen    uint32
	EnvelopeID PhotoID
}

type PhotoEntry struct {
	AttID       [AttIDLen]byte
	ContentType byte
	OrigWidth   uint16
	OrigHeight  uint16
	Variants    []VariantEntry
	Alt         string
}

func (p *PhotoEntry) Variant(v byte) (VariantEntry, bool) {
	for _, e := range p.Variants {
		if e.Variant == v {
			return e, true
		}
	}
	return VariantEntry{}, false
}

type PhotoSet struct {
	Root   [PhotoRootLen]byte
	Photos []PhotoEntry
}

func forbiddenInAlt(r rune) bool { return forbiddenInComment(r) || r == 0 }

func NormalizeAlt(raw string) (string, error) {
	if len(raw) > AltMaxBytes*4 || !utf8.ValidString(raw) {
		return "", ErrManifest
	}
	alt := trim(raw)
	if !validAlt(alt) {
		return "", ErrManifest
	}
	return alt, nil
}

func validAlt(alt string) bool {
	return len(alt) <= AltMaxBytes && utf8.ValidString(alt) && utf8.RuneCountInString(alt) <= AltMaxChars &&
		strings.IndexFunc(alt, forbiddenInAlt) < 0 && trim(alt) == alt
}

func validVariantEntry(v VariantEntry) bool {
	edge, ok := VariantEdge[v.Variant]
	return ok && v.Width >= 1 && v.Height >= 1 && int(max(v.Width, v.Height)) <= edge && photoBodyLen(v.Variant, v.BodyLen)
}

func (s *PhotoSet) check(maxCount int) bool {
	if isZero(s.Root[:]) || len(s.Photos) < 1 || len(s.Photos) > maxCount {
		return false
	}
	seen := map[[AttIDLen]byte]bool{}
	for _, p := range s.Photos {
		if isZero(p.AttID[:]) || seen[p.AttID] || (p.ContentType != ContentJPEG && p.ContentType != ContentWebP) ||
			p.OrigWidth < 1 || p.OrigHeight < 1 || p.OrigWidth > PhotoMaxDimension || p.OrigHeight > PhotoMaxDimension ||
			!validAlt(p.Alt) || len(p.Variants) < 1 || len(p.Variants) > 4 {
			return false
		}
		seen[p.AttID] = true
		hasDisplay := false
		for i, v := range p.Variants {
			if !validVariantEntry(v) || (i > 0 && p.Variants[i-1].Variant >= v.Variant) {
				return false
			}
			hasDisplay = hasDisplay || v.Variant == VariantDisplay
		}
		if !hasDisplay {
			return false
		}
	}
	return true
}

func (s *PhotoSet) Encode(maxCount int) ([]byte, error) {
	for i := range s.Photos {
		slices.SortFunc(s.Photos[i].Variants, func(a, b VariantEntry) int { return int(a.Variant) - int(b.Variant) })
	}
	if !s.check(maxCount) {
		return nil, ErrManifest
	}
	out := make([]byte, 0, PhotoRootLen+1+len(s.Photos)*PhotoEntryMax)
	out = append(out, s.Root[:]...)
	out = append(out, byte(len(s.Photos)))
	for _, p := range s.Photos {
		out = append(out, p.AttID[:]...)
		out = append(out, p.ContentType)
		out = binary.BigEndian.AppendUint16(out, p.OrigWidth)
		out = binary.BigEndian.AppendUint16(out, p.OrigHeight)
		mask := byte(0)
		for _, v := range p.Variants {
			mask |= 1 << v.Variant
		}
		out = append(out, mask)
		for bit := byte(0); bit < 4; bit++ {
			v, ok := p.Variant(bit)
			if !ok {
				continue
			}
			out = binary.BigEndian.AppendUint16(out, v.Width)
			out = binary.BigEndian.AppendUint16(out, v.Height)
			out = binary.BigEndian.AppendUint32(out, v.BodyLen)
			out = append(out, v.EnvelopeID[:]...)
		}
		out = binary.BigEndian.AppendUint16(out, uint16(len(p.Alt)))
		out = append(out, p.Alt...)
	}
	return out, nil
}

func DecodePhotoSet(raw []byte, maxCount int) (*PhotoSet, error) {
	if len(raw) < PhotoRootLen+1 {
		return nil, ErrDecrypt
	}
	s := &PhotoSet{}
	copy(s.Root[:], raw[:PhotoRootLen])
	count := int(raw[PhotoRootLen])
	rest := raw[PhotoRootLen+1:]
	for range count {
		if len(rest) < photoEntryFixed {
			return nil, ErrDecrypt
		}
		var p PhotoEntry
		copy(p.AttID[:], rest[:AttIDLen])
		p.ContentType = rest[AttIDLen]
		p.OrigWidth = binary.BigEndian.Uint16(rest[AttIDLen+1:])
		p.OrigHeight = binary.BigEndian.Uint16(rest[AttIDLen+3:])
		mask := rest[AttIDLen+5]
		rest = rest[AttIDLen+6:]
		if mask&^variantMaskAll != 0 || mask&variantMaskDisplay == 0 {
			return nil, ErrDecrypt
		}
		for bit := byte(0); bit < 4; bit++ {
			if mask&(1<<bit) == 0 {
				continue
			}
			if len(rest) < variantEntryLen {
				return nil, ErrDecrypt
			}
			v := VariantEntry{Variant: bit, Width: binary.BigEndian.Uint16(rest), Height: binary.BigEndian.Uint16(rest[2:]),
				BodyLen: binary.BigEndian.Uint32(rest[4:])}
			copy(v.EnvelopeID[:], rest[8:8+IDLen])
			p.Variants = append(p.Variants, v)
			rest = rest[variantEntryLen:]
		}
		if len(rest) < 2 {
			return nil, ErrDecrypt
		}
		altLen := int(binary.BigEndian.Uint16(rest))
		if altLen > AltMaxBytes || len(rest) < 2+altLen {
			return nil, ErrDecrypt
		}
		p.Alt = string(rest[2 : 2+altLen])
		rest = rest[2+altLen:]
		s.Photos = append(s.Photos, p)
	}
	if len(rest) != 0 || !s.check(maxCount) {
		return nil, ErrDecrypt
	}
	return s, nil
}

type ManifestHeader struct {
	PasteEnvelopeID ID
	ManifestSalt    [SaltLen]byte
	Nonce           [NonceLen]byte
	BodyLen         uint32
}

func (h *ManifestHeader) Bytes() []byte {
	out := make([]byte, 0, ManifestHeaderLen)
	out = append(out, ManifestMagic[:]...)
	out = append(out, 1)
	out = append(out, h.PasteEnvelopeID[:]...)
	out = append(out, h.ManifestSalt[:]...)
	out = append(out, h.Nonce[:]...)
	return binary.BigEndian.AppendUint32(out, h.BodyLen)
}

type ManifestEnvelope struct {
	Header     ManifestHeader
	raw        []byte
	commit     []byte
	ciphertext []byte
}

func ValidateManifest(raw []byte) (*ManifestEnvelope, error) {
	if len(raw) > ManifestMax {
		return nil, ErrTooLarge
	}
	if err := prefixError(raw, ManifestMagic); err != nil {
		return nil, err
	}
	if len(raw) < ManifestHeaderLen {
		return nil, ErrTruncated
	}
	var h ManifestHeader
	copy(h.PasteEnvelopeID[:], raw[5:37])
	copy(h.ManifestSalt[:], raw[37:69])
	copy(h.Nonce[:], raw[69:81])
	h.BodyLen = binary.BigEndian.Uint32(raw[81:85])
	if isZero(h.PasteEnvelopeID[:]) || isZero(h.ManifestSalt[:]) || isZero(h.Nonce[:]) {
		return nil, ErrRandom
	}
	if h.BodyLen < ManifestBodyMin || h.BodyLen > ManifestBodyMax || Padme(int(h.BodyLen)) != int(h.BodyLen) {
		return nil, ErrSize
	}
	commit, rest, err := field(raw[ManifestHeaderLen:], TagCommit, CommitLen)
	if err != nil {
		return nil, err
	}
	ciphertext, rest, err := field(rest, TagManifest, int(h.BodyLen)+TagLen)
	if err != nil {
		return nil, err
	}
	if len(rest) != 0 {
		return nil, ErrTrailing
	}
	return &ManifestEnvelope{Header: h, raw: raw, commit: commit, ciphertext: ciphertext}, nil
}

func (k *PasteKey) manifestKeys(header []byte) (key, commit []byte, err error) {
	digest := taggedHash(labelManifestHeader, header)
	context := k.Context()
	info := append(context[:], digest[:]...)
	if key, err = k.subkey(labelManifest, info); err != nil {
		return nil, nil, err
	}
	if commit, err = k.subkey(labelManifestCommit, info); err != nil {
		wipe(key)
		return nil, nil, err
	}
	return key, commit, nil
}

type ManifestRandom struct {
	ManifestSalt [SaltLen]byte
	Nonce        [NonceLen]byte
}

func NewManifestRandom() (ManifestRandom, error) {
	var r ManifestRandom
	if err := fill(r.ManifestSalt[:]); err != nil {
		return r, err
	}
	return r, fill(r.Nonce[:])
}

func (k *PasteKey) SealManifest(pasteEnvelopeID ID, set *PhotoSet, random ManifestRandom) ([]byte, error) {
	if isZero(pasteEnvelopeID[:]) || isZero(random.ManifestSalt[:]) || isZero(random.Nonce[:]) {
		return nil, ErrRandom
	}
	encoded, err := set.Encode(PhotoMaxCount)
	if err != nil {
		return nil, err
	}
	defer wipe(encoded)
	recordLen := Padme(max(len(encoded)+4, ManifestBodyMin))
	if recordLen > ManifestBodyMax {
		return nil, ErrManifest
	}
	record := make([]byte, recordLen)
	defer wipe(record)
	binary.BigEndian.PutUint32(record, uint32(len(encoded)))
	copy(record[4:], encoded)
	h := ManifestHeader{PasteEnvelopeID: pasteEnvelopeID, ManifestSalt: random.ManifestSalt, Nonce: random.Nonce, BodyLen: uint32(recordLen)}
	header := h.Bytes()
	key, commitKey, err := k.manifestKeys(header)
	if err != nil {
		return nil, err
	}
	defer wipe(key)
	commitment := mac(commitKey, []byte(labelManifestCommit), header)
	wipe(commitKey)
	ciphertext, err := sealRecord(key, random.Nonce, recordAAD(labelManifest, header), record)
	if err != nil {
		return nil, err
	}
	out := make([]byte, 0, ManifestFixedLen+recordLen)
	out = append(out, header...)
	out = appendField(out, TagCommit, commitment)
	return appendField(out, TagManifest, ciphertext), nil
}

func (k *PasteKey) OpenManifest(raw []byte, pasteEnvelopeID ID) (*PhotoSet, error) {
	env, err := ValidateManifest(raw)
	if err != nil {
		return nil, err
	}
	if !ctEqual(env.Header.PasteEnvelopeID[:], pasteEnvelopeID[:]) {
		return nil, ErrDecrypt
	}
	header := raw[:ManifestHeaderLen]
	key, commitKey, err := k.manifestKeys(header)
	if err != nil {
		return nil, err
	}
	defer wipe(key)
	want := mac(commitKey, []byte(labelManifestCommit), header)
	wipe(commitKey)
	if !ctEqual(want, env.commit) {
		return nil, ErrDecrypt
	}
	record, err := openRecord(key, env.Header.Nonce, recordAAD(labelManifest, header), env.ciphertext)
	if err != nil {
		return nil, err
	}
	defer wipe(record)
	n := binary.BigEndian.Uint32(record)
	if uint64(n)+4 > uint64(len(record)) || !isZero(record[4+n:]) || Padme(max(int(n)+4, ManifestBodyMin)) != len(record) {
		return nil, ErrDecrypt
	}
	return DecodePhotoSet(record[4:4+n], PhotoMaxCount)
}

func SlotCount(n int, buckets []int) (int, bool) {
	for _, b := range buckets {
		if b >= n && n >= 1 {
			return b, true
		}
	}
	return 0, false
}

func PaddingFillLen(bodyLen uint32) int { return CommitLen + BodyCiphertextLen(int(bodyLen)) }

func PaddingVariant(h PhotoHeader, fill []byte) ([]byte, error) {
	if isZero(h.AttID[:]) || isZero(h.AttSalt[:]) || isZero(h.NoncePrefix[:]) {
		return nil, ErrRandom
	}
	if !validVariant(h.Variant) || !photoBodyLen(h.Variant, h.BodyLen) {
		return nil, ErrSize
	}
	if len(fill) != PaddingFillLen(h.BodyLen) {
		return nil, ErrRandom
	}
	out := make([]byte, 0, PhotoFixedLen+BodyCiphertextLen(int(h.BodyLen)))
	out = append(out, h.Bytes()...)
	out = appendField(out, TagCommit, fill[:CommitLen])
	return appendField(out, TagBody, fill[CommitLen:]), nil
}

func RandomAttID() ([AttIDLen]byte, error) {
	var id [AttIDLen]byte
	return id, fill(id[:])
}

func (s *PhotoSet) Wipe() {
	wipe(s.Root[:])
}

func RandomPaddingSlot(model []VariantEntry) ([AttIDLen]byte, map[byte][]byte, error) {
	var attID [AttIDLen]byte
	if err := fill(attID[:]); err != nil {
		return attID, nil, err
	}
	out := map[byte][]byte{}
	for _, v := range model {
		h := PhotoHeader{AttID: attID, Variant: v.Variant, BodyLen: v.BodyLen}
		if err := fill(h.AttSalt[:]); err != nil {
			return attID, nil, err
		}
		if err := fill(h.NoncePrefix[:]); err != nil {
			return attID, nil, err
		}
		random := make([]byte, PaddingFillLen(v.BodyLen))
		if err := fill(random); err != nil {
			return attID, nil, err
		}
		env, err := PaddingVariant(h, random)
		if err != nil {
			return attID, nil, err
		}
		out[v.Variant] = env
	}
	return attID, out, nil
}

func Permutation(n int) ([]int, error) {
	out := make([]int, n)
	for i := range out {
		out[i] = i
	}
	for i := n - 1; i > 0; i-- {
		j, err := rand.Int(rand.Reader, big.NewInt(int64(i+1)))
		if err != nil {
			return nil, ErrEntropy
		}
		out[i], out[j.Int64()] = out[j.Int64()], out[i]
	}
	return out, nil
}
