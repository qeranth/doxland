package operator

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"golang.org/x/sys/unix"

	"doxland/pay/internal/address"
	"doxland/pay/internal/audit"
	"doxland/pay/internal/bip32"
	"doxland/pay/internal/clock"
	"doxland/pay/internal/config"
	"doxland/pay/internal/db"
	"doxland/pay/internal/ids"
	"doxland/pay/internal/invariants"
	"doxland/pay/internal/keystore"
	"doxland/pay/internal/payments"
	"doxland/pay/internal/registry"
)

const (
	ExitOK       = 0
	ExitUsage    = 2
	ExitRefused  = 3
	ExitProblems = 6
)

type Env struct {
	Cfg      *config.Config
	Pool     *pgxpool.Pool
	Clock    clock.Clock
	Keys     *keystore.Store
	Out      io.Writer
	Actor    audit.Actor
	Terminal func() bool
	Rescan   func(ctx context.Context, network string, from int64, reason string, actor audit.Actor) error
}

func StdinTerminal() bool {
	_, err := unix.IoctlGetTermios(int(os.Stdin.Fd()), unix.TCGETS)
	return err == nil
}

type flags struct {
	reason  string
	confirm string
	gap     int
	from    int64
}

func parse(args []string, withGap, withFrom bool) ([]string, flags, error) {
	var f flags
	fs := flag.NewFlagSet("doxland-pay", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&f.reason, "reason", "", "")
	fs.StringVar(&f.confirm, "confirm", "", "")
	if withGap {
		fs.IntVar(&f.gap, "gap", 50, "")
	}
	if withFrom {
		fs.Int64Var(&f.from, "from", 0, "")
	}
	var positional []string
	rest := args
	for len(rest) > 0 {
		if err := fs.Parse(rest); err != nil {
			return nil, f, err
		}
		rest = fs.Args()
		if len(rest) > 0 {
			positional = append(positional, rest[0])
			rest = rest[1:]
		}
	}
	f.reason = strings.TrimSpace(f.reason)
	if f.reason == "" || len([]rune(f.reason)) > 500 || strings.ContainsAny(f.reason, "\x00") {
		return nil, f, errors.New("--reason is required (1 to 500 characters)")
	}
	return positional, f, nil
}

func (e *Env) confirmAllowed(f flags) error {
	if f.confirm == "" {
		return nil
	}
	if e.Cfg.Env == config.Production && !e.Terminal() {
		return errors.New("confirmation needs a terminal in production")
	}
	return nil
}

func (e *Env) usage(msg string) int {
	fmt.Fprintln(e.Out, "error: "+msg)
	return ExitUsage
}

func (e *Env) AddressSet(ctx context.Context, args []string) int {
	pos, f, err := parse(args, false, false)
	if err != nil {
		return e.usage(err.Error())
	}
	if len(pos) != 2 {
		return e.usage("usage: address set <network> <address> --reason R [--confirm FP]")
	}
	network := pos[0]
	nw, ok := registry.NetworkByCode(network)
	if !ok || nw.Family == registry.UTXO {
		return e.usage("unknown account-chain network")
	}
	canon, err := address.Canonical(network, pos[1])
	if err != nil {
		return e.usage("the address does not validate for " + nw.Name)
	}
	fp := address.Fingerprint("address", network, canon)
	fmt.Fprintf(e.Out, "network      %s\ncanonical    %s\ndisplay      %s\nfingerprint  %s\n", nw.Name, canon,
		address.Display(network, canon), fp)
	if f.confirm == "" {
		fmt.Fprintln(e.Out, "nothing changed; compare the address with the wallet, then run again with --confirm and the fingerprint")
		return ExitOK
	}
	if err := e.confirmAllowed(f); err != nil {
		return e.usage(err.Error())
	}
	if f.confirm != fp {
		fmt.Fprintln(e.Out, "error: the confirmation does not match the fingerprint")
		return ExitRefused
	}
	now := e.Clock.Now()
	err = db.Tx(ctx, e.Pool, func(tx pgx.Tx) error {
		old, ok, err := payments.ActiveAddress(ctx, tx, network)
		if err != nil {
			return err
		}
		if ok && old.Address == canon {
			return errors.New("this address is already active")
		}
		if ok {
			until := now.Add(e.Cfg.LateWindow + e.Cfg.Quarantine)
			mac := address.RowMAC(e.Cfg.AddressKey, "receiving_addresses", old.ID, network, old.Address, "retired", old.ActivatedAt)
			if _, err := tx.Exec(ctx, `UPDATE receiving_addresses SET state = 'retired', retired_at = $2, watch_until = $3, mac = $4
                WHERE id = $1`, old.ID, now, until, mac); err != nil {
				return err
			}
			if err := audit.Append(ctx, tx, now, e.Actor, audit.Entry{Action: "address.retire", TargetType: "address", TargetID: old.ID,
				Reason: f.reason, Details: map[string]any{"network": network, "fingerprint": old.Fingerprint}}, e.Keys.AuditSealer()); err != nil {
				return err
			}
		}
		id := ids.UUIDv7(now)
		mac := address.RowMAC(e.Cfg.AddressKey, "receiving_addresses", id, network, canon, "active", &now)
		sealed, err := e.Keys.SealReason(ctx, tx, now, "receiving_addresses", "reason", id, f.reason)
		if err != nil {
			return fmt.Errorf("seal the reason: %w", err)
		}
		if _, err := tx.Exec(ctx, `INSERT INTO receiving_addresses (id, network, address, fingerprint, state, reason_sealed, created_at,
            activated_at, mac) VALUES ($1, $2, $3, $4, 'active', $5, $6, $6, $7)`, id, network, canon, fp, sealed, now, mac); err != nil {
			return err
		}
		for _, action := range []string{"address.set", "address.activate"} {
			if err := audit.Append(ctx, tx, now, e.Actor, audit.Entry{Action: action, TargetType: "address", TargetID: id,
				Reason: f.reason, Details: map[string]any{"network": network, "fingerprint": fp}}, e.Keys.AuditSealer()); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		fmt.Fprintln(e.Out, "error: "+err.Error())
		return ExitRefused
	}
	fmt.Fprintf(e.Out, "activated; add this pin to DOXLAND_PAY_PINS and restart pay:\naddress:%s:%s\n", network, fp)
	return ExitOK
}

func (e *Env) XpubSet(ctx context.Context, args []string) int {
	pos, f, err := parse(args, true, false)
	if err != nil {
		return e.usage(err.Error())
	}
	if len(pos) != 2 {
		return e.usage("usage: xpub set <network> <xpub> --gap N --reason R [--confirm FP]")
	}
	network, raw := pos[0], pos[1]
	if network != "bitcoin" && network != "litecoin" {
		return e.usage("xpubs are for bitcoin and litecoin")
	}
	if f.gap < 1 || f.gap > 1000 {
		return e.usage("--gap must be 1 to 1000")
	}
	key, err := bip32.Parse(network, raw)
	if err != nil {
		return e.usage("the extended public key is not an account-level BIP84 key for " + network)
	}
	fp := address.Fingerprint("xpub", network, raw)
	fmt.Fprintf(e.Out, "network      %s\nfingerprint  %s\ngap limit    %d\n", network, fp, f.gap)
	for i := uint32(0); i < 3; i++ {
		d, err := key.ReceiveAddress(network, i)
		if err != nil {
			return e.usage("derivation failed")
		}
		fmt.Fprintf(e.Out, "receive %d    %s\n", d.Index, d.Address)
	}
	if f.confirm == "" {
		fmt.Fprintln(e.Out, "nothing changed; compare the three addresses with the wallet, then run again with --confirm and the fingerprint")
		return ExitOK
	}
	if err := e.confirmAllowed(f); err != nil {
		return e.usage(err.Error())
	}
	if f.confirm != fp {
		fmt.Fprintln(e.Out, "error: the confirmation does not match the fingerprint")
		return ExitRefused
	}
	now := e.Clock.Now()
	err = db.Tx(ctx, e.Pool, func(tx pgx.Tx) error {
		old, ok, err := payments.ActiveXpub(ctx, tx, network, true)
		if err != nil {
			return err
		}
		if ok && old.Xpub == raw {
			return errors.New("this xpub is already active")
		}
		if ok {
			mac := address.RowMAC(e.Cfg.AddressKey, "xpubs", old.ID, network, old.Xpub, "retired", old.ActivatedAt)
			if _, err := tx.Exec(ctx, `UPDATE xpubs SET state = 'retired', retired_at = $2, mac = $3 WHERE id = $1`, old.ID, now, mac); err != nil {
				return err
			}
		}
		id := ids.UUIDv7(now)
		mac := address.RowMAC(e.Cfg.AddressKey, "xpubs", id, network, raw, "active", &now)
		sealed, err := e.Keys.SealReason(ctx, tx, now, "xpubs", "reason", id, f.reason)
		if err != nil {
			return fmt.Errorf("seal the reason: %w", err)
		}
		if _, err := tx.Exec(ctx, `INSERT INTO xpubs (id, network, xpub, fingerprint, state, gap_limit, reason_sealed, created_at,
            activated_at, mac) VALUES ($1, $2, $3, $4, 'active', $5, $6, $7, $7, $8)`, id, network, raw, fp, f.gap, sealed, now, mac); err != nil {
			return err
		}
		for _, action := range []string{"xpub.set", "xpub.activate"} {
			if err := audit.Append(ctx, tx, now, e.Actor, audit.Entry{Action: action, TargetType: "xpub", TargetID: id,
				Reason: f.reason, Details: map[string]any{"network": network, "fingerprint": fp, "gap_limit": int64(f.gap)}}, e.Keys.AuditSealer()); err != nil {
				return err
			}
		}
		return nil
	})
	if err != nil {
		fmt.Fprintln(e.Out, "error: "+err.Error())
		return ExitRefused
	}
	fmt.Fprintf(e.Out, "activated; add this pin to DOXLAND_PAY_PINS and restart pay:\nxpub:%s:%s\n", network, fp)
	return ExitOK
}

func (e *Env) TokenAdd(ctx context.Context, args []string) int {
	pos, f, err := parse(args, false, false)
	if err != nil {
		return e.usage(err.Error())
	}
	if len(pos) != 3 {
		return e.usage("usage: token add <asset key> <contract> <decimals> --reason R [--confirm FP]")
	}
	reg, err := registry.New(pos[0] + ":" + pos[1] + ":" + pos[2])
	if err != nil {
		return e.usage("only a pair without a built-in contract can take an extra token, with a valid contract and decimals")
	}
	fp := reg.ExtraTokens()[pos[0]]
	a, _ := reg.Asset(pos[0])
	fmt.Fprintf(e.Out, "asset        %s\ncontract     %s\ndecimals     %d\nfingerprint  %s\n", a.Key, a.Canon, a.Decimals, fp)
	if f.confirm == "" {
		fmt.Fprintln(e.Out, "nothing changed; compare the contract with the issuer's list, then run again with --confirm and the fingerprint")
		return ExitOK
	}
	if err := e.confirmAllowed(f); err != nil {
		return e.usage(err.Error())
	}
	if f.confirm != fp {
		fmt.Fprintln(e.Out, "error: the confirmation does not match the fingerprint")
		return ExitRefused
	}
	err = db.Tx(ctx, e.Pool, func(tx pgx.Tx) error {
		return audit.Append(ctx, tx, e.Clock.Now(), e.Actor, audit.Entry{Action: "token.add", TargetType: "network",
			TargetID: a.Network, Reason: f.reason, Details: map[string]any{"asset": a.Key, "fingerprint": fp, "decimals": int64(a.Decimals)}},
			e.Keys.AuditSealer())
	})
	if err != nil {
		fmt.Fprintln(e.Out, "error: "+err.Error())
		return ExitRefused
	}
	fmt.Fprintf(e.Out, "recorded; add to DOXLAND_PAY_EXTRA_TOKENS:\n%s:%s:%d\nand to DOXLAND_PAY_PINS:\ntoken:%s:%s\n", a.Key, a.Canon,
		a.Decimals, a.Key, fp)
	return ExitOK
}

func (e *Env) Pins(ctx context.Context) int {
	var pins []string
	for _, nw := range registry.Networks {
		if nw.Family == registry.UTXO {
			x, ok, err := payments.ActiveXpub(ctx, e.Pool, nw.Code, false)
			if err != nil {
				return e.usage("database")
			}
			if ok {
				pins = append(pins, "xpub:"+nw.Code+":"+x.Fingerprint)
			}
			continue
		}
		a, ok, err := payments.ActiveAddress(ctx, e.Pool, nw.Code)
		if err != nil {
			return e.usage("database")
		}
		if ok {
			pins = append(pins, "address:"+nw.Code+":"+a.Fingerprint)
		}
	}
	for key, fp := range e.Cfg.Registry.ExtraTokens() {
		pins = append(pins, "token:"+key+":"+fp)
	}
	sort.Strings(pins)
	fmt.Fprintln(e.Out, "DOXLAND_PAY_PINS="+strings.Join(pins, ","))
	return ExitOK
}

func (e *Env) Switch(ctx context.Context, what, op string, args []string) int {
	pos, f, err := parse(args, false, false)
	if err != nil {
		return e.usage(err.Error())
	}
	if len(pos) != 1 || (op != "enable" && op != "disable") {
		return e.usage("usage: " + what + " enable|disable <" + what + "> --reason R")
	}
	now := e.Clock.Now()
	err = db.Tx(ctx, e.Pool, func(tx pgx.Tx) error {
		var tag interface{ RowsAffected() int64 }
		var target, action string
		switch what {
		case "network":
			if !registry.IsNetwork(pos[0]) {
				return errors.New("unknown network")
			}
			sealed, err := e.Keys.SealReason(ctx, tx, now, "network_switches", "reason", pos[0], f.reason)
			if err != nil {
				return fmt.Errorf("seal the reason: %w", err)
			}
			t, err := tx.Exec(ctx, `UPDATE network_switches SET enabled = $2, version = version + 1, updated_at = $3, updated_by = $4,
                reason = NULL, reason_sealed = $5 WHERE network = $1 AND enabled <> $2`, pos[0], op == "enable", now, e.Actor.Name, sealed)
			if err != nil {
				return err
			}
			tag, target, action = t, pos[0], "network."+op
		case "asset":
			a, ok := e.Cfg.Registry.Asset(pos[0])
			if !ok {
				return errors.New("unknown asset key")
			}
			var off []string
			if err := tx.QueryRow(ctx, `SELECT assets_off FROM network_switches WHERE network = $1 FOR UPDATE`, a.Network).Scan(&off); err != nil {
				return err
			}
			has := slices.Contains(off, a.Code)
			if op == "disable" && !has {
				off = append(off, a.Code)
			} else if op == "enable" && has {
				off = slices.DeleteFunc(off, func(x string) bool { return x == a.Code })
			} else {
				return errors.New("no change")
			}
			if off == nil {
				off = []string{}
			}
			sealed, err := e.Keys.SealReason(ctx, tx, now, "network_switches", "reason", a.Network, f.reason)
			if err != nil {
				return fmt.Errorf("seal the reason: %w", err)
			}
			t, err := tx.Exec(ctx, `UPDATE network_switches SET assets_off = $2, version = version + 1, updated_at = $3, updated_by = $4,
                reason = NULL, reason_sealed = $5 WHERE network = $1`, a.Network, off, now, e.Actor.Name, sealed)
			if err != nil {
				return err
			}
			tag, target, action = t, a.Network, "asset."+op
		default:
			return errors.New("unknown switch")
		}
		if tag.RowsAffected() == 0 {
			return errors.New("no change")
		}
		return audit.Append(ctx, tx, now, e.Actor, audit.Entry{Action: action, TargetType: "network", TargetID: target,
			Reason: f.reason, Details: map[string]any{"subject": pos[0]}}, e.Keys.AuditSealer())
	})
	if err != nil {
		fmt.Fprintln(e.Out, "error: "+err.Error())
		return ExitRefused
	}
	fmt.Fprintf(e.Out, "%s %sd\n", pos[0], op)
	return ExitOK
}

func (e *Env) RescanCmd(ctx context.Context, args []string) int {
	pos, f, err := parse(args, false, true)
	if err != nil {
		return e.usage(err.Error())
	}
	if len(pos) != 1 || f.from < 1 {
		return e.usage("usage: rescan <network> --from H --reason R")
	}
	if err := e.Rescan(ctx, pos[0], f.from, f.reason, e.Actor); err != nil {
		fmt.Fprintln(e.Out, "error: rescan refused")
		return ExitRefused
	}
	fmt.Fprintf(e.Out, "%s rewound to %d\n", pos[0], f.from)
	return ExitOK
}

func (e *Env) Invariants(ctx context.Context, args []string) int {
	runner := &invariants.Runner{Pool: e.Pool, Clock: e.Clock, Keys: e.Keys}
	if len(args) >= 1 && args[0] == "check" {
		res, err := runner.Run(ctx, e.Actor)
		if err != nil {
			fmt.Fprintln(e.Out, "error: the check could not run")
			return ExitRefused
		}
		fmt.Fprintf(e.Out, "run %d ok=%t violations=%d\n", res.RunID, res.OK, len(res.Violations))
		for _, v := range res.Violations {
			fmt.Fprintf(e.Out, "  check %d %s %s\n", v.Check, v.Code, v.Ref)
		}
		if !res.OK {
			return ExitProblems
		}
		return ExitOK
	}
	if len(args) >= 2 && args[0] == "ack" {
		id, err := strconv.ParseInt(args[1], 10, 64)
		if err != nil {
			return e.usage("usage: invariants ack <run id> --reason R")
		}
		_, f, err := parse(args[2:], false, false)
		if err != nil {
			return e.usage(err.Error())
		}
		if err := runner.Ack(ctx, id, f.reason, e.Actor); err != nil {
			fmt.Fprintln(e.Out, "error: "+err.Error())
			return ExitRefused
		}
		fmt.Fprintf(e.Out, "run %d acknowledged\n", id)
		return ExitOK
	}
	return e.usage("usage: invariants check | invariants ack <run id> --reason R")
}

func (e *Env) AuditVerify(ctx context.Context) int {
	var res audit.VerifyResult
	err := db.ReadOnly(ctx, e.Pool, func(tx pgx.Tx) error {
		var err error
		res, err = audit.Verify(ctx, tx)
		return err
	})
	if err != nil {
		fmt.Fprintln(e.Out, "error: the verification could not run")
		return ExitRefused
	}
	if !res.OK {
		fmt.Fprintf(e.Out, "broken at seq %d after %d rows\n", *res.FirstBad, res.Checked)
		return ExitProblems
	}
	fmt.Fprintf(e.Out, "ok, %d rows\n", res.Checked)
	return ExitOK
}

func (e *Env) Status(ctx context.Context, svc *payments.Service) int {
	problems := 0
	fmt.Fprintf(e.Out, "env %s  crypto=%t  stars=%t\n", e.Cfg.Env, e.Cfg.CryptoEnabled, e.Cfg.StarsEnabled)
	nets, err := svc.Networks(ctx)
	if err != nil {
		return e.usage("database")
	}
	for _, n := range nets {
		line := fmt.Sprintf("%-9s enabled=%-5t", n.Code, n.Enabled)
		if n.Address != nil {
			line += fmt.Sprintf(" address=%s %s integrity=%s", n.Address.Fingerprint, n.Address.Address, n.Address.Integrity)
			if n.Address.Integrity != payments.IntegrityOK {
				problems++
			}
		}
		if n.Xpub != nil {
			line += fmt.Sprintf(" xpub=%s next=%d gap=%d/%d integrity=%s", n.Xpub.Fingerprint, n.Xpub.NextIndex, n.Xpub.GapUsed,
				n.Xpub.GapLimit, n.Xpub.Integrity)
			if n.Xpub.Integrity != payments.IntegrityOK {
				problems++
			}
		}
		for _, r := range n.Retired {
			if r.Integrity != payments.IntegrityOK {
				problems++
			}
		}
		fmt.Fprintln(e.Out, line)
	}
	watchers, err := svc.Watchers(ctx)
	if err != nil {
		return e.usage("database")
	}
	for _, w := range watchers {
		le := "-"
		if w.LastError != nil {
			le = *w.LastError
		}
		fmt.Fprintf(e.Out, "watcher %-9s %-9s last_error=%s\n", w.Network, w.State, le)
	}
	oracle, err := svc.OracleAssets(ctx)
	if err != nil {
		return e.usage("database")
	}
	for _, a := range oracle {
		fmt.Fprintf(e.Out, "oracle %-5s %s\n", a.Asset, a.State)
	}
	ov, err := svc.Overview(ctx)
	if err != nil {
		return e.usage("database")
	}
	fmt.Fprintf(e.Out, "review open=%d paused=%t\n", ov.Review.Open, ov.Paused)
	if ov.Invariants != nil {
		fmt.Fprintf(e.Out, "invariants run=%d ok=%t unacknowledged=%t\n", ov.Invariants.ID, ov.Invariants.OK, ov.Invariants.Unacknowledged)
		if ov.Invariants.Unacknowledged {
			problems++
		}
	}
	if ov.Review.OldestSeconds != nil && *ov.Review.OldestSeconds > int64(time.Hour/time.Second) {
		problems++
	}
	if problems > 0 {
		fmt.Fprintf(e.Out, "%d problem(s)\n", problems)
		return ExitProblems
	}
	return ExitOK
}
