package app

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"doxland/cli/internal/api"
)

func buildDir(t *testing.T, files map[string]string) (string, api.Integrity) {
	t.Helper()
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "assets"), 0o700); err != nil {
		t.Fatal(err)
	}
	m := api.Integrity{Version: "v1.2.0", Commit: strings.Repeat("ab", 20), BuiltAt: "2026-11-01T00:00:00Z"}
	for _, name := range []string{"assets/app-1.js", "assets/doxland_e2e-2.wasm", "assets/style-3.css"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(files[name]), 0o600); err != nil {
			t.Fatal(err)
		}
		sum, sri := api.AssetDigests([]byte(files[name]))
		m.Assets = append(m.Assets, api.IntegrityAsset{Path: "/build/" + name, SHA256: sum, SRI: sri})
	}
	m.Digest = m.ComputedDigest()
	data, _ := json.Marshal(m)
	if err := os.WriteFile(filepath.Join(dir, "integrity.json"), data, 0o600); err != nil {
		t.Fatal(err)
	}
	return dir, m
}

func site(t *testing.T, manifest api.Integrity, files map[string]string) *httptest.Server {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" {
			t.Error("verify-site sent credentials")
		}
		if r.URL.Path == api.IntegrityPath {
			writeJSON(w, 200, manifest)
			return
		}
		body, ok := files[strings.TrimPrefix(r.URL.Path, "/build/")]
		if !ok {
			http.NotFound(w, r)
			return
		}
		_, _ = w.Write([]byte(body))
	}))
	t.Cleanup(srv.Close)
	return srv
}

func TestVerifySiteComparesEveryAsset(t *testing.T) {
	files := map[string]string{"assets/app-1.js": "console.log(1)", "assets/doxland_e2e-2.wasm": "\x00asm", "assets/style-3.css": "body{}"}
	dir, manifest := buildDir(t, files)
	env := map[string]string{"DOXLAND_API_KEY": testKey}
	same := run(t, options{env: env}, "verify-site", site(t, manifest, files).URL, "--build", dir)
	expectCode(t, same, ExitOK)
	if !strings.Contains(same.stderr, "exactly the local build") || strings.Count(same.stdout, "\nok ") != 3 {
		t.Fatalf("identical site: %q %q", same.stdout, same.stderr)
	}
	tampered := map[string]string{"assets/app-1.js": "console.log('evil')", "assets/doxland_e2e-2.wasm": "\x00asm", "assets/style-3.css": "body{}"}
	_, evil := buildDir(t, tampered)
	differs := run(t, options{}, "verify-site", site(t, evil, tampered).URL, "--build", dir)
	expectCode(t, differs, ExitFailure)
	if !strings.Contains(differs.stdout, "differs from the local build") {
		t.Fatalf("tampered site: %q", differs.stdout)
	}
	lying := run(t, options{}, "verify-site", site(t, manifest, tampered).URL, "--build", dir)
	expectCode(t, lying, ExitFailure)
	if !strings.Contains(lying.stdout, "served bytes differ from the site's manifest") {
		t.Fatalf("lying site: %q", lying.stdout)
	}
	short := manifest
	short.Assets = manifest.Assets[:2]
	short.Digest = short.ComputedDigest()
	missing := run(t, options{}, "verify-site", site(t, short, files).URL, "--build", dir, "--json")
	expectCode(t, missing, ExitFailure)
	if !strings.Contains(missing.stdout, `"state": "missing on the site"`) || !strings.Contains(missing.stdout, `"identical": false`) {
		t.Fatalf("missing asset: %q", missing.stdout)
	}
	forged := manifest
	forged.Digest = strings.Repeat("0", 64)
	expectCode(t, run(t, options{}, "verify-site", site(t, forged, files).URL, "--build", dir), ExitFailure)
	if err := os.WriteFile(filepath.Join(dir, "assets/style-3.css"), []byte("changed"), 0o600); err != nil {
		t.Fatal(err)
	}
	stale := run(t, options{}, "verify-site", site(t, manifest, files).URL, "--build", dir)
	expectCode(t, stale, ExitFailure)
	if !strings.Contains(stale.stderr, "local build does not match") {
		t.Fatalf("stale local build: %q", stale.stderr)
	}
	expectCode(t, run(t, options{}, "verify-site", "ftp://x", "--build", dir), ExitUsage)
	expectCode(t, run(t, options{}, "verify-site", "https://x/path", "--build", dir), ExitUsage)
}

func TestIntegrityManifestsAreParsedStrictly(t *testing.T) {
	_, good := buildDir(t, map[string]string{})
	for name, mutate := range map[string]func(*api.Integrity){
		"traversal":   func(m *api.Integrity) { m.Assets[0].Path = "/build/assets/../../etc/passwd" },
		"unsorted":    func(m *api.Integrity) { m.Assets[0], m.Assets[1] = m.Assets[1], m.Assets[0] },
		"weak sri":    func(m *api.Integrity) { m.Assets[0].SRI = "sha256-AAAA" },
		"bad commit":  func(m *api.Integrity) { m.Commit = "HEAD" },
		"no assets":   func(m *api.Integrity) { m.Assets = nil },
		"bad version": func(m *api.Integrity) { m.Version = "<script>" },
	} {
		m := good
		m.Assets = append([]api.IntegrityAsset(nil), good.Assets...)
		mutate(&m)
		m.Digest = m.ComputedDigest()
		data, _ := json.Marshal(m)
		if _, err := api.ParseIntegrity(data); err == nil {
			t.Errorf("%s accepted", name)
		}
	}
	data, _ := json.Marshal(good)
	extra := strings.Replace(string(data), `"digest"`, `"x":1,"digest"`, 1)
	if _, err := api.ParseIntegrity([]byte(extra)); err == nil {
		t.Error("unknown members accepted")
	}
	if _, err := api.ParseIntegrity(data); err != nil {
		t.Fatal(err)
	}
}
