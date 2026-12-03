package stars

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"

	"doxland/tgbot/internal/keystore"
	"doxland/tgbot/internal/payclient"
	"doxland/tgbot/internal/rpc"
	"doxland/tgbot/internal/seal"
)

const (
	relayBatch       = 100
	relayParallel    = 8
	relayCallTimeout = 5 * time.Second
	relayMaxAttempts = 100
	relayMaxBackoff  = 600 * time.Second
)

type report struct {
	ID       int64
	Kind     string
	Payload  []byte
	Attempts int
}

func Backoff(attempts int, max time.Duration) time.Duration {
	if attempts < 1 {
		attempts = 1
	}
	d := max
	if attempts-1 < 30 {
		d = min(max, time.Duration(1<<(attempts-1))*time.Second)
	}
	half := d / 2
	var b [8]byte
	if _, err := rand.Read(b[:]); err != nil {
		return d
	}
	if half <= 0 {
		return d
	}
	return half + time.Duration(binary.BigEndian.Uint64(b[:])%uint64(half+1))
}

type sealedReport struct {
	report
	day    time.Time
	sealed []byte
}

func (s *Service) RelayOnce(ctx context.Context) (int, error) {
	now := s.Now().UTC()
	rows, err := s.Pool.Query(ctx, `SELECT id, kind, key_day, payload_sealed, attempts FROM pay_reports WHERE state = 'queued' AND next_at <= $1
ORDER BY next_at, id LIMIT $2`, now, relayBatch)
	if err != nil {
		return 0, err
	}
	sealedList, err := pgx.CollectRows(rows, func(r pgx.CollectableRow) (sealedReport, error) {
		var out sealedReport
		err := r.Scan(&out.ID, &out.Kind, &out.day, &out.sealed, &out.Attempts)
		return out, err
	})
	if err != nil {
		return 0, err
	}
	list := make([]report, 0, len(sealedList))
	for _, x := range sealedList {
		payload, err := s.Keys.OpenDay(ctx, s.Pool, x.day, seal.PayReportPayload, keystore.PayloadBinding("pay_reports", x.ID), x.sealed)
		if err != nil {
			return 0, err
		}
		x.Payload = payload
		list = append(list, x.report)
	}
	defer func() {
		for _, r := range list {
			clear(r.Payload)
		}
	}()
	sem := make(chan struct{}, relayParallel)
	done := make(chan error, len(list))
	for _, r := range list {
		sem <- struct{}{}
		go func() {
			defer func() { <-sem }()
			done <- s.deliver(ctx, r)
		}()
	}
	var first error
	for range list {
		if err := <-done; err != nil && first == nil {
			first = err
		}
	}
	return len(list), first
}

func (s *Service) deliver(ctx context.Context, r report) error {
	cctx, cancel := context.WithTimeout(ctx, relayCallTimeout)
	defer cancel()
	err := s.send(cctx, r)
	now := s.Now().UTC()
	if err == nil {
		_, err := s.Pool.Exec(ctx, "UPDATE pay_reports SET state = 'done', done_at = $2, attempts = attempts + 1, last_error = NULL WHERE id = $1", r.ID, now)
		return err
	}
	code := rpc.CodeOf(err)
	if !codeOK(code) {
		code = "malformed"
	}
	status := rpc.StatusOf(err)
	attempts := r.Attempts + 1
	permanent := errors.Is(err, errReport) || status >= 400 && status < 500 && status != 408 && status != 429
	if permanent || attempts >= relayMaxAttempts {
		s.Log.Error("pay_report_dead", "code", "pay_report_dead", "kind", r.Kind, "error", code)
		_, err := s.Pool.Exec(ctx, "UPDATE pay_reports SET state = 'dead', done_at = $2, attempts = $3, last_error = $4 WHERE id = $1",
			r.ID, now, attempts, code)
		return err
	}
	_, uerr := s.Pool.Exec(ctx, "UPDATE pay_reports SET attempts = $2, next_at = $3, last_error = $4 WHERE id = $1",
		r.ID, attempts, now.Add(Backoff(attempts, relayMaxBackoff)), code)
	return uerr
}

func codeOK(c string) bool {
	if c == "" || len(c) > 64 || c[0] < 'a' || c[0] > 'z' {
		return false
	}
	for i := 0; i < len(c); i++ {
		if !(c[i] >= 'a' && c[i] <= 'z' || c[i] >= '0' && c[i] <= '9' || c[i] == '_') {
			return false
		}
	}
	return true
}

var errReport = errors.New("stars: malformed report")

func (s *Service) send(ctx context.Context, r report) error {
	switch r.Kind {
	case "refund_result":
		var p struct {
			RefundID string  `json:"refund_id"`
			Outcome  string  `json:"outcome"`
			Code     *string `json:"code"`
		}
		if err := json.Unmarshal(r.Payload, &p); err != nil || !uuidPattern.MatchString(p.RefundID) {
			return errReport
		}
		code := ""
		if p.Code != nil {
			code = *p.Code
		}
		return s.Pay.RefundResult(ctx, p.RefundID, p.Outcome, code)
	case "refunded":
		var p struct {
			ChargeID string `json:"charge_id"`
		}
		if err := json.Unmarshal(r.Payload, &p); err != nil || !chargePattern.MatchString(p.ChargeID) {
			return errReport
		}
		_, err := s.Pay.Refunded(ctx, p.ChargeID)
		return err
	case "reconciled_payment":
		var p struct {
			ChargeID  string `json:"charge_id"`
			OrderID   string `json:"order_id"`
			PayerTgID int64  `json:"payer_tg_id"`
			Stars     int64  `json:"stars"`
			Payload   string `json:"payload"`
		}
		if err := json.Unmarshal(r.Payload, &p); err != nil || !uuidPattern.MatchString(p.OrderID) || !chargePattern.MatchString(p.ChargeID) {
			return errReport
		}
		res, err := s.Pay.Payment(ctx, payclient.PaymentRequest{ChargeID: p.ChargeID, OrderID: p.OrderID, PayerTgID: p.PayerTgID, Stars: p.Stars,
			Source: "reconcile"})
		if err != nil {
			if rpc.StatusOf(err) == 404 && rpc.CodeOf(err) == "unknown_order" {
				return s.orphan(ctx, p.ChargeID, p.PayerTgID)
			}
			return err
		}
		l, err := s.lookup(ctx, s.Pool, p.OrderID)
		if err != nil || l == nil {
			return err
		}
		return s.afterPayment(ctx, l, Payment{From: p.PayerTgID, Currency: Currency, Total: p.Stars, Payload: p.Payload, ChargeID: p.ChargeID},
			res.State)
	}
	return errReport
}
