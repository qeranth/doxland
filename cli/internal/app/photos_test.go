package app

import (
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"math/bits"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

type fakeUpload struct {
	req   api.UploadRequest
	token string
	data  []byte
	got   map[int64]bool
	state string
	fail  string
	later string
	polls int
}

type photoFake struct {
	t        *testing.T
	uploads  map[string]*fakeUpload
	order    []string
	caps     map[string][]byte
	served   map[string][]byte
	failPuts int
	puts     int
	failure  string
	tamper   bool
}

func newPhotoFake(t *testing.T, f *fake) *photoFake {
	p := &photoFake{t: t, uploads: map[string]*fakeUpload{}, caps: map[string][]byte{}, served: map[string][]byte{}}
	f.photos = p
	return p
}

func token(n int) string {
	b := make([]byte, n)
	_, _ = rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

func (p *photoFake) handle(w http.ResponseWriter, r *http.Request, body []byte) bool {
	path := r.URL.Path
	switch {
	case r.Method == http.MethodPost && path == "/api/v1/uploads":
		p.create(w, r, body)
	case strings.HasPrefix(path, "/up/"):
		p.chunk(w, r, strings.TrimPrefix(path, "/up/"), body)
	case strings.HasPrefix(path, "/e/"), strings.HasPrefix(path, "/i/"):
		if r.Header.Get("Authorization") != "" || r.Header.Get("Cookie") != "" {
			p.t.Errorf("%s carried credentials", path[:3])
		}
		data, ok := p.caps[strings.TrimPrefix(path, "/e/")]
		kind := "application/octet-stream"
		if strings.HasPrefix(path, "/i/") {
			data, ok, kind = p.served[strings.TrimPrefix(path, "/i/")], p.served[strings.TrimPrefix(path, "/i/")] != nil, "image/jpeg"
		}
		if !ok {
			writeError(w, 404, "not_found")
			return true
		}
		data = slices.Clone(data)
		if p.tamper {
			data[len(data)/2] ^= 1
		}
		w.Header().Set("Content-Type", kind)
		_, _ = w.Write(data)
	default:
		return false
	}
	return true
}

func (p *photoFake) create(w http.ResponseWriter, r *http.Request, body []byte) {
	if r.Header.Get("Authorization") != "Bearer "+testKey {
		writeError(w, 401, "unauthorized")
		return
	}
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	var req api.UploadRequest
	if err := dec.Decode(&req); err != nil {
		writeError(w, 422, "validation_failed")
		return
	}
	id := fmt.Sprintf("00000000-0000-4000-8000-%012d", len(p.uploads)+1)
	u := &fakeUpload{req: req, token: token(32), data: make([]byte, req.DeclaredBytes), got: map[int64]bool{}, state: "receiving"}
	p.uploads[id] = u
	p.order = append(p.order, id)
	writeJSON(w, 201, map[string]any{"id": id, "token": u.token, "chunk": api.UploadChunk, "expires_at": "2026-11-09T09:00:00Z"})
}

func (u *fakeUpload) answer(w http.ResponseWriter) {
	var ranges [][2]int64
	for start := int64(0); start < int64(len(u.data)); start += api.UploadChunk {
		if !u.got[start] {
			continue
		}
		end := min(start+api.UploadChunk, int64(len(u.data)))
		if n := len(ranges); n > 0 && ranges[n-1][1] == start {
			ranges[n-1][1] = end
		} else {
			ranges = append(ranges, [2]int64{start, end})
		}
	}
	var failure any
	if u.fail != "" {
		failure = u.fail
	}
	writeJSON(w, 200, map[string]any{"received": ranges, "total": len(u.data), "state": u.state, "failure": failure})
}

func (p *photoFake) chunk(w http.ResponseWriter, r *http.Request, id string, body []byte) {
	u, ok := p.uploads[id]
	if !ok || r.Header.Get("Authorization") != "Bearer "+u.token {
		writeError(w, 404, "not_found")
		return
	}
	if r.Method == http.MethodGet {
		if u.state == "processing" {
			if u.polls++; u.polls > 1 {
				u.state, u.fail = map[bool]string{true: "failed", false: "complete"}[u.later != ""], u.later
			}
		}
		u.answer(w)
		return
	}
	var a, b, total int64
	if _, err := fmt.Sscanf(r.Header.Get("Content-Range"), "bytes %d-%d/%d", &a, &b, &total); err != nil || total != int64(len(u.data)) ||
		a%api.UploadChunk != 0 || b-a+1 != int64(len(body)) || len(body) > api.UploadChunk || b >= total ||
		r.Header.Get("Content-Type") != "application/octet-stream" {
		writeError(w, 400, "bad_request")
		return
	}
	if p.puts++; p.failPuts > 0 {
		p.failPuts--
		writeError(w, 503, "service_unavailable")
		return
	}
	copy(u.data[a:], body)
	u.got[a] = true
	for start := int64(0); start < total; start += api.UploadChunk {
		if !u.got[start] {
			u.answer(w)
			return
		}
	}
	u.state = "complete"
	switch u.req.Mode {
	case "e2e":
		env, err := e2e.ValidatePhoto(u.data)
		if err != nil || hex.EncodeToString(env.Header.AttID[:]) != u.req.AttID || dbVariant[env.Header.Variant] != u.req.Variant {
			u.state, u.fail = "failed", "format"
		}
	case "public":
		u.state, u.later = "processing", p.failure
	}
	u.answer(w)
}

func (p *photoFake) bind(req api.CreatePaste) (map[string]any, string, string) {
	if !req.Encrypted {
		var items []map[string]any
		for _, a := range req.Attachments {
			u := p.uploads[a.Upload]
			if u == nil || u.state != "complete" || u.req.Mode != "public" || a.AttID != "" || a.Alt == nil {
				return nil, "attachments", "upload"
			}
			serve := token(16)
			p.served[serve+"/display"] = u.data
			items = append(items, map[string]any{"att": hex.EncodeToString(u.data[:16]), "position": a.Position, "state": "public",
				"hold_reason": nil, "w": 64, "h": 48, "alt": *a.Alt, "serve": serve, "variants": []string{"thumb", "display"}})
		}
		return map[string]any{"world": "public", "items": items}, "", ""
	}
	raw, err := e2e.Dearmor(req.Manifest)
	if err != nil {
		return nil, "manifest", "required"
	}
	manifest, err := e2e.ValidateManifest(raw)
	if err != nil {
		return nil, "manifest", "invalid_envelope"
	}
	content, _ := e2e.Dearmor(req.Content)
	paste, err := e2e.ParsePaste(content)
	if err != nil || paste.ID() != manifest.Header.PasteEnvelopeID {
		return nil, "manifest", "envelope_revision"
	}
	if n, ok := e2e.SlotCount(len(req.Attachments), e2e.PasteBuckets); !ok || n != len(req.Attachments) {
		return nil, "attachments", "slot_count"
	}
	var slots []map[string]any
	seen := map[int]bool{}
	for _, a := range req.Attachments {
		if seen[a.Position] || a.Position >= len(req.Attachments) {
			return nil, "attachments", "positions"
		}
		seen[a.Position] = true
		variants := map[string]any{}
		for _, id := range a.Uploads {
			u := p.uploads[id]
			if u == nil || u.state != "complete" || u.req.Mode != "e2e" || u.req.AttID != a.AttID {
				return nil, "attachments", "upload"
			}
			capability := token(54)
			p.caps[capability] = u.data
			for code, db := range dbVariant {
				if db == u.req.Variant {
					variants[variantNames[code]] = map[string]any{"cap": capability, "len": len(u.data)}
				}
			}
		}
		slots = append(slots, map[string]any{"att": a.AttID, "position": a.Position, "variants": variants})
	}
	return map[string]any{"world": "e2e", "manifest": req.Manifest, "slots": slots}, "", ""
}

func synthetic(t *testing.T, dir, name string, w, h int, seed uint32) string {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	x := seed | 1
	for py := range h {
		for px := range w {
			x ^= x << 13
			x ^= x >> 17
			x ^= x << 5
			img.Set(px, py, color.RGBA{uint8(px * 255 / w), uint8(py * 255 / h), uint8(bits.RotateLeft32(x, 3)), 255})
		}
	}
	var buf bytes.Buffer
	var err error
	if strings.HasSuffix(name, ".png") {
		err = png.Encode(&buf, img)
	} else {
		err = jpeg.Encode(&buf, img, &jpeg.Options{Quality: 100})
	}
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, buf.Bytes(), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestProtectedPhotosAreSealedPaddedAndReadBack(t *testing.T) {
	f := newFake(t)
	p := newPhotoFake(t, f)
	dir := t.TempDir()
	a := synthetic(t, dir, "a.jpg", 640, 480, 1)
	b := synthetic(t, dir, "b.png", 300, 200, 2)
	c := synthetic(t, dir, "c.jpg", 120, 160, 3)
	created := run(t, options{env: ownerEnv(f), stdin: "notes with photos"}, "--json", "paste", "--unlisted",
		"--photo", a, "--photo", b, "--photo", c, "--describe", "kır çiçekleri", "--describe", "")
	expectCode(t, created, 0)
	var out struct {
		Pastes []createdPaste `json:"pastes"`
	}
	if err := json.Unmarshal([]byte(created.stdout), &out); err != nil || len(out.Pastes) != 1 || out.Pastes[0].Photos != 3 {
		t.Fatalf("created %s %v", created.stdout, err)
	}
	_, body := f.last("/api/v1/pastes")
	var sent api.CreatePaste
	if err := json.Unmarshal(body, &sent); err != nil || len(sent.Attachments) != 4 || sent.Manifest == "" || !sent.Encrypted {
		t.Fatalf("create body: %d attachments, manifest %v", len(sent.Attachments), sent.Manifest != "")
	}
	originals := [][]byte{}
	for _, path := range []string{a, b, c} {
		data, _ := os.ReadFile(path)
		originals = append(originals, data[len(data)/2:len(data)/2+64])
	}
	for _, id := range p.order {
		u := p.uploads[id]
		if u.req.Mode != "e2e" || u.req.Purpose != "paste_photo" || u.req.Orientation != 0 || u.state != "complete" {
			t.Fatalf("upload %+v", u.req)
		}
		for _, o := range originals {
			if bytes.Contains(u.data, o) {
				t.Fatal("an upload carries bytes of a photo in clear")
			}
		}
	}
	saved := t.TempDir()
	got := run(t, options{env: ownerEnv(f)}, "--json", "get", out.Pastes[0].URL, "--photos", saved)
	expectCode(t, got, 0)
	var read struct {
		Content string       `json:"content"`
		Photos  []savedPhoto `json:"photos"`
	}
	if err := json.Unmarshal([]byte(got.stdout), &read); err != nil || read.Content != "notes with photos" || len(read.Photos) != 3 {
		t.Fatalf("get %s %v", got.stdout, err)
	}
	if read.Photos[0].Alt != "kır çiçekleri" || read.Photos[1].Alt != "" {
		t.Fatalf("descriptions %+v", read.Photos)
	}
	for i, s := range read.Photos {
		data, err := os.ReadFile(s.File)
		if err != nil {
			t.Fatal(err)
		}
		cfg, _, err := image.DecodeConfig(bytes.NewReader(data))
		if err != nil || cfg.Width == 0 || max(cfg.Width, cfg.Height) > 4096 {
			t.Fatalf("photo %d: %+v %v", i, cfg, err)
		}
		if info, _ := os.Stat(s.File); info.Mode().Perm() != photoFileMode {
			t.Fatalf("photo %d mode %v", i, info.Mode())
		}
	}
	again := run(t, options{env: ownerEnv(f)}, "get", out.Pastes[0].URL, "--photos", saved)
	if again.code == 0 || !strings.Contains(again.stderr, "exists") {
		t.Fatalf("an existing file was overwritten: %d %s", again.code, again.stderr)
	}
	p.tamper = true
	tampered := run(t, options{env: ownerEnv(f)}, "get", out.Pastes[0].URL, "--photos", t.TempDir())
	if tampered.code == 0 {
		t.Fatal("a changed photo was saved")
	}
}

func TestPublicPhotosUploadTheStrippedOriginalAndResume(t *testing.T) {
	f := newFake(t)
	p := newPhotoFake(t, f)
	dir := t.TempDir()
	big := synthetic(t, dir, "big.jpg", 1400, 1100, 9)
	if info, _ := os.Stat(big); info.Size() <= api.UploadChunk {
		t.Fatalf("the synthetic photo has only %d bytes", info.Size())
	}
	p.failPuts = 8
	created := run(t, options{env: ownerEnv(f), stdin: "public notes"}, "--json", "paste", "--public", "--photo", big, "--describe", "noise")
	expectCode(t, created, 0)
	if len(p.order) != 1 || p.puts < 10 {
		t.Fatalf("%d uploads, %d chunk requests", len(p.order), p.puts)
	}
	u := p.uploads[p.order[0]]
	if u.req.Mode != "public" || u.req.Orientation != 1 || u.req.AttID != "" || u.req.Variant != 0 || u.state != "complete" {
		t.Fatalf("public upload %+v %s", u.req, u.state)
	}
	if !bytes.HasPrefix(u.data, []byte{0xff, 0xd8}) {
		t.Fatal("the upload is not the JPEG")
	}
	_, body := f.last("/api/v1/pastes")
	var sent api.CreatePaste
	if err := json.Unmarshal(body, &sent); err != nil || sent.Manifest != "" || len(sent.Attachments) != 1 || *sent.Attachments[0].Alt != "noise" {
		t.Fatalf("create body %s", body)
	}
	var out struct {
		Pastes []createdPaste `json:"pastes"`
	}
	_ = json.Unmarshal([]byte(created.stdout), &out)
	saved := t.TempDir()
	got := run(t, options{env: ownerEnv(f)}, "get", out.Pastes[0].ID, "--photos", saved)
	expectCode(t, got, 0)
	if data, err := os.ReadFile(filepath.Join(saved, "01-display.jpg")); err != nil || !bytes.Equal(data, u.data) {
		t.Fatalf("saved public photo: %v", err)
	}
	p.failure = "pixels"
	refused := run(t, options{env: ownerEnv(f), stdin: "x"}, "paste", "--public", "--photo", big)
	if refused.code == 0 || !strings.Contains(refused.stderr, "more pixels") {
		t.Fatalf("a refused photo: %d %s", refused.code, refused.stderr)
	}
}

func TestPhotoFlagRules(t *testing.T) {
	f := newFake(t)
	newPhotoFake(t, f)
	dir := t.TempDir()
	a := synthetic(t, dir, "a.jpg", 64, 48, 4)
	text := filepath.Join(dir, "notes.txt")
	_ = os.WriteFile(text, []byte("hello"), 0o600)
	many := []string{"paste", "--public"}
	for range 33 {
		many = append(many, "--photo", a)
	}
	for name, c := range map[string]struct {
		env  map[string]string
		args []string
		want string
	}{
		"no key":          {map[string]string{"DOXLAND_URL": f.server.URL}, []string{"paste", "--photo", a}, "API key"},
		"two sources":     {ownerEnv(f), []string{"paste", "--photo", a, text, text}, "one paste"},
		"describe alone":  {ownerEnv(f), []string{"paste", "--describe", "x", text}, "--describe"},
		"too many":        {ownerEnv(f), many, "at most 32"},
		"long describe":   {ownerEnv(f), []string{"paste", "--photo", a, "--describe", strings.Repeat("x", 281), text}, "280"},
		"not an image":    {ownerEnv(f), []string{"paste", "--photo", text, text}, "is not a JPEG"},
		"missing file":    {ownerEnv(f), []string{"paste", "--photo", filepath.Join(dir, "none.jpg"), text}, "none.jpg"},
		"photos not dir":  {ownerEnv(f), []string{"get", "Ab3dE5gH9j01", "--photos", text}, "not a directory"},
		"photos and info": {ownerEnv(f), []string{"get", "Ab3dE5gH9j01", "--photos", dir, "--info"}, "--info"},
	} {
		r := run(t, options{env: c.env}, c.args...)
		if r.code == 0 || !strings.Contains(r.stderr, c.want) {
			t.Errorf("%s: exit %d, %s", name, r.code, r.stderr)
		}
	}
	if n := len(f.photos.order); n != 0 {
		t.Fatalf("%d uploads were created by refused commands", n)
	}
}
