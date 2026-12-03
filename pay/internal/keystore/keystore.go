package keystore

import (
	"context"
	"encoding/hex"
	"errors"
	"fmt"
	"time"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"doxland/pay/internal/audit"
	"doxland/pay/internal/keyd"
	"doxland/pay/internal/seal"
)

const (
	MaxReasonRunes = 500
	ensureAttempts = 2
)

var (
	ErrNoKey  = errors.New("keystore: object key missing")
	ErrReason = errors.New("keystore: reason outside its limits")
)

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

func MonthRef(t time.Time) string {
	return t.UTC().Format("2006-01")
}

func Binding(table, column, row string) seal.Binding {
	return seal.Binding{Table: "pay." + table, Column: column, Row: table + "/" + row}
}

func AuditBinding(prevHash []byte) seal.Binding {
	return seal.Binding{Table: "pay.audit", Column: "reason", Row: hex.EncodeToString(prevHash)}
}

func ValidReason(text string) bool {
	if text == "" || !utf8.ValidString(text) || utf8.RuneCountInString(text) > MaxReasonRunes {
		return false
	}
	for _, r := range text {
		if r == 0 {
			return false
		}
	}
	return true
}

func (s *Store) Ready() bool {
	return s != nil && s.Keys != nil && s.Keys.Ready()
}

func (s *Store) key(ctx context.Context, q Reader, ref string) ([]byte, error) {
	if s == nil || s.Keys == nil {
		return nil, keyd.ErrNotReady
	}
	var wrapped []byte
	err := q.QueryRow(ctx, "SELECT wrapped FROM object_keys WHERE domain = $1 AND ref = $2", int16(seal.DomainPayMonth), ref).Scan(&wrapped)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrNoKey
	}
	if err != nil {
		return nil, fmt.Errorf("keystore: read the key of %s: %w", ref, err)
	}
	dek, err := s.Keys.Unwrap(ctx, seal.DomainPayMonth, ref, wrapped)
	if err != nil {
		return nil, fmt.Errorf("keystore: unwrap the key of %s: %w", ref, err)
	}
	return dek, nil
}

func (s *Store) ensure(ctx context.Context, q Querier, ref string) ([]byte, error) {
	for range ensureAttempts {
		dek, err := s.key(ctx, q, ref)
		if !errors.Is(err, ErrNoKey) {
			return dek, err
		}
		dek, wrapped, err := s.Keys.NewDEK(ctx, seal.DomainPayMonth, ref)
		if err != nil {
			return nil, fmt.Errorf("keystore: new key for %s: %w", ref, err)
		}
		gen, err := seal.WrappedGeneration(wrapped)
		if err != nil {
			clear(dek)
			return nil, fmt.Errorf("keystore: new key for %s: %w", ref, err)
		}
		tag, err := q.Exec(ctx, `INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES ($1, $2, $3, $4)
ON CONFLICT (domain, ref) DO NOTHING`, int16(seal.DomainPayMonth), ref, int32(gen), wrapped)
		if err != nil {
			clear(dek)
			return nil, fmt.Errorf("keystore: store the key of %s: %w", ref, err)
		}
		if tag.RowsAffected() == 1 {
			return dek, nil
		}
		clear(dek)
	}
	return nil, ErrNoKey
}

func (s *Store) Seal(ctx context.Context, q Querier, at time.Time, p seal.Purpose, b seal.Binding, text string) ([]byte, error) {
	if !ValidReason(text) {
		return nil, ErrReason
	}
	dek, err := s.ensure(ctx, q, MonthRef(at))
	if err != nil {
		return nil, err
	}
	defer clear(dek)
	return seal.Seal(dek, p, b, []byte(text))
}

func (s *Store) Open(ctx context.Context, q Reader, at time.Time, p seal.Purpose, b seal.Binding, sealed []byte) (string, error) {
	dek, err := s.key(ctx, q, MonthRef(at))
	if err != nil {
		return "", err
	}
	defer clear(dek)
	data, err := seal.Open(dek, p, b, sealed)
	if err != nil {
		return "", fmt.Errorf("keystore: open %s.%s: %w", b.Table, b.Column, err)
	}
	defer clear(data)
	return string(data), nil
}

func (s *Store) SealReason(ctx context.Context, q Querier, at time.Time, table, column, row, text string) ([]byte, error) {
	return s.Seal(ctx, q, at, seal.PayReason, Binding(table, column, row), text)
}

func (s *Store) OptionalReason(ctx context.Context, q Querier, at time.Time, table, column, row string, text *string) ([]byte, error) {
	if text == nil || *text == "" {
		return nil, nil
	}
	return s.SealReason(ctx, q, at, table, column, row, *text)
}

func (s *Store) Reason(ctx context.Context, q Reader, at *time.Time, table, column, row string, plain *string, sealed []byte) (*string, error) {
	if sealed == nil {
		return plain, nil
	}
	if at == nil {
		return nil, fmt.Errorf("keystore: %s.%s sealed without its time", table, column)
	}
	text, err := s.Open(ctx, q, *at, seal.PayReason, Binding(table, column, row), sealed)
	if err != nil {
		return nil, err
	}
	return &text, nil
}

func (s *Store) SealAudit(ctx context.Context, q Querier, at time.Time, prevHash []byte, reason string) ([]byte, error) {
	return s.Seal(ctx, q, at, seal.PayAuditReason, AuditBinding(prevHash), reason)
}

func (s *Store) OpenAudit(ctx context.Context, q Reader, at time.Time, prevHash, sealed []byte) (string, error) {
	return s.Open(ctx, q, at, seal.PayAuditReason, AuditBinding(prevHash), sealed)
}

func (s *Store) AuditSealer() audit.SealFunc {
	return func(ctx context.Context, tx pgx.Tx, at time.Time, prevHash []byte, reason string) ([]byte, error) {
		return s.SealAudit(ctx, tx, at, prevHash, reason)
	}
}
