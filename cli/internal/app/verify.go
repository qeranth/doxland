package app

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"text/tabwriter"

	"doxland/cli/internal/api"
)

const defaultBuildDir = "web/public/build"

var (
	errSiteDiffers = errors.New("the deployed client differs from the local build")
	errLocalBuild  = errors.New("the local build does not match its own integrity.json; build it again")
)

type assetCheck struct {
	Path   string `json:"path"`
	State  string `json:"state"`
	SHA256 string `json:"sha256,omitempty"`
}

func readLocalBuild(dir string) (api.Integrity, error) {
	f, err := os.Open(filepath.Join(dir, "integrity.json"))
	if err != nil {
		return api.Integrity{}, fileError("open", filepath.Join(dir, "integrity.json"), err)
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, api.MaxManifestBytes+1))
	if err != nil {
		return api.Integrity{}, err
	}
	local, err := api.ParseIntegrity(data)
	if err != nil {
		return api.Integrity{}, fmt.Errorf("%s: %w", singleLine(dir), err)
	}
	for _, asset := range local.Assets {
		bytes, err := os.ReadFile(filepath.Join(dir, filepath.FromSlash(strings.TrimPrefix(asset.Path, "/build/"))))
		if err != nil {
			return api.Integrity{}, errLocalBuild
		}
		sum, sri := api.AssetDigests(bytes)
		if sum != asset.SHA256 || sri != asset.SRI {
			return api.Integrity{}, errLocalBuild
		}
	}
	return local, nil
}

func compareSite(ctx context.Context, client *api.Client, local, remote api.Integrity) ([]assetCheck, error) {
	checks := make([]assetCheck, 0, len(remote.Assets)+len(local.Assets))
	for _, asset := range remote.Assets {
		bytes, err := client.Asset(ctx, remote, asset.Path)
		if err != nil {
			return nil, err
		}
		sum, sri := api.AssetDigests(bytes)
		mine, known := local.Lookup(asset.Path)
		state := "ok"
		switch {
		case sum != asset.SHA256 || sri != asset.SRI:
			state = "served bytes differ from the site's manifest"
		case !known:
			state = "not in the local build"
		case mine.SHA256 != sum || mine.SRI != sri:
			state = "differs from the local build"
		}
		checks = append(checks, assetCheck{Path: asset.Path, State: state, SHA256: sum})
	}
	for _, asset := range local.Assets {
		if _, served := remote.Lookup(asset.Path); !served {
			checks = append(checks, assetCheck{Path: asset.Path, State: "missing on the site"})
		}
	}
	return checks, nil
}

func cmdVerifySite(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("verify-site")
	dir := defaultBuildDir
	fs.StringVar(&dir, "build", defaultBuildDir, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland verify-site needs exactly one site URL")
	}
	base, err := api.ParseBase(positional[0])
	if err != nil {
		return usagef("%s", err.Error())
	}
	local, err := readLocalBuild(dir)
	if err != nil {
		return err
	}
	client, err := api.New(base, "", r.opts.timeout)
	if err != nil {
		return err
	}
	r.configure(client)
	remote, err := client.Integrity(ctx)
	if err != nil {
		return err
	}
	checks, err := compareSite(ctx, client, local, remote)
	if err != nil {
		return err
	}
	same := remote.Digest == local.Digest
	for _, c := range checks {
		same = same && c.State == "ok"
	}
	if r.opts.json {
		if err := r.printJSON(map[string]any{"site": base.String(), "site_commit": remote.Commit, "local_commit": local.Commit, "site_digest": remote.Digest, "local_digest": local.Digest, "identical": same, "assets": checks}); err != nil {
			return err
		}
	} else {
		w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
		fmt.Fprintln(w, "STATE\tASSET")
		for _, c := range checks {
			fmt.Fprintf(w, "%s\t%s\n", c.State, singleLine(c.Path))
		}
		if err := w.Flush(); err != nil {
			return err
		}
		fmt.Fprintf(r.sys.Stdout, "site   %s  digest %s  commit %s\nlocal  %s  digest %s  commit %s\n",
			singleLine(base.String()), remote.Digest, remote.Commit, singleLine(dir), local.Digest, local.Commit)
	}
	if !same {
		return errSiteDiffers
	}
	if !r.opts.json {
		r.stderr("the site serves exactly the local build\n")
	}
	return nil
}
