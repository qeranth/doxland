package app

import (
	"errors"
	"net/url"
	"path/filepath"
	"regexp"
	"strings"

	"doxland/cli/internal/api"
	"doxland/cli/internal/e2e"
)

type pasteRef struct {
	id       string
	origin   *url.URL
	fragment *e2e.Fragment
	keyItem  bool
	linkErr  error
}

var (
	refPath        = regexp.MustCompile(`^/(?:p|raw)/([0-9A-Za-z]{12})(?:/[A-Za-z0-9/_-]*)?$`)
	collectionPath = regexp.MustCompile(`^/c/([0-9A-Za-z]{12})/?$`)
	secretItems    = map[string]bool{"k": true, "k2": true, "p2": true, "h2": true}
	errBadRef      = errors.New("expected a paste id (12 letters and digits) or a paste URL")
	errBadColl     = errors.New("expected a collection id (12 letters and digits) or a collection URL")
	errNoKey       = errors.New("this paste is end-to-end encrypted and the URL has no key (#k2=, #p2= or #k=)")
	errBadKeyRef   = errors.New("the key part of the URL is malformed or incomplete")
)

func originOf(raw string, path *regexp.Regexp, fail error) (*url.URL, string, string, error) {
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" || u.User != nil || u.Opaque != "" || u.RawQuery != "" {
		return nil, "", "", usagef("%s", fail.Error())
	}
	m := path.FindStringSubmatch(u.EscapedPath())
	if m == nil {
		return nil, "", "", usagef("%s", fail.Error())
	}
	return &url.URL{Scheme: strings.ToLower(u.Scheme), Host: strings.ToLower(u.Host)}, m[1], u.EscapedFragment(), nil
}

func parseRef(raw string) (pasteRef, error) {
	if api.ValidID(raw) {
		return pasteRef{id: raw}, nil
	}
	origin, id, fragment, err := originOf(raw, refPath, errBadRef)
	if err != nil {
		return pasteRef{}, err
	}
	ref := pasteRef{id: id, origin: origin}
	for _, item := range strings.Split(fragment, "&") {
		name, _, _ := strings.Cut(item, "=")
		ref.keyItem = ref.keyItem || secretItems[name]
	}
	if !ref.keyItem {
		return ref, nil
	}
	parsed, err := e2e.ParseFragment(fragment)
	if err != nil {
		ref.linkErr = errBadKeyRef
		return ref, nil
	}
	ref.fragment = parsed
	return ref, nil
}

func (p pasteRef) link() (*e2e.Fragment, error) {
	switch {
	case p.linkErr != nil:
		return nil, p.linkErr
	case p.fragment == nil:
		return &e2e.Fragment{}, nil
	default:
		return p.fragment, nil
	}
}

func parseCollectionRef(raw string) (*url.URL, string, error) {
	if api.ValidID(raw) {
		return nil, raw, nil
	}
	origin, id, fragment, err := originOf(raw, collectionPath, errBadColl)
	if err != nil || fragment != "" {
		return nil, "", usagef("%s", errBadColl.Error())
	}
	return origin, id, nil
}

func (r *runtime) refArg(arg string, stdinTaken bool) (pasteRef, error) {
	if arg != "-" {
		return parseRef(arg)
	}
	if stdinTaken {
		return pasteRef{}, usagef("stdin can only be read once: read the secret from the terminal or pass the paste URL as an argument")
	}
	line, err := readLine(r.sys.Stdin)
	if err != nil {
		return pasteRef{}, usagef("could not read the paste URL from stdin")
	}
	return parseRef(strings.TrimSpace(line))
}

var extensionSyntax = map[string]string{
	".sh":       "bash",
	".bash":     "bash",
	".zsh":      "bash",
	".bat":      "batch",
	".cmd":      "batch",
	".c":        "c",
	".h":        "c",
	".clj":      "clojure",
	".cljs":     "clojure",
	".edn":      "clojure",
	".cpp":      "cpp",
	".cc":       "cpp",
	".cxx":      "cpp",
	".hpp":      "cpp",
	".hh":       "cpp",
	".hxx":      "cpp",
	".cs":       "csharp",
	".css":      "css",
	".d":        "d",
	".diff":     "diff",
	".patch":    "diff",
	".erl":      "erlang",
	".hrl":      "erlang",
	".go":       "go",
	".groovy":   "groovy",
	".gradle":   "groovy",
	".hs":       "haskell",
	".html":     "html",
	".htm":      "html",
	".java":     "java",
	".js":       "javascript",
	".mjs":      "javascript",
	".cjs":      "javascript",
	".json":     "json",
	".tex":      "latex",
	".lisp":     "lisp",
	".el":       "lisp",
	".lsp":      "lisp",
	".lua":      "lua",
	".mk":       "makefile",
	".md":       "markdown",
	".markdown": "markdown",
	".mm":       "objc",
	".ml":       "ocaml",
	".mli":      "ocaml",
	".pas":      "pascal",
	".pl":       "perl",
	".pm":       "perl",
	".php":      "php",
	".py":       "python",
	".pyw":      "python",
	".r":        "r",
	".rb":       "ruby",
	".rs":       "rust",
	".scala":    "scala",
	".sql":      "sql",
	".tcl":      "tcl",
	".xml":      "xml",
	".xsd":      "xml",
	".xsl":      "xml",
	".yaml":     "yaml",
	".yml":      "yaml",
}

func syntaxFor(path string) string {
	base := filepath.Base(path)
	if base == "Makefile" || base == "makefile" || base == "GNUmakefile" {
		return "makefile"
	}
	if syntax, ok := extensionSyntax[strings.ToLower(filepath.Ext(base))]; ok {
		return syntax
	}
	return "text"
}
