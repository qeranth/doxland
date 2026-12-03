package seal

import (
	"crypto/rand"
	"testing"
)

var benchPurpose = Purpose{ID: 0x40ff, Label: "bench_payload", Pad: PadPadme, Limit: 3 << 20}

func benchOpen(b *testing.B, size int) {
	dek := make([]byte, KeySize)
	data := make([]byte, size)
	_, _ = rand.Read(dek)
	_, _ = rand.Read(data)
	bind := Binding{Table: "tg.updates", Column: "payload", Row: "1", Version: 1}
	sealed, err := Seal(dek, benchPurpose, bind, data)
	if err != nil {
		b.Fatal(err)
	}
	b.SetBytes(int64(size))
	b.ReportAllocs()
	for b.Loop() {
		if _, err := Open(dek, benchPurpose, bind, sealed); err != nil {
			b.Fatal(err)
		}
	}
}

func BenchmarkOpen1KiB(b *testing.B)  { benchOpen(b, 1<<10) }
func BenchmarkOpen64KiB(b *testing.B) { benchOpen(b, 64<<10) }
func BenchmarkOpen2MiB(b *testing.B)  { benchOpen(b, 2<<20) }
