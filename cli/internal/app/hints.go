package app

import (
	"errors"
	"flag"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"doxland/cli/internal/api"
	"doxland/cli/internal/config"
	"doxland/cli/internal/e2e"
	"doxland/cli/internal/pow"
)

var codeHints = map[string]string{
	"unauthorized":               "check the API key: doxland config set api-key, or DOXLAND_API_KEY",
	"invalid_api_key":            "check the API key: doxland config set api-key, or DOXLAND_API_KEY",
	"forbidden":                  "this API key may not do that",
	"banned":                     "this account or address is banned from creating content",
	"delete_token_invalid":       "the delete token does not match this paste",
	"burn_confirmation_required": "run again with --burn to read and destroy the paste",
	"pow_invalid":                "the proof of work expired or was already used; run the command again",
	"pow_required":               "anonymous pastes need a proof of work; do not use --no-pow, or use an API key",
	"not_found":                  "check the paste id or URL",
	"gone":                       "the paste expired or was deleted",
	"rate_limited":               "slow down and try again after the time shown",
	"payload_too_large":          "the content is larger than the server accepts",
	"blocked_content":            "this content was blocked by the site's moderation",
	"validation_failed":          "the server refused one of the fields shown in brackets",
	"service_unavailable":        "the server is temporarily unavailable; try again shortly",
	"idempotency_key_mismatch":   "the retry did not match the first attempt; run the command again",
	"idempotency_in_progress":    "the same paste is still being created; try again in a moment",
	"invalid_cursor":             "the --after cursor is stale; start again without it",
	"view_confirmation_required": "run again with --burn to read the paste; it uses one of its views",
	"revision_conflict":          "the paste changed since it was read; check doxland history and edit again",
	"no_change":                  "the edit changes nothing",
	"not_editable":               "only active pastes that are not burn-after-read or view-limited can be edited, up to 100 revisions",
	"not_forkable":               "burn-after-read and view-limited pastes cannot be forked",
	"not_diffable":               "encrypted pastes are compared in the browser, where the key is",
	"limit_reached":              "the limit has been reached; a paste with 100 revisions can be forked instead",
	"invalid_transition":         "the current revision cannot be removed; edit the paste instead",
	"keys_unavailable":           "the key service is sealed; it is unsealed by an operator, try again later",
}

var transportHints = map[string]string{
	"refused":  "nothing is listening at the server URL; check --url, DOXLAND_URL or doxland config",
	"connect":  "the server could not be reached; check the URL and your network",
	"dns":      "check the host name in the server URL",
	"tls_cert": "the certificate is not valid for this host; check the URL (the client never skips verification)",
	"tls":      "the server may not speak TLS; check http:// versus https:// in the URL",
	"timeout":  "the server did not answer in time; try again or raise --timeout",
	"reset":    "the connection dropped; try again",
}

func hint(err error) string {
	var apiErr *api.Error
	if errors.As(err, &apiErr) {
		if apiErr.Code == "unexpected_redirect" {
			if apiErr.Redirect != "" {
				return "the server redirects to " + apiErr.Redirect + "; use --url " + apiErr.Redirect
			}
			return "the server URL redirects elsewhere; use the final URL with --url"
		}
		if h := rankHint(apiErr); h != "" {
			return h
		}
		if h, ok := codeHints[apiErr.Code]; ok {
			return h
		}
		switch {
		case apiErr.Status == 401:
			return codeHints["unauthorized"]
		case apiErr.Status == 413:
			return codeHints["payload_too_large"]
		case apiErr.Status == 429:
			return codeHints["rate_limited"]
		case apiErr.Status >= 500:
			return codeHints["service_unavailable"]
		}
		return ""
	}
	var te *api.TransportError
	if errors.As(err, &te) {
		return transportHints[te.Kind]
	}
	switch {
	case errors.Is(err, config.ErrPermissions):
		return "chmod 600 the file shown by doxland config path"
	case errors.Is(err, errNoKey), errors.Is(err, errBadKeyRef), errors.Is(err, e2e.ErrKeyMissing), errors.Is(err, e2e.ErrLink):
		return "use the complete URL as printed by doxland paste, including the part after #"
	case errors.Is(err, e2e.ErrPassphraseRequired):
		return "use --passphrase or --passphrase-stdin"
	case errors.Is(err, e2e.ErrPassphraseShort):
		return "choose a passphrase of at least 12 characters, or drop --passphrase-only"
	case errors.Is(err, e2e.ErrMemory):
		return "the paste's Argon2id cost needs more free memory than this machine has now"
	case e2e.PublicClass(err) == "failed":
		return "the key or passphrase is wrong, or the paste was modified"
	case errors.Is(err, api.ErrInsecureKey), errors.Is(err, api.ErrInsecureSecret):
		return "use an https:// server URL"
	case errors.Is(err, pow.ErrExhausted), errors.Is(err, errChallengeExpired):
		return "the proof of work did not finish in time; run the command again"
	}
	return ""
}

func hasCode(e *api.Error, field, code string) bool {
	return slices.Contains(e.Fields[field], code)
}

func rankHint(e *api.Error) string {
	switch {
	case hasCode(e, "content", "e2e_required"), hasCode(e, "password", "e2e_required"):
		return "unlisted, private, password, burn and view-limited pastes must be end-to-end encrypted; this client (doxland 1.7) does that by itself, so update any other tool you used"
	case hasCode(e, "visibility", "e2e_not_public"):
		return "an encrypted paste can never be public; publish a copy with doxland fork --public"
	case hasCode(e, "visibility", "narrowing_requires_new_paste"):
		return "a public paste cannot become protected; make a protected copy with doxland fork --unlisted"
	case hasCode(e, "expiry", "rank_required"):
		if e.Meta != nil && len(e.Meta.Expiries) > 0 {
			return "this account may use --expire " + strings.Join(e.Meta.Expiries, ", ") + "; never comes with the rich and elite ranks"
		}
		return "this --expire needs a paid rank; doxland whoami shows the values this account may use"
	case hasCode(e, "content", "too_long"):
		if e.Meta != nil && e.Meta.ContentLimit > 0 {
			return "this account may paste up to " + humanBytes(e.Meta.ContentLimit) + "; doxland whoami shows its limits"
		}
		return "the content is larger than this account may paste; doxland whoami shows its limits"
	case hasCode(e, "revisions", "rank_limit"):
		return "this account's revision limit for one paste is reached; fork the paste, or see doxland whoami"
	case e.Status == 403 && e.Reason == "rank_required":
		return "this needs the elite rank; doxland whoami shows the account's rank"
	}
	return ""
}

func distance(a, b string) int {
	ra, rb := []rune(a), []rune(b)
	rows := make([][]int, len(ra)+1)
	for i := range rows {
		rows[i] = make([]int, len(rb)+1)
		rows[i][0] = i
	}
	for j := range rows[0] {
		rows[0][j] = j
	}
	for i := 1; i <= len(ra); i++ {
		for j := 1; j <= len(rb); j++ {
			cost := 1
			if ra[i-1] == rb[j-1] {
				cost = 0
			}
			rows[i][j] = min(rows[i-1][j]+1, rows[i][j-1]+1, rows[i-1][j-1]+cost)
			if i > 1 && j > 1 && ra[i-1] == rb[j-2] && ra[i-2] == rb[j-1] {
				rows[i][j] = min(rows[i][j], rows[i-2][j-2]+1)
			}
		}
	}
	return rows[len(ra)][len(rb)]
}

func suggest(word string, candidates []string) string {
	if word == "" || len(word) > 64 {
		return ""
	}
	lower := strings.ToLower(word)
	limit := 2
	if len([]rune(word)) <= 3 {
		limit = 1
	}
	best, bestDist := "", limit+1
	for _, c := range candidates {
		d := distance(lower, c)
		if strings.HasPrefix(c, lower) && len(word) >= 3 {
			d = min(d, 1)
		}
		if d < bestDist {
			best, bestDist = c, d
		}
	}
	return best
}

func flagError(err error, cmd *commandDoc) error {
	msg := err.Error()
	if rest, ok := strings.CutPrefix(msg, "flag provided but not defined: "); ok {
		name := strings.TrimLeft(rest, "-")
		where := "doxland"
		candidates := make([]string, 0, len(commonFlags))
		for _, f := range commonFlags {
			candidates = append(candidates, f.name)
		}
		if cmd != nil {
			where = "doxland " + cmd.name
			candidates = cmd.flagNames()
		}
		text := fmt.Sprintf("unknown flag --%s for %s", api.Printable(clipRunes(name, 64)), where)
		if s := suggest(name, candidates); s != "" {
			text += " (did you mean --" + s + "?)"
		}
		return &usageError{msg: text}
	}
	if rest, ok := strings.CutPrefix(msg, "flag needs an argument: "); ok {
		name := strings.TrimLeft(rest, "-")
		return usagef("--%s needs a value%s", api.Printable(clipRunes(name, 64)), flagHelp(cmd, name))
	}
	for _, prefix := range []string{"invalid value ", "invalid boolean value "} {
		rest, ok := strings.CutPrefix(msg, prefix)
		if !ok {
			continue
		}
		quoted, qerr := strconv.QuotedPrefix(rest)
		if qerr != nil {
			break
		}
		after := strings.TrimPrefix(strings.TrimPrefix(rest[len(quoted):], " for flag "), " for ")
		name, _, _ := strings.Cut(strings.TrimLeft(after, "-"), ":")
		return usagef("invalid value for --%s%s", api.Printable(clipRunes(name, 64)), flagHelp(cmd, name))
	}
	return &usageError{msg: api.Printable(msg)}
}

func flagHelp(cmd *commandDoc, name string) string {
	if cmd == nil {
		for _, f := range commonFlags {
			if f.name == name {
				return ": " + f.help
			}
		}
		return ""
	}
	if f, ok := cmd.flag(name); ok {
		return ": " + f.help
	}
	return ""
}

func isHelp(err error) bool {
	return errors.Is(err, flag.ErrHelp)
}
