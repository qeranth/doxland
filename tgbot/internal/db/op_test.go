package db

import (
	"errors"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

func TestOpNamesTheOperationAndKeepsTheCause(t *testing.T) {
	if Op("channel: mark a message sent", nil) != nil {
		t.Fatal("a nil error must stay nil")
	}
	cause := &pgconn.PgError{Code: "40P01"}
	err := Op("channel: mark a message sent", cause)
	if err.Error() != "channel: mark a message sent: "+cause.Error() || !Retryable(err) || !errors.Is(err, cause) {
		t.Fatalf("wrapped error %q lost its cause", err)
	}
	if !errors.Is(Op("links: read a pending token", pgx.ErrNoRows), pgx.ErrNoRows) {
		t.Fatal("no-rows must stay detectable")
	}
	if code(Op("x", &pgconn.PgError{Code: "57014"})) != "57014" {
		t.Fatal("the SQLSTATE must stay readable through the wrap")
	}
}
