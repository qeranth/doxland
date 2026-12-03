package e2e

import (
	"strings"
	"unicode/utf8"

	"golang.org/x/text/unicode/norm"
)

func isBidiControl(r rune) bool {
	return r == '\u061c' || r == '\u200e' || r == '\u200f' ||
		(r >= '\u202a' && r <= '\u202e') || (r >= '\u2066' && r <= '\u2069')
}

func isControl(r rune) bool { return r <= 0x1F || (r >= 0x7F && r <= 0x9F) }

func isTrimmed(r rune) bool {
	switch {
	case r >= 0x09 && r <= 0x0D, r == 0x20, r == 0x85, r == 0xA0, r == 0x1680,
		r >= 0x2000 && r <= 0x200A, r == 0x2028, r == 0x2029, r == 0x202F, r == 0x205F, r == 0x3000:
		return true
	default:
		return false
	}
}

func forbiddenInTitle(r rune) bool { return isControl(r) || isBidiControl(r) }

func forbiddenInComment(r rune) bool {
	return (isControl(r) && r != '\t' && r != '\n' && r != '\r') || isBidiControl(r)
}

func trim(text string) string { return strings.TrimFunc(text, isTrimmed) }

func NormalizeTitle(raw string) (string, error) {
	if len(raw) > TitleMaxBytes*16 || !utf8.ValidString(raw) {
		return "", ErrTitle
	}
	cleaned := strings.Map(func(r rune) rune {
		if forbiddenInTitle(r) {
			return -1
		}
		return r
	}, raw)
	title := trim(norm.NFC.String(cleaned))
	if utf8.RuneCountInString(title) > TitleMaxChars || len(title) > TitleMaxBytes {
		return "", ErrTitle
	}
	return title, nil
}

func isValidTitle(title string) bool {
	return len(title) <= TitleMaxBytes && utf8.ValidString(title) &&
		utf8.RuneCountInString(title) <= TitleMaxChars && strings.IndexFunc(title, forbiddenInTitle) < 0
}

func NormalizeComment(raw string) (string, error) {
	if len(raw) > CommentMaxBytes*4 || !utf8.ValidString(raw) {
		return "", ErrComment
	}
	text := trim(raw)
	if !isValidComment(text) {
		return "", ErrComment
	}
	return text, nil
}

func isValidComment(text string) bool {
	chars := utf8.RuneCountInString(text)
	return chars >= 1 && chars <= CommentMaxChars && len(text) <= CommentMaxBytes &&
		utf8.ValidString(text) && strings.IndexFunc(text, forbiddenInComment) < 0
}

func isValidContent(content string) bool {
	return len(content) <= ContentMaxBytes && utf8.ValidString(content) && strings.IndexByte(content, 0) < 0
}

func isValidSyntax(syntax []byte) bool {
	if len(syntax) < 1 || len(syntax) > SyntaxMaxBytes {
		return false
	}
	for _, c := range syntax {
		if !(c >= 'a' && c <= 'z' || c >= '0' && c <= '9') {
			return false
		}
	}
	return true
}
