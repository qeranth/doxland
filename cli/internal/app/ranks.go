package app

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"text/tabwriter"

	"doxland/cli/internal/api"
)

const maxNameRunes = 40

func nameWithBadge(name string, rank api.Rank) string {
	out := clipRunes(singleLine(name), maxNameRunes)
	if badge := rank.Badge(); badge != "" {
		out += " " + badge
	}
	return out
}

func authorCell(p api.Paste) string {
	if p.Author == nil || *p.Author == "" {
		return "anonymous"
	}
	return nameWithBadge(*p.Author, p.AuthorRank)
}

func quotaText(q api.Quota) string {
	per := map[int64]string{60: "minute", 3600: "hour", 86400: "day"}[q.W]
	if per == "" {
		per = strconv.FormatInt(q.W, 10) + " s"
	}
	return fmt.Sprintf("%d per %s, burst %d", q.Q, per, q.B)
}

func tierRows(t api.Tier) [][2]string {
	expiries := strings.Join(t.Expiries, " ")
	rows := [][2]string{
		{"tier", t.Tier},
		{"paste size", humanBytes(t.ContentBytes)},
		{"expiries", expiries + " (default " + t.DefaultExpiry + ")"},
		{"proof of work", map[string]string{"required": "required on the site", "none": "never asked"}[t.Pow]},
		{"pastes", quotaText(t.PasteCreate)},
	}
	if t.Tier == "guest" {
		return append(rows, [2]string{"editing", "sign in to edit, collect and use API keys"})
	}
	rows = append(rows,
		[2]string{"revisions", strconv.Itoa(t.Revisions) + " per paste"},
		[2]string{"collections", fmt.Sprintf("%d, %d pastes each", t.Collections, t.CollectionItems)},
	)
	for _, class := range api.APIClasses {
		if q, ok := t.API[class]; ok {
			rows = append(rows, [2]string{"api " + strings.ReplaceAll(class, "_", " "), quotaText(q)})
		}
	}
	if t.BioChars > 0 {
		rows = append(rows, [2]string{"profile bio", strconv.Itoa(t.BioChars) + " characters"})
	}
	if t.Pins > 0 {
		rows = append(rows, [2]string{"pinned pastes", strconv.Itoa(t.Pins)})
	}
	return rows
}

type whoami struct {
	Username *string  `json:"username"`
	Rank     api.Rank `json:"rank"`
	Tier     api.Tier `json:"tier"`
}

func cmdWhoami(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("whoami")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland whoami takes no arguments")
	}
	client, err := r.client(true)
	if err != nil {
		return err
	}
	var out whoami
	if client.HasKey() {
		me, err := client.Me(ctx)
		if err != nil {
			return err
		}
		out = whoami{Username: &me.Username, Rank: me.Rank, Tier: me.Tier}
	} else {
		tiers, err := client.RankTiers(ctx)
		if err != nil {
			return err
		}
		out = whoami{Tier: tiers[0]}
	}
	if r.opts.json {
		return r.printJSON(out)
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	user := "(no API key: guest limits)"
	if out.Username != nil {
		user = nameWithBadge(*out.Username, out.Rank)
	}
	fmt.Fprintf(w, "user\t%s\n", user)
	for _, row := range tierRows(out.Tier) {
		fmt.Fprintf(w, "%s\t%s\n", row[0], row[1])
	}
	if err := w.Flush(); err != nil {
		return err
	}
	ranks := strings.TrimSuffix(client.Base().String(), "/") + "/ranks"
	switch out.Tier.Tier {
	case "elite":
	case "rich":
		r.stderr("higher limits come with the elite rank: %s\n", ranks)
	default:
		r.stderr("higher limits come with the rich and elite ranks: %s\n", ranks)
	}
	return nil
}

func cmdForks(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("forks")
	var limit int
	var after string
	fs.IntVar(&limit, "limit", 20, "")
	fs.StringVar(&after, "after", "", "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland forks needs exactly one paste URL or id")
	}
	if limit < 1 || limit > 100 {
		return usagef("--limit must be between 1 and 100")
	}
	ref, err := r.refArg(positional[0], false)
	if err != nil {
		return err
	}
	client, err := r.clientFor(ref.origin)
	if err != nil {
		return err
	}
	page, err := client.Forks(ctx, ref.id, after, limit)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(map[string]any{"items": page.Items, "next": page.Next})
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	fmt.Fprintln(w, "ID\tCREATED\tKIND\tAUTHOR\tTITLE")
	for _, p := range page.Items {
		fmt.Fprintf(w, "%s\t%s\t%s\t%s\t%s\n", singleLine(p.ID), singleLine(p.CreatedAt), kindCell(p), authorCell(p), clipRunes(singleLine(titleOrUntitled(p.Title)), 60))
	}
	if err := w.Flush(); err != nil {
		return err
	}
	if len(page.Items) == 0 {
		r.stderr("no listable forks\n")
	}
	if page.Next != nil && cursorOK(*page.Next) {
		r.stderr("more: doxland forks %s --after %s\n", ref.id, *page.Next)
	}
	return nil
}
