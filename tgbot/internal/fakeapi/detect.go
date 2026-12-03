package fakeapi

import (
	"regexp"
	"slices"
	"unicode/utf16"

	"doxland/tgbot/internal/botapi"
)

var autoKinds = []struct {
	kind string
	re   *regexp.Regexp
}{
	{"email", regexp.MustCompile(`[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}`)},
	{"url", regexp.MustCompile(`(?i)\b(https?://)?([a-z0-9-]+\.)+[a-z]{2,}(/[^\s"<>]*)?`)},
	{"mention", regexp.MustCompile(`@[A-Za-z0-9_]{3,32}`)},
	{"hashtag", regexp.MustCompile(`#[\p{L}\p{N}_]+`)},
	{"cashtag", regexp.MustCompile(`\$[A-Z]{1,8}\b`)},
	{"bot_command", regexp.MustCompile(`(^|\s)/[A-Za-z0-9_]{1,64}`)},
	{"phone_number", regexp.MustCompile(`\+?[0-9][0-9 ()-]{6,}[0-9]`)},
}

func inert(entities []botapi.MessageEntity, start, end int) bool {
	for _, e := range entities {
		if (e.Type == "code" || e.Type == "pre" || e.Type == "text_link") && start < e.Offset+e.Length && e.Offset < end {
			return true
		}
	}
	return false
}

func Detect(text string, entities []botapi.MessageEntity) []botapi.MessageEntity {
	var out []botapi.MessageEntity
	taken := func(start, end int) bool {
		return slices.ContainsFunc(out, func(e botapi.MessageEntity) bool { return start < e.Offset+e.Length && e.Offset < end })
	}
	for _, k := range autoKinds {
		for _, m := range k.re.FindAllStringIndex(text, -1) {
			from, to := m[0], m[1]
			if k.kind == "bot_command" && text[from] != '/' {
				from++
			}
			start := utf16Len(text[:from])
			end := start + utf16Len(text[from:to])
			if inert(entities, start, end) || taken(start, end) {
				continue
			}
			out = append(out, botapi.MessageEntity{Type: k.kind, Offset: start, Length: end - start})
		}
	}
	slices.SortFunc(out, func(a, b botapi.MessageEntity) int { return a.Offset - b.Offset })
	return out
}

func Slice(text string, e botapi.MessageEntity) string {
	u := utf16.Encode([]rune(text))
	if e.Offset < 0 || e.Length < 0 || e.Offset+e.Length > len(u) {
		return ""
	}
	return string(utf16.Decode(u[e.Offset : e.Offset+e.Length]))
}
