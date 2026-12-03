package app

import (
	"context"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/media"
)

const (
	maxPhotos      = api.MaxPhotoSlots
	maxPhotoBytes  = media.MaxInput
	photoFileMode  = 0o600
	photoNameWidth = 2
)

var (
	dbVariant    = map[byte]int{e2e.VariantThumb: 1, e2e.VariantMedium: 2, e2e.VariantDisplay: 3, e2e.VariantFull: 4}
	variantNames = map[byte]string{e2e.VariantThumb: "thumb", e2e.VariantMedium: "medium", e2e.VariantDisplay: "display", e2e.VariantFull: "full"}
	extensions   = map[byte]string{e2e.ContentJPEG: ".jpg", e2e.ContentWebP: ".webp"}
	bestFirst    = []byte{e2e.VariantFull, e2e.VariantDisplay, e2e.VariantMedium, e2e.VariantThumb}
	refusals     = map[string]string{
		"format":    "is not a JPEG, PNG, WebP or GIF image",
		"too_large": "is larger than 20 MiB",
		"pixels":    "has more than 50 megapixels, a side longer than 16384 pixels or too many frames",
		"decode":    "could not be decoded",
		"trailing":  "has data after the end of the image",
		"output":    "could not be re-encoded within the size limits",
		"memory":    "needs more memory than the media module allows",
		"options":   "could not be prepared",
	}
	errPhotoSource = &usageError{msg: "photos belong to one paste: give one file or stdin with --photo"}
	errDescribe    = &usageError{msg: "--describe gives one description per photo, so there cannot be more of them than --photo"}
	errPhotoCount  = &usageError{msg: "a paste holds at most 32 photos"}
	errNoPhotos    = errors.New("this paste has no photos")
)

type listFlag []string

func (l *listFlag) String() string { return strings.Join(*l, ",") }

func (l *listFlag) Set(v string) error {
	*l = append(*l, v)
	return nil
}

type photoInput struct {
	path string
	alt  string
}

func photoInputs(paths, descriptions []string) ([]photoInput, error) {
	switch {
	case len(paths) > maxPhotos:
		return nil, errPhotoCount
	case len(descriptions) > len(paths):
		return nil, errDescribe
	}
	out := make([]photoInput, len(paths))
	for i, path := range paths {
		out[i].path = path
		if i < len(descriptions) {
			alt, err := e2e.NormalizeAlt(descriptions[i])
			if err != nil {
				return nil, &usageError{msg: fmt.Sprintf("--describe %d: a description has at most 280 characters and no control or direction characters", i+1)}
			}
			out[i].alt = alt
		}
	}
	return out, nil
}

func readPhoto(path string) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, fileError("open", path, err)
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, fileError("stat", path, err)
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("%s is not a regular file", singleLine(path))
	}
	if info.Size() > maxPhotoBytes {
		return nil, fmt.Errorf("%s %s", singleLine(path), refusals["too_large"])
	}
	data, err := io.ReadAll(io.LimitReader(f, maxPhotoBytes+1))
	switch {
	case err != nil:
		return nil, fileError("read", path, err)
	case len(data) > maxPhotoBytes:
		clear(data)
		return nil, fmt.Errorf("%s %s", singleLine(path), refusals["too_large"])
	case len(data) == 0:
		return nil, fmt.Errorf("%s is empty", singleLine(path))
	}
	return data, nil
}

func photoError(path string, err error) error {
	var refusal *media.Refusal
	if errors.As(err, &refusal) {
		if text, ok := refusals[refusal.Code]; ok {
			return fmt.Errorf("%s %s", singleLine(path), text)
		}
	}
	return fmt.Errorf("%s: %w", singleLine(path), err)
}

type sealedPhoto struct {
	attID     [e2e.AttIDLen]byte
	envelopes map[byte][]byte
}

func (s sealedPhoto) variants() []byte {
	out := make([]byte, 0, len(s.envelopes))
	for v := range s.envelopes {
		out = append(out, v)
	}
	slices.Sort(out)
	return out
}

func sealOne(ctx context.Context, engine *media.Engine, root *e2e.PhotoRoot, in photoInput) (e2e.PhotoEntry, sealedPhoto, error) {
	data, err := readPhoto(in.path)
	if err != nil {
		return e2e.PhotoEntry{}, sealedPhoto{}, err
	}
	tr, err := engine.Transcode(ctx, data, media.RoleProtected)
	clear(data)
	if err != nil {
		return e2e.PhotoEntry{}, sealedPhoto{}, photoError(in.path, err)
	}
	defer tr.Wipe()
	att, err := e2e.RandomAttID()
	if err != nil {
		return e2e.PhotoEntry{}, sealedPhoto{}, err
	}
	entry := e2e.PhotoEntry{AttID: att, ContentType: tr.ContentType, OrigWidth: tr.OrigWidth, OrigHeight: tr.OrigHeight, Alt: in.alt}
	sealed := sealedPhoto{attID: att, envelopes: map[byte][]byte{}}
	for _, v := range tr.Variants {
		random, err := e2e.NewPhotoRandom()
		if err != nil {
			return e2e.PhotoEntry{}, sealedPhoto{}, err
		}
		envelope, id, err := root.SealPhoto(att, v.Code, v.Image, random)
		if err != nil {
			return e2e.PhotoEntry{}, sealedPhoto{}, photoError(in.path, err)
		}
		parsed, err := e2e.ValidatePhoto(envelope)
		if err != nil {
			return e2e.PhotoEntry{}, sealedPhoto{}, err
		}
		if _, opened, err := root.OpenPhoto(envelope, id); err != nil || !slices.Equal(opened, v.Image) {
			return e2e.PhotoEntry{}, sealedPhoto{}, e2e.ErrDecrypt
		}
		entry.Variants = append(entry.Variants, e2e.VariantEntry{Variant: v.Code, Width: v.Width, Height: v.Height,
			BodyLen: parsed.Header.BodyLen, EnvelopeID: id})
		sealed.envelopes[v.Code] = envelope
	}
	slices.SortFunc(entry.Variants, func(a, b e2e.VariantEntry) int { return int(a.Variant) - int(b.Variant) })
	return entry, sealed, nil
}

func (r *runtime) progress(format string, args ...any) {
	if !r.opts.json && r.sys.StderrIsTTY {
		r.stderr("\r\033[K"+format, args...)
	}
}

func (r *runtime) endProgress() {
	if !r.opts.json && r.sys.StderrIsTTY {
		r.stderr("\r\033[K")
	}
}

func (r *runtime) sendUpload(ctx context.Context, client *api.Client, req api.UploadRequest, data []byte) (string, error) {
	upload, err := client.CreateUpload(ctx, req)
	if err != nil {
		return "", err
	}
	if _, err := client.SendUpload(ctx, upload, data); err != nil {
		return "", err
	}
	if _, err := client.WaitUpload(ctx, upload, int64(len(data)), 0); err != nil {
		return "", err
	}
	return upload.ID, nil
}

func (r *runtime) protectedPhotos(ctx context.Context, client *api.Client, inputs []photoInput) ([]api.Attachment, *e2e.PhotoSet, error) {
	engine, err := media.New(ctx)
	if err != nil {
		return nil, nil, err
	}
	defer func() { _ = engine.Close(context.Background()) }()
	root, err := e2e.RandomPhotoRoot()
	if err != nil {
		return nil, nil, err
	}
	defer root.Wipe()
	set := &e2e.PhotoSet{Root: root.Bytes()}
	slots := make([]sealedPhoto, 0, len(inputs))
	for i, in := range inputs {
		r.progress("photos: preparing %d of %d", i+1, len(inputs))
		entry, sealed, err := sealOne(ctx, engine, root, in)
		if err != nil {
			r.endProgress()
			set.Wipe()
			return nil, nil, err
		}
		set.Photos = append(set.Photos, entry)
		slots = append(slots, sealed)
	}
	count, ok := e2e.SlotCount(len(inputs), e2e.PasteBuckets)
	if !ok {
		set.Wipe()
		return nil, nil, errPhotoCount
	}
	for k := len(inputs); k < count; k++ {
		att, envelopes, err := e2e.RandomPaddingSlot(set.Photos[k%len(inputs)].Variants)
		if err != nil {
			set.Wipe()
			return nil, nil, err
		}
		slots = append(slots, sealedPhoto{attID: att, envelopes: envelopes})
	}
	positions, err := e2e.Permutation(count)
	if err != nil {
		set.Wipe()
		return nil, nil, err
	}
	byPosition := make([]int, count)
	for slot, position := range positions {
		byPosition[position] = slot
	}
	attachments := make([]api.Attachment, 0, count)
	for position, slot := range byPosition {
		r.progress("photos: uploading %d of %d", position+1, count)
		s := slots[slot]
		item := api.Attachment{AttID: hex.EncodeToString(s.attID[:]), Position: position}
		for _, v := range s.variants() {
			id, err := r.sendUpload(ctx, client, api.UploadRequest{Purpose: "paste_photo", Mode: "e2e", DeclaredBytes: len(s.envelopes[v]),
				AttID: item.AttID, Variant: dbVariant[v]}, s.envelopes[v])
			if err != nil {
				r.endProgress()
				set.Wipe()
				return nil, nil, fmt.Errorf("photo upload: %w", err)
			}
			item.Uploads = append(item.Uploads, id)
		}
		attachments = append(attachments, item)
	}
	r.endProgress()
	return attachments, set, nil
}

func (r *runtime) publicPhotos(ctx context.Context, client *api.Client, inputs []photoInput) ([]api.Attachment, error) {
	engine, err := media.New(ctx)
	if err != nil {
		return nil, err
	}
	defer func() { _ = engine.Close(context.Background()) }()
	attachments := make([]api.Attachment, 0, len(inputs))
	for i, in := range inputs {
		r.progress("photos: uploading %d of %d", i+1, len(inputs))
		data, err := readPhoto(in.path)
		if err != nil {
			r.endProgress()
			return nil, err
		}
		stripped, err := engine.Strip(ctx, data)
		clear(data)
		if err != nil {
			r.endProgress()
			return nil, photoError(in.path, err)
		}
		id, err := r.sendUpload(ctx, client, api.UploadRequest{Purpose: "paste_photo", Mode: "public", DeclaredBytes: len(stripped.File),
			Orientation: int(stripped.Orientation)}, stripped.File)
		clear(stripped.File)
		if err != nil {
			r.endProgress()
			return nil, photoError(in.path, err)
		}
		alt := in.alt
		attachments = append(attachments, api.Attachment{Position: i, Upload: id, Alt: &alt})
	}
	r.endProgress()
	return attachments, nil
}

type savedPhoto struct {
	Position int    `json:"position"`
	Variant  string `json:"variant"`
	File     string `json:"file"`
	Alt      string `json:"alt,omitempty"`
}

func photoDir(dir string) error {
	info, err := os.Stat(dir)
	if err != nil {
		return fileError("open", dir, err)
	}
	if !info.IsDir() {
		return &usageError{msg: fmt.Sprintf("--photos %s is not a directory", singleLine(dir))}
	}
	return nil
}

func writePhoto(dir string, index int, variant string, ext string, data []byte) (string, error) {
	name := filepath.Join(dir, fmt.Sprintf("%0*d-%s%s", photoNameWidth, index+1, variant, ext))
	f, err := os.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, photoFileMode)
	if err != nil {
		return "", fileError("create", name, err)
	}
	if _, err := f.Write(data); err != nil {
		_ = f.Close()
		_ = os.Remove(name)
		return "", fileError("write", name, err)
	}
	if err := f.Sync(); err != nil {
		_ = f.Close()
		_ = os.Remove(name)
		return "", fileError("sync", name, err)
	}
	if err := f.Close(); err != nil {
		_ = os.Remove(name)
		return "", fileError("close", name, err)
	}
	return name, nil
}

func slotFor(photos *api.Photos, att [e2e.AttIDLen]byte) (api.PhotoSlot, bool) {
	want := hex.EncodeToString(att[:])
	for _, s := range photos.Slots {
		if s.Att == want {
			return s, true
		}
	}
	return api.PhotoSlot{}, false
}

func (r *runtime) saveProtected(ctx context.Context, client *api.Client, photos *api.Photos, key *e2e.PasteKey, envelopeID e2e.ID, dir string) ([]savedPhoto, error) {
	if photos.Manifest == nil {
		return nil, errNoPhotos
	}
	raw, err := e2e.Dearmor(*photos.Manifest)
	if err != nil {
		return nil, err
	}
	set, err := key.OpenManifest(raw, envelopeID)
	if err != nil {
		return nil, err
	}
	defer set.Wipe()
	root, err := e2e.NewPhotoRoot(set.Root)
	if err != nil {
		return nil, err
	}
	defer root.Wipe()
	var saved []savedPhoto
	for index, entry := range set.Photos {
		slot, ok := slotFor(photos, entry.AttID)
		if !ok {
			return saved, fmt.Errorf("photo %d is missing on the server", index+1)
		}
		image, variant, err := r.fetchBest(ctx, client, root, entry, slot)
		if err != nil {
			return saved, fmt.Errorf("photo %d: %w", index+1, err)
		}
		name, err := writePhoto(dir, index, variantNames[variant], extensions[entry.ContentType], image)
		clear(image)
		if err != nil {
			return saved, err
		}
		saved = append(saved, savedPhoto{Position: index, Variant: variantNames[variant], File: name, Alt: singleLine(entry.Alt)})
	}
	return saved, nil
}

func (r *runtime) fetchBest(ctx context.Context, client *api.Client, root *e2e.PhotoRoot, entry e2e.PhotoEntry, slot api.PhotoSlot) ([]byte, byte, error) {
	for _, v := range bestFirst {
		listed, inManifest := entry.Variant(v)
		served, onServer := slot.Variants[variantNames[v]]
		if !inManifest || !onServer {
			continue
		}
		raw, err := client.FetchEnvelope(ctx, served.Cap, served.Len)
		if err != nil {
			return nil, 0, err
		}
		_, image, err := root.OpenPhoto(raw, listed.EnvelopeID)
		if err != nil {
			return nil, 0, err
		}
		return image, v, nil
	}
	return nil, 0, errNoPhotos
}

func (r *runtime) savePublic(ctx context.Context, client *api.Client, photos *api.Photos, dir string) ([]savedPhoto, error) {
	items := slices.Clone(photos.Items)
	slices.SortFunc(items, func(a, b api.PublicPhoto) int { return a.Position - b.Position })
	var saved []savedPhoto
	for index, it := range items {
		if it.Serve == nil || it.State != "public" {
			continue
		}
		for _, v := range bestFirst {
			name := variantNames[v]
			if !slices.Contains(it.Variants, name) {
				continue
			}
			data, kind, err := client.FetchPublicPhoto(ctx, *it.Serve, name)
			if err != nil {
				return saved, fmt.Errorf("photo %d: %w", index+1, err)
			}
			ext := extensions[e2e.ContentJPEG]
			if kind == "image/webp" {
				ext = extensions[e2e.ContentWebP]
			}
			file, err := writePhoto(dir, index, name, ext, data)
			if err != nil {
				return saved, err
			}
			saved = append(saved, savedPhoto{Position: index, Variant: name, File: file, Alt: singleLine(it.Alt)})
			break
		}
	}
	if len(saved) == 0 {
		return nil, errNoPhotos
	}
	return saved, nil
}
