package draw

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"image"
	"image/png"
	"strings"
	"testing"
	"time"

	"doxland/cards/internal/fonts"
)

func renderer(t *testing.T) *Renderer {
	t.Helper()
	set, err := fonts.Embedded()
	if err != nil {
		t.Fatal(err)
	}
	r, err := New(set)
	if err != nil {
		t.Fatal(err)
	}
	return r
}

var day = time.Date(2026, 11, 4, 10, 0, 0, 0, time.UTC)

func fixtures() map[string]Paste {
	return map[string]Paste{
		"grocery":   {Title: "grocery list", Author: "ayla_dev", Lines: []string{"eggs", "bread", "olive oil", "tomatoes"}, Created: day},
		"anonymous": {Title: "", Lines: []string{"just text"}, Created: day},
		"cjk":       {Title: "日本語", Author: "zoe_writes", Rank: "elite", Lines: []string{"日本語のテキスト"}, Created: day},
		"full": {Title: strings.Repeat("long title ", 30), Author: "mert_codes", Rank: "rich", Created: day,
			Lines: strings.Split(strings.Repeat(strings.Repeat("x", 72)+"\n", 14)[:14*73-1], "\n")},
		"empty": {Title: "no lines", Created: day},
	}
}

func digest(b []byte) string {
	s := sha256.Sum256(b)
	return hex.EncodeToString(s[:])
}

func TestCardsAreDeterministicPalettedAndSmall(t *testing.T) {
	r := renderer(t)
	for name, p := range fixtures() {
		a, err := r.Paste(context.Background(), p)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		b, _ := r.Paste(context.Background(), p)
		if !bytes.Equal(a, b) {
			t.Fatalf("%s: rendering is not deterministic", name)
		}
		if len(a) > MaxImageBytes {
			t.Fatalf("%s: %d bytes", name, len(a))
		}
		img, err := png.Decode(bytes.NewReader(a))
		if err != nil {
			t.Fatal(err)
		}
		if img.Bounds().Dx() != Width || img.Bounds().Dy() != Height {
			t.Fatalf("%s: size %v", name, img.Bounds())
		}
		if _, ok := img.(*image.Paletted); !ok {
			t.Fatalf("%s: not an indexed image", name)
		}
		seen := map[uint32]bool{}
		for y := 0; y < Height; y += 3 {
			for x := 0; x < Width; x += 3 {
				r, g, b, _ := img.At(x, y).RGBA()
				seen[r>>8<<16|g>>8<<8|b>>8] = true
			}
		}
		for c := range seen {
			if c != 0x000000 && c != 0xc0c0c0 && c != 0xffffff && c != 0x8a8a85 {
				t.Fatalf("%s: colour %06x outside the classic palette", name, c)
			}
		}
	}
}

func TestGoldenCards(t *testing.T) {
	r := renderer(t)
	golden := map[string]string{}
	for name, p := range fixtures() {
		b, err := r.Paste(context.Background(), p)
		if err != nil {
			t.Fatal(err)
		}
		golden[name] = digest(b)
	}
	u, err := r.Profile(context.Background(), Profile{Username: "zoe_writes", Rank: "elite", Banner: []string{" _____ ", "|  z  |", "|_____|"},
		Joined: day})
	if err != nil {
		t.Fatal(err)
	}
	golden["profile"] = digest(u)
	want := map[string]string{
		"grocery":   "2547ad7faa0c65d89739bc7d9dbc4f4ef948f265ca1bd6d28713c0dd14749d1b",
		"anonymous": "3c262a0a92b6b71981d33b6756de3e901e0e82346bc65e32f02d660b9e14c5df",
		"cjk":       "49b9754c3e1c071aa0129b796e7bdf385a6ddb532e21599a1079a036bfcc2e98",
		"full":      "9de6668996f26c68838b986fc5432d4920150e9dfb8e0ee6cb8c3bc11c3c2bb4",
		"empty":     "3f703892fd0f3286c20b2a5726b456d33c23a4b4e39bb79eb2d8d50401315742",
		"profile":   "9ebb3341e6fc44b3a40ecec0768f111e3c8f7cd01c498a7631f0c0305c83db8b",
	}
	for name, w := range want {
		if golden[name] != w {
			t.Errorf("%s: %s", name, golden[name])
		}
	}
}

func TestTitlesOfMissingGlyphsBecomeTheTypeLine(t *testing.T) {
	r := renderer(t)
	if got := r.Clean("日本語", 80); got != "···" || !onlyMissing(got) {
		t.Fatalf("clean %q", got)
	}
	a, _ := r.Paste(context.Background(), Paste{Title: "日本語", Created: day})
	b, _ := r.Paste(context.Background(), Paste{Title: "", Created: day})
	if !bytes.Equal(a, b) {
		t.Fatal("a title made only of missing glyphs must render as the bare type line")
	}
}

func TestCleanRemovesControlAndFormatCharacters(t *testing.T) {
	r := renderer(t)
	cases := map[string]string{
		"a\tb":                  "a   b",
		"evil\u202etxt.exe":     "eviltxt.exe",
		"bell\x07\x1b[2J":       "bell[2J",
		"trailing   ":           "trailing",
		strings.Repeat("x", 80): strings.Repeat("x", 72),
		"\xffbad":               "bad",
	}
	for in, want := range cases {
		if got := r.Clean(in, MaxLineColumns); got != want {
			t.Errorf("Clean(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestInvalidInputAndDeadlines(t *testing.T) {
	r := renderer(t)
	if _, err := r.Paste(context.Background(), Paste{Lines: make([]string, MaxLines+1), Created: day}); !errors.Is(err, ErrInput) {
		t.Fatal("too many lines accepted")
	}
	if _, err := r.Paste(context.Background(), Paste{}); !errors.Is(err, ErrInput) {
		t.Fatal("a paste without a date accepted")
	}
	if _, err := r.Profile(context.Background(), Profile{Username: strings.Repeat("a", 25), Joined: day}); !errors.Is(err, ErrInput) {
		t.Fatal("a name beyond the banner limit accepted")
	}
	if _, err := r.Profile(context.Background(), Profile{Username: "x", Banner: make([]string, MaxBannerLines+1), Joined: day}); !errors.Is(err, ErrInput) {
		t.Fatal("too many banner lines accepted")
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := r.Paste(ctx, Paste{Title: "x", Created: day}); err == nil {
		t.Fatal("a cancelled render produced an image")
	}
}

func TestWrap(t *testing.T) {
	r := renderer(t)
	got := r.wrap(":: "+strings.Repeat("word ", 40), TitleColumns, MaxTitleLines)
	if len(got) != 2 || !strings.HasSuffix(got[1], "…") || len([]rune(got[0])) > TitleColumns || len([]rune(got[1])) > TitleColumns {
		t.Fatalf("wrap %q", got)
	}
	if got := r.wrap(":: short", TitleColumns, MaxTitleLines); len(got) != 1 || got[0] != ":: short" {
		t.Fatalf("short %q", got)
	}
	if got := r.wrap(strings.Repeat("x", 200), TitleColumns, MaxTitleLines); len(got) != 2 || len([]rune(got[1])) != TitleColumns {
		t.Fatalf("hard wrap %q", got)
	}
}
