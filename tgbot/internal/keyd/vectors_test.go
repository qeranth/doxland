package keyd_test

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"io"
	"net"
	"os"
	"path/filepath"
	"testing"

	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
)

type vframe struct {
	Name  string `json:"name"`
	Frame string `json:"frame"`
}

func TestProtocolMatchesTheVectors(t *testing.T) {
	b, err := os.ReadFile("../../../docs/vectors/storage-v1.json")
	if err != nil {
		t.Fatal(err)
	}
	var v struct {
		Proto struct {
			Requests  []vframe `json:"requests"`
			Responses []vframe `json:"responses"`
		} `json:"proto"`
	}
	if err := json.Unmarshal(b, &v); err != nil {
		t.Fatal(err)
	}
	if len(v.Proto.Requests) != 6 || len(v.Proto.Responses) != 5 {
		t.Fatalf("unexpected vector set: %d requests, %d responses", len(v.Proto.Requests), len(v.Proto.Responses))
	}
	dir, err := os.MkdirTemp("", "kd")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	path := filepath.Join(dir, "k.sock")
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ln.Close() })
	mismatch := make(chan string, 8)
	go func() {
		var c net.Conn
		for i, want := range v.Proto.Requests {
			var lb [4]byte
			for c == nil {
				if c, err = ln.Accept(); err != nil {
					return
				}
			}
			if _, err := io.ReadFull(c, lb[:]); err != nil {
				_ = c.Close()
				c = nil
				if c, err = ln.Accept(); err != nil {
					return
				}
				if _, err := io.ReadFull(c, lb[:]); err != nil {
					return
				}
			}
			body := make([]byte, binary.BigEndian.Uint32(lb[:]))
			if _, err := io.ReadFull(c, body); err != nil {
				return
			}
			if got := hex.EncodeToString(append(lb[:], body...)); got != want.Frame {
				mismatch <- want.Name
			}
			if i < len(v.Proto.Responses) {
				resp, _ := hex.DecodeString(v.Proto.Responses[i].Frame)
				if _, err := c.Write(resp); err != nil {
					return
				}
			} else {
				_, _ = c.Write(append([]byte{0, 0, 0, 9}, append([]byte("DXK1\x00"), body[5:9]...)...))
			}
		}
		_ = c.Close()
	}()
	conn := &keyd.Conn{Path: path}
	ctx := context.Background()
	h, err := conn.Hello(ctx)
	if err != nil || h.Unsealed != true || h.CurrentGen != 1 || h.KeyringRevision != 3 || h.IPEpoch != 20761 {
		t.Fatalf("hello %+v %v", h, err)
	}
	dek, wrapped, err := conn.NewDEK(ctx, 0x01, "AbCdEfGh1234")
	if err != nil || hex.EncodeToString(dek) != "f74be9452cc31499fcbec470ca65d522142c83eaf02b3bdb9121b72e3c4e573c" || len(wrapped) != seal.WrappedSize {
		t.Fatalf("new dek %v", err)
	}
	rs, err := conn.Unwrap(ctx, []keyd.Item{{Domain: 0x01, Ref: "AbCdEfGh1234", Wrapped: wrapped}, {Domain: 0x01, Ref: "AbCdEfGh1234", Wrapped: wrapped}})
	if err != nil || len(rs) != 2 || rs[0].Status != keyd.StatusOK || !bytes.Equal(rs[0].Key, dek) || rs[1].Status != keyd.StatusAuthFailed || rs[1].Key != nil {
		t.Fatalf("unwrap %+v %v", rs, err)
	}
	pk, err := conn.PurposeKey(ctx, 7, 20761)
	if err != nil || pk.Version != 20761 || len(pk.Key) != 32 || pk.NotAfter.IsZero() {
		t.Fatalf("purpose key %+v %v", pk, err)
	}
	if _, err := conn.PurposeKey(ctx, 4, 0); err == nil {
		t.Fatal("denied answer accepted")
	} else if s, _ := keyd.StatusOf(err); s != keyd.StatusDenied {
		t.Fatalf("want denied, got %v", err)
	}
	if err := conn.GenUsage(ctx, 1, 0x20, 42); err != nil {
		t.Fatalf("gen usage after reconnect: %v", err)
	}
	close(mismatch)
	for name := range mismatch {
		t.Errorf("request frame %s differs from the vector", name)
	}
}
