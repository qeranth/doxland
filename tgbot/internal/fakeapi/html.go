package fakeapi

import (
	"errors"
	"strings"
	"unicode/utf16"
	"unicode/utf8"

	"doxland/tgbot/internal/botapi"
)

var errEntities = errors.New("fakeapi: cannot parse entities")

var tagKinds = map[string]string{"b": "bold", "strong": "bold", "i": "italic", "em": "italic", "u": "underline", "ins": "underline",
	"s": "strikethrough", "strike": "strikethrough", "del": "strikethrough", "code": "code", "pre": "pre", "a": "text_link"}

var namedEntities = map[string]string{"lt": "<", "gt": ">", "amp": "&", "quot": `"`}

func utf16Len(s string) int {
	return len(utf16.Encode([]rune(s)))
}

type open struct {
	tag    string
	offset int
	url    string
}

func ParseHTML(src string) (string, []botapi.MessageEntity, error) {
	var text strings.Builder
	var stack []open
	var entities []botapi.MessageEntity
	pos := 0
	for i := 0; i < len(src); {
		switch src[i] {
		case '<':
			j := strings.IndexByte(src[i:], '>')
			if j < 0 {
				return "", nil, errEntities
			}
			raw := src[i+1 : i+j]
			i += j + 1
			if strings.HasPrefix(raw, "/") {
				name := strings.ToLower(strings.TrimSpace(raw[1:]))
				if len(stack) == 0 || stack[len(stack)-1].tag != name {
					return "", nil, errEntities
				}
				top := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				if pos > top.offset {
					e := botapi.MessageEntity{Type: tagKinds[name], Offset: top.offset, Length: pos - top.offset}
					if name == "a" {
						e.URL = top.url
					}
					entities = append(entities, e)
				}
				continue
			}
			name, attrs, _ := strings.Cut(raw, " ")
			name = strings.ToLower(name)
			if _, ok := tagKinds[name]; !ok {
				return "", nil, errEntities
			}
			o := open{tag: name, offset: pos}
			if name == "a" {
				href, ok := hrefOf(attrs)
				if !ok {
					return "", nil, errEntities
				}
				unescaped, err := unescape(href)
				if err != nil {
					return "", nil, err
				}
				o.url = unescaped
			} else if strings.TrimSpace(attrs) != "" {
				return "", nil, errEntities
			}
			stack = append(stack, o)
		case '&':
			j := strings.IndexByte(src[i:], ';')
			if j < 0 {
				return "", nil, errEntities
			}
			v, ok := namedEntities[src[i+1:i+j]]
			if !ok {
				return "", nil, errEntities
			}
			text.WriteString(v)
			pos += utf16Len(v)
			i += j + 1
		case '>':
			return "", nil, errEntities
		default:
			_, n := utf8.DecodeRuneInString(src[i:])
			text.WriteString(src[i : i+n])
			pos += utf16Len(src[i : i+n])
			i += n
		}
	}
	if len(stack) > 0 {
		return "", nil, errEntities
	}
	return text.String(), entities, nil
}

func hrefOf(attrs string) (string, bool) {
	attrs = strings.TrimSpace(attrs)
	rest, ok := strings.CutPrefix(attrs, `href="`)
	if !ok {
		return "", false
	}
	end := strings.IndexByte(rest, '"')
	if end < 0 || strings.TrimSpace(rest[end+1:]) != "" {
		return "", false
	}
	return rest[:end], true
}

func unescape(s string) (string, error) {
	var b strings.Builder
	for i := 0; i < len(s); {
		if s[i] != '&' {
			b.WriteByte(s[i])
			i++
			continue
		}
		j := strings.IndexByte(s[i:], ';')
		if j < 0 {
			return "", errEntities
		}
		v, ok := namedEntities[s[i+1:i+j]]
		if !ok {
			return "", errEntities
		}
		b.WriteString(v)
		i += j + 1
	}
	return b.String(), nil
}
