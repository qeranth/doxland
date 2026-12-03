package app

import (
	"context"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"text/tabwriter"

	"doxland/cli/internal/api"
	"doxland/cli/internal/config"
)

func cmdDelete(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("delete")
	var token, tokenStdin bool
	fs.BoolVar(&token, "token", false, "")
	fs.BoolVar(&tokenStdin, "token-stdin", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland delete needs exactly one paste URL or id")
	}
	if token && tokenStdin {
		return usagef("use either --token or --token-stdin")
	}
	ref, err := r.refArg(positional[0], tokenStdin)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	deleteToken := ""
	switch {
	case token || tokenStdin:
		deleteToken, err = r.secret(tokenStdin, "delete token", false)
		if err != nil {
			return err
		}
	case r.sys.Getenv("DOXLAND_DELETE_TOKEN") != "":
		deleteToken = r.sys.Getenv("DOXLAND_DELETE_TOKEN")
	case !client.HasKey():
		return usagef("anonymous pastes are deleted with their delete token: use --token, --token-stdin or DOXLAND_DELETE_TOKEN")
	}
	if deleteToken != "" && !api.ValidDeleteToken(deleteToken) {
		return api.ErrInvalidToken
	}
	if err := client.DeletePaste(ctx, ref.id, deleteToken); err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]string{"deleted": ref.id})
	}
	fmt.Fprintf(r.sys.Stdout, "deleted %s\n", ref.id)
	return nil
}

func cmdList(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("list")
	var public bool
	var limit int
	var after, kind string
	fs.BoolVar(&public, "public", false, "")
	fs.IntVar(&limit, "limit", 20, "")
	fs.StringVar(&after, "after", "", "")
	fs.StringVar(&kind, "kind", "", "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland list takes no arguments")
	}
	if limit < 1 || limit > 100 {
		return usagef("--limit must be between 1 and 100")
	}
	if kind != "" && !api.ValidKind(kind) {
		return usagef("--kind must be one of %s", strings.Join(api.Kinds, ", "))
	}
	client, err := r.client(true)
	if err != nil {
		return err
	}
	mine := client.HasKey() && !public
	if mine && kind != "" {
		return usagef("--kind filters the public archive; add --public to list it")
	}
	var page api.Page
	if mine {
		page, err = client.ListMine(ctx, after, limit)
	} else {
		page, err = client.ListPublic(ctx, after, limit, kind)
	}
	if err != nil {
		return err
	}
	if kind != "" {
		page.Items = slices.DeleteFunc(page.Items, func(p api.Paste) bool { return string(p.Kind) != kind })
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"items": page.Items, "next": page.Next})
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	fmt.Fprintln(w, "ID\tCREATED\tVISIBILITY\tKIND\tSIZE\tVIEWS\tAUTHOR\tTITLE")
	for _, p := range page.Items {
		fmt.Fprintf(w, "%s\t%s\t%s\t%s\t%s\t%d\t%s\t%s\n", singleLine(p.ID), singleLine(p.CreatedAt), singleLine(p.Visibility), kindCell(p), strconv.FormatInt(p.SizeBytes, 10), p.Views, authorCell(p), clipRunes(singleLine(titleOrUntitled(p.Title)), 60))
	}
	if err := w.Flush(); err != nil {
		return err
	}
	if page.Next != nil && cursorOK(*page.Next) {
		more := ""
		if !mine {
			more = " --public"
		}
		if kind != "" {
			more += " --kind " + kind
		}
		r.stderr("more: doxland list%s --after %s\n", more, *page.Next)
	}
	return nil
}

func kindCell(p api.Paste) string {
	switch {
	case p.Encrypted:
		return "-"
	case p.Kind == "":
		return "pending"
	case p.Kind == "code" && p.Syntax != "" && p.Syntax != "text":
		return "code:" + clipRunes(singleLine(p.Syntax), 32)
	default:
		return string(p.Kind)
	}
}

func cursorOK(cursor string) bool {
	if len(cursor) < 16 || len(cursor) > 200 {
		return false
	}
	for _, c := range cursor {
		if !(c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '_' || c == '-') {
			return false
		}
	}
	return true
}

func cmdLangs(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("langs")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland langs takes no arguments")
	}
	client, err := r.client(false)
	if err != nil {
		return err
	}
	languages, err := client.Languages(ctx)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"languages": languages})
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	for _, l := range languages {
		fmt.Fprintf(w, "%s\t%s\n", singleLine(l.ID), singleLine(l.Name))
	}
	return w.Flush()
}

const keyHintLen = len("doxland_") + 4

func keyHint(key string) string {
	if len(key) < keyHintLen {
		return "set"
	}
	return "set (" + key[:keyHintLen] + "...)"
}

func cmdConfig(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("config")
	var fromStdin bool
	fs.BoolVar(&fromStdin, "stdin", false, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) == 0 || positional[0] == "show" {
		if len(positional) > 1 {
			return usagef("doxland config show takes no arguments")
		}
		return r.showConfig()
	}
	switch positional[0] {
	case "path":
		if len(positional) != 1 {
			return usagef("doxland config path takes no arguments")
		}
		if r.opts.json {
			return r.printJSON(map[string]string{"path": r.cfgPath})
		}
		fmt.Fprintln(r.sys.Stdout, r.cfgPath)
		return nil
	case "set":
		if len(positional) < 2 {
			return usagef("doxland config set url URL, or doxland config set api-key")
		}
		return r.setConfig(positional[1], positional[2:], fromStdin)
	case "unset":
		if len(positional) != 2 {
			return usagef("doxland config unset url|api-key")
		}
		cfg := r.cfg
		switch positional[1] {
		case "url":
			cfg.URL = ""
		case "api-key":
			cfg.APIKey = ""
		default:
			return usagef("doxland config unset url|api-key")
		}
		return r.saveConfig(cfg, "removed "+positional[1])
	default:
		return usagef("unknown config action %q", singleLine(positional[0]))
	}
}

func (r *runtime) setConfig(name string, values []string, fromStdin bool) error {
	cfg := r.cfg
	switch name {
	case "url":
		if len(values) != 1 {
			return usagef("doxland config set url URL")
		}
		base, err := api.ParseBase(values[0])
		if err != nil {
			return usagef("%s", err.Error())
		}
		cfg.URL = base.String()
		return r.saveConfig(cfg, "url set to "+cfg.URL)
	case "api-key":
		if len(values) != 0 {
			return usagef("the API key is never passed as an argument; it is read from stdin or the terminal")
		}
		key, err := r.secret(fromStdin || !r.sys.StdinIsTTY, "API key", false)
		if err != nil {
			return err
		}
		if !api.ValidAPIKey(key) {
			return api.ErrInvalidAPIKey
		}
		cfg.APIKey = key
		return r.saveConfig(cfg, "api key saved")
	default:
		return usagef("doxland config set url URL, or doxland config set api-key")
	}
}

func (r *runtime) saveConfig(cfg config.Config, message string) error {
	if err := config.Save(r.cfgPath, cfg); err != nil {
		return err
	}
	r.cfg = cfg
	if r.opts.json {
		return r.printJSON(map[string]string{"result": message, "path": r.cfgPath})
	}
	fmt.Fprintln(r.sys.Stdout, message)
	return nil
}

func (r *runtime) showConfig() error {
	base, source, err := r.baseURL()
	if err != nil {
		return err
	}
	key, keySource := r.apiKey()
	keyState := "not set"
	if key != "" {
		keyState = keyHint(key)
	}
	if r.opts.json {
		return r.printJSON(map[string]any{
			"path":           r.cfgPath,
			"url":            base.String(),
			"url_source":     source,
			"api_key":        key != "",
			"api_key_source": keySource,
		})
	}
	fmt.Fprintf(r.sys.Stdout, "config file  %s\nurl          %s (%s)\napi key      %s", r.cfgPath, base.String(), source, keyState)
	if keySource != "" {
		fmt.Fprintf(r.sys.Stdout, " (%s)", keySource)
	}
	fmt.Fprintln(r.sys.Stdout)
	return nil
}
