package e2e

import "errors"

type Error struct {
	code   string
	public string
	text   string
}

func (e *Error) Error() string  { return e.text }
func (e *Error) Code() string   { return e.code }
func (e *Error) Public() string { return e.public }

const failedText = "the paste cannot be decrypted: the key or passphrase is wrong, or the data was changed"

func failure(code string) *Error {
	return &Error{code: code, public: "failed", text: failedText}
}

func badInput(code, text string) *Error {
	return &Error{code: code, public: "bad_input", text: text}
}

var (
	ErrTooLarge  = failure("too_large")
	ErrTruncated = failure("truncated")
	ErrMagic     = failure("magic")
	ErrVersion   = failure("version")
	ErrKind      = failure("kind")
	ErrMode      = failure("mode")
	ErrKDF       = failure("kdf")
	ErrChain     = failure("chain")
	ErrRandom    = failure("random")
	ErrSize      = failure("size")
	ErrField     = failure("field")
	ErrTrailing  = failure("trailing")
	ErrEncoding  = failure("encoding")
	ErrDecrypt   = failure("decrypt")
	ErrHistory   = failure("history")

	ErrContent         = badInput("content", "the content cannot be encrypted: it contains a NUL byte, is not UTF-8 or is larger than 2 MiB")
	ErrTitle           = badInput("title", "the title is longer than 120 characters or 480 bytes, or is not UTF-8")
	ErrSyntax          = badInput("syntax", "the syntax id must be 1 to 32 lowercase letters and digits")
	ErrExpiry          = badInput("expiry", "the expiry is beyond the year 9999")
	ErrComment         = badInput("comment", "a comment is 1 to 2000 characters without control or direction characters")
	ErrPassphrase      = badInput("passphrase", "the passphrase must be 1 to 1024 bytes of UTF-8")
	ErrPassphraseShort = badInput("passphrase_short", "a passphrase-only paste needs a passphrase of at least 12 characters")
	ErrParams          = badInput("params", "the Argon2id parameters are outside the creation policy")

	ErrLink               = &Error{code: "link", public: "bad_link", text: "the key part of the link is malformed"}
	ErrKeyMissing         = &Error{code: "key_missing", public: "no_key", text: "the link has no key, or no anchor for a passphrase-only paste"}
	ErrPassphraseRequired = &Error{code: "passphrase_required", public: "need_passphrase", text: "this paste also needs its passphrase"}
	ErrMemory             = &Error{code: "memory", public: "no_memory", text: "this machine cannot provide the memory the passphrase protection needs"}
	ErrExpired            = &Error{code: "expired", public: "expired", text: "the author's expiry for this paste has passed"}
	ErrEntropy            = &Error{code: "entropy", public: "unavailable", text: "the system random number generator is unavailable"}
)

func Code(err error) string {
	var e *Error
	if errors.As(err, &e) {
		return e.code
	}
	return ""
}

func PublicClass(err error) string {
	var e *Error
	if errors.As(err, &e) {
		return e.public
	}
	return ""
}
