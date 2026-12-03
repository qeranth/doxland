package config

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestParse(t *testing.T) {
	c, err := Parse([]byte("# comment\n\nurl = \"https://doxland.example\" # trailing\r\napi_key = \"doxland_\\u0041bc\"\n"))
	if err != nil {
		t.Fatal(err)
	}
	if c.URL != "https://doxland.example" || c.APIKey != "doxland_Abc" {
		t.Fatalf("parsed %+v", c)
	}
}

func TestParseRejects(t *testing.T) {
	bad := []string{
		"url = https://x",
		"url = 'x'",
		"url = \"x\"\nurl = \"y\"",
		"token = \"x\"",
		"[server]\nurl = \"x\"",
		"url = \"x\" extra",
		"url = \"unterminated",
		"url = \"bad \\x41 escape\"",
		"url = \"\\u0007\"",
		"url = \"\\ud800\"",
		"url = \"\\u12\"",
		"url = \"tab\there\"",
		"url",
		"\xff = \"x\"",
		strings.Repeat("a", maxFileBytes+10),
	}
	for _, text := range bad {
		if _, err := Parse([]byte(text)); err == nil {
			t.Fatalf("accepted %q", text)
		}
	}
}

func TestFormatRoundTrip(t *testing.T) {
	c := Config{URL: `https://doxland.example/"quoted"\`, APIKey: "doxland_abcdefghijklmnopqrstuvwxyz012345"}
	back, err := Parse(Format(c))
	if err != nil || back != c {
		t.Fatalf("round trip: %+v %v", back, err)
	}
}

func TestSaveAndLoad(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "nested", "doxland", FileName)
	c := Config{URL: "http://127.0.0.1:21080", APIKey: "doxland_abcdefghijklmnopqrstuvwxyz012345"}
	if err := Save(path, c); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if info.Mode().Perm() != 0o600 {
		t.Fatalf("file mode %v", info.Mode().Perm())
	}
	dirInfo, err := os.Stat(filepath.Dir(path))
	if err != nil {
		t.Fatal(err)
	}
	if dirInfo.Mode().Perm() != 0o700 {
		t.Fatalf("dir mode %v", dirInfo.Mode().Perm())
	}
	loaded, err := Load(path)
	if err != nil || loaded != c {
		t.Fatalf("load: %+v %v", loaded, err)
	}
	entries, err := os.ReadDir(filepath.Dir(path))
	if err != nil || len(entries) != 1 {
		t.Fatalf("temporary files left behind: %v", entries)
	}
}

func TestLoadMissingIsEmpty(t *testing.T) {
	c, err := Load(filepath.Join(t.TempDir(), "absent.toml"))
	if err != nil || c != (Config{}) {
		t.Fatalf("missing file: %+v %v", c, err)
	}
}

func TestLoadRefusesOpenPermissions(t *testing.T) {
	path := filepath.Join(t.TempDir(), FileName)
	if err := os.WriteFile(path, []byte("url = \"http://127.0.0.1:21080\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := Load(path); !errors.Is(err, ErrPermissions) {
		t.Fatalf("open permissions accepted: %v", err)
	}
}

func TestLoadRefusesNonRegular(t *testing.T) {
	if _, err := Load(t.TempDir()); err == nil {
		t.Fatal("a directory was accepted as the config file")
	}
}

func TestSaveLeavesNoTemporaryFiles(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, FileName)
	for i := range 3 {
		if err := Save(path, Config{URL: "http://127.0.0.1:" + string(rune('1'+i))}); err != nil {
			t.Fatal(err)
		}
	}
	entries, err := os.ReadDir(dir)
	if err != nil || len(entries) != 1 || entries[0].Name() != FileName {
		t.Fatalf("directory holds %v %v", entries, err)
	}
	info, err := os.Stat(path)
	if err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("mode %v %v", info, err)
	}
}

func TestSaveIntoReadOnlyDirectoryFails(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root ignores directory permissions")
	}
	dir := t.TempDir()
	if err := os.Chmod(dir, 0o500); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0o700) })
	if err := Save(filepath.Join(dir, FileName), Config{URL: "http://127.0.0.1:1"}); err == nil {
		t.Fatal("save into a read-only directory succeeded")
	}
}

func FuzzParse(f *testing.F) {
	f.Add("url = \"https://doxland.example\"\napi_key = \"doxland_x\"\n")
	f.Add("# c\nurl = \"\\u0041\" # t\n")
	f.Add("url = \"\\\"\\\\\"")
	f.Fuzz(func(t *testing.T, in string) {
		c, err := Parse([]byte(in))
		if err != nil {
			var se *SyntaxError
			if !errors.As(err, &se) || se.Line < 1 {
				t.Fatalf("error without a line: %v", err)
			}
			return
		}
		back, err := Parse(Format(c))
		if err != nil || back != c {
			t.Fatalf("format of %+v does not parse back: %+v %v", c, back, err)
		}
	})
}
