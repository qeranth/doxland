package ranks

import (
	"context"
	"errors"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/pay/internal/db"
	"doxland/pay/internal/outbox"
)

const (
	None  = "none"
	Rich  = "rich"
	Elite = "elite"
)

type Grant struct {
	Rank   string
	Kind   string
	Active bool
}

func Level(rank string) int {
	switch rank {
	case Rich:
		return 1
	case Elite:
		return 2
	}
	return 0
}

func Effective(grants []Grant) string {
	base := None
	upgrade := false
	for _, g := range grants {
		if !g.Active {
			continue
		}
		switch g.Kind {
		case "purchase", "admin":
			if Level(g.Rank) > Level(base) {
				base = g.Rank
			}
		case "upgrade":
			upgrade = true
		}
	}
	if upgrade && Level(base) >= Level(Rich) {
		return Elite
	}
	return base
}

func ProductAllowed(product, rank string) bool {
	switch product {
	case "rich", "elite":
		return rank == None
	case "upgrade":
		return rank == Rich
	}
	return false
}

func RankTo(product string) string {
	if product == "rich" {
		return Rich
	}
	return Elite
}

type Change struct {
	Rank    string
	Version int64
	Changed bool
	Before  string
}

func Current(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, userID string) (string, int64, error) {
	var rank string
	var version int64
	err := q.QueryRow(ctx, `SELECT rank, version FROM entitlements WHERE user_id = $1`, userID).Scan(&rank, &version)
	if errors.Is(err, pgx.ErrNoRows) {
		return None, 0, nil
	}
	return rank, version, db.Op("ranks: read the current rank", err)
}

func ActiveGrants(ctx context.Context, tx pgx.Tx, userID string) ([]Grant, error) {
	rows, err := tx.Query(ctx, `SELECT rank, kind FROM rank_grants WHERE user_id = $1 AND revoked_at IS NULL`, userID)
	if err != nil {
		return nil, db.Op("ranks: read active grants", err)
	}
	grants, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (Grant, error) {
		g := Grant{Active: true}
		err := r.Scan(&g.Rank, &g.Kind)
		return g, err
	})
	return grants, db.Op("ranks: read active grants", err)
}

func Recompute(ctx context.Context, tx pgx.Tx, at time.Time, userID string) (Change, error) {
	grants, err := ActiveGrants(ctx, tx, userID)
	if err != nil {
		return Change{}, err
	}
	eff := Effective(grants)
	var rank string
	var version int64
	err = tx.QueryRow(ctx, `SELECT rank, version FROM entitlements WHERE user_id = $1 FOR UPDATE`, userID).Scan(&rank, &version)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		if eff == None {
			return Change{Rank: None, Before: None}, nil
		}
		version = 1
		if _, err := tx.Exec(ctx, `INSERT INTO entitlements (user_id, rank, version, changed_at) VALUES ($1, $2, 1, $3)`,
			userID, eff, at); err != nil {
			return Change{}, err
		}
		rank = None
	case err != nil:
		return Change{}, err
	case rank == eff:
		return Change{Rank: rank, Version: version, Before: rank}, nil
	default:
		version++
		if _, err := tx.Exec(ctx, `UPDATE entitlements SET rank = $2, version = $3, changed_at = $4 WHERE user_id = $1`,
			userID, eff, version, at); err != nil {
			return Change{}, err
		}
	}
	if err := enqueue(ctx, tx, at, userID, eff, version, rank); err != nil {
		return Change{}, err
	}
	return Change{Rank: eff, Version: version, Changed: true, Before: rank}, nil
}

func enqueue(ctx context.Context, tx pgx.Tx, at time.Time, userID, rank string, version int64, before string) error {
	v := strconv.FormatInt(version, 10)
	if err := outbox.Enqueue(ctx, tx, at, outbox.Core, outbox.RankPush, "rank.push:"+userID+":"+v, map[string]any{
		"user_id": userID, "rank": rank, "version": version, "changed_at": at.UTC().Format(time.RFC3339),
	}); err != nil {
		return err
	}
	template, shown := "rank_active", rank
	if Level(rank) < Level(before) {
		template, shown = "rank_removed", before
	}
	return outbox.Enqueue(ctx, tx, at, outbox.Tgbot, outbox.Notify, "notify:"+userID+":"+v, map[string]any{
		"user_id": userID, "template": template, "rank": shown, "version": version,
	})
}
