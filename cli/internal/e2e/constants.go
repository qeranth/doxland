package e2e

const (
	Version     byte = 2
	KindPaste   byte = 1
	KindComment byte = 2
	KindPhoto   byte = 3

	TagCommit byte = 1
	TagTitle  byte = 2
	TagMeta   byte = 3
	TagBody   byte = 4
	TagText   byte = 5

	KeyLen         = 32
	SaltLen        = 32
	IDLen          = 32
	AnchorLen      = 16
	NoncePrefixLen = 7
	NonceLen       = 12
	TagLen         = 16
	CommitLen      = 32
	FieldHeadLen   = 5

	ChunkLen        = 65_536
	ContentMaxBytes = 2_097_152
	BodyMinLen      = 4096

	TitleMaxChars     = 120
	TitleMaxBytes     = 480
	TitleRecordLen    = 512
	MetaRecordLen     = 64
	SyntaxMaxBytes    = 32
	ExpiresAtMax      = 253_402_300_799
	FlagBurnAfterRead = 1

	CommentMaxChars   = 2000
	CommentMaxBytes   = 8000
	CommentBodyMinLen = 256
	CommentBodyMaxLen = 8192

	ContextLen       = 45
	PasteHeaderLen   = 124
	CommentHeaderLen = 54

	PasteFixedLen = PasteHeaderLen + FieldHeadLen + CommitLen + FieldHeadLen + TitleRecordLen + TagLen +
		FieldHeadLen + MetaRecordLen + TagLen + FieldHeadLen
	PasteEnvelopeMax     = PasteFixedLen + ContentMaxBytes + TagLen*(ContentMaxBytes/ChunkLen)
	CommentFixedLen      = CommentHeaderLen + FieldHeadLen + CommitLen + FieldHeadLen + TagLen
	CommentEnvelopeMax   = CommentFixedLen + CommentBodyMaxLen
	ArmorMaxChars        = 2_797_931
	SiteArmorMaxChars    = 2_097_152
	SiteContentMaxBytes  = 1_540_096
	CommentArmorMinChars = 491
	CommentArmorMaxChars = 11_072

	PassphraseMaxBytes     = 1024
	PassphraseOnlyMinChars = 12

	ArgonMMinKiB          = 32_768
	ArgonMMaxKiB          = 1_048_576
	ArgonMStepKiB         = 1024
	ArgonTMin             = 2
	ArgonTMax             = 10
	ArgonP                = 1
	ArgonCostMax          = 4_194_304
	PassphraseOnlyMMinKiB = 131_072
	PassphraseOnlyTMin    = 3

	ReviewPasteLen   = 5 + IDLen + 3*KeyLen
	ReviewCommentLen = 5 + IDLen + KeyLen

	FragmentMaxBytes   = 8192
	V1EnvelopeMaxBytes = 2_097_152
)

var (
	Magic                 = [4]byte{'D', 'X', 'E', '2'}
	ReviewMagic           = [4]byte{'D', 'X', 'R', '2'}
	KeyPassphraseDefault  = ArgonParams{MKiB: 65_536, T: 3}
	PassphraseOnlyDefault = ArgonParams{MKiB: 262_144, T: 3}
)

const (
	labelHeader        = "doxland-e2e-v2 header\x00"
	labelID            = "doxland-e2e-v2 id\x00"
	labelCommit        = "doxland-e2e-v2 commit\x00"
	labelTitle         = "doxland-e2e-v2 title\x00"
	labelMeta          = "doxland-e2e-v2 meta\x00"
	labelContent       = "doxland-e2e-v2 content\x00"
	labelComment       = "doxland-e2e-v2 comment\x00"
	labelCommentCommit = "doxland-e2e-v2 comment-commit\x00"
)

var Labels = map[string]string{
	"header":         labelHeader,
	"id":             labelID,
	"commit":         labelCommit,
	"title":          labelTitle,
	"meta":           labelMeta,
	"content":        labelContent,
	"comment":        labelComment,
	"comment-commit": labelCommentCommit,
}

func ArmoredLen(n int) int {
	rest := n % 3
	if rest == 0 {
		return n / 3 * 4
	}
	return n/3*4 + rest + 1
}
