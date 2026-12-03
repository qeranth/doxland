package e2e

import (
	"crypto/aes"
	"crypto/cipher"
)

type PasteInput struct {
	Content       string
	Title         string
	Syntax        string
	ExpiresAt     uint64
	BurnAfterRead bool
}

type EnvelopeRandom struct {
	EnvelopeSalt [SaltLen]byte
	NoncePrefix  [NoncePrefixLen]byte
}

type Protection struct {
	Mode       Mode
	Key        *MasterKey
	Passphrase *Passphrase
	Params     ArgonParams
}

type Secret struct {
	Key        *MasterKey
	Passphrase *Passphrase
	Anchor     *[AnchorLen]byte
}

type OpenedPaste struct {
	ID            ID
	Revision      uint32
	Parent        ID
	Title         string
	Syntax        string
	ExpiresAt     uint64
	BurnAfterRead bool
	Content       string
}

type readKeys struct {
	title   []byte
	meta    []byte
	content []byte
}

func (k *readKeys) wipe() {
	wipe(k.title)
	wipe(k.meta)
	wipe(k.content)
}

type PasteKey struct {
	ikm       []byte
	mode      Mode
	argon     ArgonParams
	pasteSalt [SaltLen]byte
}

func (k *PasteKey) String() string { return "PasteKey(" + k.mode.String() + ")" }

func (k *PasteKey) Mode() Mode { return k.mode }

func (k *PasteKey) Params() ArgonParams { return k.argon }

func (k *PasteKey) Wipe() { wipe(k.ikm) }

func (k *PasteKey) Context() [ContextLen]byte { return encodeContext(k.mode, k.argon, k.pasteSalt) }

func (k *PasteKey) Anchor() [AnchorLen]byte {
	var anchor [AnchorLen]byte
	copy(anchor[:], k.pasteSalt[:AnchorLen])
	return anchor
}

func buildIKM(key *MasterKey, stretched []byte) []byte {
	ikm := make([]byte, 0, 2*KeyLen)
	if key != nil {
		ikm = append(ikm, key.b[:]...)
	}
	ikm = append(ikm, stretched...)
	wipe(stretched)
	return ikm
}

func CreatePasteKey(p Protection, pasteSalt [SaltLen]byte) (*PasteKey, error) {
	if isZero(pasteSalt[:]) {
		return nil, ErrRandom
	}
	key := &PasteKey{mode: p.Mode, pasteSalt: pasteSalt}
	switch p.Mode {
	case ModeKey:
		if p.Key == nil {
			return nil, ErrParams
		}
		key.ikm = buildIKM(p.Key, nil)
	case ModeKeyPassphrase:
		if p.Key == nil || p.Passphrase == nil || !p.Params.Allowed(ModeKeyPassphrase) {
			return nil, ErrParams
		}
		stretched, err := stretch(p.Passphrase, pasteSalt[:], p.Params)
		if err != nil {
			return nil, err
		}
		key.argon = p.Params
		key.ikm = buildIKM(p.Key, stretched)
	case ModePassphrase:
		if p.Passphrase == nil {
			return nil, ErrParams
		}
		if p.Passphrase.chars < PassphraseOnlyMinChars {
			return nil, ErrPassphraseShort
		}
		if !p.Params.Allowed(ModePassphrase) {
			return nil, ErrParams
		}
		stretched, err := stretch(p.Passphrase, pasteSalt[:], p.Params)
		if err != nil {
			return nil, err
		}
		key.argon = p.Params
		key.ikm = buildIKM(nil, stretched)
	default:
		return nil, ErrParams
	}
	return key, nil
}

func DerivePasteKey(h *PasteHeader, s Secret) (*PasteKey, error) {
	key := &PasteKey{mode: h.Mode, argon: h.Argon, pasteSalt: h.PasteSalt}
	switch {
	case h.Mode == ModeKey && s.Key != nil:
		key.ikm = buildIKM(s.Key, nil)
	case h.Mode == ModeKeyPassphrase && s.Key != nil:
		if s.Passphrase == nil {
			return nil, ErrPassphraseRequired
		}
		stretched, err := stretch(s.Passphrase, h.PasteSalt[:], h.Argon)
		if err != nil {
			return nil, err
		}
		key.ikm = buildIKM(s.Key, stretched)
	case h.Mode == ModePassphrase && s.Anchor != nil && s.Passphrase != nil:
		if *s.Anchor != h.Anchor() {
			return nil, ErrDecrypt
		}
		stretched, err := stretch(s.Passphrase, h.PasteSalt[:], h.Argon)
		if err != nil {
			return nil, err
		}
		key.ikm = buildIKM(nil, stretched)
	default:
		return nil, ErrDecrypt
	}
	return key, nil
}

func (k *PasteKey) subkey(label string, context []byte) ([]byte, error) {
	return subkey(k.ikm, k.pasteSalt[:], label, context)
}

func (k *PasteKey) envelopeKeys(header []byte) ([]byte, readKeys, error) {
	digest := headerDigest(header)
	commit, err := k.subkey(labelCommit, digest[:])
	if err != nil {
		return nil, readKeys{}, err
	}
	var keys readKeys
	if keys.title, err = k.subkey(labelTitle, digest[:]); err != nil {
		return nil, readKeys{}, err
	}
	if keys.meta, err = k.subkey(labelMeta, digest[:]); err != nil {
		return nil, readKeys{}, err
	}
	if keys.content, err = k.subkey(labelContent, digest[:]); err != nil {
		return nil, readKeys{}, err
	}
	return commit, keys, nil
}

func (k *PasteKey) authenticate(env *PasteEnvelope) (readKeys, error) {
	if env.Header.Context() != k.Context() {
		return readKeys{}, ErrDecrypt
	}
	commit, keys, err := k.envelopeKeys(env.HeaderBytes())
	if err != nil {
		return readKeys{}, err
	}
	expected := mac(commit, []byte(labelCommit), env.HeaderBytes())
	wipe(commit)
	if !ctEqual(expected, env.commit) {
		keys.wipe()
		return readKeys{}, ErrDecrypt
	}
	return keys, nil
}

func (k *PasteKey) Seal(in PasteInput, previous []byte, random EnvelopeRandom) ([]byte, error) {
	title, err := NormalizeTitle(in.Title)
	if err != nil {
		return nil, err
	}
	if !isValidContent(in.Content) {
		return nil, ErrContent
	}
	if !isValidSyntax([]byte(in.Syntax)) {
		return nil, ErrSyntax
	}
	if in.ExpiresAt > ExpiresAtMax {
		return nil, ErrExpiry
	}
	var revision uint32
	var parent ID
	if previous != nil {
		prev, err := ParsePaste(previous)
		if err != nil {
			return nil, err
		}
		keys, err := k.authenticate(prev)
		if err != nil {
			return nil, err
		}
		keys.wipe()
		if prev.Header.Revision == 0xFFFFFFFF {
			return nil, ErrHistory
		}
		revision, parent = prev.Header.Revision+1, prev.ID()
	}
	header := PasteHeader{
		Mode:         k.mode,
		Argon:        k.argon,
		PasteSalt:    k.pasteSalt,
		Revision:     revision,
		Parent:       parent,
		EnvelopeSalt: random.EnvelopeSalt,
		NoncePrefix:  random.NoncePrefix,
		BodyLen:      uint32(BodyLen(len(in.Content))),
	}
	titlePlain, ok := titleRecord(title)
	if !ok {
		return nil, ErrTitle
	}
	metaPlain, ok := metaRecord(meta{
		contentLen:    uint32(len(in.Content)),
		expiresAt:     in.ExpiresAt,
		burnAfterRead: in.BurnAfterRead,
		syntax:        in.Syntax,
	})
	if !ok {
		return nil, ErrSyntax
	}
	body, ok := contentBody(in.Content)
	if !ok {
		return nil, ErrContent
	}
	defer wipe(titlePlain)
	defer wipe(metaPlain)
	defer wipe(body)
	return k.sealRecords(&header, titlePlain, metaPlain, body)
}

func (k *PasteKey) sealRecords(h *PasteHeader, title, metaPlain, body []byte) ([]byte, error) {
	if isZero(h.EnvelopeSalt[:]) || isZero(h.NoncePrefix[:]) {
		return nil, ErrRandom
	}
	headerArray := h.Encode()
	header := headerArray[:]
	commit, keys, err := k.envelopeKeys(header)
	if err != nil {
		return nil, err
	}
	defer keys.wipe()
	commitment := mac(commit, []byte(labelCommit), header)
	wipe(commit)
	titleCT, err := sealRecord(keys.title, titleNonce(h.NoncePrefix), recordAAD(labelTitle, header), title)
	if err != nil {
		return nil, err
	}
	metaCT, err := sealRecord(keys.meta, metaNonce(h.NoncePrefix), recordAAD(labelMeta, header), metaPlain)
	if err != nil {
		return nil, err
	}
	bodyCT, err := sealBody(keys.content, header, h.NoncePrefix, body)
	if err != nil {
		return nil, err
	}
	out := make([]byte, 0, PasteFixedLen+len(bodyCT))
	out = append(out, header...)
	out = appendField(out, TagCommit, commitment)
	out = appendField(out, TagTitle, titleCT)
	out = appendField(out, TagMeta, metaCT)
	out = appendField(out, TagBody, bodyCT)
	if _, err := ParsePaste(out); err != nil {
		return nil, err
	}
	return out, nil
}

func (k *PasteKey) Open(envelope []byte, now uint64) (*OpenedPaste, error) {
	env, err := ParsePaste(envelope)
	if err != nil {
		return nil, err
	}
	keys, err := k.authenticate(env)
	if err != nil {
		return nil, err
	}
	defer keys.wipe()
	opened, err := openWith(env, keys)
	if err != nil {
		return nil, err
	}
	if opened.ExpiresAt != 0 && now >= opened.ExpiresAt {
		return nil, ErrExpired
	}
	return opened, nil
}

func (k *PasteKey) VerifyHistory(revisions [][]byte) ([]*ID, error) {
	if len(revisions) == 0 || revisions[len(revisions)-1] == nil {
		return nil, ErrHistory
	}
	ids := make([]*ID, 0, len(revisions))
	var previous *ID
	for index, raw := range revisions {
		if raw == nil {
			ids = append(ids, nil)
			previous = nil
			continue
		}
		env, err := ParsePaste(raw)
		if err != nil {
			return nil, err
		}
		keys, err := k.authenticate(env)
		if err != nil {
			return nil, err
		}
		keys.wipe()
		if uint64(env.Header.Revision) != uint64(index) || (previous != nil && *previous != env.Header.Parent) {
			return nil, ErrHistory
		}
		if index > 0 && ids[index-1] == nil {
			attested := env.Header.Parent
			ids[index-1] = &attested
		}
		id := env.ID()
		ids = append(ids, &id)
		previous = &id
	}
	return ids, nil
}

func openWith(env *PasteEnvelope, keys readKeys) (*OpenedPaste, error) {
	header := env.HeaderBytes()
	prefix := env.Header.NoncePrefix
	metaPlain, err := openRecord(keys.meta, metaNonce(prefix), recordAAD(labelMeta, header), env.meta)
	if err != nil {
		return nil, err
	}
	defer wipe(metaPlain)
	m, ok := parseMetaRecord(metaPlain, int(env.Header.BodyLen))
	if !ok {
		return nil, ErrDecrypt
	}
	titlePlain, err := openRecord(keys.title, titleNonce(prefix), recordAAD(labelTitle, header), env.title)
	if err != nil {
		return nil, err
	}
	defer wipe(titlePlain)
	title, ok := parseTitleRecord(titlePlain)
	if !ok {
		return nil, ErrDecrypt
	}
	body, err := openBody(keys.content, header, prefix, env.body, int(env.Header.BodyLen))
	if err != nil {
		return nil, err
	}
	defer wipe(body)
	content, ok := parseContentBody(body, int(m.contentLen))
	if !ok {
		return nil, ErrDecrypt
	}
	return &OpenedPaste{
		ID:            env.ID(),
		Revision:      env.Header.Revision,
		Parent:        env.Header.Parent,
		Title:         title,
		Syntax:        m.syntax,
		ExpiresAt:     m.expiresAt,
		BurnAfterRead: m.burnAfterRead,
		Content:       content,
	}, nil
}

func newGCM(key []byte) (cipher.AEAD, error) {
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, ErrDecrypt
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		return nil, ErrDecrypt
	}
	return gcm, nil
}

func sealRecord(key []byte, nonce [NonceLen]byte, aad, plaintext []byte) ([]byte, error) {
	gcm, err := newGCM(key)
	if err != nil {
		return nil, err
	}
	return gcm.Seal(make([]byte, 0, len(plaintext)+TagLen), nonce[:], plaintext, aad), nil
}

func openRecord(key []byte, nonce [NonceLen]byte, aad, ciphertext []byte) ([]byte, error) {
	gcm, err := newGCM(key)
	if err != nil {
		return nil, err
	}
	if len(ciphertext) < TagLen {
		return nil, ErrDecrypt
	}
	plain, err := gcm.Open(nil, nonce[:], ciphertext, aad)
	if err != nil {
		return nil, ErrDecrypt
	}
	return plain, nil
}

func sealBody(key, header []byte, prefix [NoncePrefixLen]byte, body []byte) ([]byte, error) {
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
		out = gcm.Seal(out, nonce[:], body[start:end], chunkAAD(header, uint32(index)))
	}
	return out, nil
}

func openBody(key, header []byte, prefix [NoncePrefixLen]byte, ciphertext []byte, bodyLen int) ([]byte, error) {
	if len(ciphertext) != BodyCiphertextLen(bodyLen) {
		return nil, ErrDecrypt
	}
	gcm, err := newGCM(key)
	if err != nil {
		return nil, err
	}
	chunks := ChunkCount(bodyLen)
	out := make([]byte, 0, bodyLen)
	offset := 0
	for index := range chunks {
		plainLen := min(ChunkLen, bodyLen-index*ChunkLen)
		piece := ciphertext[offset : offset+plainLen+TagLen]
		offset += plainLen + TagLen
		nonce := chunkNonce(prefix, uint32(index), index+1 == chunks)
		opened, err := gcm.Open(out, nonce[:], piece, chunkAAD(header, uint32(index)))
		if err != nil {
			wipe(out[:cap(out)])
			return nil, ErrDecrypt
		}
		out = opened
	}
	return out, nil
}
