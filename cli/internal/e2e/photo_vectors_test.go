package e2e

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"strconv"
	"testing"
)

type imageSpec struct {
	Bytes     int    `json:"bytes"`
	RepeatHex string `json:"repeat_hex"`
	SHA256Hex string `json:"sha256_hex"`
}

type photoVariantCase struct {
	Variant        int       `json:"variant"`
	Width          int       `json:"width"`
	Height         int       `json:"height"`
	BodyLen        int       `json:"body_len"`
	AttSaltHex     string    `json:"att_salt_hex"`
	NoncePrefixHex string    `json:"nonce_prefix_hex"`
	HeaderHex      string    `json:"header_hex"`
	DigestHex      string    `json:"header_digest_hex"`
	KPhotoHex      string    `json:"k_photo_hex"`
	KCommitHex     string    `json:"k_photo_commit_hex"`
	CommitmentHex  string    `json:"commitment_hex"`
	EnvelopeIDHex  string    `json:"envelope_id_hex"`
	EnvelopeLen    int       `json:"envelope_len"`
	EnvelopeSHA    string    `json:"envelope_sha256_hex"`
	FirstAADHex    string    `json:"first_chunk_aad_hex"`
	FirstNonceHex  string    `json:"first_chunk_nonce_hex"`
	LastNonceHex   string    `json:"last_chunk_nonce_hex"`
	ChunkCount     int       `json:"chunk_count"`
	Image          imageSpec `json:"image"`
}

type photoCase struct {
	Label       string             `json:"label"`
	AttIDHex    string             `json:"att_id_hex"`
	ContentType int                `json:"content_type"`
	OrigWidth   int                `json:"orig_width"`
	OrigHeight  int                `json:"orig_height"`
	Alt         string             `json:"alt"`
	Variants    []photoVariantCase `json:"variants"`
}

type manifestCase struct {
	HeaderHex    string `json:"header_hex"`
	DigestHex    string `json:"header_digest_hex"`
	KManifest    string `json:"k_manifest_hex"`
	KCommit      string `json:"k_manifest_commit_hex"`
	Commitment   string `json:"commitment_hex"`
	SaltHex      string `json:"manifest_salt_hex"`
	NonceHex     string `json:"nonce_hex"`
	AADHex       string `json:"aad_hex"`
	PhotoSetHex  string `json:"photo_set_hex"`
	Armored      string `json:"armored"`
	RecordSHA256 string `json:"record_sha256_hex"`
	ContextHex   string `json:"context_hex"`
}

type envelopeRef struct {
	Armored string `json:"armored"`
	IDHex   string `json:"id_hex"`
}

type photoSetCase struct {
	Name          string        `json:"name"`
	Paste         string        `json:"paste"`
	PasteIDHex    string        `json:"paste_envelope_id_hex"`
	RootHex       string        `json:"root_hex"`
	MaxCount      int           `json:"max_count"`
	Photos        []photoCase   `json:"photos"`
	Envelopes     []envelopeRef `json:"envelopes"`
	Manifest      manifestCase  `json:"manifest"`
	Added         photoCase     `json:"added"`
	AddedEnvs     []envelopeRef `json:"added_envelopes"`
	KeptAttIDHex  string        `json:"kept_att_id_hex"`
	DroppedAttHex string        `json:"dropped_att_id_hex"`
}

type paddingCase struct {
	Slots     int   `json:"slots"`
	Photos    int   `json:"photos"`
	Positions []int `json:"positions"`
	Padding   []struct {
		Variant        json.Number `json:"variant"`
		BodyLen        json.Number `json:"body_len"`
		AttIDHex       string      `json:"att_id_hex"`
		AttSaltHex     string      `json:"att_salt_hex"`
		NoncePrefixHex string      `json:"nonce_prefix_hex"`
		Fill           struct {
			Case  string      `json:"case"`
			Field string      `json:"field"`
			Bytes json.Number `json:"bytes"`
		} `json:"fill_synth"`
		EnvelopeIDHex string      `json:"envelope_id_hex"`
		EnvelopeLen   json.Number `json:"envelope_len"`
	} `json:"padding_slot"`
}

type photoNegative struct {
	Name      string `json:"name"`
	Operation string `json:"operation"`
	Armored   string `json:"armored"`
	Expect    struct {
		Error  string `json:"error"`
		Public string `json:"public"`
	} `json:"expect"`
	RootHex         string `json:"root_hex"`
	ExpectedIDHex   string `json:"expected_id_hex"`
	BodyHex         string `json:"body_hex"`
	Fragment        string `json:"fragment"`
	PasteEnvelopeID string `json:"paste_envelope_id_hex"`
	Alt             string `json:"alt"`
	Base            string `json:"base"`
	Token           string `json:"token"`
}

type photoVectors struct {
	Photos struct {
		Positive       []photoSetCase  `json:"positive"`
		SecondRevision photoSetCase    `json:"second_revision"`
		Message        json.RawMessage `json:"message"`
		Padding        paddingCase     `json:"padding"`
		Review         struct {
			DisplayArmored string `json:"display_armored"`
			Token          string `json:"token"`
			TargetHex      string `json:"target_hex"`
			ImageSHA256    string `json:"expected_image_sha256_hex"`
		} `json:"review"`
		Large struct {
			AttIDHex       string    `json:"att_id_hex"`
			AttSaltHex     string    `json:"att_salt_hex"`
			NoncePrefixHex string    `json:"nonce_prefix_hex"`
			RootHex        string    `json:"root_hex"`
			Variant        int       `json:"variant"`
			BodyLen        int       `json:"body_len"`
			Image          imageSpec `json:"image"`
		} `json:"large"`
		Negative []photoNegative `json:"negative"`
	} `json:"photos"`
}

type messageCase struct {
	RootHex     string        `json:"root_hex"`
	MaxCount    int           `json:"max_count"`
	PhotoSetHex string        `json:"photo_set_hex"`
	Photo       photoCase     `json:"photo"`
	Envelopes   []envelopeRef `json:"envelopes"`
}

func imageOf(t testing.TB, spec imageSpec) []byte {
	t.Helper()
	block := unhex(t, spec.RepeatHex)
	out := make([]byte, 0, spec.Bytes)
	for len(out) < spec.Bytes {
		out = append(out, block[:min(len(block), spec.Bytes-len(out))]...)
	}
	return out
}

func synthBytes(name, fieldName string, n int) []byte {
	out := make([]byte, 0, n+32)
	for counter := uint32(0); len(out) < n; counter++ {
		h := sha256.New()
		h.Write([]byte("doxland-e2e-v2 vectors\x00" + name + "\x00" + fieldName + "\x00"))
		h.Write(binary.BigEndian.AppendUint32(nil, counter))
		out = h.Sum(out)
	}
	return out[:n]
}

func rootOf(t testing.TB, text string) *PhotoRoot {
	t.Helper()
	var b [PhotoRootLen]byte
	array(t, text, b[:])
	root, err := NewPhotoRoot(b)
	if err != nil {
		t.Fatal(err)
	}
	return root
}

func sealCase(t *testing.T, root *PhotoRoot, p photoCase) (PhotoEntry, map[string][]byte) {
	t.Helper()
	entry := PhotoEntry{ContentType: byte(p.ContentType), OrigWidth: uint16(p.OrigWidth), OrigHeight: uint16(p.OrigHeight), Alt: p.Alt}
	array(t, p.AttIDHex, entry.AttID[:])
	out := map[string][]byte{}
	for _, v := range p.Variants {
		var random PhotoRandom
		array(t, v.AttSaltHex, random.AttSalt[:])
		array(t, v.NoncePrefixHex, random.NoncePrefix[:])
		image := imageOf(t, v.Image)
		envelope, id, err := root.SealPhoto(entry.AttID, byte(v.Variant), image, random)
		if err != nil {
			t.Fatalf("%s/%d: %v", p.Label, v.Variant, err)
		}
		if hex.EncodeToString(id[:]) != v.EnvelopeIDHex || len(envelope) != v.EnvelopeLen ||
			hex.EncodeToString(envelope[:PhotoHeaderLen]) != v.HeaderHex {
			t.Fatalf("%s/%d: envelope differs", p.Label, v.Variant)
		}
		digest := taggedHash(labelPhotoHeader, envelope[:PhotoHeaderLen])
		key, commit, err := root.photoKeys(envelope[:PhotoHeaderLen], random.AttSalt)
		if err != nil || hexOf(digest[:]) != v.DigestHex || hexOf(key) != v.KPhotoHex || hexOf(commit) != v.KCommitHex ||
			hexOf(envelope[PhotoHeaderLen+FieldHeadLen:PhotoHeaderLen+FieldHeadLen+CommitLen]) != v.CommitmentHex ||
			hexOf(photoAAD(envelope[:PhotoHeaderLen], 0)) != v.FirstAADHex || ChunkCount(v.BodyLen) != v.ChunkCount {
			t.Fatalf("%s/%d: intermediate values differ", p.Label, v.Variant)
		}
		first := chunkNonce(random.NoncePrefix, 0, v.ChunkCount == 1)
		last := chunkNonce(random.NoncePrefix, uint32(v.ChunkCount-1), true)
		if hexOf(first[:]) != v.FirstNonceHex || hexOf(last[:]) != v.LastNonceHex {
			t.Fatalf("%s/%d: chunk nonces differ", p.Label, v.Variant)
		}
		_, opened, err := root.OpenPhoto(envelope, id)
		if err != nil || !bytes.Equal(opened, image) {
			t.Fatalf("%s/%d: open: %v", p.Label, v.Variant, err)
		}
		entry.Variants = append(entry.Variants, VariantEntry{Variant: byte(v.Variant), Width: uint16(v.Width), Height: uint16(v.Height),
			BodyLen: uint32(v.BodyLen), EnvelopeID: id})
		out[v.EnvelopeIDHex] = envelope
	}
	return entry, out
}

func checkManifest(t *testing.T, key *PasteKey, pasteID ID, set *PhotoSet, m manifestCase) {
	t.Helper()
	encoded, err := set.Encode(PhotoMaxCount)
	if err != nil || hexOf(encoded) != m.PhotoSetHex {
		t.Fatalf("photo set differs: %v", err)
	}
	var random ManifestRandom
	array(t, m.SaltHex, random.ManifestSalt[:])
	array(t, m.NonceHex, random.Nonce[:])
	sealed, err := key.SealManifest(pasteID, set, random)
	if err != nil || Armor(sealed) != m.Armored || hexOf(sealed[:ManifestHeaderLen]) != m.HeaderHex {
		t.Fatalf("manifest differs: %v", err)
	}
	mk, mc, err := key.manifestKeys(sealed[:ManifestHeaderLen])
	context := key.Context()
	if err != nil || hexOf(mk) != m.KManifest || hexOf(mc) != m.KCommit || hexOf(context[:]) != m.ContextHex[:2*ContextLen] ||
		hexOf(recordAAD(labelManifest, sealed[:ManifestHeaderLen])) != m.AADHex {
		t.Fatalf("manifest keys differ: %v", err)
	}
	opened, err := key.OpenManifest(sealed, pasteID)
	if err != nil {
		t.Fatal(err)
	}
	again, _ := opened.Encode(PhotoMaxCount)
	if !bytes.Equal(again, encoded) {
		t.Fatal("manifest does not round trip")
	}
	other := pasteID
	other[0] ^= 1
	if _, err := key.OpenManifest(sealed, other); Code(err) != "decrypt" {
		t.Fatalf("a manifest opened for another revision: %v", err)
	}
}

func pasteID(t testing.TB, s *suite, name string) ID {
	t.Helper()
	env, err := ParsePaste(s.envelopes[name])
	if err != nil {
		t.Fatal(err)
	}
	return env.ID()
}

func TestPhotoVectorsReseal(t *testing.T) {
	s := load(t)
	var v photoVectors
	readVectors(t, "e2e-v2.json", &v)
	if len(v.Photos.Positive) < 2 {
		t.Fatal("no positive photo vectors")
	}
	envelopes := map[string][]byte{}
	for _, c := range v.Photos.Positive {
		t.Run(c.Name, func(t *testing.T) {
			root := rootOf(t, c.RootHex)
			id := pasteID(t, s, c.Paste)
			if hexOf(id[:]) != c.PasteIDHex {
				t.Fatal("paste envelope id differs")
			}
			set := &PhotoSet{Root: root.Bytes()}
			for _, p := range c.Photos {
				entry, envs := sealCase(t, root, p)
				set.Photos = append(set.Photos, entry)
				for k, e := range envs {
					envelopes[k] = e
				}
			}
			for _, e := range c.Envelopes {
				if Armor(envelopes[e.IDHex]) != e.Armored {
					t.Fatalf("armored envelope %s differs", e.IDHex)
				}
			}
			checkManifest(t, s.keys[c.Paste], id, set, c.Manifest)
		})
	}
	t.Run("second_revision", func(t *testing.T) {
		c := v.Photos.SecondRevision
		first := v.Photos.Positive[0]
		root := rootOf(t, first.RootHex)
		added, envs := sealCase(t, root, c.Added)
		for _, e := range c.AddedEnvs {
			if Armor(envs[e.IDHex]) != e.Armored {
				t.Fatal("added envelope differs")
			}
		}
		kept, _ := sealCase(t, root, first.Photos[0])
		if hexOf(kept.AttID[:]) != c.KeptAttIDHex || first.Photos[1].AttIDHex != c.DroppedAttHex {
			t.Fatal("kept or dropped photo differs")
		}
		set := &PhotoSet{Root: root.Bytes(), Photos: []PhotoEntry{added, kept}}
		id := pasteID(t, s, c.Paste)
		if hexOf(id[:]) != c.PasteIDHex {
			t.Fatal("revision id differs")
		}
		checkManifest(t, s.keys[c.Paste], id, set, c.Manifest)
	})
	t.Run("message", func(t *testing.T) {
		var m messageCase
		if err := json.Unmarshal(v.Photos.Message, &m); err != nil {
			t.Fatal(err)
		}
		root := rootOf(t, m.RootHex)
		photo := m.Photo
		entry, envs := sealCase(t, root, photo)
		set := &PhotoSet{Root: root.Bytes(), Photos: []PhotoEntry{entry}}
		encoded, err := set.Encode(MessagePhotoMax)
		if err != nil || hexOf(encoded) != m.PhotoSetHex {
			t.Fatalf("message photo set differs: %v", err)
		}
		for _, e := range m.Envelopes {
			if Armor(envs[e.IDHex]) != e.Armored {
				t.Fatal("message envelope differs")
			}
		}
		if _, err := DecodePhotoSet(encoded, MessagePhotoMax); err != nil {
			t.Fatal(err)
		}
	})
	t.Run("padding", func(t *testing.T) {
		c := v.Photos.Padding
		if n, ok := SlotCount(c.Photos, PasteBuckets); !ok || n != c.Slots {
			t.Fatalf("slots for %d photos: %d", c.Photos, n)
		}
		for _, p := range c.Padding {
			variant, _ := strconv.Atoi(string(p.Variant))
			bodyLen, _ := strconv.Atoi(string(p.BodyLen))
			fillLen, _ := strconv.Atoi(string(p.Fill.Bytes))
			envLen, _ := strconv.Atoi(string(p.EnvelopeLen))
			h := PhotoHeader{Variant: byte(variant), BodyLen: uint32(bodyLen)}
			array(t, p.AttIDHex, h.AttID[:])
			array(t, p.AttSaltHex, h.AttSalt[:])
			array(t, p.NoncePrefixHex, h.NoncePrefix[:])
			if PaddingFillLen(h.BodyLen) != fillLen {
				t.Fatalf("fill length %d", fillLen)
			}
			env, err := PaddingVariant(h, synthBytes(p.Fill.Case, p.Fill.Field, fillLen))
			if err != nil || len(env) != envLen {
				t.Fatalf("padding variant: %v", err)
			}
			id := PhotoEnvelopeID(env)
			if hexOf(id[:]) != p.EnvelopeIDHex {
				t.Fatal("padding envelope differs")
			}
			if _, err := ValidatePhoto(env); err != nil {
				t.Fatal(err)
			}
			if _, _, err := rootOf(t, v.Photos.Positive[0].RootHex).OpenPhoto(env, id); Code(err) != "decrypt" {
				t.Fatalf("a padding slot opened: %v", err)
			}
		}
	})
	t.Run("review", func(t *testing.T) {
		r := v.Photos.Review
		display, err := Dearmor(r.DisplayArmored)
		if err != nil {
			t.Fatal(err)
		}
		root := rootOf(t, v.Photos.Positive[0].RootHex)
		var target PhotoID
		array(t, r.TargetHex, target[:])
		token, err := root.PhotoReviewToken(display, target)
		if err != nil || token.Encode() != r.Token {
			t.Fatalf("photo token differs: %v", err)
		}
		parsed, err := ParseReviewToken(r.Token)
		if err != nil {
			t.Fatal(err)
		}
		image, err := ReviewPhoto(parsed, display)
		sum := sha256.Sum256(image)
		if err != nil || hexOf(sum[:]) != r.ImageSHA256 {
			t.Fatalf("review open: %v", err)
		}
		if _, err := ReviewComment(parsed, display); Code(err) != "link" {
			t.Fatalf("a photo token opened a comment: %v", err)
		}
	})
}

func TestLargePhotoVector(t *testing.T) {
	if testing.Short() {
		t.Skip("12 MiB envelope")
	}
	var v photoVectors
	readVectors(t, "e2e-v2.json", &v)
	var large struct {
		Photos map[string]struct {
			EnvelopeIDHex string `json:"envelope_id_hex"`
		} `json:"photos"`
	}
	readVectors(t, "e2e-v2-large.json", &large)
	c := v.Photos.Large
	root := rootOf(t, c.RootHex)
	var att [AttIDLen]byte
	var random PhotoRandom
	array(t, c.AttIDHex, att[:])
	array(t, c.AttSaltHex, random.AttSalt[:])
	array(t, c.NoncePrefixHex, random.NoncePrefix[:])
	image := imageOf(t, c.Image)
	envelope, id, err := root.SealPhoto(att, byte(c.Variant), image, random)
	if err != nil || len(envelope) != PhotoEnvelopeMax || hexOf(id[:]) != large.Photos["photo_full_max"].EnvelopeIDHex {
		t.Fatalf("largest envelope differs: %d %v", len(envelope), err)
	}
	if _, _, err := root.SealPhoto(att, byte(c.Variant), append(image, 0), random); Code(err) != "photo" {
		t.Fatalf("a body over the cap: %v", err)
	}
}

func TestPhotoNegativeVectors(t *testing.T) {
	s := load(t)
	var v photoVectors
	readVectors(t, "e2e-v2.json", &v)
	if len(v.Photos.Negative) < 30 {
		t.Fatalf("only %d negative photo cases", len(v.Photos.Negative))
	}
	for _, c := range v.Photos.Negative {
		t.Run(c.Name, func(t *testing.T) {
			raw, derr := Dearmor(c.Armored)
			if c.Base != "" {
				raw, derr = s.envelopes[c.Base], nil
			}
			var err error
			switch c.Operation {
			case "validate_photo":
				if derr == nil {
					_, err = ValidatePhoto(raw)
				}
			case "validate_manifest":
				if derr == nil {
					_, err = ValidateManifest(raw)
				}
			case "validate":
				if derr == nil {
					_, err = ParsePaste(raw)
				}
			case "open_photo":
				var id PhotoID
				array(t, c.ExpectedIDHex, id[:])
				_, _, err = rootOf(t, c.RootHex).OpenPhoto(raw, id)
			case "photo_open_body":
				_, err = PhotoImage(unhex(t, c.BodyHex))
			case "open_manifest":
				var id ID
				array(t, c.PasteEnvelopeID, id[:])
				key := s.keys[v.Photos.Positive[0].Paste]
				_, err = key.OpenManifest(raw, id)
			case "normalize_alt":
				_, err = NormalizeAlt(c.Alt)
			case "review_photo":
				token, perr := ParseReviewToken(c.Token)
				if perr != nil {
					err = perr
					break
				}
				display, _ := Dearmor(v.Photos.Review.DisplayArmored)
				var other []byte
				for _, p := range v.Photos.Positive[0].Envelopes {
					if candidate, _ := Dearmor(p.Armored); candidate != nil && !bytes.Equal(candidate, display) {
						if e, verr := ValidatePhoto(candidate); verr == nil && e.Header.Variant == VariantDisplay {
							other = candidate
						}
					}
				}
				_, err = ReviewPhoto(token, other)
			default:
				t.Fatalf("operation %s", c.Operation)
			}
			if derr != nil && err == nil {
				err = derr
			}
			if Code(err) != c.Expect.Error || PublicClass(err) != c.Expect.Public {
				t.Fatalf("got %q/%q (%v), want %s/%s", Code(err), PublicClass(err), err, c.Expect.Error, c.Expect.Public)
			}
		})
	}
}

func TestSlotsPaddingAndPermutations(t *testing.T) {
	for n, want := range map[int]int{1: 1, 2: 2, 3: 4, 5: 8, 9: 16, 17: 24, 25: 32, 32: 32} {
		if got, ok := SlotCount(n, PasteBuckets); !ok || got != want {
			t.Errorf("%d photos: %d slots", n, got)
		}
	}
	for _, n := range []int{0, 33} {
		if _, ok := SlotCount(n, PasteBuckets); ok {
			t.Errorf("%d photos accepted", n)
		}
	}
	if got, ok := SlotCount(3, MessageBuckets); !ok || got != 4 {
		t.Fatalf("message slots %d", got)
	}
	if _, ok := SlotCount(5, MessageBuckets); ok {
		t.Fatal("five message photos accepted")
	}
	seen := map[string]bool{}
	for range 200 {
		p, err := Permutation(4)
		if err != nil {
			t.Fatal(err)
		}
		used := map[int]bool{}
		for _, x := range p {
			used[x] = true
		}
		if len(used) != 4 {
			t.Fatalf("not a permutation: %v", p)
		}
		seen[strconv.Itoa(p[0])+strconv.Itoa(p[1])+strconv.Itoa(p[2])+strconv.Itoa(p[3])] = true
	}
	if len(seen) < 12 {
		t.Fatalf("only %d of 24 permutations in 200 draws", len(seen))
	}
	model := []VariantEntry{{Variant: VariantThumb, BodyLen: 4096}, {Variant: VariantDisplay, BodyLen: 8192}}
	att, slot, err := RandomPaddingSlot(model)
	if err != nil || len(slot) != 2 || isZero(att[:]) {
		t.Fatalf("padding slot %v", err)
	}
	for variant, env := range slot {
		parsed, err := ValidatePhoto(env)
		if err != nil || parsed.Header.Variant != variant || parsed.Header.AttID != att {
			t.Fatalf("padding %d: %v", variant, err)
		}
	}
}

func FuzzPhotoAndManifest(f *testing.F) {
	var v photoVectors
	readVectors(f, "e2e-v2.json", &v)
	for _, e := range v.Photos.Positive[0].Envelopes[:2] {
		raw, _ := Dearmor(e.Armored)
		f.Add(raw)
	}
	manifest, _ := Dearmor(v.Photos.Positive[0].Manifest.Armored)
	f.Add(manifest)
	f.Add(unhex(f, v.Photos.Positive[0].Manifest.PhotoSetHex))
	root := rootOf(f, v.Photos.Positive[0].RootHex)
	f.Fuzz(func(t *testing.T, raw []byte) {
		if env, err := ValidatePhoto(raw); err == nil {
			if len(raw) != PhotoFixedLen+BodyCiphertextLen(int(env.Header.BodyLen)) {
				t.Fatal("a photo envelope of the wrong length validated")
			}
			_, _, _ = root.OpenPhoto(raw, env.ID())
		}
		if m, err := ValidateManifest(raw); err == nil && int(m.Header.BodyLen) > ManifestBodyMax {
			t.Fatal("an oversized manifest validated")
		}
		if set, err := DecodePhotoSet(raw, PhotoMaxCount); err == nil {
			again, err := set.Encode(PhotoMaxCount)
			if err != nil || !bytes.Equal(again, raw) {
				t.Fatal("a photo set does not re-encode to its bytes")
			}
		}
	})
}
