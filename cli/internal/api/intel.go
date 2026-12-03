package api

import (
	"encoding/json"
	"slices"
)

const MaxContentBytes = 2_097_152

var (
	Displays = []string{"auto", "text", "code"}
	Kinds    = []string{"text", "code", "mixed", "data", "log", "diff", "markdown", "art"}
	Dirs     = []string{"ltr", "rtl"}
	Langs    = []string{"ar", "bn", "cs", "de", "en", "es", "fa", "fil", "fr", "hi", "id", "it", "ja", "ko",
		"ms", "nl", "pl", "pt-BR", "ro", "ru", "sw", "th", "tr", "uk", "ur", "vi", "zh-CN", "und"}
)

func ValidDisplay(s string) bool { return slices.Contains(Displays, s) }

func ValidKind(s string) bool { return slices.Contains(Kinds, s) }

func closedValue(data []byte, list []string) string {
	var s string
	if json.Unmarshal(data, &s) != nil || !slices.Contains(list, s) {
		return ""
	}
	return s
}

func optional(s string) ([]byte, error) {
	if s == "" {
		return []byte("null"), nil
	}
	return json.Marshal(s)
}

type Display string

func (d *Display) UnmarshalJSON(data []byte) error {
	*d = Display(closedValue(data, Displays))
	return nil
}

func (d Display) MarshalJSON() ([]byte, error) { return optional(string(d)) }

type Kind string

func (k *Kind) UnmarshalJSON(data []byte) error {
	*k = Kind(closedValue(data, Kinds))
	return nil
}

func (k Kind) MarshalJSON() ([]byte, error) { return optional(string(k)) }

type Lang string

func (l *Lang) UnmarshalJSON(data []byte) error {
	*l = Lang(closedValue(data, Langs))
	return nil
}

func (l Lang) MarshalJSON() ([]byte, error) { return optional(string(l)) }

type Dir string

func (d *Dir) UnmarshalJSON(data []byte) error {
	*d = Dir(closedValue(data, Dirs))
	return nil
}

func (d Dir) MarshalJSON() ([]byte, error) { return optional(string(d)) }

type Stats struct {
	Bytes          int64 `json:"bytes"`
	Chars          int64 `json:"chars"`
	Words          int64 `json:"words"`
	Lines          int64 `json:"lines"`
	CJKChars       int64 `json:"cjk_chars"`
	ReadingSeconds int64 `json:"reading_seconds"`
}

func (s *Stats) Plausible() bool {
	return s.Bytes >= 0 && s.Bytes <= MaxContentBytes && s.Chars >= 0 && s.Chars <= s.Bytes &&
		s.Words >= 0 && s.Words <= s.Chars && s.CJKChars >= 0 && s.CJKChars <= s.Words &&
		s.Lines >= 0 && s.Lines <= s.Bytes+1 && s.ReadingSeconds >= 0 && s.ReadingSeconds <= 60*s.Words
}

func plausibleStats(s *Stats) *Stats {
	if s == nil || !s.Plausible() {
		return nil
	}
	return s
}

type KindCount struct {
	Kind   Kind  `json:"kind"`
	Pastes int64 `json:"pastes"`
}
