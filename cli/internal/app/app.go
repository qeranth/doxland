package app

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/url"
	"time"

	"doxland/cli/internal/api"
	"doxland/cli/internal/config"
	"doxland/cli/internal/e2e"
)

const (
	Version    = "1.7.0"
	DefaultURL = "http://127.0.0.1:21080"
)

const (
	ExitOK          = 0
	ExitFailure     = 1
	ExitUsage       = 2
	ExitNotFound    = 3
	ExitAuth        = 4
	ExitRateLimited = 5
	ExitRejected    = 6
	ExitUnavailable = 7
	ExitCrypto      = 8
)

const (
	minTimeout     = time.Second
	maxTimeout     = time.Hour
	defaultTimeout = 60 * time.Second
	defaultRetries = 2
)

type IO struct {
	Stdin       io.Reader
	Stdout      io.Writer
	Stderr      io.Writer
	StdinIsTTY  bool
	StdoutIsTTY bool
	StderrIsTTY bool
	Prompt      func(prompt string) (string, error)
	Getenv      func(name string) string
	ConfigPath  func() (string, error)
	RetryDelay  time.Duration
	Width       func() int
}

type usageError struct{ msg string }

func (e *usageError) Error() string { return e.msg }

func usagef(format string, args ...any) error {
	return &usageError{msg: fmt.Sprintf(format, args...)}
}

type common struct {
	url     string
	json    bool
	timeout time.Duration
	retries int
}

func (c *common) register(fs *flag.FlagSet, defaults common) {
	fs.StringVar(&c.url, "url", defaults.url, "")
	fs.BoolVar(&c.json, "json", defaults.json, "")
	fs.DurationVar(&c.timeout, "timeout", defaults.timeout, "")
	fs.IntVar(&c.retries, "retries", defaults.retries, "")
}

func (c *common) validate() error {
	if c.timeout < minTimeout || c.timeout > maxTimeout {
		return usagef("--timeout must be between 1s and 1h")
	}
	if c.retries < 0 || c.retries > api.MaxRetries {
		return usagef("--retries must be between 0 and %d", api.MaxRetries)
	}
	return nil
}

type runtime struct {
	sys     IO
	opts    common
	cfg     config.Config
	cfgPath string
	cmd     *commandDoc
	flags   *flag.FlagSet
}

func newFlagSet(name string) *flag.FlagSet {
	fs := flag.NewFlagSet(name, flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	return fs
}

func (r *runtime) newFlags(name string) *flag.FlagSet {
	fs := newFlagSet(name)
	r.opts.register(fs, r.opts)
	r.flags = fs
	return fs
}

func parseArgs(fs *flag.FlagSet, args []string) ([]string, error) {
	var positional []string
	for {
		if err := fs.Parse(args); err != nil {
			return nil, err
		}
		rest := fs.Args()
		consumed := len(args) - len(rest)
		if consumed > 0 && args[consumed-1] == "--" {
			return append(positional, rest...), nil
		}
		if len(rest) == 0 {
			return positional, nil
		}
		positional = append(positional, rest[0])
		args = rest[1:]
	}
}

func (r *runtime) parse(fs *flag.FlagSet, args []string) ([]string, error) {
	positional, err := parseArgs(fs, args)
	if err != nil {
		if isHelp(err) {
			return nil, err
		}
		return nil, flagError(err, r.cmd)
	}
	if err := r.opts.validate(); err != nil {
		return nil, err
	}
	return positional, nil
}

func (r *runtime) baseURL() (*url.URL, string, error) {
	raw, source := r.opts.url, "flag"
	if raw == "" {
		raw, source = r.sys.Getenv("DOXLAND_URL"), "env"
	}
	if raw == "" {
		raw, source = r.cfg.URL, "config"
	}
	if raw == "" {
		raw, source = DefaultURL, "default"
	}
	u, err := api.ParseBase(raw)
	if err != nil {
		return nil, source, usagef("%s (from %s)", err.Error(), source)
	}
	return u, source, nil
}

func (r *runtime) apiKey() (string, string) {
	if key := r.sys.Getenv("DOXLAND_API_KEY"); key != "" {
		return key, "env"
	}
	if r.cfg.APIKey != "" {
		return r.cfg.APIKey, "config"
	}
	return "", ""
}

func (r *runtime) configure(c *api.Client) *api.Client {
	c.SetRetries(r.opts.retries, r.sys.RetryDelay)
	return c
}

func (r *runtime) client(withKey bool) (*api.Client, error) {
	base, _, err := r.baseURL()
	if err != nil {
		return nil, err
	}
	key := ""
	if withKey {
		key, _ = r.apiKey()
	}
	c, err := api.New(base, key, r.opts.timeout)
	if err != nil {
		return nil, err
	}
	return r.configure(c), nil
}

func (r *runtime) clientFor(origin *url.URL) (*api.Client, error) {
	base, _, err := r.baseURL()
	if err != nil {
		return nil, err
	}
	if origin == nil || api.SameOrigin(origin, base) {
		return r.client(true)
	}
	c, err := api.New(origin, "", r.opts.timeout)
	if err != nil {
		return nil, err
	}
	return r.configure(c), nil
}

func (r *runtime) printJSON(v any) error {
	return encodeJSON(r.sys.Stdout, v, true)
}

func (r *runtime) stderr(format string, args ...any) {
	fmt.Fprintf(r.sys.Stderr, format, args...)
}

func needsConfig(command string, rest []string) bool {
	switch command {
	case "help", "version", "completion", "man":
		return false
	case "config":
		return len(rest) == 0 || rest[0] != "path"
	default:
		return true
	}
}

func needsConfigPath(command string) bool {
	switch command {
	case "help", "version", "completion", "man":
		return false
	default:
		return true
	}
}

func Run(ctx context.Context, args []string, sys IO) int {
	global := newFlagSet("doxland")
	opts := common{timeout: defaultTimeout, retries: defaultRetries}
	opts.register(global, opts)
	if err := global.Parse(args); err != nil {
		if isHelp(err) {
			fmt.Fprint(sys.Stdout, usageText())
			return ExitOK
		}
		return report(sys, opts.json, flagError(err, nil))
	}
	if err := opts.validate(); err != nil {
		return report(sys, opts.json, err)
	}
	rest := global.Args()
	if len(rest) == 0 {
		fmt.Fprint(sys.Stderr, usageText())
		return ExitUsage
	}
	name, rest := rest[0], rest[1:]
	cmd, ok := commands[name]
	if !ok {
		msg := fmt.Sprintf("unknown command %q", api.Printable(clipRunes(name, 64)))
		if s := suggest(name, commandNames()); s != "" {
			msg += " (did you mean " + s + "?)"
		}
		return report(sys, opts.json, &usageError{msg: msg})
	}
	r := &runtime{sys: sys, opts: opts, cmd: cmd}
	if needsConfigPath(name) {
		path, err := sys.ConfigPath()
		if err != nil {
			return report(sys, opts.json, err)
		}
		r.cfgPath = path
	}
	if needsConfig(name, rest) {
		cfg, err := config.Load(r.cfgPath)
		if err != nil {
			return report(sys, opts.json, err)
		}
		r.cfg = cfg
	}
	if err := cmd.run(ctx, r, rest); err != nil {
		if isHelp(err) {
			fmt.Fprint(sys.Stdout, commandUsage(cmd))
			return ExitOK
		}
		return report(sys, r.opts.json, err)
	}
	return ExitOK
}

type handlerFunc func(ctx context.Context, r *runtime, args []string) error

func ExitCode(err error) int {
	var usage *usageError
	if errors.As(err, &usage) {
		return ExitUsage
	}
	var apiErr *api.Error
	if errors.As(err, &apiErr) {
		switch {
		case apiErr.Status == 404 || apiErr.Status == 410:
			return ExitNotFound
		case apiErr.Status == 401 || apiErr.Status == 403:
			return ExitAuth
		case apiErr.Status == 429:
			return ExitRateLimited
		case apiErr.Status >= 500:
			return ExitUnavailable
		case apiErr.Status >= 400:
			return ExitRejected
		default:
			return ExitFailure
		}
	}
	var transport *api.TransportError
	if errors.As(err, &transport) {
		return ExitUnavailable
	}
	var sealErr *e2e.Error
	if errors.As(err, &sealErr) {
		if sealErr.Public() == "bad_input" {
			return ExitUsage
		}
		return ExitCrypto
	}
	if errors.Is(err, errNoKey) || errors.Is(err, errBadKeyRef) {
		return ExitCrypto
	}
	for _, inputErr := range []error{api.ErrInvalidID, api.ErrInvalidAPIKey, api.ErrInvalidToken, api.ErrInvalidCursor, api.ErrInvalidKind, api.ErrInvalidRevision, api.ErrInvalidPage, api.ErrInsecureKey, api.ErrInsecureSecret, config.ErrPermissions} {
		if errors.Is(err, inputErr) {
			return ExitUsage
		}
	}
	return ExitFailure
}

func report(sys IO, asJSON bool, err error) int {
	code := ExitCode(err)
	message := api.Printable(err.Error())
	advice := hint(err)
	if asJSON {
		body := map[string]any{"message": message, "exit_code": code}
		var apiErr *api.Error
		if errors.As(err, &apiErr) {
			body["status"] = apiErr.Status
			body["code"] = apiErr.Code
			if apiErr.RetryAfter > 0 {
				body["retry_after"] = apiErr.RetryAfter
			}
			if len(apiErr.Fields) > 0 {
				body["fields"] = apiErr.Fields
			}
			if apiErr.RequestID != "" {
				body["request_id"] = apiErr.RequestID
			}
		}
		var te *api.TransportError
		if errors.As(err, &te) {
			body["transport"] = te.Kind
		}
		if advice != "" {
			body["hint"] = advice
		}
		_ = encodeJSON(sys.Stderr, map[string]any{"error": body}, false)
		return code
	}
	fmt.Fprintf(sys.Stderr, "doxland: %s\n", message)
	if advice != "" {
		fmt.Fprintf(sys.Stderr, "hint: %s\n", advice)
	}
	if code == ExitUsage && advice == "" {
		fmt.Fprintln(sys.Stderr, "run doxland help for usage")
	}
	return code
}

func cmdVersion(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("version")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland version takes no arguments")
	}
	if r.opts.json {
		return r.printJSON(map[string]string{"version": Version, "user_agent": api.UserAgent})
	}
	fmt.Fprintf(r.sys.Stdout, "doxland %s\n", Version)
	return nil
}

func cmdHelp(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("help")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	switch len(positional) {
	case 0:
		fmt.Fprint(r.sys.Stdout, usageText())
		return nil
	case 1:
		cmd, ok := commands[positional[0]]
		if !ok {
			msg := fmt.Sprintf("no help for %q", api.Printable(clipRunes(positional[0], 64)))
			if s := suggest(positional[0], commandNames()); s != "" {
				msg += " (did you mean " + s + "?)"
			}
			return &usageError{msg: msg}
		}
		fmt.Fprint(r.sys.Stdout, commandUsage(cmd))
		return nil
	default:
		return usagef("doxland help takes at most one command")
	}
}

func cmdCompletion(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("completion")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland completion needs one shell: bash, zsh or fish")
	}
	var script string
	switch positional[0] {
	case "bash":
		script = bashCompletion()
	case "zsh":
		script = zshCompletion()
	case "fish":
		script = fishCompletion()
	default:
		return usagef("unsupported shell %q: use bash, zsh or fish", api.Printable(clipRunes(positional[0], 32)))
	}
	_, err = io.WriteString(r.sys.Stdout, script)
	return err
}

func cmdMan(_ context.Context, r *runtime, args []string) error {
	fs := r.newFlags("man")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland man takes no arguments")
	}
	_, err = io.WriteString(r.sys.Stdout, manPage())
	return err
}

func cmdPing(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("ping")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland ping takes no arguments")
	}
	client, err := r.client(true)
	if err != nil {
		return err
	}
	started := time.Now()
	if err := client.Health(ctx); err != nil {
		return err
	}
	elapsed := time.Since(started)
	keyState := "not set"
	if client.HasKey() {
		if _, err := client.ListMine(ctx, "", 1); err != nil {
			return err
		}
		keyState = "accepted"
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"url": client.Base().String(), "status": "ok", "latency_ms": elapsed.Milliseconds(), "api_key": keyState})
	}
	fmt.Fprintf(r.sys.Stdout, "%s ok (%d ms), api key %s\n", client.Base().String(), elapsed.Milliseconds(), keyState)
	return nil
}
