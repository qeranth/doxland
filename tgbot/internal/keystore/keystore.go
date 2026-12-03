package keystore

import (
	"context"
	"encoding/hex"
	"errors"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"doxland/tgbot/internal/db"
	"doxland/tgbot/internal/keyd"
	"doxland/tgbot/internal/seal"
)

const (
	PayloadKeep = 7 * 24 * time.Hour
	DayKeyKeep  = 8 * 24 * time.Hour
)

var ErrNoKey = errors.New("keystore: object key missing")

type Reader interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}

type Querier interface {
	Reader
	Exec(context.Context, string, ...any) (pgconn.CommandTag, error)
}

type Store struct {
	Keys *keyd.Keys
}

func DayRef(t time.Time) string {
	return t.UTC().Format(time.DateOnly)
}

func Day(t time.Time) time.Time {
	y, m, d := t.UTC().Date()
	return time.Date(y, m, d, 0, 0, 0, 0, time.UTC)
}

func UserRef(tag []byte) string {
	return hex.EncodeToString(tag)
}

func UserIDBinding(tag []byte) seal.Binding {
	return seal.Binding{Table: "tg.users", Column: "tg_user_id_sealed", Row: UserRef(tag)}
}

func UsernameBinding(tag []byte, version int32) seal.Binding {
	return seal.Binding{Table: "tg.users", Column: "username", Row: UserRef(tag), Version: uint32(version)}
}

func PayloadBinding(table string, id int64) seal.Binding {
	return seal.Binding{Table: "tg." + table, Column: "payload", Row: strconv.FormatInt(id, 10)}
}

func (s *Store) Tagger(ctx context.Context) (*seal.Tagger, error) {
	return s.Keys.Tagger(ctx)
}

func (s *Store) Key(ctx context.Context, q Reader, domain seal.Domain, ref string) ([]byte, error) {
	var wrapped []byte
	err := q.QueryRow(ctx, "SELECT wrapped FROM object_keys WHERE domain = $1 AND ref = $2", int16(domain), ref).Scan(&wrapped)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrNoKey
	}
	if err != nil {
		return nil, db.Op("keystore: read a wrapped key", err)
	}
	return s.Keys.Unwrap(ctx, domain, ref, wrapped)
}

func (s *Store) Ensure(ctx context.Context, q Querier, domain seal.Domain, ref string) ([]byte, error) {
	for range 2 {
		dek, err := s.Key(ctx, q, domain, ref)
		if !errors.Is(err, ErrNoKey) {
			return dek, err
		}
		dek, wrapped, err := s.Keys.NewDEK(ctx, domain, ref)
		if err != nil {
			return nil, err
		}
		gen, err := seal.WrappedGeneration(wrapped)
		if err != nil {
			clear(dek)
			return nil, err
		}
		tag, err := q.Exec(ctx, `INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES ($1, $2, $3, $4)
ON CONFLICT (domain, ref) DO NOTHING`, int16(domain), ref, int32(gen), wrapped)
		if err != nil {
			clear(dek)
			return nil, err
		}
		if tag.RowsAffected() == 1 {
			return dek, nil
		}
		clear(dek)
	}
	return nil, ErrNoKey
}

func (s *Store) SealDay(ctx context.Context, q Querier, day time.Time, p seal.Purpose, b seal.Binding, data []byte) ([]byte, error) {
	dek, err := s.Ensure(ctx, q, seal.DomainTgDay, DayRef(day))
	if err != nil {
		return nil, err
	}
	defer clear(dek)
	return seal.Seal(dek, p, b, data)
}

func (s *Store) OpenDay(ctx context.Context, q Reader, day time.Time, p seal.Purpose, b seal.Binding, sealed []byte) ([]byte, error) {
	dek, err := s.Key(ctx, q, seal.DomainTgDay, DayRef(day))
	if err != nil {
		return nil, err
	}
	defer clear(dek)
	return seal.Open(dek, p, b, sealed)
}

func (s *Store) SealUser(ctx context.Context, q Querier, tag []byte, p seal.Purpose, b seal.Binding, data []byte) ([]byte, error) {
	dek, err := s.Ensure(ctx, q, seal.DomainTgUser, UserRef(tag))
	if err != nil {
		return nil, err
	}
	defer clear(dek)
	return seal.Seal(dek, p, b, data)
}

func (s *Store) OpenUser(ctx context.Context, q Reader, tag []byte, p seal.Purpose, b seal.Binding, sealed []byte) ([]byte, error) {
	dek, err := s.Key(ctx, q, seal.DomainTgUser, UserRef(tag))
	if err != nil {
		return nil, err
	}
	defer clear(dek)
	return seal.Open(dek, p, b, sealed)
}

func (s *Store) DropUser(ctx context.Context, q Querier, tag []byte) error {
	_, err := q.Exec(ctx, "DELETE FROM object_keys WHERE domain = $1 AND ref = $2", int16(seal.DomainTgUser), UserRef(tag))
	return db.Op("keystore: drop the key of a user", err)
}
