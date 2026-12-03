package e2e

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
)

type Mode byte

const (
	ModeKey           Mode = 1
	ModeKeyPassphrase Mode = 2
	ModePassphrase    Mode = 3
)

func (m Mode) String() string {
	switch m {
	case ModeKey:
		return "key"
	case ModeKeyPassphrase:
		return "key_passphrase"
	case ModePassphrase:
		return "passphrase"
	default:
		return "unknown"
	}
}

type ArgonParams struct {
	MKiB uint32
	T    uint32
}

func (p ArgonParams) Allowed(mode Mode) bool {
	var mMin, tMin uint32
	switch mode {
	case ModeKeyPassphrase:
		mMin, tMin = ArgonMMinKiB, ArgonTMin
	case ModePassphrase:
		mMin, tMin = PassphraseOnlyMMinKiB, PassphraseOnlyTMin
	default:
		return false
	}
	return p.MKiB >= mMin && p.MKiB <= ArgonMMaxKiB && p.MKiB%ArgonMStepKiB == 0 &&
		p.T >= tMin && p.T <= ArgonTMax && uint64(p.MKiB)*uint64(p.T) <= ArgonCostMax
}

func DefaultParams(mode Mode) (ArgonParams, bool) {
	switch mode {
	case ModeKeyPassphrase:
		return KeyPassphraseDefault, true
	case ModePassphrase:
		return PassphraseOnlyDefault, true
	default:
		return ArgonParams{}, false
	}
}

type ID = [IDLen]byte

func taggedHash(label string, data []byte) [32]byte {
	h := sha256.New()
	h.Write([]byte(label))
	h.Write(data)
	var out [32]byte
	h.Sum(out[:0])
	return out
}

func EnvelopeID(envelope []byte) ID { return taggedHash(labelID, envelope) }

func headerDigest(header []byte) [32]byte { return taggedHash(labelHeader, header) }

func recordAAD(label string, header []byte) []byte {
	out := make([]byte, 0, len(label)+len(header)+4)
	out = append(out, label...)
	return append(out, header...)
}

func chunkAAD(header []byte, index uint32) []byte {
	return binary.BigEndian.AppendUint32(recordAAD(labelContent, header), index)
}

func chunkNonce(prefix [NoncePrefixLen]byte, index uint32, last bool) [NonceLen]byte {
	var nonce [NonceLen]byte
	copy(nonce[:NoncePrefixLen], prefix[:])
	binary.BigEndian.PutUint32(nonce[NoncePrefixLen:], index)
	if last {
		nonce[NonceLen-1] = 1
	}
	return nonce
}

func recordNonce(prefix [NoncePrefixLen]byte, last byte) [NonceLen]byte {
	nonce := chunkNonce(prefix, 0xFFFFFFFF, false)
	nonce[NonceLen-1] = last
	return nonce
}

func titleNonce(prefix [NoncePrefixLen]byte) [NonceLen]byte { return recordNonce(prefix, 2) }

func metaNonce(prefix [NoncePrefixLen]byte) [NonceLen]byte { return recordNonce(prefix, 3) }

type PasteHeader struct {
	Mode         Mode
	Argon        ArgonParams
	PasteSalt    [SaltLen]byte
	Revision     uint32
	Parent       ID
	EnvelopeSalt [SaltLen]byte
	NoncePrefix  [NoncePrefixLen]byte
	BodyLen      uint32
}

func encodeContext(mode Mode, argon ArgonParams, salt [SaltLen]byte) [ContextLen]byte {
	var out [ContextLen]byte
	copy(out[:4], Magic[:])
	out[4] = Version
	out[5] = KindPaste
	out[6] = byte(mode)
	if mode != ModeKey {
		binary.BigEndian.PutUint32(out[7:11], argon.MKiB)
		out[11] = byte(argon.T)
		out[12] = ArgonP
	}
	copy(out[13:], salt[:])
	return out
}

func (h *PasteHeader) Context() [ContextLen]byte { return encodeContext(h.Mode, h.Argon, h.PasteSalt) }

func (h *PasteHeader) Anchor() [AnchorLen]byte {
	var anchor [AnchorLen]byte
	copy(anchor[:], h.PasteSalt[:AnchorLen])
	return anchor
}

func (h *PasteHeader) Encode() [PasteHeaderLen]byte {
	var out [PasteHeaderLen]byte
	context := h.Context()
	copy(out[:ContextLen], context[:])
	binary.BigEndian.PutUint32(out[45:49], h.Revision)
	copy(out[49:81], h.Parent[:])
	copy(out[81:113], h.EnvelopeSalt[:])
	copy(out[113:120], h.NoncePrefix[:])
	binary.BigEndian.PutUint32(out[120:124], h.BodyLen)
	return out
}

func checkPrefix(b []byte, kind byte) error {
	n := min(len(b), len(Magic))
	if !bytes.Equal(b[:n], Magic[:n]) {
		return ErrMagic
	}
	if len(b) < 6 {
		return ErrTruncated
	}
	if b[4] != Version {
		return ErrVersion
	}
	if b[5] != kind {
		return ErrKind
	}
	return nil
}

func decodeContext(b []byte) (Mode, ArgonParams, [SaltLen]byte, error) {
	var salt [SaltLen]byte
	if err := checkPrefix(b, KindPaste); err != nil {
		return 0, ArgonParams{}, salt, err
	}
	if len(b) < ContextLen {
		return 0, ArgonParams{}, salt, ErrTruncated
	}
	mode := Mode(b[6])
	if mode != ModeKey && mode != ModeKeyPassphrase && mode != ModePassphrase {
		return 0, ArgonParams{}, salt, ErrMode
	}
	argon := ArgonParams{MKiB: u32(b, 7), T: uint32(b[11])}
	p := b[12]
	if mode == ModeKey {
		if argon.MKiB != 0 || argon.T != 0 || p != 0 {
			return 0, ArgonParams{}, salt, ErrKDF
		}
	} else if p != ArgonP || !argon.Allowed(mode) {
		return 0, ArgonParams{}, salt, ErrKDF
	}
	copy(salt[:], b[13:45])
	if isZero(salt[:]) {
		return 0, ArgonParams{}, salt, ErrRandom
	}
	return mode, argon, salt, nil
}

func decodePasteHeader(b []byte) (PasteHeader, error) {
	var h PasteHeader
	if err := checkPrefix(b, KindPaste); err != nil {
		return h, err
	}
	if len(b) < PasteHeaderLen {
		return h, ErrTruncated
	}
	mode, argon, salt, err := decodeContext(b)
	if err != nil {
		return h, err
	}
	h = PasteHeader{Mode: mode, Argon: argon, PasteSalt: salt, Revision: u32(b, 45), BodyLen: u32(b, 120)}
	copy(h.Parent[:], b[49:81])
	copy(h.EnvelopeSalt[:], b[81:113])
	copy(h.NoncePrefix[:], b[113:120])
	if (h.Revision == 0) != isZero(h.Parent[:]) {
		return h, ErrChain
	}
	if isZero(h.EnvelopeSalt[:]) || isZero(h.NoncePrefix[:]) {
		return h, ErrRandom
	}
	if !isBodyLen(int(h.BodyLen)) {
		return h, ErrSize
	}
	return h, nil
}

type CommentHeader struct {
	PasteEnvelopeID ID
	Nonce           [NonceLen]byte
	BodyLen         uint32
}

func (h *CommentHeader) Encode() [CommentHeaderLen]byte {
	var out [CommentHeaderLen]byte
	copy(out[:4], Magic[:])
	out[4] = Version
	out[5] = KindComment
	copy(out[6:38], h.PasteEnvelopeID[:])
	copy(out[38:50], h.Nonce[:])
	binary.BigEndian.PutUint32(out[50:54], h.BodyLen)
	return out
}

func decodeCommentHeader(b []byte) (CommentHeader, error) {
	var h CommentHeader
	if err := checkPrefix(b, KindComment); err != nil {
		return h, err
	}
	if len(b) < CommentHeaderLen {
		return h, ErrTruncated
	}
	copy(h.PasteEnvelopeID[:], b[6:38])
	copy(h.Nonce[:], b[38:50])
	h.BodyLen = u32(b, 50)
	if isZero(h.PasteEnvelopeID[:]) || isZero(h.Nonce[:]) {
		return h, ErrRandom
	}
	if !isCommentBodyLen(int(h.BodyLen)) {
		return h, ErrSize
	}
	return h, nil
}

type reader struct {
	b   []byte
	pos int
}

func (r *reader) take(n int) ([]byte, error) {
	if n < 0 || n > len(r.b)-r.pos {
		return nil, ErrTruncated
	}
	out := r.b[r.pos : r.pos+n]
	r.pos += n
	return out, nil
}

func (r *reader) field(tag byte, n int) ([]byte, error) {
	head, err := r.take(FieldHeadLen)
	if err != nil {
		return nil, err
	}
	if head[0] != tag || int64(u32(head, 1)) != int64(n) {
		return nil, ErrField
	}
	return r.take(n)
}

func (r *reader) finish() error {
	if r.pos != len(r.b) {
		return ErrTrailing
	}
	return nil
}

type PasteEnvelope struct {
	Header PasteHeader
	raw    []byte
	commit []byte
	title  []byte
	meta   []byte
	body   []byte
}

func (e *PasteEnvelope) Bytes() []byte       { return e.raw }
func (e *PasteEnvelope) HeaderBytes() []byte { return e.raw[:PasteHeaderLen] }
func (e *PasteEnvelope) Commitment() []byte  { return e.commit }
func (e *PasteEnvelope) ID() ID              { return EnvelopeID(e.raw) }

func (e *PasteEnvelope) Follows(previous *PasteEnvelope) bool {
	return e.Header.Context() == previous.Header.Context() &&
		previous.Header.Revision != 0xFFFFFFFF && previous.Header.Revision+1 == e.Header.Revision &&
		e.Header.Parent == previous.ID()
}

type CommentEnvelope struct {
	Header CommentHeader
	raw    []byte
	commit []byte
	text   []byte
}

func (e *CommentEnvelope) Bytes() []byte       { return e.raw }
func (e *CommentEnvelope) HeaderBytes() []byte { return e.raw[:CommentHeaderLen] }
func (e *CommentEnvelope) ID() ID              { return EnvelopeID(e.raw) }

func ParsePaste(b []byte) (*PasteEnvelope, error) {
	if len(b) > PasteEnvelopeMax {
		return nil, ErrTooLarge
	}
	header, err := decodePasteHeader(b)
	if err != nil {
		return nil, err
	}
	r := reader{b: b, pos: PasteHeaderLen}
	env := &PasteEnvelope{Header: header, raw: b}
	if env.commit, err = r.field(TagCommit, CommitLen); err != nil {
		return nil, err
	}
	if env.title, err = r.field(TagTitle, TitleRecordLen+TagLen); err != nil {
		return nil, err
	}
	if env.meta, err = r.field(TagMeta, MetaRecordLen+TagLen); err != nil {
		return nil, err
	}
	if env.body, err = r.field(TagBody, BodyCiphertextLen(int(header.BodyLen))); err != nil {
		return nil, err
	}
	if err := r.finish(); err != nil {
		return nil, err
	}
	return env, nil
}

func ParseComment(b []byte) (*CommentEnvelope, error) {
	if len(b) > PasteEnvelopeMax {
		return nil, ErrTooLarge
	}
	if err := checkPrefix(b, KindComment); err != nil {
		return nil, err
	}
	if len(b) > CommentEnvelopeMax {
		return nil, ErrTooLarge
	}
	header, err := decodeCommentHeader(b)
	if err != nil {
		return nil, err
	}
	r := reader{b: b, pos: CommentHeaderLen}
	env := &CommentEnvelope{Header: header, raw: b}
	if env.commit, err = r.field(TagCommit, CommitLen); err != nil {
		return nil, err
	}
	if env.text, err = r.field(TagText, int(header.BodyLen)+TagLen); err != nil {
		return nil, err
	}
	if err := r.finish(); err != nil {
		return nil, err
	}
	return env, nil
}

type Envelope struct {
	Paste   *PasteEnvelope
	Comment *CommentEnvelope
}

func ValidateEnvelope(b []byte) (Envelope, error) {
	if len(b) > PasteEnvelopeMax {
		return Envelope{}, ErrTooLarge
	}
	n := min(len(b), len(Magic))
	if !bytes.Equal(b[:n], Magic[:n]) {
		return Envelope{}, ErrMagic
	}
	if len(b) < 6 {
		return Envelope{}, ErrTruncated
	}
	if b[4] != Version {
		return Envelope{}, ErrVersion
	}
	switch b[5] {
	case KindPaste:
		env, err := ParsePaste(b)
		return Envelope{Paste: env}, err
	case KindComment:
		env, err := ParseComment(b)
		return Envelope{Comment: env}, err
	default:
		return Envelope{}, ErrKind
	}
}

func appendField(out []byte, tag byte, value []byte) []byte {
	out = append(out, tag)
	out = binary.BigEndian.AppendUint32(out, uint32(len(value)))
	return append(out, value...)
}
