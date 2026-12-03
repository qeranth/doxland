package jsonx

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"
)

const (
	MaxValues = 1024
	MaxDepth  = 16
	MaxKey    = 64
)

var (
	ErrSyntax    = errors.New("jsonx: invalid json")
	ErrDuplicate = errors.New("jsonx: duplicate key")
	ErrLimits    = errors.New("jsonx: structural limits exceeded")
	ErrNotObject = errors.New("jsonx: body is not an object")
)

type FieldError struct {
	Fields map[string][]string
}

func (e *FieldError) Error() string {
	return "jsonx: invalid members"
}

var fieldName = regexp.MustCompile(`^[a-z][a-z0-9_]{0,31}$`)

func ReportedName(name string) string {
	if fieldName.MatchString(name) {
		return name
	}
	return "unknown"
}

func Scan(body []byte) ([]string, error) {
	if !utf8.Valid(body) {
		return nil, ErrSyntax
	}
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.UseNumber()
	s := scanner{dec: dec}
	tok, err := dec.Token()
	if err != nil {
		return nil, ErrSyntax
	}
	if d, ok := tok.(json.Delim); !ok || d != '{' {
		return nil, ErrNotObject
	}
	keys, err := s.object(1, true)
	if err != nil {
		return nil, err
	}
	if _, err := dec.Token(); err != io.EOF {
		return nil, ErrSyntax
	}
	return keys, nil
}

type scanner struct {
	dec    *json.Decoder
	values int
}

func (s *scanner) count() error {
	s.values++
	if s.values > MaxValues {
		return ErrLimits
	}
	return nil
}

func (s *scanner) object(depth int, top bool) ([]string, error) {
	if depth > MaxDepth {
		return nil, ErrLimits
	}
	if err := s.count(); err != nil {
		return nil, err
	}
	seen := map[string]bool{}
	var keys []string
	for s.dec.More() {
		tok, err := s.dec.Token()
		if err != nil {
			return nil, ErrSyntax
		}
		k, ok := tok.(string)
		if !ok {
			return nil, ErrSyntax
		}
		if len(k) > MaxKey {
			return nil, ErrLimits
		}
		if seen[k] {
			return nil, ErrDuplicate
		}
		seen[k] = true
		if top {
			keys = append(keys, k)
		}
		if err := s.value(depth); err != nil {
			return nil, err
		}
	}
	if _, err := s.dec.Token(); err != nil {
		return nil, ErrSyntax
	}
	return keys, nil
}

func (s *scanner) value(depth int) error {
	tok, err := s.dec.Token()
	if err != nil {
		return ErrSyntax
	}
	switch t := tok.(type) {
	case json.Delim:
		switch t {
		case '{':
			_, err := s.object(depth+1, false)
			return err
		case '[':
			if depth+1 > MaxDepth {
				return ErrLimits
			}
			if err := s.count(); err != nil {
				return err
			}
			for s.dec.More() {
				if err := s.value(depth + 1); err != nil {
					return err
				}
			}
			if _, err := s.dec.Token(); err != nil {
				return ErrSyntax
			}
			return nil
		}
		return ErrSyntax
	default:
		return s.count()
	}
}

func members(t reflect.Type) []string {
	var out []string
	for i := range t.NumField() {
		f := t.Field(i)
		tag := f.Tag.Get("json")
		name, _, _ := strings.Cut(tag, ",")
		if name == "-" || !f.IsExported() {
			continue
		}
		if name == "" {
			name = f.Name
		}
		out = append(out, name)
	}
	return out
}

func DecodeStrict(body []byte, v any) error {
	keys, err := Scan(body)
	if err != nil {
		return err
	}
	rt := reflect.TypeOf(v)
	if rt.Kind() != reflect.Pointer || rt.Elem().Kind() != reflect.Struct {
		panic("jsonx: DecodeStrict needs a pointer to a struct")
	}
	want := members(rt.Elem())
	fields := map[string][]string{}
	for _, k := range keys {
		if !slices.Contains(want, k) {
			fields[ReportedName(k)] = []string{"unknown"}
		}
	}
	if len(fields) > 0 {
		return &FieldError{Fields: fields}
	}
	for _, w := range want {
		if !slices.Contains(keys, w) {
			fields[w] = []string{"required"}
		}
	}
	if len(fields) > 0 {
		return &FieldError{Fields: fields}
	}
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	if err := dec.Decode(v); err != nil {
		var te *json.UnmarshalTypeError
		if errors.As(err, &te) && te.Field != "" {
			name, _, _ := strings.Cut(te.Field, ".")
			return &FieldError{Fields: map[string][]string{ReportedName(name): {"invalid"}}}
		}
		return &FieldError{Fields: map[string][]string{"unknown": {"invalid"}}}
	}
	return nil
}

func Canonical(v any) ([]byte, error) {
	var b bytes.Buffer
	if err := canonical(&b, v); err != nil {
		return nil, err
	}
	return b.Bytes(), nil
}

func canonical(b *bytes.Buffer, v any) error {
	switch t := v.(type) {
	case nil:
		b.WriteString("null")
	case bool:
		if t {
			b.WriteString("true")
		} else {
			b.WriteString("false")
		}
	case string:
		return writeString(b, t)
	case int:
		b.WriteString(strconv.Itoa(t))
	case int64:
		b.WriteString(strconv.FormatInt(t, 10))
	case int32:
		b.WriteString(strconv.FormatInt(int64(t), 10))
	case json.Number:
		if _, err := strconv.ParseInt(string(t), 10, 64); err != nil {
			return fmt.Errorf("jsonx: canonical json refuses non-integer number %q", string(t))
		}
		b.WriteString(string(t))
	case []any:
		b.WriteByte('[')
		for i, e := range t {
			if i > 0 {
				b.WriteByte(',')
			}
			if err := canonical(b, e); err != nil {
				return err
			}
		}
		b.WriteByte(']')
	case []string:
		b.WriteByte('[')
		for i, e := range t {
			if i > 0 {
				b.WriteByte(',')
			}
			if err := writeString(b, e); err != nil {
				return err
			}
		}
		b.WriteByte(']')
	case map[string]any:
		keys := make([]string, 0, len(t))
		for k := range t {
			keys = append(keys, k)
		}
		slices.Sort(keys)
		b.WriteByte('{')
		for i, k := range keys {
			if i > 0 {
				b.WriteByte(',')
			}
			if err := writeString(b, k); err != nil {
				return err
			}
			b.WriteByte(':')
			if err := canonical(b, t[k]); err != nil {
				return err
			}
		}
		b.WriteByte('}')
	default:
		return fmt.Errorf("jsonx: canonical json refuses %T", v)
	}
	return nil
}

func writeString(b *bytes.Buffer, s string) error {
	if !utf8.ValidString(s) || strings.IndexByte(s, 0) >= 0 {
		return errors.New("jsonx: canonical json refuses invalid utf-8 or nul")
	}
	const hexDigits = "0123456789abcdef"
	b.WriteByte('"')
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch c {
		case '"':
			b.WriteString(`\"`)
		case '\\':
			b.WriteString(`\\`)
		case '\b':
			b.WriteString(`\b`)
		case '\f':
			b.WriteString(`\f`)
		case '\n':
			b.WriteString(`\n`)
		case '\r':
			b.WriteString(`\r`)
		case '\t':
			b.WriteString(`\t`)
		default:
			if c < 0x20 {
				b.WriteString(`\u00`)
				b.WriteByte(hexDigits[c>>4])
				b.WriteByte(hexDigits[c&15])
			} else {
				b.WriteByte(c)
			}
		}
	}
	b.WriteByte('"')
	return nil
}

func Marshal(v any) []byte {
	var b bytes.Buffer
	enc := json.NewEncoder(&b)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		panic(err)
	}
	return bytes.TrimSuffix(b.Bytes(), []byte{'\n'})
}
