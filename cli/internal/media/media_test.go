package media

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"testing"
)

type vectorCase struct {
	Name        string `json:"name"`
	Op          byte   `json:"op"`
	Role        byte   `json:"role"`
	Orientation byte   `json:"orientation"`
	Cols        uint16 `json:"cols"`
	Request     string `json:"request"`
	Expect      struct {
		Status         string          `json:"status"`
		ResponseLen    int             `json:"response_len"`
		ResponseSHA256 string          `json:"response_sha256"`
		Result         json.RawMessage `json:"result"`
	} `json:"expect"`
}

type vectorFile struct {
	Module   string       `json:"module"`
	Cases    []vectorCase `json:"cases"`
	Refusals []vectorCase `json:"refusals"`
}

func engine(t *testing.T) *Engine {
	t.Helper()
	e, err := New(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = e.Close(context.Background()) })
	return e
}

func vectors(t *testing.T) vectorFile {
	t.Helper()
	raw, err := os.ReadFile("../../../docs/vectors/media-v1.json")
	if err != nil {
		t.Fatal(err)
	}
	var v vectorFile
	if err := json.Unmarshal(raw, &v); err != nil {
		t.Fatal(err)
	}
	return v
}

func TestEveryMediaVectorReproducesUnderWazero(t *testing.T) {
	e := engine(t)
	v := vectors(t)
	if v.Module != "doxland-media" || len(v.Cases) < 40 || len(v.Refusals) < 8 {
		t.Fatalf("unexpected vector file: %s, %d cases, %d refusals", v.Module, len(v.Cases), len(v.Refusals))
	}
	for _, c := range append(v.Cases, v.Refusals...) {
		t.Run(c.Name, func(t *testing.T) {
			frame, err := base64.StdEncoding.DecodeString(c.Request)
			if err != nil {
				t.Fatal(err)
			}
			response, err := e.Run(context.Background(), frame)
			if err != nil {
				t.Fatal(err)
			}
			sum := sha256.Sum256(response)
			if len(response) != c.Expect.ResponseLen || hex.EncodeToString(sum[:]) != c.Expect.ResponseSHA256 {
				t.Fatalf("response differs: %d bytes", len(response))
			}
			var perr error
			switch c.Op {
			case OpProbe:
				_, perr = ParseProbe(response)
			case OpStrip:
				_, perr = ParseStrip(response)
			case OpTranscode:
				_, perr = ParseTranscode(response, c.Role)
			default:
				_, perr = result(response)
			}
			var refusal *Refusal
			switch {
			case c.Expect.Status == "ok" && perr != nil:
				t.Fatalf("parse: %v", perr)
			case c.Expect.Status != "ok" && (!errors.As(perr, &refusal) || refusal.Code != c.Expect.Status):
				t.Fatalf("refusal %v, want %s", perr, c.Expect.Status)
			}
		})
	}
}

func TestFramesAndStrictParsing(t *testing.T) {
	frame, err := Frame(OpProbe, 0, 0, 0, []byte{0xff, 0xd8})
	if err != nil || string(frame[:4]) != "DXMJ" || len(frame) != headLen+2 {
		t.Fatalf("frame %x %v", frame, err)
	}
	for _, in := range [][]byte{nil, make([]byte, MaxInput+1)} {
		if _, err := Frame(OpProbe, 0, 0, 0, in); !errors.Is(err, ErrTooLarge) {
			t.Fatalf("input of %d bytes: %v", len(in), err)
		}
	}
	ok := []byte("DXMR\x01\x00\x01\x00\x10\x00\x10\x00\x01\x00\x01\x00\x00\x00\x40")
	if p, err := ParseProbe(ok); err != nil || p.Width != 16 || p.Orientation != 1 {
		t.Fatalf("probe %+v %v", p, err)
	}
	for name, response := range map[string][]byte{
		"magic":         []byte("DXMQ\x01\x00"),
		"version":       []byte("DXMR\x02\x00"),
		"short":         []byte("DXMR\x01"),
		"unknown":       []byte("DXMR\x01\x09"),
		"refusal tail":  []byte("DXMR\x01\x01\x00"),
		"trailing":      append(append([]byte{}, ok...), 0),
		"zero width":    []byte("DXMR\x01\x00\x01\x00\x00\x00\x10\x00\x01\x00\x01\x00\x00\x00\x40"),
		"orientation 9": []byte("DXMR\x01\x00\x01\x00\x10\x00\x10\x00\x01\x00\x09\x00\x00\x00\x40"),
	} {
		var refusal *Refusal
		if _, err := ParseProbe(response); err == nil || (name != "refusal tail" && name != "unknown" && errors.As(err, &refusal)) {
			t.Errorf("%s accepted: %v", name, err)
		}
	}
	if _, err := ParseProbe([]byte("DXMR\x01\x03")); err == nil || err.Error() != "media: refused: pixels" {
		t.Fatalf("pixels refusal: %v", err)
	}
}

func TestTheModuleIsPinnedAndIsolated(t *testing.T) {
	if Hash() != ModuleSHA256 {
		t.Fatal("embedded module differs from its pin")
	}
	saved := module
	defer func() { module = saved }()
	module = append([]byte(nil), saved...)
	module[len(module)-1] ^= 1
	if _, err := New(context.Background()); !errors.Is(err, ErrModule) {
		t.Fatalf("a changed module was accepted: %v", err)
	}
}

func TestCallsAreCancelled(t *testing.T) {
	e := engine(t)
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	frame, _ := Frame(OpProbe, 0, 0, 0, []byte{0xff, 0xd8, 0xff})
	if _, err := e.Run(ctx, frame); err == nil {
		t.Fatal("a cancelled call ran")
	}
}

func FuzzParseResponses(f *testing.F) {
	f.Add([]byte("DXMR\x01\x00\x01\x00\x10\x00\x10\x00\x01\x00\x01\x00\x00\x00\x40"), byte(1))
	f.Add([]byte("DXMR\x01\x03"), byte(2))
	f.Fuzz(func(t *testing.T, response []byte, role byte) {
		if p, err := ParseProbe(response); err == nil && (p.Width == 0 || p.Orientation < 1 || p.Orientation > 8) {
			t.Fatalf("probe accepted %+v", p)
		}
		if s, err := ParseStrip(response); err == nil && (len(s.File) == 0 || len(s.File) > MaxInput) {
			t.Fatal("strip accepted an empty or oversized file")
		}
		if tr, err := ParseTranscode(response, role); err == nil {
			if _, ok := tr.Variant(VariantDisplay); !ok {
				t.Fatal("transcode accepted a result without the display variant")
			}
		}
	})
}
