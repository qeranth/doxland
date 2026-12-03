package app

import (
	"fmt"
	"strconv"
	"strings"
	"text/tabwriter"

	"doxland/cli/internal/api"
)

const (
	statsServer = "server"
	statsLocal  = "local"
)

type pasteInfo struct {
	Paste       api.Paste   `json:"paste"`
	Stats       *api.Stats  `json:"stats"`
	StatsSource *string     `json:"stats_source"`
	Decrypted   bool        `json:"decrypted"`
	E2E         *sealedView `json:"e2e,omitempty"`
	title       string
	display     string
	syntax      string
	detected    bool
	revision    int
}

func plainInfo(result readResult, content string) pasteInfo {
	p := result.Paste
	info := pasteInfo{Paste: p, title: p.Title, display: string(p.Display), syntax: p.Syntax, detected: p.SyntaxDetected, revision: p.Revision}
	if d := result.detail; d != nil {
		info.title, info.display, info.syntax, info.detected, info.revision = d.Title, string(d.Display), d.Syntax, false, d.Revision
	}
	source := statsServer
	info.Stats, info.StatsSource = result.Stats, &source
	if result.Stats == nil || result.detail != nil {
		local := countStats(content)
		source = statsLocal
		info.Stats = &local
	}
	return info
}

func sealedInfo(result readResult, view *sealedView, plain string) pasteInfo {
	info := pasteInfo{Paste: result.Paste, revision: result.Paste.Revision}
	if result.detail != nil {
		info.revision = result.detail.Revision
	}
	if view == nil {
		return info
	}
	info.Decrypted, info.E2E, info.display, info.syntax = true, view, displayAuto, "text"
	if view.Title != nil {
		info.title = *view.Title
	}
	if view.Syntax != nil {
		info.display, info.syntax = hintDisplay(*view.Syntax)
	}
	local, source := countStats(plain), statsLocal
	info.Stats, info.StatsSource = &local, &source
	return info
}

func humanBytes(n int64) string {
	switch {
	case n < 1024:
		return strconv.FormatInt(n, 10) + " bytes"
	case n < 1024*1024:
		return fmt.Sprintf("%.1f KiB (%d bytes)", float64(n)/1024, n)
	default:
		return fmt.Sprintf("%.1f MiB (%d bytes)", float64(n)/(1024*1024), n)
	}
}

func orDash(s string) string {
	if s == "" {
		return "-"
	}
	return singleLine(s)
}

func (i pasteInfo) kind() string {
	switch {
	case i.Paste.Encrypted:
		return "- (encrypted pastes are analysed only in the browser)"
	case i.Paste.Kind == "":
		return "pending"
	default:
		return string(i.Paste.Kind)
	}
}

func (i pasteInfo) marks() string {
	var marks []string
	p := i.Paste
	if p.Encrypted {
		marks = append(marks, "encrypted")
	}
	if p.HasPassword {
		marks = append(marks, "password")
	}
	if p.BurnAfterRead {
		marks = append(marks, "burn after read")
	}
	if p.ViewsLeft != nil {
		marks = append(marks, strconv.Itoa(max(*p.ViewsLeft, 0))+" views left")
	}
	if !p.CommentsEnabled {
		marks = append(marks, "comments off")
	}
	return strings.Join(marks, ", ")
}

func (i pasteInfo) rows() [][2]string {
	p := i.Paste
	title := i.title
	switch {
	case p.Encrypted && !i.Decrypted:
		title = "(sealed; the URL carries no key)"
	case title == "":
		title = "untitled"
	}
	author := authorCell(p)
	syntax := orDash(i.syntax)
	if i.detected {
		syntax += " (detected)"
	}
	size, lines, words, reading := humanBytes(p.SizeBytes), strconv.FormatInt(p.LineCount, 10), "-", "-"
	if s := i.Stats; s != nil {
		size, lines, words = humanBytes(s.Bytes), strconv.FormatInt(s.Lines, 10), strconv.FormatInt(s.Words, 10)
		reading = strconv.FormatInt((s.ReadingSeconds+59)/60, 10) + " min"
	}
	expires := "never"
	if p.ExpiresAt != nil {
		expires = *p.ExpiresAt
	}
	rows := [][2]string{
		{"title", clipRunes(singleLine(title), 120)},
		{"author", author},
		{"display", orDash(i.display)},
		{"kind", i.kind()},
		{"language", orDash(string(p.Lang))},
		{"direction", orDash(string(p.Dir))},
		{"syntax", syntax},
		{"size", size},
		{"lines", lines},
		{"words", words},
		{"reading", reading},
		{"views", strconv.FormatInt(p.Views, 10)},
		{"reactions", orDash(p.Reactions.Line())},
		{"revision", strconv.Itoa(i.revision)},
		{"created", singleLine(p.CreatedAt)},
		{"expires", singleLine(expires)},
	}
	if marks := i.marks(); marks != "" {
		rows = append(rows, [2]string{"marks", marks})
	}
	return rows
}

func (r *runtime) writeInfo(info pasteInfo) error {
	if r.opts.json {
		return r.printJSON(info)
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	for _, row := range info.rows() {
		fmt.Fprintf(w, "%s\t%s\n", row[0], row[1])
	}
	return w.Flush()
}
