package e2e

type OpenedComment struct {
	ID              ID
	PasteEnvelopeID ID
	Text            string
}

func (k *PasteKey) commentKeys() (commit, text []byte, err error) {
	context := k.Context()
	if commit, err = k.subkey(labelCommentCommit, context[:]); err != nil {
		return nil, nil, err
	}
	if text, err = k.subkey(labelComment, context[:]); err != nil {
		wipe(commit)
		return nil, nil, err
	}
	return commit, text, nil
}

func (k *PasteKey) SealComment(pasteEnvelope []byte, text string, nonce [NonceLen]byte) ([]byte, error) {
	paste, err := ParsePaste(pasteEnvelope)
	if err != nil {
		return nil, err
	}
	keys, err := k.authenticate(paste)
	if err != nil {
		return nil, err
	}
	keys.wipe()
	normalized, err := NormalizeComment(text)
	if err != nil {
		return nil, err
	}
	record, ok := commentRecord(normalized)
	if !ok {
		return nil, ErrComment
	}
	defer wipe(record)
	return k.sealCommentRecord(paste.ID(), nonce, record)
}

func (k *PasteKey) sealCommentRecord(pasteEnvelopeID ID, nonce [NonceLen]byte, record []byte) ([]byte, error) {
	if isZero(nonce[:]) {
		return nil, ErrRandom
	}
	h := CommentHeader{PasteEnvelopeID: pasteEnvelopeID, Nonce: nonce, BodyLen: uint32(len(record))}
	headerArray := h.Encode()
	header := headerArray[:]
	commitKey, textKey, err := k.commentKeys()
	if err != nil {
		return nil, err
	}
	defer wipe(textKey)
	commitment := mac(commitKey, []byte(labelCommit), header)
	wipe(commitKey)
	sealed, err := sealRecord(textKey, nonce, recordAAD(labelComment, header), record)
	if err != nil {
		return nil, err
	}
	out := make([]byte, 0, CommentFixedLen+len(record))
	out = append(out, header...)
	out = appendField(out, TagCommit, commitment)
	out = appendField(out, TagText, sealed)
	if _, err := ParseComment(out); err != nil {
		return nil, err
	}
	return out, nil
}

func (k *PasteKey) OpenComment(comment []byte) (*OpenedComment, error) {
	env, err := ParseComment(comment)
	if err != nil {
		return nil, err
	}
	commitKey, textKey, err := k.commentKeys()
	if err != nil {
		return nil, err
	}
	defer wipe(textKey)
	expected := mac(commitKey, []byte(labelCommit), env.HeaderBytes())
	wipe(commitKey)
	if !ctEqual(expected, env.commit) {
		return nil, ErrDecrypt
	}
	return openCommentWith(env, textKey)
}

func openCommentWith(env *CommentEnvelope, key []byte) (*OpenedComment, error) {
	record, err := openRecord(key, env.Header.Nonce, recordAAD(labelComment, env.HeaderBytes()), env.text)
	if err != nil {
		return nil, err
	}
	defer wipe(record)
	text, ok := parseCommentRecord(record)
	if !ok {
		return nil, ErrDecrypt
	}
	return &OpenedComment{ID: env.ID(), PasteEnvelopeID: env.Header.PasteEnvelopeID, Text: text}, nil
}
