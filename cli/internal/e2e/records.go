package e2e

import (
	"encoding/binary"
	"unicode/utf8"
)

type meta struct {
	contentLen    uint32
	expiresAt     uint64
	burnAfterRead bool
	syntax        string
}

func titleRecord(title string) ([]byte, bool) {
	if !isValidTitle(title) {
		return nil, false
	}
	record := make([]byte, TitleRecordLen)
	binary.BigEndian.PutUint16(record, uint16(len(title)))
	copy(record[2:], title)
	return record, true
}

func parseTitleRecord(record []byte) (string, bool) {
	if len(record) != TitleRecordLen {
		return "", false
	}
	n := int(binary.BigEndian.Uint16(record))
	if n > TitleMaxBytes || !isZero(record[2+n:]) {
		return "", false
	}
	title := string(record[2 : 2+n])
	return title, isValidTitle(title)
}

func metaRecord(m meta) ([]byte, bool) {
	syntax := []byte(m.syntax)
	if !isValidSyntax(syntax) || m.expiresAt > ExpiresAtMax || m.contentLen > ContentMaxBytes {
		return nil, false
	}
	record := make([]byte, MetaRecordLen)
	binary.BigEndian.PutUint32(record[0:4], m.contentLen)
	binary.BigEndian.PutUint64(record[4:12], m.expiresAt)
	if m.burnAfterRead {
		record[12] = FlagBurnAfterRead
	}
	record[13] = byte(len(syntax))
	copy(record[14:], syntax)
	return record, true
}

func parseMetaRecord(record []byte, expectedBodyLen int) (meta, bool) {
	if len(record) != MetaRecordLen {
		return meta{}, false
	}
	contentLen := binary.BigEndian.Uint32(record[0:4])
	expiresAt := binary.BigEndian.Uint64(record[4:12])
	flags := record[12]
	syntaxLen := int(record[13])
	if contentLen > ContentMaxBytes || BodyLen(int(contentLen)) != expectedBodyLen || expiresAt > ExpiresAtMax ||
		flags&^FlagBurnAfterRead != 0 || syntaxLen > SyntaxMaxBytes || !isZero(record[14+syntaxLen:]) {
		return meta{}, false
	}
	syntax := record[14 : 14+syntaxLen]
	if !isValidSyntax(syntax) {
		return meta{}, false
	}
	return meta{
		contentLen:    contentLen,
		expiresAt:     expiresAt,
		burnAfterRead: flags&FlagBurnAfterRead != 0,
		syntax:        string(syntax),
	}, true
}

func contentBody(content string) ([]byte, bool) {
	if !isValidContent(content) {
		return nil, false
	}
	body := make([]byte, BodyLen(len(content)))
	copy(body, content)
	return body, true
}

func parseContentBody(body []byte, contentLen int) (string, bool) {
	if contentLen > len(body) || len(body) != BodyLen(contentLen) {
		return "", false
	}
	if !isZero(body[contentLen:]) || !utf8.Valid(body[:contentLen]) {
		return "", false
	}
	content := string(body[:contentLen])
	return content, isValidContent(content)
}

func commentRecord(text string) ([]byte, bool) {
	if !isValidComment(text) {
		return nil, false
	}
	record := make([]byte, CommentBodyLen(len(text)))
	binary.BigEndian.PutUint16(record, uint16(len(text)))
	copy(record[2:], text)
	return record, true
}

func parseCommentRecord(record []byte) (string, bool) {
	if len(record) < 2 {
		return "", false
	}
	n := int(binary.BigEndian.Uint16(record))
	if n > CommentMaxBytes || CommentBodyLen(n) != len(record) || !isZero(record[2+n:]) {
		return "", false
	}
	text := string(record[2 : 2+n])
	return text, isValidComment(text)
}
