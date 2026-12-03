package gateway

import (
	"strings"
)

type access int

const (
	accessForm access = iota
	accessRead
	accessWrite
	accessPut
)

const (
	tgHookPath   = "/tg/hook"
	limitTgHook  = 256 << 10
	orderRefSize = 16
	uuidSize     = 36
	tokenSize    = 43
	maxSeqDigits = 19
)

type segment struct {
	match   func(string) bool
	literal bool
}

var segments = map[string]segment{
	"product":         {match: oneOf("rich", "elite", "upgrade")},
	"ref":             {match: isOrderRef},
	"dashed":          {match: isDashedOrderRef},
	"uuid":            {match: isUUID},
	"cursor":          {match: isCursor},
	"seq":             {match: isSeq},
	"token":           {match: isPreviewToken},
	"paste":           {match: isPasteID},
	"network":         {match: oneOf("bitcoin", "litecoin", "ethereum", "bsc", "polygon", "arbitrum", "base", "tron", "solana", "ton")},
	"rank":            {match: oneOf("rich", "elite")},
	"order_state":     {match: oneOf("open", "underpaid", "review", "fulfilled", "expired", "cancelled", "credited", "refunded", "reversed")},
	"transfer_state":  {match: oneOf("seen", "final", "orphaned", "reversed", "dust")},
	"review_state":    {match: oneOf("open", "waiting_customer", "auto", "resolved")},
	"channel_state":   {match: oneOf("tracking", "queued", "live", "retracting", "retracted", "skipped", "dropped")},
	"order_action":    {match: oneOf("cancel", "remainder", "claim", "stars-link"), literal: true},
	"suppression":     {match: oneOf("suppress", "unsuppress"), literal: true},
	"chain":           {match: oneOf("pay", "tg"), literal: true},
	"username":        {match: isUsername},
	"week":            {match: isWeek},
	"badge":           {match: isCode},
	"report_target":   {match: oneOf("paste", "comment", "collection", "user")},
	"relation":        {match: oneOf("follow", "unfollow", "block", "unblock"), literal: true},
	"entry_verdict":   {match: oneOf("disqualify", "requalify"), literal: true},
	"votes_action":    {match: oneOf("release", "void"), literal: true},
	"people":          {match: oneOf("followers", "following", "friends"), literal: true},
	"tag":             {match: isCrewTag},
	"peer":            {match: isPeer},
	"day":             {match: isDay},
	"att":             {match: isAttID},
	"position":        {match: isPosition},
	"variant":         {match: oneOf("thumb", "medium", "display", "full"), literal: true},
	"crew_action":     {match: oneOf("join", "ask", "leave", "invite", "transfer", "delete"), literal: true},
	"request_action":  {match: oneOf("accept", "decline"), literal: true},
	"member_action":   {match: oneOf("role", "remove"), literal: true},
	"message_action":  {match: oneOf("accept", "decline", "mute", "unmute", "delete"), literal: true},
	"photo_action":    {match: oneOf("approve", "remove"), literal: true},
	"crew_moderation": {match: oneOf("reset-name", "reset-tag", "hide", "unhide", "remove"), literal: true},
	"friend_action":   {match: oneOf("request", "cancel", "accept", "decline", "remove"), literal: true},
	"gid":             {match: isGroupID},
	"group_action":    {match: oneOf("mute", "unmute"), literal: true},
	"suspension":      {match: oneOf("suspend", "lift"), literal: true},
	"crew_status":     {match: oneOf("held", "hidden", "reported"), literal: true},
	"tag_prefix":      {match: isTagPrefix},
}

type pageTemplate struct {
	path   string
	access access
}

var templateParts = func() [][]string {
	out := make([][]string, len(pageTemplates))
	for i, t := range pageTemplates {
		out[i] = strings.Split(t.path, "/")[1:]
	}
	return out
}()

var pageTemplates = []pageTemplate{
	{"/ranks", accessRead},
	{"/ranks/buy/{product}", accessForm},
	{"/ranks/orders/{ref}", accessRead},
	{"/ranks/orders/{dashed}", accessRead},
	{"/ranks/orders/{ref}/status", accessRead},
	{"/ranks/orders/{ref}/{order_action}", accessWrite},
	{"/account/rank", accessRead},
	{"/account/rank/orders", accessRead},
	{"/account/rank/orders/after/{cursor}", accessRead},
	{"/account/rank/credit", accessRead},
	{"/account/rank/credit/after/{cursor}", accessRead},
	{"/account/telegram", accessRead},
	{"/account/telegram/link", accessWrite},
	{"/account/telegram/state", accessRead},
	{"/account/telegram/unlink", accessWrite},
	{"/account/telegram/visibility", accessWrite},
	{"/account/telegram/widget", accessForm},
	{"/account/showcase", accessRead},
	{"/account/showcase/bio", accessWrite},
	{"/account/showcase/bio/delete", accessWrite},
	{"/account/showcase/pins", accessWrite},
	{"/admin/payments", accessRead},
	{"/admin/payments/health", accessRead},
	{"/admin/payments/orders", accessRead},
	{"/admin/payments/orders/after/{cursor}", accessRead},
	{"/admin/payments/orders/status/{order_state}", accessRead},
	{"/admin/payments/orders/status/{order_state}/after/{cursor}", accessRead},
	{"/admin/payments/orders/{ref}", accessRead},
	{"/admin/payments/orders/{ref}/refund", accessWrite},
	{"/admin/payments/transfers", accessRead},
	{"/admin/payments/transfers/after/{cursor}", accessRead},
	{"/admin/payments/transfers/status/{transfer_state}", accessRead},
	{"/admin/payments/transfers/status/{transfer_state}/after/{cursor}", accessRead},
	{"/admin/payments/transfers/{uuid}", accessRead},
	{"/admin/payments/review", accessRead},
	{"/admin/payments/review/after/{cursor}", accessRead},
	{"/admin/payments/review/status/{review_state}", accessRead},
	{"/admin/payments/review/status/{review_state}/after/{cursor}", accessRead},
	{"/admin/payments/review/{uuid}", accessRead},
	{"/admin/payments/review/{uuid}/resolve", accessWrite},
	{"/admin/payments/stars", accessRead},
	{"/admin/payments/stars/after/{cursor}", accessRead},
	{"/admin/payments/stars/{uuid}", accessRead},
	{"/admin/payments/stars/{uuid}/refund", accessWrite},
	{"/admin/payments/ledger", accessRead},
	{"/admin/payments/ledger/after/{cursor}", accessRead},
	{"/admin/payments/ledger/verify", accessWrite},
	{"/admin/payments/prices", accessRead},
	{"/admin/payments/prices/preview", accessWrite},
	{"/admin/payments/prices/preview/{token}", accessRead},
	{"/admin/payments/prices/preview/{token}/apply", accessWrite},
	{"/admin/payments/networks", accessRead},
	{"/admin/payments/watchers/{network}/rescan", accessWrite},
	{"/admin/ranks", accessRead},
	{"/admin/ranks/after/{cursor}", accessRead},
	{"/admin/ranks/{rank}", accessRead},
	{"/admin/ranks/{rank}/after/{cursor}", accessRead},
	{"/admin/channel", accessRead},
	{"/admin/channel/after/{cursor}", accessRead},
	{"/admin/channel/state/{channel_state}", accessRead},
	{"/admin/channel/state/{channel_state}/after/{cursor}", accessRead},
	{"/admin/channel/pastes/{paste}/{suppression}", accessWrite},
	{"/admin/audit/{chain}", accessRead},
	{"/admin/audit/{chain}/before/{seq}", accessRead},
	{"/browse", accessRead},
	{"/browse/after/{cursor}", accessRead},
	{"/best", accessRead},
	{"/best/{week}", accessRead},
	{"/following", accessRead},
	{"/following/after/{cursor}", accessRead},
	{"/random", accessRead},
	{"/p/{paste}/next", accessRead},
	{"/p/{paste}/react", accessWrite},
	{"/comments/{uuid}/react", accessWrite},
	{"/u/{username}/{relation}", accessWrite},
	{"/u/{username}/report", accessForm},
	{"/u/{username}/{people}", accessRead},
	{"/u/{username}/{people}/after/{cursor}", accessRead},
	{"/contest", accessRead},
	{"/contest/{week}", accessRead},
	{"/contest/{week}/enter", accessForm},
	{"/contest/{week}/withdraw", accessWrite},
	{"/contest/{week}/vote", accessWrite},
	{"/contests", accessRead},
	{"/contests/after/{cursor}", accessRead},
	{"/tools/banner", accessRead},
	{"/keyboard", accessRead},
	{"/prefs/theme", accessWrite},
	{"/prefs/keys", accessWrite},
	{"/j/recent", accessRead},
	{"/j/peek/{paste}", accessRead},
	{"/inbox", accessRead},
	{"/inbox/after/{cursor}", accessRead},
	{"/inbox/read", accessWrite},
	{"/inbox/count", accessRead},
	{"/account/notifications", accessForm},
	{"/account/security", accessRead},
	{"/account/blocked", accessRead},
	{"/account/blocked/after/{cursor}", accessRead},
	{"/account/badges", accessRead},
	{"/account/showcase/banner", accessWrite},
	{"/account/showcase/banner/delete", accessWrite},
	{"/admin", accessRead},
	{"/admin/numbers", accessRead},
	{"/admin/contests", accessRead},
	{"/admin/contests/{week}", accessRead},
	{"/admin/contests/{week}/theme", accessWrite},
	{"/admin/contests/{week}/entries/{paste}/{entry_verdict}", accessWrite},
	{"/admin/contests/{week}/votes/{votes_action}", accessWrite},
	{"/admin/reports/target/{report_target}", accessRead},
	{"/admin/users/{username}/badges/{badge}/revoke", accessWrite},
	{"/live", accessRead},
	{"/live/after/{cursor}", accessRead},
	{"/j/live/after/{seq}", accessRead},
	{"/today", accessRead},
	{"/today/{day}", accessRead},
	{"/days", accessRead},
	{"/days/after/{cursor}", accessRead},
	{"/crews/new", accessForm},
	{"/crew/{tag}", accessRead},
	{"/crew/{tag}/after/{cursor}", accessRead},
	{"/crew/{tag}/members", accessRead},
	{"/crew/{tag}/report", accessForm},
	{"/crew/{tag}/settings", accessForm},
	{"/crew/{tag}/{crew_action}", accessWrite},
	{"/crew/{tag}/invites/{username}/cancel", accessWrite},
	{"/crew/{tag}/requests/{username}/{request_action}", accessWrite},
	{"/crew/{tag}/members/{username}/{member_action}", accessWrite},
	{"/messages", accessRead},
	{"/messages/after/{cursor}", accessRead},
	{"/messages/requests", accessRead},
	{"/messages/requests/after/{cursor}", accessRead},
	{"/messages/new", accessForm},
	{"/messages/{peer}", accessRead},
	{"/messages/{peer}/report", accessForm},
	{"/messages/{peer}/{message_action}", accessWrite},
	{"/account/messages", accessForm},
	{"/account/messages/devices/{uuid}/remove", accessWrite},
	{"/account/crew", accessForm},
	{"/account/style", accessWrite},
	{"/uploads", accessWrite},
	{"/uploads/{uuid}/discard", accessWrite},
	{"/p/{paste}/report/photo/{att}", accessForm},
	{"/p/{paste}/photos/{position}/{variant}", accessRead},
	{"/p/{paste}/vault-entry", accessPut},
	{"/admin/photos", accessRead},
	{"/admin/photos/after/{cursor}", accessRead},
	{"/admin/photos/{paste}/{position}", accessRead},
	{"/admin/photos/{paste}/{position}/{variant}", accessRead},
	{"/admin/photos/{paste}/{position}/{photo_action}", accessWrite},
	{"/admin/today", accessRead},
	{"/admin/today/veto", accessWrite},
	{"/admin/crews", accessRead},
	{"/admin/crews/after/{cursor}", accessRead},
	{"/admin/crews/status/{crew_status}", accessRead},
	{"/admin/crews/status/{crew_status}/after/{cursor}", accessRead},
	{"/admin/crews/search/{tag_prefix}", accessRead},
	{"/admin/crews/{tag}", accessRead},
	{"/admin/crews/{tag}/{crew_moderation}", accessWrite},
	{"/rules", accessRead},
	{"/onion", accessRead},
	{"/account/keyring/wrap", accessRead},
	{"/friends", accessRead},
	{"/friends/after/{cursor}", accessRead},
	{"/friends/requests", accessRead},
	{"/friends/requests/after/{cursor}", accessRead},
	{"/friends/sent", accessRead},
	{"/friends/sent/after/{cursor}", accessRead},
	{"/friends/{username}/{friend_action}", accessWrite},
	{"/account/friends", accessForm},
	{"/groups", accessRead},
	{"/groups/after/{cursor}", accessRead},
	{"/groups/invites", accessRead},
	{"/groups/new", accessRead},
	{"/groups/{gid}", accessRead},
	{"/groups/{gid}/members", accessRead},
	{"/groups/{gid}/settings", accessRead},
	{"/groups/{gid}/report", accessForm},
	{"/groups/{gid}/{group_action}", accessWrite},
	{"/crew/{tag}/chat", accessRead},
	{"/admin/groups", accessRead},
	{"/admin/groups/after/{cursor}", accessRead},
	{"/admin/groups/{gid}", accessRead},
	{"/admin/groups/{gid}/close", accessWrite},
	{"/admin/users/{username}/groups/{suspension}", accessWrite},
}

var pagePrefixes = map[string]bool{"ranks": true, "account": true, "admin": true, "browse": true, "best": true, "following": true,
	"random": true, "p": true, "comments": true, "u": true, "contest": true, "contests": true, "tools": true, "keyboard": true, "prefs": true,
	"j": true, "inbox": true, "live": true, "today": true, "days": true, "crew": true, "crews": true, "messages": true, "uploads": true,
	"rules": true, "onion": true, "friends": true, "groups": true}

func variable(part string) (string, bool) {
	if len(part) > 2 && part[0] == '{' && part[len(part)-1] == '}' {
		return part[1 : len(part)-1], true
	}
	return "", false
}

func (t pageTemplate) label(parts []string) (string, bool) {
	return labelFor(strings.Split(t.path, "/")[1:], parts)
}

func labelFor(want, parts []string) (string, bool) {
	if len(parts) != len(want) {
		return "", false
	}
	out := make([]string, len(want))
	for i, w := range want {
		name, isVar := variable(w)
		switch {
		case !isVar:
			if parts[i] != w {
				return "", false
			}
			out[i] = w
		case !segments[name].match(parts[i]):
			return "", false
		case segments[name].literal:
			out[i] = parts[i]
		default:
			out[i] = "*"
		}
	}
	return "/" + strings.Join(out, "/"), true
}

func pageRoute(seg []string) (route, bool) {
	if len(seg) < 2 || !pagePrefixes[seg[1]] {
		return route{}, false
	}
	parts := seg[1:]
	for i, t := range pageTemplates {
		label, ok := labelFor(templateParts[i], parts)
		if !ok {
			continue
		}
		rt := route{kind: routeWeb, label: label}
		switch t.access {
		case accessRead:
			rt.readOnly = true
		case accessWrite:
			rt.writeOnly = true
		case accessPut:
			rt.putOnly, rt.json = true, true
		}
		return rt, true
	}
	return route{}, false
}

func oneOf(values ...string) func(string) bool {
	set := make(map[string]bool, len(values))
	for _, v := range values {
		set[v] = true
	}
	return func(s string) bool { return set[s] }
}

func isOrderRef(s string) bool {
	if len(s) != orderRefSize {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z' || c == 'i' || c == 'l' || c == 'o' || c == 'u') {
			return false
		}
	}
	return true
}

func isDashedOrderRef(s string) bool {
	if len(s) != orderRefSize+3 {
		return false
	}
	for i := 4; i < len(s); i += 5 {
		if s[i] != '-' {
			return false
		}
	}
	return isOrderRef(s[0:4] + s[5:9] + s[10:14] + s[15:19])
}

func isUUID(s string) bool {
	if len(s) != uuidSize {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch i {
		case 8, 13, 18, 23:
			if c != '-' {
				return false
			}
		default:
			if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
				return false
			}
		}
	}
	return true
}

func isWeek(s string) bool {
	if len(s) == 10 {
		return s[4] == '-' && s[7] == '-' && digits(s[:4]) && digits(s[5:7]) && digits(s[8:]) && s[:2] == "20"
	}
	return len(s) == 8 && s[:2] == "20" && digits(s[:4]) && s[4] == '-' && (s[5] == 'w' || s[5] == 'W') && digits(s[6:])
}

func digits(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return s != ""
}

func isCode(s string) bool {
	if s == "" || len(s) > 32 || s[0] < 'a' || s[0] > 'z' {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && c != '_' {
			return false
		}
	}
	return true
}

func isSeq(s string) bool {
	if s == "" || len(s) > maxSeqDigits || s[0] == '0' {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

func isPreviewToken(s string) bool {
	if len(s) != tokenSize {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && c != '_' && c != '-' {
			return false
		}
	}
	return true
}

func isCrewTag(s string) bool {
	if len(s) < 2 || len(s) > 5 || s[0] < 'a' || s[0] > 'z' {
		return false
	}
	for i := 1; i < len(s); i++ {
		if c := s[i]; (c < 'a' || c > 'z') && (c < '0' || c > '9') {
			return false
		}
	}
	return true
}

func isDay(s string) bool {
	return len(s) == 10 && s[:2] == "20" && digits(s[2:4]) && s[4] == '-' && (s[5] == '0' || s[5] == '1') && digits(s[5:7]) &&
		s[7] == '-' && s[8] >= '0' && s[8] <= '3' && digits(s[8:])
}

func isAttID(s string) bool {
	if len(s) != 32 {
		return false
	}
	for i := 0; i < len(s); i++ {
		if c := s[i]; (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

func isPosition(s string) bool {
	switch len(s) {
	case 1:
		return s[0] >= '0' && s[0] <= '9'
	case 2:
		return (s[0] == '1' || s[0] == '2') && s[1] >= '0' && s[1] <= '9' || s[0] == '3' && (s[1] == '0' || s[1] == '1')
	default:
		return false
	}
}

const groupIDChars = 22

func isGroupID(s string) bool {
	return isBase64URL(s, groupIDChars)
}

func isTagPrefix(s string) bool {
	return len(s) == 1 && s[0] >= 'a' && s[0] <= 'z' || isCrewTag(s)
}

var messagePages = map[string]bool{"new": true, "requests": true, "after": true}

func isPeer(s string) bool {
	return isUsername(s) && !messagePages[s]
}
