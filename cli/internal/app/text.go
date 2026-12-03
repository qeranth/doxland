package app

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"unicode/utf16"
	"unicode/utf8"
)

const maxSecretBytes = 4096

func singleLine(s string) string {
	return strings.Map(func(r rune) rune {
		if r == '\t' || unsafeRune(r) || r == utf8.RuneError {
			return '?'
		}
		return r
	}, s)
}

func escapeJSONControls(encoded []byte) []byte {
	var b bytes.Buffer
	b.Grow(len(encoded))
	for len(encoded) > 0 {
		r, size := utf8.DecodeRune(encoded)
		if (r < utf8.RuneSelf && r != 0x7F) || !unsafeRune(r) {
			b.Write(encoded[:size])
		} else if hi, lo := utf16.EncodeRune(r); hi != utf8.RuneError {
			fmt.Fprintf(&b, `\u%04x\u%04x`, hi, lo)
		} else {
			fmt.Fprintf(&b, `\u%04x`, r)
		}
		encoded = encoded[size:]
	}
	return b.Bytes()
}

func encodeJSON(w io.Writer, v any, indent bool) error {
	var encoded []byte
	var err error
	if indent {
		encoded, err = json.MarshalIndent(v, "", "  ")
	} else {
		encoded, err = json.Marshal(v)
	}
	if err != nil {
		return err
	}
	_, err = w.Write(append(escapeJSONControls(encoded), '\n'))
	return err
}

func clipRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	r := []rune(s)
	return string(r[:n-1]) + "…"
}

func readLine(in io.Reader) (string, error) {
	reader := bufio.NewReaderSize(in, maxSecretBytes+2)
	line, err := reader.ReadSlice('\n')
	if err != nil && !errors.Is(err, io.EOF) {
		if errors.Is(err, bufio.ErrBufferFull) {
			return "", errors.New("the secret on stdin is too long")
		}
		return "", fmt.Errorf("read stdin: %w", err)
	}
	text := strings.TrimSuffix(strings.TrimSuffix(string(line), "\n"), "\r")
	if len(text) > maxSecretBytes {
		return "", errors.New("the secret on stdin is too long")
	}
	if !utf8.ValidString(text) {
		return "", errors.New("the secret on stdin is not valid UTF-8")
	}
	return text, nil
}

func (r *runtime) secret(fromStdin bool, prompt string, confirm bool) (string, error) {
	if fromStdin {
		value, err := readLine(r.sys.Stdin)
		if err != nil {
			return "", err
		}
		if value == "" {
			return "", usagef("the secret on stdin is empty")
		}
		return value, nil
	}
	if r.sys.Prompt == nil {
		return "", usagef("no terminal is available to ask for the secret; use the -stdin variant of the flag")
	}
	value, err := r.sys.Prompt(prompt + ": ")
	if err != nil {
		return "", usagef("could not read the secret from the terminal; use the -stdin variant of the flag")
	}
	if value == "" {
		return "", usagef("an empty secret was entered")
	}
	if len(value) > maxSecretBytes || !utf8.ValidString(value) {
		return "", usagef("the secret is too long or not valid UTF-8")
	}
	if confirm {
		again, err := r.sys.Prompt(prompt + " (again): ")
		if err != nil || again != value {
			return "", usagef("the two entries do not match")
		}
	}
	return value, nil
}
