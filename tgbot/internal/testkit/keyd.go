package testkit

import (
	"context"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"golang.org/x/crypto/chacha20poly1305"

	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
)

type Keyd struct {
	Path string

	mu       sync.Mutex
	unsealed bool
	gen      uint32
	keks     map[uint32][]byte
	retired  map[uint32]bool
	tgIDs    []byte
	usage    map[[2]uint32]uint64
	Revision atomic.Uint64
	Calls    atomic.Int64
	ln       net.Listener
}

func Label(s string) []byte {
	h := sha256.Sum256([]byte(s))
	return h[:]
}

func NewKeyd(t testing.TB) *Keyd {
	dir, err := os.MkdirTemp("", "kd")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	k := &Keyd{Path: filepath.Join(dir, "k.sock"), unsealed: true, gen: 1, keks: map[uint32][]byte{1: Label("kek-1")},
		retired: map[uint32]bool{}, tgIDs: Label("tg.ids"), usage: map[[2]uint32]uint64{}}
	k.Revision.Store(1)
	ln, err := net.Listen("unix", k.Path)
	if err != nil {
		t.Fatal(err)
	}
	k.ln = ln
	go k.accept()
	t.Cleanup(func() { _ = ln.Close() })
	return k
}

func (k *Keyd) Keys(now func() time.Time) *keyd.Keys {
	ks := &keyd.Keys{Conn: &keyd.Conn{Path: k.Path}, Now: now}
	ks.PollOnce(context.Background())
	return ks
}

func (k *Keyd) SetUnsealed(on bool) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.unsealed = on
}

func (k *Keyd) Rotate() uint32 {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.gen++
	k.keks[k.gen] = Label("kek-" + strconv.FormatUint(uint64(k.gen), 10))
	k.Revision.Add(1)
	return k.gen
}

func (k *Keyd) Retire(gen uint32) {
	k.mu.Lock()
	defer k.mu.Unlock()
	k.retired[gen] = true
}

func (k *Keyd) Usage(gen uint32, domain seal.Domain) (uint64, bool) {
	k.mu.Lock()
	defer k.mu.Unlock()
	v, ok := k.usage[[2]uint32{gen, uint32(domain)}]
	return v, ok
}

func (k *Keyd) TgIDs() []byte {
	return append([]byte(nil), k.tgIDs...)
}

func wrapAAD(gen uint32, domain byte, ref string) []byte {
	a := append([]byte(seal.MagicWrapped), seal.Version)
	a = binary.BigEndian.AppendUint32(a, gen)
	a = append(a, domain, byte(len(ref)))
	return append(a, ref...)
}

func wrapKey(kek []byte) []byte {
	kw, err := hkdf.Key(sha256.New, kek, nil, "doxland-keyd-v1 wrap\x00", 32)
	if err != nil {
		panic(err)
	}
	return kw
}

func Wrap(kek []byte, gen uint32, domain byte, ref string, dek, nonce []byte) []byte {
	aead, err := chacha20poly1305.NewX(wrapKey(kek))
	if err != nil {
		panic(err)
	}
	out := append([]byte(seal.MagicWrapped), seal.Version)
	out = binary.BigEndian.AppendUint32(out, gen)
	out = append(out, nonce...)
	return aead.Seal(out, nonce, dek, wrapAAD(gen, domain, ref))
}

func Unwrap(kek []byte, domain byte, ref string, wrapped []byte) ([]byte, error) {
	gen, err := seal.WrappedGeneration(wrapped)
	if err != nil {
		return nil, err
	}
	aead, err := chacha20poly1305.NewX(wrapKey(kek))
	if err != nil {
		return nil, err
	}
	return aead.Open(nil, wrapped[9:33], wrapped[33:], wrapAAD(gen, domain, ref))
}

func (k *Keyd) accept() {
	for {
		c, err := k.ln.Accept()
		if err != nil {
			return
		}
		go k.serve(c)
	}
}

func (k *Keyd) serve(c net.Conn) {
	defer c.Close()
	for {
		var lb [4]byte
		if _, err := io.ReadFull(c, lb[:]); err != nil {
			return
		}
		n := binary.BigEndian.Uint32(lb[:])
		if n < 9 || n > 32768 {
			return
		}
		body := make([]byte, n)
		if _, err := io.ReadFull(c, body); err != nil || string(body[:4]) != "DXK1" {
			return
		}
		k.Calls.Add(1)
		status, fields, closeAfter := k.handle(body[4], body[9:])
		resp := binary.BigEndian.AppendUint32(nil, uint32(9+len(fields)))
		resp = append(resp, "DXK1"...)
		resp = append(resp, byte(status))
		resp = append(resp, body[5:9]...)
		resp = append(resp, fields...)
		if _, err := c.Write(resp); err != nil || closeAfter {
			return
		}
	}
}

var errMalformed = errors.New("malformed")

type reader struct{ b []byte }

func (r *reader) take(n int) ([]byte, error) {
	if len(r.b) < n {
		return nil, errMalformed
	}
	out := r.b[:n]
	r.b = r.b[n:]
	return out, nil
}

func (r *reader) ref() (byte, string, error) {
	h, err := r.take(2)
	if err != nil || h[1] < 1 || h[1] > 64 {
		return 0, "", errMalformed
	}
	s, err := r.take(int(h[1]))
	if err != nil || !keyd.ValidRef(string(s)) {
		return 0, "", errMalformed
	}
	return h[0], string(s), nil
}

func (k *Keyd) handle(op byte, fields []byte) (keyd.Status, []byte, bool) {
	k.mu.Lock()
	defer k.mu.Unlock()
	r := &reader{b: fields}
	if op == 0x01 {
		if len(fields) != 0 {
			return keyd.StatusMalformed, nil, true
		}
		out := []byte{0, 3}
		if k.unsealed {
			out[0] = 1
		}
		out = binary.BigEndian.AppendUint32(out, k.gen)
		out = binary.BigEndian.AppendUint64(out, k.Revision.Load())
		out = binary.BigEndian.AppendUint32(out, uint32(time.Now().Unix()/86400))
		out = binary.BigEndian.AppendUint32(out, uint32(time.Now().Unix()/3600))
		return keyd.StatusOK, out, false
	}
	if !k.unsealed {
		return keyd.StatusSealed, nil, false
	}
	switch op {
	case 0x02:
		domain, ref, err := r.ref()
		if err != nil || len(r.b) != 0 {
			return keyd.StatusMalformed, nil, true
		}
		if domain < 0x40 || domain > 0x5F {
			return keyd.StatusDenied, nil, true
		}
		dek := make([]byte, 32)
		nonce := make([]byte, 24)
		_, _ = rand.Read(dek)
		_, _ = rand.Read(nonce)
		return keyd.StatusOK, append(dek, Wrap(k.keks[k.gen], k.gen, domain, ref, dek, nonce)...), false
	case 0x03, 0x04:
		h, err := r.take(2)
		if err != nil {
			return keyd.StatusMalformed, nil, true
		}
		count := int(binary.BigEndian.Uint16(h))
		if count < 1 || count > 256 {
			return keyd.StatusMalformed, nil, true
		}
		var out []byte
		for range count {
			domain, ref, err := r.ref()
			if err != nil {
				return keyd.StatusMalformed, nil, true
			}
			if domain < 0x40 || domain > 0x5F {
				return keyd.StatusDenied, nil, true
			}
			wrapped, err := r.take(81)
			if err != nil {
				return keyd.StatusMalformed, nil, true
			}
			gen, err := seal.WrappedGeneration(wrapped)
			var dek []byte
			status := keyd.StatusOK
			switch {
			case err != nil:
				status = keyd.StatusMalformed
			case k.keks[gen] == nil:
				status = keyd.StatusUnknownGeneration
			case k.retired[gen]:
				status = keyd.StatusRetiredGeneration
			default:
				dek, err = Unwrap(k.keks[gen], domain, ref, wrapped)
				if err != nil {
					status = keyd.StatusAuthFailed
				}
			}
			out = append(out, byte(status))
			switch {
			case op == 0x03 && status == keyd.StatusOK:
				out = append(out, dek...)
			case op == 0x03:
				out = append(out, make([]byte, 32)...)
			case status == keyd.StatusOK:
				nonce := make([]byte, 24)
				_, _ = rand.Read(nonce)
				out = append(out, Wrap(k.keks[k.gen], k.gen, domain, ref, dek, nonce)...)
			default:
				out = append(out, make([]byte, 81)...)
			}
		}
		if len(r.b) != 0 {
			return keyd.StatusMalformed, nil, true
		}
		return keyd.StatusOK, out, false
	case 0x05:
		if len(fields) != 5 {
			return keyd.StatusMalformed, nil, true
		}
		if fields[0] != keyd.PurposeTgIDs {
			return keyd.StatusDenied, nil, true
		}
		out := binary.BigEndian.AppendUint32(nil, 1)
		out = append(out, k.tgIDs...)
		return keyd.StatusOK, binary.BigEndian.AppendUint64(out, 0), false
	case 0x06:
		if len(fields) != 13 {
			return keyd.StatusMalformed, nil, true
		}
		gen := binary.BigEndian.Uint32(fields)
		if fields[4] < 0x40 || fields[4] > 0x5F {
			return keyd.StatusDenied, nil, true
		}
		if k.keks[gen] == nil {
			return keyd.StatusUnknownGeneration, nil, false
		}
		k.usage[[2]uint32{gen, uint32(fields[4])}] = binary.BigEndian.Uint64(fields[5:])
		return keyd.StatusOK, nil, false
	}
	return keyd.StatusMalformed, nil, true
}
