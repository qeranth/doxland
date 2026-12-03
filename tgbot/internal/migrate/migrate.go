package migrate

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"io/fs"
	"regexp"
	"slices"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"
)

const (
	lockKey      = 8399
	lockPoll     = 250 * time.Millisecond
	lockDeadline = 5 * time.Minute
)

var fileName = regexp.MustCompile(`^([0-9]{4})_([a-z0-9_]{1,48})\.sql$`)

type Migration struct {
	Version int
	Name    string
	SQL     string
	SHA256  [32]byte
}

var (
	ErrLockTimeout = errors.New("migrate: advisory lock not acquired")
	ErrUnknown     = errors.New("migrate: database carries an unknown migration")
	ErrEdited      = errors.New("migrate: database carries an edited migration")
	ErrPending     = errors.New("migrate: migrations pending")
)

func Load(files fs.FS) ([]Migration, error) {
	entries, err := fs.ReadDir(files, ".")
	if err != nil {
		return nil, err
	}
	var out []Migration
	for _, e := range entries {
		if e.IsDir() || e.Name() == "embed.go" {
			continue
		}
		m := fileName.FindStringSubmatch(e.Name())
		if m == nil {
			if len(e.Name()) > 4 && e.Name()[len(e.Name())-4:] == ".sql" {
				return nil, fmt.Errorf("migrate: malformed migration file name %q", e.Name())
			}
			continue
		}
		body, err := fs.ReadFile(files, e.Name())
		if err != nil {
			return nil, err
		}
		v, _ := strconv.Atoi(m[1])
		out = append(out, Migration{Version: v, Name: m[2], SQL: string(body), SHA256: sha256.Sum256(body)})
	}
	slices.SortFunc(out, func(a, b Migration) int { return a.Version - b.Version })
	for i, m := range out {
		if m.Version != i+1 {
			return nil, fmt.Errorf("migrate: migration versions must be contiguous from 1, found %04d", m.Version)
		}
	}
	return out, nil
}

type applied struct {
	version int
	name    string
	sum     []byte
}

type Hook func(ctx context.Context, tx pgx.Tx) error

func Apply(ctx context.Context, conn *pgx.Conn, migrations []Migration, hooks map[int]Hook) (int, error) {
	if _, err := conn.Exec(ctx, "SET lock_timeout = '10s'"); err != nil {
		return 0, err
	}
	if _, err := conn.Exec(ctx, "SET statement_timeout = 0"); err != nil {
		return 0, err
	}
	if err := acquire(ctx, conn); err != nil {
		return 0, err
	}
	defer func() {
		releaseCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
		defer cancel()
		_, _ = conn.Exec(releaseCtx, "SELECT pg_advisory_unlock($1, 0)", lockKey)
	}()
	if _, err := conn.Exec(ctx, `CREATE TABLE IF NOT EXISTS schema_migrations (
    version     integer     PRIMARY KEY,
    name        text        NOT NULL,
    sha256      bytea       NOT NULL,
    applied_at  timestamptz NOT NULL
)`); err != nil {
		return 0, err
	}
	if _, err := conn.Exec(ctx, "GRANT SELECT ON schema_migrations TO doxland_tg"); err != nil {
		return 0, err
	}
	done, err := readApplied(ctx, conn)
	if err != nil {
		return 0, err
	}
	if err := verify(done, migrations); err != nil {
		return 0, err
	}
	count := 0
	for _, m := range migrations[len(done):] {
		if err := applyOne(ctx, conn, m, hooks[m.Version]); err != nil {
			return count, fmt.Errorf("migrate: %04d_%s: %w", m.Version, m.Name, err)
		}
		count++
	}
	return count, nil
}

func acquire(ctx context.Context, conn *pgx.Conn) error {
	deadline := time.Now().Add(lockDeadline)
	for {
		var ok bool
		if err := conn.QueryRow(ctx, "SELECT pg_try_advisory_lock($1, 0)", lockKey).Scan(&ok); err != nil {
			return err
		}
		if ok {
			return nil
		}
		if time.Now().After(deadline) {
			return ErrLockTimeout
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(lockPoll):
		}
	}
}

func readApplied(ctx context.Context, q Querier) ([]applied, error) {
	rows, err := q.Query(ctx, "SELECT version, name, sha256 FROM schema_migrations ORDER BY version")
	if err != nil {
		return nil, fmt.Errorf("migrate: read the applied migrations: %w", err)
	}
	list, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (applied, error) {
		var a applied
		err := r.Scan(&a.version, &a.name, &a.sum)
		return a, err
	})
	if err != nil {
		return nil, fmt.Errorf("migrate: read the applied migrations: %w", err)
	}
	return list, nil
}

func verify(done []applied, migrations []Migration) error {
	if len(done) > len(migrations) {
		return ErrUnknown
	}
	for i, a := range done {
		m := migrations[i]
		if a.version != m.Version || a.name != m.Name {
			return ErrUnknown
		}
		if string(a.sum) != string(m.SHA256[:]) {
			return ErrEdited
		}
	}
	return nil
}

func applyOne(ctx context.Context, conn *pgx.Conn, m Migration, hook Hook) error {
	tx, err := conn.Begin(ctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback(context.WithoutCancel(ctx)) }()
	if hook != nil {
		if err := hook(ctx, tx); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(ctx, m.SQL, pgx.QueryExecModeSimpleProtocol); err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, "INSERT INTO schema_migrations (version, name, sha256, applied_at) VALUES ($1, $2, $3, clock_timestamp())",
		m.Version, m.Name, m.SHA256[:]); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

type Querier interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}

func Check(ctx context.Context, q Querier, migrations []Migration) error {
	done, err := readApplied(ctx, q)
	if err != nil {
		return err
	}
	if err := verify(done, migrations); err != nil {
		return err
	}
	if len(done) != len(migrations) {
		return ErrPending
	}
	return nil
}
