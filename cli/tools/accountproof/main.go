package main

import (
	"crypto/hkdf"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"regexp"
	"strings"
	"unicode/utf8"

	"golang.org/x/crypto/argon2"
	"golang.org/x/text/unicode/norm"
)

const (
	labelPrefix    = "doxland-account-v1 "
	argonTime      = 3
	argonMemoryKiB = 64 * 1024
	argonThreads   = 1
	keyLength      = 32
	maxRawPassword = 4096
	maxPassword    = 1024
	maxInput       = 16 << 10
)

var usernamePattern = regexp.MustCompile(`^[a-z0-9_]{3,24}$`)

type input struct {
	Username string `json:"username"`
	Password string `json:"password"`
}

type output struct {
	Proof string `json:"proof"`
}

func label(name string) []byte {
	return append([]byte(labelPrefix+name), 0)
}

func proof(username, password string) (string, error) {
	u := strings.Map(func(r rune) rune {
		if r >= 'A' && r <= 'Z' {
			return r + ('a' - 'A')
		}
		return r
	}, username)
	if !usernamePattern.MatchString(u) {
		return "", errors.New("the username must match ^[a-z0-9_]{3,24}$ after ASCII lowercasing")
	}
	if len(password) > maxRawPassword || !utf8.ValidString(password) {
		return "", errors.New("the password must be UTF-8 of at most 4096 bytes")
	}
	p := norm.NFC.String(password)
	if p == "" || len(p) > maxPassword {
		return "", errors.New("the password must be 1 to 1024 bytes after NFC")
	}
	saltHash := sha256.Sum256(append(label("salt"), u...))
	salt := saltHash[:]
	mk := argon2.IDKey([]byte(p), salt, argonTime, argonMemoryKiB, argonThreads, keyLength)
	auth, err := hkdf.Key(sha256.New, mk, salt, string(label("auth")), keyLength)
	if err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(auth), nil
}

func run(stdin io.Reader, stdout io.Writer) error {
	dec := json.NewDecoder(io.LimitReader(stdin, maxInput))
	dec.DisallowUnknownFields()
	var in input
	if err := dec.Decode(&in); err != nil {
		return errors.New("stdin must hold one JSON object with username and password")
	}
	out, err := proof(in.Username, in.Password)
	if err != nil {
		return err
	}
	return json.NewEncoder(stdout).Encode(output{Proof: out})
}

func main() {
	if err := run(os.Stdin, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "accountproof: %v\n", err)
		os.Exit(1)
	}
}
