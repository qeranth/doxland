package e2e

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
)

type argonCase struct {
	MKiB uint32 `json:"m_kib"`
	T    uint32 `json:"t"`
	P    uint32 `json:"p"`
}

type pasteCase struct {
	Name             string     `json:"name"`
	Mode             string     `json:"mode"`
	MasterKey        *string    `json:"master_key"`
	Passphrase       *string    `json:"passphrase"`
	PassphraseNFCHex *string    `json:"passphrase_nfc_hex"`
	Argon2id         *argonCase `json:"argon2id"`
	PasteSaltHex     string     `json:"paste_salt_hex"`
	EnvelopeSaltHex  string     `json:"envelope_salt_hex"`
	NoncePrefixHex   string     `json:"nonce_prefix_hex"`
	ParentHex        string     `json:"parent_hex"`
	Previous         *string    `json:"previous"`
	Revision         uint32     `json:"revision"`
	Input            struct {
		Title         string `json:"title"`
		Syntax        string `json:"syntax"`
		ExpiresAt     uint64 `json:"expires_at"`
		BurnAfterRead bool   `json:"burn_after_read"`
	} `json:"input"`
	Content        *string `json:"content"`
	ContentPattern *struct {
		Repeat string `json:"repeat"`
		Bytes  int    `json:"bytes"`
	} `json:"content_pattern"`
	Armored       *string `json:"armored"`
	ArmoredIn     *string `json:"armored_in"`
	EnvelopeIDHex string  `json:"envelope_id_hex"`
	EnvelopeLen   int     `json:"envelope_len"`
	Fragment      string  `json:"fragment"`
	Expected      struct {
		Title            string `json:"title"`
		Syntax           string `json:"syntax"`
		ExpiresAt        uint64 `json:"expires_at"`
		BurnAfterRead    bool   `json:"burn_after_read"`
		ContentLen       int    `json:"content_len"`
		ContentSHA256Hex string `json:"content_sha256_hex"`
	} `json:"expected"`
	Intermediate map[string]any `json:"intermediate"`
}

type commentCase struct {
	Name               string `json:"name"`
	Paste              string `json:"paste"`
	Revision           string `json:"revision"`
	Input              string `json:"input"`
	NonceHex           string `json:"nonce_hex"`
	HeaderHex          string `json:"header_hex"`
	CommitmentHex      string `json:"commitment_hex"`
	RecordHex          string `json:"record_hex"`
	BodyLen            int    `json:"body_len"`
	PasteEnvelopeIDHex string `json:"paste_envelope_id_hex"`
	CommentIDHex       string `json:"comment_id_hex"`
	Armored            string `json:"armored"`
	Expected           string `json:"expected"`
}

type negativeCase struct {
	Name        string            `json:"name"`
	Operation   string            `json:"operation"`
	Base        *string           `json:"base"`
	Ops         []json.RawMessage `json:"ops"`
	Text        *string           `json:"text"`
	Armored     *string           `json:"armored"`
	Fragment    *string           `json:"fragment"`
	Passphrase  json.RawMessage   `json:"passphrase"`
	Now         *uint64           `json:"now"`
	Paste       string            `json:"paste"`
	BaseComment string            `json:"base_comment"`
	Envelopes   []*string         `json:"envelopes"`
	Envelope    string            `json:"envelope"`
	Comment     string            `json:"comment"`
	Token       string            `json:"token"`
	Expect      struct {
		Error  string `json:"error"`
		Public string `json:"public"`
	} `json:"expect"`
}

type vectorFile struct {
	Now       uint64          `json:"now"`
	Constants json.RawMessage `json:"constants"`
	Pastes    []pasteCase     `json:"pastes"`
	Comments  []commentCase   `json:"comments"`
	Histories []struct {
		Name      string    `json:"name"`
		Paste     string    `json:"paste"`
		Envelopes []*string `json:"envelopes"`
		Attested  []*string `json:"attested"`
	} `json:"histories"`
	Reviews []struct {
		Name                     string `json:"name"`
		Paste                    string `json:"paste"`
		Comment                  string `json:"comment"`
		Token                    string `json:"token"`
		Expected                 string `json:"expected"`
		ExpectedContentSHA256Hex string `json:"expected_content_sha256_hex"`
	} `json:"reviews"`
	V1 []struct {
		Name       string  `json:"name"`
		Fragment   string  `json:"fragment"`
		Passphrase *string `json:"passphrase"`
		Text       string  `json:"text"`
		Expected   string  `json:"expected"`
	} `json:"v1"`
	Links struct {
		Valid []struct {
			Fragment string  `json:"fragment"`
			Secret   *string `json:"secret"`
			Pin      *string `json:"pin"`
		} `json:"valid"`
		Invalid []string `json:"invalid"`
	} `json:"links"`
	Sizes struct {
		Padme          [][2]int `json:"padme"`
		BodyLen        [][2]int `json:"body_len_from_content_len"`
		CommentBodyLen [][2]int `json:"comment_body_len_from_text_len"`
	} `json:"sizes"`
	Negative []negativeCase `json:"negative"`
}

type suite struct {
	file      vectorFile
	large     map[string]string
	cases     map[string]*pasteCase
	envelopes map[string][]byte
	keys      map[string]*PasteKey
	comments  map[string][]byte
}

var (
	loadOnce sync.Once
	loaded   *suite
	loadErr  error
)

func vectorPath(name string) string {
	return filepath.Join("..", "..", "..", "docs", "vectors", name)
}

func readVectors(t testing.TB, name string, into any) {
	t.Helper()
	data, err := os.ReadFile(vectorPath(name))
	if err != nil {
		t.Fatalf("read %s: %v", name, err)
	}
	if err := json.Unmarshal(data, into); err != nil {
		t.Fatalf("decode %s: %v", name, err)
	}
}

func unhex(t testing.TB, text string) []byte {
	t.Helper()
	b, err := hex.DecodeString(text)
	if err != nil {
		t.Fatalf("hex %q: %v", text, err)
	}
	return b
}

func array[T ~[]byte](t testing.TB, text string, out T) {
	t.Helper()
	b := unhex(t, text)
	if len(b) != len(out) {
		t.Fatalf("hex %q has %d bytes, want %d", text, len(b), len(out))
	}
	copy(out, b)
}

func contentOf(c *pasteCase) string {
	if c.Content != nil {
		return *c.Content
	}
	p := c.ContentPattern
	return strings.Repeat(p.Repeat, p.Bytes/len(p.Repeat)+1)[:p.Bytes]
}

func modeOf(t testing.TB, name string) Mode {
	t.Helper()
	switch name {
	case "key":
		return ModeKey
	case "key_passphrase":
		return ModeKeyPassphrase
	case "passphrase":
		return ModePassphrase
	}
	t.Fatalf("mode %q", name)
	return 0
}

func passphraseOf(t testing.TB, text *string) *Passphrase {
	t.Helper()
	if text == nil {
		return nil
	}
	p, err := NewPassphrase(*text)
	if err != nil {
		t.Fatalf("passphrase: %v", err)
	}
	return p
}

func reseal(t testing.TB, c *pasteCase, envelopes map[string][]byte) (*PasteKey, []byte) {
	t.Helper()
	p := Protection{Mode: modeOf(t, c.Mode), Passphrase: passphraseOf(t, c.Passphrase)}
	if c.MasterKey != nil {
		key, err := ParseMasterKey(*c.MasterKey)
		if err != nil {
			t.Fatalf("%s: master key: %v", c.Name, err)
		}
		p.Key = key
	}
	if c.Argon2id != nil {
		p.Params = ArgonParams{MKiB: c.Argon2id.MKiB, T: c.Argon2id.T}
	}
	var salt [SaltLen]byte
	array(t, c.PasteSaltHex, salt[:])
	key, err := CreatePasteKey(p, salt)
	if err != nil {
		t.Fatalf("%s: create: %v", c.Name, err)
	}
	var random EnvelopeRandom
	array(t, c.EnvelopeSaltHex, random.EnvelopeSalt[:])
	array(t, c.NoncePrefixHex, random.NoncePrefix[:])
	var previous []byte
	if c.Previous != nil {
		previous = envelopes[*c.Previous]
	}
	envelope, err := key.Seal(PasteInput{
		Content:       contentOf(c),
		Title:         c.Input.Title,
		Syntax:        c.Input.Syntax,
		ExpiresAt:     c.Input.ExpiresAt,
		BurnAfterRead: c.Input.BurnAfterRead,
	}, previous, random)
	if err != nil {
		t.Fatalf("%s: seal: %v", c.Name, err)
	}
	return key, envelope
}

func load(t testing.TB) *suite {
	t.Helper()
	loadOnce.Do(func() {
		s := &suite{
			cases:     map[string]*pasteCase{},
			envelopes: map[string][]byte{},
			keys:      map[string]*PasteKey{},
			comments:  map[string][]byte{},
		}
		readVectors(t, "e2e-v2.json", &s.file)
		var large struct {
			Armored map[string]string `json:"armored"`
		}
		readVectors(t, "e2e-v2-large.json", &large)
		s.large = large.Armored
		for i := range s.file.Pastes {
			c := &s.file.Pastes[i]
			key, sealed := reseal(t, c, s.envelopes)
			var stored string
			switch {
			case c.Armored != nil:
				stored = *c.Armored
			case c.ArmoredIn != nil:
				stored = s.large[c.Name]
			}
			if stored != "" && Armor(sealed) != stored {
				loadErr = fmt.Errorf("%s: sealing is not byte exact", c.Name)
				return
			}
			s.cases[c.Name] = c
			s.envelopes[c.Name] = sealed
			s.keys[c.Name] = key
		}
		for _, c := range s.file.Comments {
			b, err := Dearmor(c.Armored)
			if err != nil {
				loadErr = err
				return
			}
			s.comments[c.Name] = b
		}
		loaded = s
	})
	if loadErr != nil {
		t.Fatal(loadErr)
	}
	if loaded == nil {
		t.Fatal("vectors did not load")
	}
	return loaded
}

func hexOf(b []byte) string { return hex.EncodeToString(b) }

func TestConstantsMatchTheVectors(t *testing.T) {
	var c struct {
		Argon2id struct {
			CostMax               uint64    `json:"cost_max_kib_passes"`
			KeyPassphraseDefault  [2]uint32 `json:"key_passphrase_default"`
			MMax                  uint32    `json:"m_max_kib"`
			MMin                  uint32    `json:"m_min_kib"`
			MStep                 uint32    `json:"m_step_kib"`
			P                     uint32    `json:"p"`
			PassphraseOnlyDefault [2]uint32 `json:"passphrase_only_default"`
			PassphraseOnlyMMin    uint32    `json:"passphrase_only_m_min_kib"`
			PassphraseOnlyMin     int       `json:"passphrase_only_min_chars"`
			PassphraseOnlyTMin    uint32    `json:"passphrase_only_t_min"`
			TMax                  uint32    `json:"t_max"`
			TMin                  uint32    `json:"t_min"`
		} `json:"argon2id"`
		BodyMinLen           int               `json:"body_min_len"`
		ChunkLen             int               `json:"chunk_len"`
		CommentArmorMaxChars int               `json:"comment_armor_max_chars"`
		CommentArmorMinChars int               `json:"comment_armor_min_chars"`
		CommentBodyMaxLen    int               `json:"comment_body_max_len"`
		CommentBodyMinLen    int               `json:"comment_body_min_len"`
		CommentHeaderLen     int               `json:"comment_header_len"`
		ContentMaxBytes      int               `json:"content_max_bytes"`
		Labels               map[string]string `json:"labels"`
		Magic                string            `json:"magic"`
		PasteEnvelopeMax     int               `json:"paste_envelope_max"`
		PasteFixedLen        int               `json:"paste_fixed_len"`
		PasteHeaderLen       int               `json:"paste_header_len"`
		SiteArmorMaxChars    int               `json:"site_armor_max_chars"`
		SiteContentMaxBytes  int               `json:"site_content_max_bytes"`
		Version              byte              `json:"version"`
	}
	if err := json.Unmarshal(load(t).file.Constants, &c); err != nil {
		t.Fatal(err)
	}
	a := c.Argon2id
	checks := []struct {
		name      string
		got, want uint64
	}{
		{"cost max", ArgonCostMax, a.CostMax},
		{"m max", ArgonMMaxKiB, uint64(a.MMax)},
		{"m min", ArgonMMinKiB, uint64(a.MMin)},
		{"m step", ArgonMStepKiB, uint64(a.MStep)},
		{"p", ArgonP, uint64(a.P)},
		{"t max", ArgonTMax, uint64(a.TMax)},
		{"t min", ArgonTMin, uint64(a.TMin)},
		{"passphrase only m min", PassphraseOnlyMMinKiB, uint64(a.PassphraseOnlyMMin)},
		{"passphrase only t min", PassphraseOnlyTMin, uint64(a.PassphraseOnlyTMin)},
		{"passphrase only chars", PassphraseOnlyMinChars, uint64(a.PassphraseOnlyMin)},
		{"key passphrase default m", uint64(KeyPassphraseDefault.MKiB), uint64(a.KeyPassphraseDefault[0])},
		{"key passphrase default t", uint64(KeyPassphraseDefault.T), uint64(a.KeyPassphraseDefault[1])},
		{"passphrase default m", uint64(PassphraseOnlyDefault.MKiB), uint64(a.PassphraseOnlyDefault[0])},
		{"passphrase default t", uint64(PassphraseOnlyDefault.T), uint64(a.PassphraseOnlyDefault[1])},
		{"body min", BodyMinLen, uint64(c.BodyMinLen)},
		{"chunk", ChunkLen, uint64(c.ChunkLen)},
		{"comment armor max", CommentArmorMaxChars, uint64(c.CommentArmorMaxChars)},
		{"comment armor min", CommentArmorMinChars, uint64(c.CommentArmorMinChars)},
		{"comment body max", CommentBodyMaxLen, uint64(c.CommentBodyMaxLen)},
		{"comment body min", CommentBodyMinLen, uint64(c.CommentBodyMinLen)},
		{"comment header", CommentHeaderLen, uint64(c.CommentHeaderLen)},
		{"content max", ContentMaxBytes, uint64(c.ContentMaxBytes)},
		{"paste envelope max", PasteEnvelopeMax, uint64(c.PasteEnvelopeMax)},
		{"paste fixed", PasteFixedLen, uint64(c.PasteFixedLen)},
		{"paste header", PasteHeaderLen, uint64(c.PasteHeaderLen)},
		{"site armor max", SiteArmorMaxChars, uint64(c.SiteArmorMaxChars)},
		{"site content max", SiteContentMaxBytes, uint64(c.SiteContentMaxBytes)},
		{"version", uint64(Version), uint64(c.Version)},
		{"armor max", ArmorMaxChars, uint64(ArmoredLen(PasteEnvelopeMax))},
		{"comment armor min derived", CommentArmorMinChars, uint64(ArmoredLen(CommentFixedLen + CommentBodyMinLen))},
		{"comment armor max derived", CommentArmorMaxChars, uint64(ArmoredLen(CommentEnvelopeMax))},
		{"review paste", ReviewPasteLen, 133},
		{"review comment", ReviewCommentLen, 69},
	}
	for _, check := range checks {
		if check.got != check.want {
			t.Errorf("%s: %d, vectors say %d", check.name, check.got, check.want)
		}
	}
	if string(Magic[:]) != c.Magic {
		t.Errorf("magic %q", c.Magic)
	}
	if len(c.Labels) != len(Labels) {
		t.Errorf("labels: %d, want %d", len(Labels), len(c.Labels))
	}
	for name, label := range c.Labels {
		if Labels[name] != label {
			t.Errorf("label %s: %q, want %q", name, Labels[name], label)
		}
	}
}

func TestPastesSealByteExactAndOpen(t *testing.T) {
	s := load(t)
	for name, c := range s.cases {
		t.Run(name, func(t *testing.T) {
			envelope := s.envelopes[name]
			id := EnvelopeID(envelope)
			if hexOf(id[:]) != c.EnvelopeIDHex || len(envelope) != c.EnvelopeLen {
				t.Fatalf("id or length differ")
			}
			checkIntermediates(t, s, c, envelope)
			fragment, err := ParseFragment(c.Fragment)
			if err != nil {
				t.Fatalf("fragment: %v", err)
			}
			opened, err := OpenText(Armor(envelope), fragment, passphraseOf(t, c.Passphrase), s.file.Now)
			if err != nil || opened.V2 == nil {
				t.Fatalf("open: %v", err)
			}
			o := opened.V2
			e := c.Expected
			sum := sha256.Sum256([]byte(o.Content))
			if o.Title != e.Title || o.Syntax != e.Syntax || o.ExpiresAt != e.ExpiresAt || o.BurnAfterRead != e.BurnAfterRead ||
				len(o.Content) != e.ContentLen || hexOf(sum[:]) != e.ContentSHA256Hex || o.Content != contentOf(c) {
				t.Fatalf("opened values differ")
			}
			if o.Revision != c.Revision || hexOf(o.Parent[:]) != c.ParentHex || o.ID != id {
				t.Fatalf("chain values differ")
			}
		})
	}
}

func intermediate(t *testing.T, c *pasteCase, name string) string {
	t.Helper()
	value, ok := c.Intermediate[name]
	if !ok {
		t.Fatalf("%s: intermediate %s missing", c.Name, name)
	}
	if value == nil {
		return ""
	}
	if text, ok := value.(string); ok {
		return text
	}
	if number, ok := value.(float64); ok {
		return jsonNumber(number)
	}
	t.Fatalf("%s: intermediate %s has an unexpected type", c.Name, name)
	return ""
}

func jsonNumber(f float64) string {
	b, _ := json.Marshal(f)
	return string(b)
}

func checkIntermediates(t *testing.T, s *suite, c *pasteCase, envelope []byte) {
	t.Helper()
	env, err := ParsePaste(envelope)
	if err != nil {
		t.Fatal(err)
	}
	key := s.keys[c.Name]
	header := env.HeaderBytes()
	context := env.Header.Context()
	digest := headerDigest(header)
	commit, read, err := key.envelopeKeys(header)
	if err != nil {
		t.Fatal(err)
	}
	commentCommit, commentText, err := key.commentKeys()
	if err != nil {
		t.Fatal(err)
	}
	title, err := NormalizeTitle(c.Input.Title)
	if err != nil {
		t.Fatal(err)
	}
	titlePlain, _ := titleRecord(title)
	content := contentOf(c)
	metaPlain, _ := metaRecord(meta{contentLen: uint32(len(content)), expiresAt: c.Input.ExpiresAt, burnAfterRead: c.Input.BurnAfterRead, syntax: c.Input.Syntax})
	body, _ := contentBody(content)
	bodySum := sha256.Sum256(body)
	chunks := ChunkCount(int(env.Header.BodyLen))
	first := chunkNonce(env.Header.NoncePrefix, 0, chunks == 1)
	last := chunkNonce(env.Header.NoncePrefix, uint32(chunks-1), true)
	titleN := titleNonce(env.Header.NoncePrefix)
	metaN := metaNonce(env.Header.NoncePrefix)
	stretched := ""
	if c.Argon2id != nil {
		out, err := stretch(passphraseOf(t, c.Passphrase), env.Header.PasteSalt[:], env.Header.Argon)
		if err != nil {
			t.Fatal(err)
		}
		stretched = hexOf(out)
		if c.PassphraseNFCHex == nil || hexOf(passphraseOf(t, c.Passphrase).b) != *c.PassphraseNFCHex {
			t.Errorf("passphrase NFC bytes differ")
		}
	}
	want := map[string]string{
		"argon2id_output_hex":    stretched,
		"ikm_hex":                hexOf(key.ikm),
		"header_hex":             hexOf(header),
		"context_hex":            hexOf(context[:]),
		"header_digest_hex":      hexOf(digest[:]),
		"commit_key_hex":         hexOf(commit),
		"title_key_hex":          hexOf(read.title),
		"meta_key_hex":           hexOf(read.meta),
		"content_key_hex":        hexOf(read.content),
		"comment_key_hex":        hexOf(commentText),
		"comment_commit_key_hex": hexOf(commentCommit),
		"commitment_hex":         hexOf(env.commit),
		"title_record_hex":       hexOf(titlePlain),
		"meta_record_hex":        hexOf(metaPlain),
		"body_sha256_hex":        hexOf(bodySum[:]),
		"title_nonce_hex":        hexOf(titleN[:]),
		"meta_nonce_hex":         hexOf(metaN[:]),
		"first_chunk_nonce_hex":  hexOf(first[:]),
		"last_chunk_nonce_hex":   hexOf(last[:]),
		"body_len":               jsonNumber(float64(env.Header.BodyLen)),
		"chunk_count":            jsonNumber(float64(chunks)),
	}
	names := make([]string, 0, len(c.Intermediate))
	for name := range c.Intermediate {
		names = append(names, name)
	}
	slices.Sort(names)
	for _, name := range names {
		expected, ok := want[name]
		if !ok {
			t.Errorf("intermediate %s is not checked", name)
			continue
		}
		if got := intermediate(t, c, name); got != expected {
			t.Errorf("intermediate %s: %s, want %s", name, expected, got)
		}
	}
	if _, err := key.Open(envelope, s.file.Now); err != nil {
		t.Fatalf("reopen: %v", err)
	}
}

func TestCommentsHistoriesReviewsAndV1(t *testing.T) {
	s := load(t)
	for _, c := range s.file.Comments {
		key := s.keys[c.Paste]
		raw := s.comments[c.Name]
		opened, err := key.OpenComment(raw)
		if err != nil || opened.Text != c.Expected || hexOf(opened.ID[:]) != c.CommentIDHex {
			t.Fatalf("%s: open comment: %v", c.Name, err)
		}
		revision := s.envelopes[c.Revision]
		if opened.PasteEnvelopeID != EnvelopeID(revision) || hexOf(opened.PasteEnvelopeID[:]) != c.PasteEnvelopeIDHex {
			t.Fatalf("%s: binding differs", c.Name)
		}
		var nonce [NonceLen]byte
		array(t, c.NonceHex, nonce[:])
		resealed, err := key.SealComment(revision, c.Input, nonce)
		if err != nil || Armor(resealed) != c.Armored {
			t.Fatalf("%s: reseal is not byte exact: %v", c.Name, err)
		}
		env, err := ValidateEnvelope(raw)
		if err != nil || env.Comment == nil || hexOf(env.Comment.HeaderBytes()) != c.HeaderHex ||
			hexOf(env.Comment.commit) != c.CommitmentHex || int(env.Comment.Header.BodyLen) != c.BodyLen {
			t.Fatalf("%s: comment structure differs: %v", c.Name, err)
		}
		normalized, _ := NormalizeComment(c.Input)
		record, _ := commentRecord(normalized)
		if hexOf(record) != c.RecordHex {
			t.Fatalf("%s: record differs", c.Name)
		}
	}
	for _, h := range s.file.Histories {
		list := make([][]byte, len(h.Envelopes))
		for i, name := range h.Envelopes {
			if name != nil {
				list[i] = s.envelopes[*name]
			}
		}
		ids, err := s.keys[h.Paste].VerifyHistory(list)
		if err != nil || len(ids) != len(list) {
			t.Fatalf("%s: %v", h.Name, err)
		}
		for i, raw := range list {
			var want *ID
			switch {
			case raw != nil:
				id := EnvelopeID(raw)
				want = &id
			case h.Attested != nil && h.Attested[i] != nil:
				id := EnvelopeID(s.envelopes[*h.Attested[i]])
				want = &id
			}
			if (want == nil) != (ids[i] == nil) || (want != nil && *want != *ids[i]) {
				t.Fatalf("%s: id %d differs", h.Name, i)
			}
		}
	}
	for _, r := range s.file.Reviews {
		token, err := ParseReviewToken(r.Token)
		if err != nil {
			t.Fatalf("%s: %v", r.Name, err)
		}
		if r.Comment != "" {
			opened, err := ReviewComment(token, s.comments[r.Comment])
			if err != nil || opened.Text != r.Expected {
				t.Fatalf("%s: %v", r.Name, err)
			}
			again, err := s.keys[r.Paste].CommentReviewToken(s.comments[r.Comment])
			if err != nil || again.Encode() != r.Token {
				t.Fatalf("%s: token not reproduced: %v", r.Name, err)
			}
			continue
		}
		opened, err := ReviewPaste(token, s.envelopes[r.Paste])
		sum := sha256.Sum256([]byte(opened.Content))
		if err != nil || hexOf(sum[:]) != r.ExpectedContentSHA256Hex {
			t.Fatalf("%s: %v", r.Name, err)
		}
		again, err := s.keys[r.Paste].ReviewToken(s.envelopes[r.Paste])
		if err != nil || again.Encode() != r.Token {
			t.Fatalf("%s: token not reproduced: %v", r.Name, err)
		}
	}
	for _, v := range s.file.V1 {
		fragment, err := ParseFragment(v.Fragment)
		if err != nil {
			t.Fatal(err)
		}
		opened, err := OpenText(v.Text, fragment, passphraseOf(t, v.Passphrase), 0)
		if err != nil || opened.V1 == nil || *opened.V1 != v.Expected {
			t.Fatalf("%s: %v", v.Name, err)
		}
	}
}

func TestLinksAndSizes(t *testing.T) {
	s := load(t)
	kinds := map[SecretKind]string{SecretV1: "v1", SecretKey: "key", SecretPassphrase: "passphrase"}
	for _, l := range s.file.Links.Valid {
		f, err := ParseFragment(l.Fragment)
		if err != nil {
			t.Fatalf("%q: %v", l.Fragment, err)
		}
		kind, ok := kinds[f.Kind]
		if (l.Secret == nil) == ok || (ok && kind != *l.Secret) {
			t.Fatalf("%q: secret kind differs", l.Fragment)
		}
		if (l.Pin == nil) != (f.Pin == nil) || (f.Pin != nil && EncodeID(*f.Pin) != *l.Pin) {
			t.Fatalf("%q: pin differs", l.Fragment)
		}
	}
	for _, text := range s.file.Links.Invalid {
		if _, err := ParseFragment(text); err != ErrLink {
			t.Fatalf("%q: %v", text, err)
		}
	}
	for _, pair := range s.file.Sizes.Padme {
		if Padme(pair[0]) != pair[1] {
			t.Fatalf("padme(%d)", pair[0])
		}
	}
	for _, pair := range s.file.Sizes.BodyLen {
		if BodyLen(pair[0]) != pair[1] {
			t.Fatalf("body_len(%d)", pair[0])
		}
	}
	for _, pair := range s.file.Sizes.CommentBodyLen {
		if CommentBodyLen(pair[0]) != pair[1] {
			t.Fatalf("comment_body_len(%d)", pair[0])
		}
	}
}

type op struct {
	Op        string `json:"op"`
	At        int    `json:"at"`
	Bit       uint   `json:"bit"`
	Delete    int    `json:"delete"`
	InsertHex string `json:"insert_hex"`
	A         int    `json:"a"`
	B         int    `json:"b"`
	Len       int    `json:"len"`
}

func apply(t testing.TB, base []byte, ops []json.RawMessage) []byte {
	t.Helper()
	out := slices.Clone(base)
	for _, raw := range ops {
		var o op
		if err := json.Unmarshal(raw, &o); err != nil {
			t.Fatal(err)
		}
		switch o.Op {
		case "flip":
			out[o.At] ^= 1 << o.Bit
		case "splice":
			out = slices.Concat(out[:o.At], unhex(t, o.InsertHex), out[o.At+o.Delete:])
		case "swap":
			a := slices.Clone(out[o.A : o.A+o.Len])
			copy(out[o.A:o.A+o.Len], out[o.B:o.B+o.Len])
			copy(out[o.B:o.B+o.Len], a)
		case "zeros":
			out = slices.Concat(out[:o.At], make([]byte, o.Len), out[o.At:])
		default:
			t.Fatalf("unknown op %s", o.Op)
		}
	}
	return out
}

func (s *suite) baseBytes(t testing.TB, c *negativeCase) []byte {
	t.Helper()
	switch {
	case c.Armored != nil:
		b, err := Dearmor(*c.Armored)
		if err != nil {
			t.Fatal(err)
		}
		return b
	case c.Text != nil:
		return []byte(*c.Text)
	default:
		return apply(t, s.envelopes[*c.Base], c.Ops)
	}
}

func (s *suite) negative(t *testing.T, c *negativeCase) error {
	t.Helper()
	switch c.Operation {
	case "open":
		text := ""
		if c.Text != nil {
			text = *c.Text
		} else {
			text = Armor(s.baseBytes(t, c))
		}
		var base *pasteCase
		if c.Base != nil {
			base = s.cases[*c.Base]
		}
		fragmentText := ""
		switch {
		case c.Fragment != nil:
			fragmentText = *c.Fragment
		case base != nil:
			fragmentText = base.Fragment
		}
		var passText *string
		if c.Passphrase != nil {
			if err := json.Unmarshal(c.Passphrase, &passText); err != nil {
				t.Fatal(err)
			}
		} else if base != nil {
			passText = base.Passphrase
		}
		fragment, err := ParseFragment(fragmentText)
		if err != nil {
			t.Fatalf("fragment: %v", err)
		}
		now := s.file.Now
		if c.Now != nil {
			now = *c.Now
		}
		_, err = OpenText(text, fragment, passphraseOf(t, passText), now)
		if c.Armored != nil {
			s.refuseReviewToken(t, c, fragmentText, passText)
		}
		return err
	case "validate":
		_, err := ValidateEnvelope(s.baseBytes(t, c))
		return err
	case "comment":
		var raw []byte
		if c.Armored != nil {
			var err error
			if raw, err = Dearmor(*c.Armored); err != nil {
				t.Fatal(err)
			}
		} else {
			raw = apply(t, s.comments[c.BaseComment], c.Ops)
		}
		_, err := s.keys[c.Paste].OpenComment(raw)
		if token, tokenErr := s.keys[c.Paste].CommentReviewToken(raw); tokenErr == nil {
			token.Wipe()
			t.Fatalf("%s: a review token was built for a comment that does not open", c.Name)
		}
		return err
	case "history":
		list := make([][]byte, len(c.Envelopes))
		for i, name := range c.Envelopes {
			if name != nil {
				list[i] = s.envelopes[*name]
			}
		}
		_, err := s.keys[c.Paste].VerifyHistory(list)
		return err
	case "review", "review_comment":
		token, err := ParseReviewToken(c.Token)
		if err != nil {
			return err
		}
		if c.Operation == "review" {
			_, err = ReviewPaste(token, s.envelopes[c.Envelope])
		} else {
			_, err = ReviewComment(token, s.comments[c.Comment])
		}
		return err
	}
	t.Fatalf("unknown operation %s", c.Operation)
	return nil
}

func (s *suite) refuseReviewToken(t *testing.T, c *negativeCase, fragmentText string, passText *string) {
	t.Helper()
	raw := s.baseBytes(t, c)
	for name, paste := range s.cases {
		samePassphrase := (paste.Passphrase == nil) == (passText == nil) && (passText == nil || *paste.Passphrase == *passText)
		if paste.Fragment != fragmentText || !samePassphrase {
			continue
		}
		if token, err := s.keys[name].ReviewToken(raw); err == nil {
			token.Wipe()
			t.Fatalf("%s: a review token was built for an envelope that does not open", c.Name)
		}
		return
	}
}

func TestNegativeVectors(t *testing.T) {
	s := load(t)
	if len(s.file.Negative) < 100 {
		t.Fatalf("only %d negative cases", len(s.file.Negative))
	}
	for i := range s.file.Negative {
		c := &s.file.Negative[i]
		t.Run(c.Name, func(t *testing.T) {
			err := s.negative(t, c)
			if Code(err) != c.Expect.Error || PublicClass(err) != c.Expect.Public {
				t.Fatalf("got %q/%q (%v), want %s/%s", Code(err), PublicClass(err), err, c.Expect.Error, c.Expect.Public)
			}
		})
	}
}
