package app

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"text/tabwriter"

	"doxland/cli/internal/api"
)

func cmdTrending(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("trending")
	var limit int
	fs.IntVar(&limit, "limit", 20, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland trending takes no arguments")
	}
	if limit < 1 || limit > api.MaxTrending {
		return usagef("--limit must be between 1 and %d", api.MaxTrending)
	}
	client, err := r.client(false)
	if err != nil {
		return err
	}
	trending, err := client.Trending(ctx, limit)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(trending)
	}
	if trending.ComputedAt == nil {
		r.stderr("trending has not been computed yet\n")
		return nil
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	fmt.Fprintln(w, "#\tID\tVISITORS\tKIND\tCREATED\tAUTHOR\tTITLE")
	for _, item := range trending.Items {
		fmt.Fprintf(w, "%d\t%s\t%d\t%s\t%s\t%s\t%s\n", item.Rank, singleLine(item.Paste.ID), item.Uniques, kindCell(item.Paste), singleLine(item.Paste.CreatedAt), authorCell(item.Paste), clipRunes(singleLine(titleOrUntitled(item.Paste.Title)), 60))
	}
	if err := w.Flush(); err != nil {
		return err
	}
	r.stderr("computed at %s\n", singleLine(*trending.ComputedAt))
	return nil
}

func titleOrUntitled(title string) string {
	if title == "" {
		return "untitled"
	}
	return title
}

const statsBarWidth = 40

func bar(value, largest int64) string {
	if largest <= 0 || value <= 0 {
		return ""
	}
	return strings.Repeat("#", max(1, int(value*statsBarWidth/largest)))
}

func cmdStats(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("stats")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 0 {
		return usagef("doxland stats takes no arguments")
	}
	client, err := r.client(false)
	if err != nil {
		return err
	}
	stats, err := client.Stats(ctx)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(stats)
	}
	t := stats.Totals
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	for _, row := range [][2]string{
		{"active pastes", strconv.FormatInt(t.ActivePastes, 10)},
		{"public pastes", strconv.FormatInt(t.PublicPastes, 10)},
		{"pastes in the last 24 hours", strconv.FormatInt(t.PastesLast24h, 10)},
		{"pastes in the last 30 days", strconv.FormatInt(t.Pastes30d, 10)},
		{"public collections", strconv.FormatInt(t.Collections, 10)},
	} {
		fmt.Fprintf(w, "%s\t%s\n", row[0], row[1])
	}
	fmt.Fprintln(w)
	var busiest int64
	for _, day := range stats.Days {
		busiest = max(busiest, day.Pastes)
	}
	for _, day := range stats.Days {
		fmt.Fprintf(w, "%s\t%d\t%s\n", singleLine(day.Day), day.Pastes, bar(day.Pastes, busiest))
	}
	if len(stats.Kinds) > 0 {
		fmt.Fprintln(w)
		fmt.Fprintln(w, "pastes by kind (30 days)")
		var top int64
		for _, k := range stats.Kinds {
			top = max(top, k.Pastes)
		}
		for _, k := range stats.Kinds {
			fmt.Fprintf(w, "%s\t%d\t%s\n", string(k.Kind), k.Pastes, bar(k.Pastes, top))
		}
		if stats.KindsPending > 0 {
			fmt.Fprintf(w, "not analysed yet\t%d\t\n", stats.KindsPending)
		}
	}
	if len(stats.Syntaxes) > 0 {
		fmt.Fprintln(w)
		var top int64
		for _, s := range stats.Syntaxes {
			top = max(top, s.Pastes)
		}
		for _, s := range stats.Syntaxes {
			fmt.Fprintf(w, "%s\t%d\t%s\n", singleLine(s.Name), s.Pastes, bar(s.Pastes, top))
		}
	}
	if err := w.Flush(); err != nil {
		return err
	}
	r.stderr("computed at %s\n", singleLine(stats.ComputedAt))
	return nil
}

func cmdCollection(ctx context.Context, r *runtime, args []string) error {
	fs := r.newFlags("collection")
	var page int
	fs.IntVar(&page, "page", 1, "")
	positional, err := r.parse(fs, args)
	if err != nil {
		return err
	}
	if len(positional) != 1 {
		return usagef("doxland collection needs exactly one collection URL or id")
	}
	if page < 1 || page > api.MaxCollectionPage {
		return usagef("--page must be between 1 and %d", api.MaxCollectionPage)
	}
	origin, id, err := parseCollectionRef(positional[0])
	if err != nil {
		return err
	}
	client, err := r.clientFor(origin)
	if err != nil {
		return err
	}
	c, err := client.Collection(ctx, id, page)
	if err != nil {
		return err
	}
	if r.opts.json {
		return r.printJSON(c)
	}
	fmt.Fprintf(r.sys.Stdout, "%s (%s, %d pastes, by %s)\n", clipRunes(singleLine(titleOrUntitled(c.Collection.Title)), 80), singleLine(c.Collection.Visibility), c.Collection.Items, nameWithBadge(c.Collection.OwnerName, c.Collection.OwnerRank))
	if c.Collection.Description != "" {
		fmt.Fprintln(r.sys.Stdout, clipRunes(singleLine(c.Collection.Description), 200))
	}
	w := tabwriter.NewWriter(r.sys.Stdout, 0, 4, 2, ' ', 0)
	fmt.Fprintln(w, "#\tID\tKIND\tAUTHOR\tTITLE\tNOTE")
	for _, item := range c.Items {
		paste, title, kind, author := "-", "(not available)", "-", "-"
		if item.Paste != nil {
			paste, title, kind, author = singleLine(item.Paste.ID), titleOrUntitled(item.Paste.Title), kindCell(*item.Paste), authorCell(*item.Paste)
		}
		fmt.Fprintf(w, "%d\t%s\t%s\t%s\t%s\t%s\n", item.Position, paste, kind, author, clipRunes(singleLine(title), 50), clipRunes(singleLine(item.Note), 50))
	}
	if err := w.Flush(); err != nil {
		return err
	}
	if c.Page < c.Pages {
		r.stderr("more: doxland collection %s --page %d\n", id, c.Page+1)
	}
	return nil
}
