package media

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"slices"
	"time"

	"github.com/tetratelabs/wazero"
	"github.com/tetratelabs/wazero/api"
)

//go:embed doxland_media.wasm
var module []byte

const (
	MaxInput     = 20_971_520
	MaxPixels    = 50_000_000
	CallDeadline = 60 * time.Second
	memoryPages  = 16_384
	headLen      = 22
	responseHead = 6
)

const (
	OpProbe     byte = 1
	OpStrip     byte = 2
	OpTranscode byte = 3

	RoleProtected byte = 1
	RolePublic    byte = 2
	RoleMessage   byte = 3

	FormatJPEG byte = 1
	FormatPNG  byte = 2
	FormatWebP byte = 3
	FormatGIF  byte = 4

	ContentJPEG byte = 1
	ContentWebP byte = 2

	VariantThumb   byte = 0
	VariantDisplay byte = 1
	VariantFull    byte = 2
	VariantMedium  byte = 3
)

var (
	requestMagic  = []byte("DXMJ")
	responseMagic = []byte("DXMR")

	variantEdge = map[byte]int{VariantThumb: 320, VariantMedium: 800, VariantDisplay: 1600, VariantFull: 4096}
	variantCap  = map[byte]int{VariantThumb: 262_140, VariantMedium: 1_048_572, VariantDisplay: 4_194_300, VariantFull: 12_582_908}

	statusCodes = map[byte]string{1: "format", 2: "too_large", 3: "pixels", 4: "decode", 5: "trailing", 6: "output", 7: "memory",
		8: "options"}

	ErrModule   = errors.New("media: the embedded module does not match its pinned hash")
	ErrWorker   = errors.New("media: the module answered outside its contract")
	ErrTimeout  = errors.New("media: the module did not answer within its deadline")
	ErrTooLarge = &Refusal{Code: "too_large"}
)

type Refusal struct {
	Code string
}

func (r *Refusal) Error() string { return "media: refused: " + r.Code }

func Hash() string {
	sum := sha256.Sum256(module)
	return hex.EncodeToString(sum[:])
}

type Engine struct {
	rt       wazero.Runtime
	compiled wazero.CompiledModule
}

func New(ctx context.Context) (*Engine, error) {
	if Hash() != ModuleSHA256 {
		return nil, ErrModule
	}
	rt := wazero.NewRuntimeWithConfig(ctx, wazero.NewRuntimeConfig().WithMemoryLimitPages(memoryPages).WithCloseOnContextDone(true))
	compiled, err := rt.CompileModule(ctx, module)
	if err != nil {
		_ = rt.Close(ctx)
		return nil, fmt.Errorf("media: compile: %w", err)
	}
	if len(compiled.ImportedFunctions()) != 0 || len(compiled.ImportedMemories()) != 0 || !exportsMatch(compiled) {
		_ = rt.Close(ctx)
		return nil, ErrModule
	}
	return &Engine{rt: rt, compiled: compiled}, nil
}

func exportsMatch(c wazero.CompiledModule) bool {
	var names []string
	for name := range c.ExportedFunctions() {
		names = append(names, name)
	}
	slices.Sort(names)
	_, hasMemory := c.ExportedMemories()["memory"]
	return hasMemory && len(c.ExportedMemories()) == 1 && slices.Equal(names, []string{"dx_alloc", "dx_out", "dx_reset", "dx_run"})
}

func (e *Engine) Close(ctx context.Context) error {
	return e.rt.Close(ctx)
}

func (e *Engine) Run(ctx context.Context, frame []byte) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, CallDeadline)
	defer cancel()
	mod, err := e.rt.InstantiateModule(ctx, e.compiled, wazero.NewModuleConfig().WithName("").WithStartFunctions())
	if err != nil {
		return nil, e.callError(ctx, "instantiate", err)
	}
	defer func() { _ = mod.Close(context.Background()) }()
	ptr, err := call(ctx, mod, "dx_alloc", uint64(len(frame)))
	if err != nil {
		return nil, e.callError(ctx, "alloc", err)
	}
	mem := mod.Memory()
	if ptr == 0 || !mem.Write(uint32(ptr), frame) {
		return nil, ErrWorker
	}
	n, err := call(ctx, mod, "dx_run", ptr, uint64(len(frame)))
	if err != nil {
		return nil, e.callError(ctx, "run", err)
	}
	out, err := call(ctx, mod, "dx_out")
	if err != nil {
		return nil, e.callError(ctx, "out", err)
	}
	view, ok := mem.Read(uint32(out), uint32(n))
	if !ok || n > uint64(MaxInput)*2 {
		return nil, ErrWorker
	}
	response := slices.Clone(view)
	clear(view)
	if _, err := call(ctx, mod, "dx_reset"); err != nil {
		clear(response)
		return nil, e.callError(ctx, "reset", err)
	}
	return response, nil
}

func call(ctx context.Context, mod api.Module, name string, args ...uint64) (uint64, error) {
	fn := mod.ExportedFunction(name)
	if fn == nil {
		return 0, ErrWorker
	}
	res, err := fn.Call(ctx, args...)
	if err != nil {
		return 0, err
	}
	if len(res) == 0 {
		return 0, nil
	}
	return res[0], nil
}

func (e *Engine) callError(ctx context.Context, step string, err error) error {
	if errors.Is(ctx.Err(), context.DeadlineExceeded) {
		return ErrTimeout
	}
	return fmt.Errorf("media: %s: %w: %w", step, ErrWorker, err)
}

func Frame(op, role, orientation byte, cols uint16, input []byte) ([]byte, error) {
	if len(input) == 0 || len(input) > MaxInput {
		return nil, ErrTooLarge
	}
	out := make([]byte, 0, headLen+len(input))
	out = append(out, requestMagic...)
	out = append(out, 1, op, role, orientation)
	out = binary.BigEndian.AppendUint32(out, MaxInput)
	out = binary.BigEndian.AppendUint32(out, MaxPixels)
	out = binary.BigEndian.AppendUint16(out, cols)
	out = binary.BigEndian.AppendUint32(out, uint32(len(input)))
	return append(out, input...), nil
}

type reader struct {
	b   []byte
	bad bool
}

func (r *reader) take(n int) []byte {
	if r.bad || n < 0 || len(r.b) < n {
		r.bad = true
		return nil
	}
	out := r.b[:n]
	r.b = r.b[n:]
	return out
}

func (r *reader) u8() byte {
	b := r.take(1)
	if b == nil {
		return 0
	}
	return b[0]
}

func (r *reader) u16() uint16 {
	b := r.take(2)
	if b == nil {
		return 0
	}
	return binary.BigEndian.Uint16(b)
}

func (r *reader) u32() uint32 {
	b := r.take(4)
	if b == nil {
		return 0
	}
	return binary.BigEndian.Uint32(b)
}

func (r *reader) done() bool { return !r.bad && len(r.b) == 0 }

func result(response []byte) (*reader, error) {
	if len(response) < responseHead || string(response[:4]) != string(responseMagic) || response[4] != 1 {
		return nil, ErrWorker
	}
	status := response[5]
	if status != 0 {
		code, ok := statusCodes[status]
		if !ok || len(response) != responseHead {
			return nil, ErrWorker
		}
		return nil, &Refusal{Code: code}
	}
	return &reader{b: response[responseHead:]}, nil
}

type Probe struct {
	Format       byte
	Width        uint16
	Height       uint16
	Frames       uint16
	Alpha        bool
	Orientation  byte
	ContainerLen uint32
}

func ParseProbe(response []byte) (Probe, error) {
	r, err := result(response)
	if err != nil {
		return Probe{}, err
	}
	p := Probe{Format: r.u8(), Width: r.u16(), Height: r.u16(), Frames: r.u16()}
	alpha := r.u8()
	p.Alpha, p.Orientation, p.ContainerLen = alpha == 1, r.u8(), r.u32()
	if !r.done() || p.Format < FormatJPEG || p.Format > FormatGIF || p.Width == 0 || p.Height == 0 || p.Frames == 0 || alpha > 1 ||
		p.Orientation < 1 || p.Orientation > 8 || p.ContainerLen == 0 || p.ContainerLen > MaxInput {
		return Probe{}, ErrWorker
	}
	return p, nil
}

type Stripped struct {
	Format      byte
	Orientation byte
	File        []byte
}

func ParseStrip(response []byte) (Stripped, error) {
	r, err := result(response)
	if err != nil {
		return Stripped{}, err
	}
	s := Stripped{Format: r.u8(), Orientation: r.u8()}
	n := r.u32()
	s.File = r.take(int(n))
	if !r.done() || s.Format < FormatJPEG || s.Format > FormatGIF || s.Orientation < 1 || s.Orientation > 8 || n == 0 || n > MaxInput {
		return Stripped{}, ErrWorker
	}
	return s, nil
}

type Variant struct {
	Code   byte
	Width  uint16
	Height uint16
	Image  []byte
}

type Transcoded struct {
	ContentType byte
	OrigWidth   uint16
	OrigHeight  uint16
	PixelDigest [32]byte
	PHash       uint64
	DocScore    uint16
	Variants    []Variant
}

func (t *Transcoded) Variant(code byte) (Variant, bool) {
	for _, v := range t.Variants {
		if v.Code == code {
			return v, true
		}
	}
	return Variant{}, false
}

func (t *Transcoded) Wipe() {
	for _, v := range t.Variants {
		clear(v.Image)
	}
}

func ParseTranscode(response []byte, role byte) (Transcoded, error) {
	r, err := result(response)
	if err != nil {
		return Transcoded{}, err
	}
	t := Transcoded{ContentType: r.u8(), OrigWidth: r.u16(), OrigHeight: r.u16()}
	copy(t.PixelDigest[:], r.take(32))
	if b := r.take(8); b != nil {
		t.PHash = binary.BigEndian.Uint64(b)
	}
	t.DocScore = r.u16()
	count := int(r.u8())
	if r.bad || count < 1 || count > 4 || (t.ContentType != ContentJPEG && t.ContentType != ContentWebP) || t.OrigWidth == 0 ||
		t.OrigHeight == 0 || t.DocScore > 1000 {
		return Transcoded{}, ErrWorker
	}
	if role != RolePublic && (t.PixelDigest != [32]byte{} || t.PHash != 0 || t.DocScore != 0) {
		return Transcoded{}, ErrWorker
	}
	hasDisplay := false
	for i := range count {
		v := Variant{Code: r.u8(), Width: r.u16(), Height: r.u16()}
		v.Image = r.take(int(r.u32()))
		edge, known := variantEdge[v.Code]
		if r.bad || !known || (i > 0 && t.Variants[i-1].Code >= v.Code) || v.Width == 0 || v.Height == 0 ||
			int(max(v.Width, v.Height)) > edge || len(v.Image) == 0 || len(v.Image) > variantCap[v.Code] {
			return Transcoded{}, ErrWorker
		}
		hasDisplay = hasDisplay || v.Code == VariantDisplay
		t.Variants = append(t.Variants, v)
	}
	if !r.done() || !hasDisplay {
		return Transcoded{}, ErrWorker
	}
	return t, nil
}

func (e *Engine) Probe(ctx context.Context, image []byte) (Probe, error) {
	frame, err := Frame(OpProbe, 0, 0, 0, image)
	if err != nil {
		return Probe{}, err
	}
	response, err := e.Run(ctx, frame)
	if err != nil {
		return Probe{}, err
	}
	return ParseProbe(response)
}

func (e *Engine) Strip(ctx context.Context, image []byte) (Stripped, error) {
	frame, err := Frame(OpStrip, 0, 0, 0, image)
	if err != nil {
		return Stripped{}, err
	}
	response, err := e.Run(ctx, frame)
	if err != nil {
		return Stripped{}, err
	}
	return ParseStrip(response)
}

func (e *Engine) Transcode(ctx context.Context, image []byte, role byte) (Transcoded, error) {
	if role != RoleProtected && role != RoleMessage {
		return Transcoded{}, ErrWorker
	}
	frame, err := Frame(OpTranscode, role, 0, 0, image)
	if err != nil {
		return Transcoded{}, err
	}
	defer clear(frame)
	response, err := e.Run(ctx, frame)
	if err != nil {
		return Transcoded{}, err
	}
	return ParseTranscode(response, role)
}
