package jsonx

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"unicode/utf8"
)

var (
	ErrSyntax    = errors.New("jsonx: syntax")
	ErrDuplicate = errors.New("jsonx: duplicate key")
	ErrTooDeep   = errors.New("jsonx: too deep")
	ErrTooMany   = errors.New("jsonx: too many values")
	ErrKeyLong   = errors.New("jsonx: key too long")
)

type Limits struct {
	MaxDepth  int
	MaxValues int
	MaxKeyLen int
}

var (
	Request  = Limits{MaxDepth: 16, MaxValues: 1024, MaxKeyLen: 64}
	Upstream = Limits{MaxDepth: 64, MaxValues: 4 << 20, MaxKeyLen: 256}
)

type frame struct {
	object bool
	keys   map[string]struct{}
	expect bool
}

func Check(data []byte, lim Limits) error {
	if !utf8.Valid(data) {
		return ErrSyntax
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()
	var stack []*frame
	values := 0
	started := false
	for {
		tok, err := dec.Token()
		if err == io.EOF {
			if len(stack) != 0 || !started {
				return ErrSyntax
			}
			return nil
		}
		if err != nil {
			return ErrSyntax
		}
		if started && len(stack) == 0 {
			return ErrSyntax
		}
		started = true
		top := (*frame)(nil)
		if len(stack) > 0 {
			top = stack[len(stack)-1]
		}
		if top != nil && top.object && top.expect {
			key, ok := tok.(string)
			if !ok {
				if d, ok := tok.(json.Delim); ok && d == '}' {
					stack = stack[:len(stack)-1]
					continue
				}
				return ErrSyntax
			}
			if len(key) > lim.MaxKeyLen {
				return ErrKeyLong
			}
			if _, dup := top.keys[key]; dup {
				return ErrDuplicate
			}
			top.keys[key] = struct{}{}
			top.expect = false
			continue
		}
		if d, ok := tok.(json.Delim); ok && (d == '}' || d == ']') {
			stack = stack[:len(stack)-1]
			continue
		}
		values++
		if values > lim.MaxValues {
			return ErrTooMany
		}
		if top != nil && top.object {
			top.expect = true
		}
		if d, ok := tok.(json.Delim); ok {
			if len(stack)+1 > lim.MaxDepth {
				return ErrTooDeep
			}
			f := &frame{object: d == '{'}
			if f.object {
				f.keys = map[string]struct{}{}
				f.expect = true
			}
			stack = append(stack, f)
		}
	}
}

func Decode(data []byte, lim Limits, v any) error {
	if err := Check(data, lim); err != nil {
		return err
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.UseNumber()
	if err := dec.Decode(v); err != nil {
		return ErrSyntax
	}
	return nil
}

func Object(data []byte, lim Limits) (map[string]json.RawMessage, error) {
	if err := Check(data, lim); err != nil {
		return nil, err
	}
	trimmed := bytes.TrimSpace(data)
	if len(trimmed) == 0 || trimmed[0] != '{' {
		return nil, ErrSyntax
	}
	var m map[string]json.RawMessage
	if err := json.Unmarshal(trimmed, &m); err != nil {
		return nil, ErrSyntax
	}
	return m, nil
}

func IsNull(raw json.RawMessage) bool {
	return string(bytes.TrimSpace(raw)) == "null"
}
