package config

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"unicode"
	"unicode/utf8"
)

const (
	FileName     = "config.toml"
	DirName      = "doxland"
	maxFileBytes = 64 << 10
)

type Config struct {
	URL    string
	APIKey string
}

var (
	ErrPermissions = errors.New("the config file is readable by other users; run chmod 600 on it")
	knownKeys      = map[string]bool{"url": true, "api_key": true}
)

type SyntaxError struct {
	Line   int
	Reason string
}

func (e *SyntaxError) Error() string {
	return fmt.Sprintf("config line %d: %s", e.Line, e.Reason)
}

func Path() (string, error) {
	dir, err := os.UserConfigDir()
	if err != nil {
		return "", fmt.Errorf("locate the config directory: %w", err)
	}
	return filepath.Join(dir, DirName, FileName), nil
}

func Load(path string) (Config, error) {
	f, err := os.Open(path)
	if errors.Is(err, fs.ErrNotExist) {
		return Config{}, nil
	}
	if err != nil {
		return Config{}, fmt.Errorf("open the config file: %w", err)
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return Config{}, fmt.Errorf("stat the config file: %w", err)
	}
	if !info.Mode().IsRegular() {
		return Config{}, errors.New("the config path is not a regular file")
	}
	if runtime.GOOS != "windows" && info.Mode().Perm()&0o077 != 0 {
		return Config{}, ErrPermissions
	}
	data, err := io.ReadAll(io.LimitReader(f, maxFileBytes+1))
	if err != nil {
		return Config{}, fmt.Errorf("read the config file: %w", err)
	}
	if len(data) > maxFileBytes {
		return Config{}, errors.New("the config file is too large")
	}
	return Parse(data)
}

func Parse(data []byte) (Config, error) {
	if !utf8.Valid(data) {
		return Config{}, &SyntaxError{Line: 1, Reason: "not valid UTF-8"}
	}
	var c Config
	seen := map[string]bool{}
	scanner := bufio.NewScanner(bytes.NewReader(data))
	scanner.Buffer(make([]byte, 0, 4096), maxFileBytes)
	line := 0
	for scanner.Scan() {
		line++
		text := strings.TrimSpace(strings.TrimSuffix(scanner.Text(), "\r"))
		if text == "" || strings.HasPrefix(text, "#") {
			continue
		}
		key, rest, ok := strings.Cut(text, "=")
		if !ok {
			return Config{}, &SyntaxError{Line: line, Reason: "expected key = \"value\""}
		}
		key = strings.TrimSpace(key)
		if !knownKeys[key] {
			return Config{}, &SyntaxError{Line: line, Reason: "unknown key"}
		}
		if seen[key] {
			return Config{}, &SyntaxError{Line: line, Reason: "duplicate key"}
		}
		seen[key] = true
		value, err := parseString(strings.TrimSpace(rest))
		if err != nil {
			return Config{}, &SyntaxError{Line: line, Reason: err.Error()}
		}
		switch key {
		case "url":
			c.URL = value
		case "api_key":
			c.APIKey = value
		}
	}
	if err := scanner.Err(); err != nil {
		return Config{}, &SyntaxError{Line: line + 1, Reason: "line too long"}
	}
	return c, nil
}

func parseString(text string) (string, error) {
	if len(text) < 2 || text[0] != '"' {
		return "", errors.New("values must be double-quoted strings")
	}
	end := closingQuote(text)
	if end < 0 {
		return "", errors.New("unterminated string")
	}
	tail := strings.TrimSpace(text[end+1:])
	if tail != "" && !strings.HasPrefix(tail, "#") {
		return "", errors.New("unexpected text after the value")
	}
	return unescape(text[1:end])
}

func unescape(body string) (string, error) {
	var b strings.Builder
	for i := 0; i < len(body); i++ {
		ch := body[i]
		if ch < 0x20 || ch == 0x7f {
			return "", errors.New("control characters are not allowed")
		}
		if ch != '\\' {
			b.WriteByte(ch)
			continue
		}
		i++
		if i >= len(body) {
			return "", errors.New("invalid string escape")
		}
		switch body[i] {
		case '"':
			b.WriteByte('"')
		case '\\':
			b.WriteByte('\\')
		case 'u', 'U':
			width := 4
			if body[i] == 'U' {
				width = 8
			}
			if i+1+width > len(body) {
				return "", errors.New("invalid string escape")
			}
			code, err := strconv.ParseUint(body[i+1:i+1+width], 16, 32)
			if err != nil || code > utf8.MaxRune || !utf8.ValidRune(rune(code)) || unicode.IsControl(rune(code)) {
				return "", errors.New("invalid string escape")
			}
			b.WriteRune(rune(code))
			i += width
		default:
			return "", errors.New("invalid string escape")
		}
	}
	return b.String(), nil
}

func quote(value string) string {
	return `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(value) + `"`
}

func closingQuote(text string) int {
	for i := 1; i < len(text); i++ {
		switch text[i] {
		case '\\':
			i++
		case '"':
			return i
		}
	}
	return -1
}

func Format(c Config) []byte {
	var b bytes.Buffer
	b.WriteString("# doxland command-line client configuration\n")
	if c.URL != "" {
		fmt.Fprintf(&b, "url = %s\n", quote(c.URL))
	}
	if c.APIKey != "" {
		fmt.Fprintf(&b, "api_key = %s\n", quote(c.APIKey))
	}
	return b.Bytes()
}

func Save(path string, c Config) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return fmt.Errorf("create the config directory: %w", err)
	}
	tmp, err := os.CreateTemp(dir, ".config-*.toml")
	if err != nil {
		return fmt.Errorf("create a temporary config file: %w", err)
	}
	name := tmp.Name()
	cleanup := func() {
		_ = tmp.Close()
		_ = os.Remove(name)
	}
	if err := tmp.Chmod(0o600); err != nil {
		cleanup()
		return fmt.Errorf("protect the config file: %w", err)
	}
	if _, err := tmp.Write(Format(c)); err != nil {
		cleanup()
		return fmt.Errorf("write the config file: %w", err)
	}
	if err := tmp.Sync(); err != nil {
		cleanup()
		return fmt.Errorf("sync the config file: %w", err)
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(name)
		return fmt.Errorf("close the config file: %w", err)
	}
	if err := os.Rename(name, path); err != nil {
		_ = os.Remove(name)
		return fmt.Errorf("replace the config file: %w", err)
	}
	return syncDir(dir)
}

func syncDir(dir string) error {
	if runtime.GOOS == "windows" {
		return nil
	}
	d, err := os.Open(dir)
	if err != nil {
		return fmt.Errorf("open the config directory: %w", err)
	}
	defer d.Close()
	if err := d.Sync(); err != nil && !errors.Is(err, syscall.EINVAL) && !errors.Is(err, syscall.ENOTSUP) {
		return fmt.Errorf("sync the config directory: %w", err)
	}
	return nil
}
