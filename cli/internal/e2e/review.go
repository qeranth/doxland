package e2e

import "bytes"

type ReviewToken struct{ b []byte }

func (t *ReviewToken) String() string { return "ReviewToken(..)" }

func ParseReviewToken(text string) (*ReviewToken, error) {
	raw, ok := decodeBounded(text, ArmoredLen(ReviewPasteLen))
	if !ok || len(raw) < 5 {
		wipe(raw)
		return nil, ErrLink
	}
	var expected int
	switch raw[4] {
	case KindPaste:
		expected = ReviewPasteLen
	case KindComment:
		expected = ReviewCommentLen
	case KindPhoto:
		expected = ReviewPhotoLen
	default:
		wipe(raw)
		return nil, ErrLink
	}
	if len(raw) != expected || !bytes.Equal(raw[:4], ReviewMagic[:]) {
		wipe(raw)
		return nil, ErrLink
	}
	return &ReviewToken{b: raw}, nil
}

func (t *ReviewToken) Encode() string { return encode(t.b) }

func (t *ReviewToken) IsPaste() bool { return t.b[4] == KindPaste }

func (t *ReviewToken) Kind() byte { return t.b[4] }

func (t *ReviewToken) Target() ID {
	var id ID
	copy(id[:], t.b[5:5+IDLen])
	return id
}

func (t *ReviewToken) Wipe() { wipe(t.b) }

func (t *ReviewToken) key(index int) []byte {
	start := 5 + IDLen + index*KeyLen
	return append([]byte(nil), t.b[start:start+KeyLen]...)
}

func buildReviewToken(kind byte, target ID, keys ...[]byte) *ReviewToken {
	out := make([]byte, 0, ReviewPasteLen)
	out = append(out, ReviewMagic[:]...)
	out = append(out, kind)
	out = append(out, target[:]...)
	for _, key := range keys {
		out = append(out, key...)
	}
	return &ReviewToken{b: out}
}

func (k *PasteKey) ReviewToken(envelope []byte) (*ReviewToken, error) {
	env, err := ParsePaste(envelope)
	if err != nil {
		return nil, err
	}
	keys, err := k.authenticate(env)
	if err != nil {
		return nil, err
	}
	defer keys.wipe()
	if _, err := openWith(env, keys); err != nil {
		return nil, err
	}
	return buildReviewToken(KindPaste, env.ID(), keys.title, keys.meta, keys.content), nil
}

func (k *PasteKey) CommentReviewToken(comment []byte) (*ReviewToken, error) {
	opened, err := k.OpenComment(comment)
	if err != nil {
		return nil, err
	}
	commitKey, textKey, err := k.commentKeys()
	if err != nil {
		return nil, err
	}
	wipe(commitKey)
	defer wipe(textKey)
	return buildReviewToken(KindComment, opened.ID, textKey), nil
}

func ReviewPaste(token *ReviewToken, envelope []byte) (*OpenedPaste, error) {
	if !token.IsPaste() {
		return nil, ErrLink
	}
	env, err := ParsePaste(envelope)
	if err != nil {
		return nil, err
	}
	id, target := env.ID(), token.Target()
	if !ctEqual(id[:], target[:]) {
		return nil, ErrDecrypt
	}
	keys := readKeys{title: token.key(0), meta: token.key(1), content: token.key(2)}
	defer keys.wipe()
	return openWith(env, keys)
}

func ReviewComment(token *ReviewToken, comment []byte) (*OpenedComment, error) {
	if token.Kind() != KindComment {
		return nil, ErrLink
	}
	env, err := ParseComment(comment)
	if err != nil {
		return nil, err
	}
	id, target := env.ID(), token.Target()
	if !ctEqual(id[:], target[:]) {
		return nil, ErrDecrypt
	}
	key := token.key(0)
	defer wipe(key)
	return openCommentWith(env, key)
}
