package migrate

import (
	"bytes"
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

	"doxland/pay/migrations"
)

type Migration struct {
	Version int
	Name    string
	SQL     string
	SHA256  []byte
}

var (
	ErrUnknown  = errors.New("migrate: database carries an unknown migration")
	ErrEdited   = errors.New("migrate: database carries an edited migration")
	ErrLocked   = errors.New("migrate: another migrator holds the lock")
	ErrPending  = errors.New("migrate: migrations pending")
	filePattern = regexp.MustCompile(`^([0-9]{4})_([a-z0-9_]{1,60})\.sql$`)
)

func Load() ([]Migration, error) {
	entries, err := fs.ReadDir(migrations.Files, ".")
	if err != nil {
		return nil, err
	}
	var out []Migration
	for _, e := range entries {
		m := filePattern.FindStringSubmatch(e.Name())
		if m == nil {
			continue
		}
		body, err := fs.ReadFile(migrations.Files, e.Name())
		if err != nil {
			return nil, err
		}
		v, _ := strconv.Atoi(m[1])
		sum := sha256.Sum256(body)
		out = append(out, Migration{Version: v, Name: m[2], SQL: string(body), SHA256: sum[:]})
	}
	slices.SortFunc(out, func(a, b Migration) int { return a.Version - b.Version })
	for i, m := range out {
		if m.Version != i+1 {
			return nil, fmt.Errorf("migrate: migration numbering has a gap at %d", m.Version)
		}
	}
	return out, nil
}

type applied struct {
	version int
	name    string
	sum     []byte
}

func readApplied(ctx context.Context, q interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}) ([]applied, error) {
	rows, err := q.Query(ctx, `SELECT version, name, sha256 FROM schema_migrations ORDER BY version`)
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

func compare(ms []Migration, done []applied) (int, error) {
	byVersion := map[int]Migration{}
	for _, m := range ms {
		byVersion[m.Version] = m
	}
	for _, a := range done {
		m, ok := byVersion[a.version]
		if !ok {
			return 0, ErrUnknown
		}
		if a.name != m.Name || !bytes.Equal(a.sum, m.SHA256) {
			return 0, ErrEdited
		}
	}
	return len(done), nil
}

func Run(ctx context.Context, conn *pgx.Conn, now func() time.Time) (int, error) {
	ms, err := Load()
	if err != nil {
		return 0, err
	}
	if err := acquire(ctx, conn); err != nil {
		return 0, err
	}
	defer func() {
		releaseCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
		defer cancel()
		_, _ = conn.Exec(releaseCtx, `SELECT pg_advisory_unlock(8299, 0)`)
	}()
	if _, err := conn.Exec(ctx, `CREATE TABLE IF NOT EXISTS schema_migrations (
    version integer PRIMARY KEY,
    name text NOT NULL,
    sha256 bytea NOT NULL,
    applied_at timestamptz NOT NULL
)`); err != nil {
		return 0, err
	}
	done, err := readApplied(ctx, conn)
	if err != nil {
		return 0, err
	}
	n, err := compare(ms, done)
	if err != nil {
		return 0, err
	}
	count := 0
	for _, m := range ms[n:] {
		err := pgx.BeginFunc(ctx, conn, func(tx pgx.Tx) error {
			if _, err := tx.Exec(ctx, `SET LOCAL lock_timeout = '10s'`); err != nil {
				return err
			}
			if _, err := tx.Exec(ctx, `SET LOCAL statement_timeout = 0`); err != nil {
				return err
			}
			if _, err := tx.Exec(ctx, m.SQL); err != nil {
				return fmt.Errorf("migrate: %04d_%s: %w", m.Version, m.Name, err)
			}
			_, err := tx.Exec(ctx, `INSERT INTO schema_migrations (version, name, sha256, applied_at) VALUES ($1, $2, $3, $4)`,
				m.Version, m.Name, m.SHA256, now())
			return err
		})
		if err != nil {
			return count, err
		}
		count++
	}
	return count, nil
}

func acquire(ctx context.Context, conn *pgx.Conn) error {
	deadline := time.Now().Add(5 * time.Minute)
	for {
		var ok bool
		if err := conn.QueryRow(ctx, `SELECT pg_try_advisory_lock(8299, 0)`).Scan(&ok); err != nil {
			return err
		}
		if ok {
			return nil
		}
		if time.Now().After(deadline) {
			return ErrLocked
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(250 * time.Millisecond):
		}
	}
}

func Check(ctx context.Context, q interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}) error {
	ms, err := Load()
	if err != nil {
		return err
	}
	done, err := readApplied(ctx, q)
	if err != nil {
		return err
	}
	n, err := compare(ms, done)
	if err != nil {
		return err
	}
	if n != len(ms) {
		return ErrPending
	}
	return nil
}
