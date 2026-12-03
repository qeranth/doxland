package config

import (
	"context"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"math/big"
	"net"
	"net/netip"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"syscall"
	"time"

	"doxland/pay/internal/registry"
)

type Env string

const (
	QA         Env = "qa"
	Production Env = "production"
)

var Sources = []string{"coinbase", "kraken", "binance", "coingecko"}

type Config struct {
	Env            Env
	Addr           string
	MetricsAddr    string
	KeydSocket     string
	DatabaseURL    string
	MaxConns       int32
	VerifyKeys     map[string][]byte
	CoreURL        *url.URL
	CoreKeyID      string
	CoreKey        []byte
	TgURL          *url.URL
	TgKeyID        string
	TgKey          []byte
	AddressKey     []byte
	CursorKey      []byte
	CryptoEnabled  bool
	StarsEnabled   bool
	LogLevel       slog.Level
	Pins           map[string]string
	ExtraTokens    string
	RPC            map[string][2][]*url.URL
	RPCSpacing     time.Duration
	PriceURLs      map[string]*url.URL
	InvoiceWindow  time.Duration
	LateWindow     time.Duration
	Quarantine     time.Duration
	LargeCents     int64
	StarsMax       int64
	StarsUSDMicros int64
	UTXOMinBits    map[string]uint32
	Registry       *registry.Registry
	ResolveHost    func(ctx context.Context, host string) ([]netip.Addr, error)
}

type Error struct{ Var string }

func (e *Error) Error() string { return "config: invalid or missing " + e.Var }

func bad(v string) error { return &Error{Var: v} }

var (
	keyIDPattern   = regexp.MustCompile(`^(web|tgbot)-[0-9]{1,4}$`)
	payKeyPattern  = regexp.MustCompile(`^pay-[0-9]{1,4}$`)
	hexKeyPattern  = regexp.MustCompile(`^[0-9a-f]{64}$`)
	fpPattern      = `[0-9A-HJKMNP-TV-Z]{4}(-[0-9A-HJKMNP-TV-Z]{4}){3}`
	pinPattern     = regexp.MustCompile(`^(address|xpub):([a-z]+):(` + fpPattern + `)$`)
	tokenPinRegexp = regexp.MustCompile(`^token:([a-z]+\.[A-Z]{3,4}):(` + fpPattern + `)$`)
)

var ProductionMinBits = map[string]uint32{"bitcoin": 0x18011978, "litecoin": 0x1a10c6e6}

const QAMinBits = 0x207fffff

func Load(getenv func(string) string) (*Config, error) {
	c := &Config{VerifyKeys: map[string][]byte{}, Pins: map[string]string{}, RPC: map[string][2][]*url.URL{},
		PriceURLs: map[string]*url.URL{}, UTXOMinBits: map[string]uint32{}}
	switch Env(getenv("DOXLAND_ENV")) {
	case QA:
		c.Env = QA
	case Production:
		c.Env = Production
	default:
		return nil, bad("DOXLAND_ENV")
	}
	var err error
	if c.Addr, err = loopbackAddr(getenv, "DOXLAND_PAY_ADDR"); err != nil {
		return nil, err
	}
	if c.MetricsAddr, err = loopbackAddr(getenv, "DOXLAND_PAY_METRICS_ADDR"); err != nil {
		return nil, err
	}
	if c.KeydSocket, err = SocketPath(getenv("DOXLAND_KEYD_SOCKET")); err != nil {
		return nil, bad("DOXLAND_KEYD_SOCKET")
	}
	c.DatabaseURL = getenv("DOXLAND_PAY_DATABASE_URL")
	if !strings.HasPrefix(c.DatabaseURL, "postgres://") && !strings.HasPrefix(c.DatabaseURL, "postgresql://") {
		return nil, bad("DOXLAND_PAY_DATABASE_URL")
	}
	n, err := intRange(getenv, "DOXLAND_PAY_DATABASE_MAX_CONNECTIONS", 1, 20, -1)
	if err != nil {
		return nil, err
	}
	c.MaxConns = int32(n)
	if err := c.parseVerifyKeys(getenv("DOXLAND_PAY_HMAC_KEYS")); err != nil {
		return nil, err
	}
	if c.CoreURL, err = serviceURL(getenv, "DOXLAND_PAY_CORE_URL"); err != nil {
		return nil, err
	}
	if c.TgURL, err = serviceURL(getenv, "DOXLAND_PAY_TG_URL"); err != nil {
		return nil, err
	}
	if c.CoreKeyID = getenv("DOXLAND_PAY_CORE_HMAC_KEY_ID"); !payKeyPattern.MatchString(c.CoreKeyID) {
		return nil, bad("DOXLAND_PAY_CORE_HMAC_KEY_ID")
	}
	if c.TgKeyID = getenv("DOXLAND_PAY_TG_HMAC_KEY_ID"); !payKeyPattern.MatchString(c.TgKeyID) {
		return nil, bad("DOXLAND_PAY_TG_HMAC_KEY_ID")
	}
	for name, dst := range map[string]*[]byte{
		"DOXLAND_PAY_CORE_HMAC_KEY": &c.CoreKey, "DOXLAND_PAY_TG_HMAC_KEY": &c.TgKey,
		"DOXLAND_PAY_ADDRESS_KEY": &c.AddressKey, "DOXLAND_PAY_CURSOR_KEY": &c.CursorKey,
	} {
		k, err := secret(getenv(name))
		if err != nil {
			return nil, bad(name)
		}
		*dst = k
	}
	if err := c.checkDistinct(); err != nil {
		return nil, err
	}
	if c.CryptoEnabled, err = boolVar(getenv, "DOXLAND_PAY_CRYPTO_ENABLED"); err != nil {
		return nil, err
	}
	if c.StarsEnabled, err = boolVar(getenv, "DOXLAND_PAY_STARS_ENABLED"); err != nil {
		return nil, err
	}
	switch getenv("DOXLAND_PAY_LOG") {
	case "error":
		c.LogLevel = slog.LevelError
	case "warn":
		c.LogLevel = slog.LevelWarn
	case "info":
		c.LogLevel = slog.LevelInfo
	case "debug":
		if c.Env == Production {
			return nil, bad("DOXLAND_PAY_LOG")
		}
		c.LogLevel = slog.LevelDebug
	default:
		return nil, bad("DOXLAND_PAY_LOG")
	}
	c.ExtraTokens = getenv("DOXLAND_PAY_EXTRA_TOKENS")
	if c.Registry, err = registry.New(c.ExtraTokens); err != nil {
		return nil, bad("DOXLAND_PAY_EXTRA_TOKENS")
	}
	if err := c.parsePins(getenv("DOXLAND_PAY_PINS")); err != nil {
		return nil, err
	}
	for key, fp := range c.Registry.ExtraTokens() {
		if c.Pins["token:"+key] != fp {
			return nil, bad("DOXLAND_PAY_PINS")
		}
	}
	for _, nw := range registry.Networks {
		var lists [2][]*url.URL
		for i, side := range []string{"A", "B"} {
			name := "DOXLAND_PAY_RPC_" + strings.ToUpper(nw.Code) + "_" + side
			raw := getenv(name)
			if raw == "" {
				continue
			}
			parts := strings.Split(raw, ",")
			if len(parts) > 3 {
				return nil, bad(name)
			}
			for _, p := range parts {
				u, err := c.integrationURL(strings.TrimSpace(p))
				if err != nil {
					return nil, bad(name)
				}
				lists[i] = append(lists[i], u)
			}
		}
		if (len(lists[0]) == 0) != (len(lists[1]) == 0) {
			return nil, bad("DOXLAND_PAY_RPC_" + strings.ToUpper(nw.Code) + "_B")
		}
		if len(lists[0]) > 0 {
			if c.Env == Production && sharesHost(lists[0], lists[1]) {
				return nil, bad("DOXLAND_PAY_RPC_" + strings.ToUpper(nw.Code) + "_B")
			}
			c.RPC[nw.Code] = lists
		}
	}
	spacing, err := intRange(getenv, "DOXLAND_PAY_RPC_SPACING_MS", 0, 10000, 200)
	if err != nil {
		return nil, err
	}
	c.RPCSpacing = time.Duration(spacing) * time.Millisecond
	for _, s := range Sources {
		name := "DOXLAND_PAY_PRICE_" + strings.ToUpper(s) + "_URL"
		if raw := getenv(name); raw != "" {
			u, err := c.integrationURL(raw)
			if err != nil {
				return nil, bad(name)
			}
			c.PriceURLs[s] = u
		}
	}
	if c.Env == Production && c.CryptoEnabled && len(c.PriceURLs) < 3 {
		return nil, bad("DOXLAND_PAY_PRICE_COINBASE_URL")
	}
	minutes, err := intRange(getenv, "DOXLAND_PAY_INVOICE_MINUTES", 15, 60, 30)
	if err != nil {
		return nil, err
	}
	c.InvoiceWindow = time.Duration(minutes) * time.Minute
	hours, err := intRange(getenv, "DOXLAND_PAY_LATE_HOURS", 1, 72, 24)
	if err != nil {
		return nil, err
	}
	c.LateWindow = time.Duration(hours) * time.Hour
	days, err := intRange(getenv, "DOXLAND_PAY_QUARANTINE_DAYS", 1, 30, 7)
	if err != nil {
		return nil, err
	}
	c.Quarantine = time.Duration(days) * 24 * time.Hour
	large, err := intRange(getenv, "DOXLAND_PAY_LARGE_CENTS", 1000, 10000000, 50000)
	if err != nil {
		return nil, err
	}
	c.LargeCents = int64(large)
	starsMax, err := intRange(getenv, "DOXLAND_PAY_STARS_MAX", 1, 100000, 10000)
	if err != nil {
		return nil, err
	}
	c.StarsMax = int64(starsMax)
	micros, err := intRange(getenv, "DOXLAND_PAY_STARS_USD_MICROS", 1000, 100000, 13000)
	if err != nil {
		return nil, err
	}
	c.StarsUSDMicros = int64(micros)
	for _, nw := range []string{"bitcoin", "litecoin"} {
		floor := uint32(QAMinBits)
		if c.Env == Production {
			floor = ProductionMinBits[nw]
		}
		name := "DOXLAND_PAY_UTXO_MIN_BITS_" + strings.ToUpper(nw)
		if raw := getenv(name); raw != "" {
			v, err := strconv.ParseUint(strings.TrimPrefix(raw, "0x"), 16, 32)
			if err != nil || !strings.HasPrefix(raw, "0x") || len(raw) != 10 {
				return nil, bad(name)
			}
			t := Target(uint32(v))
			if t == nil || t.Cmp(Target(floor)) > 0 {
				return nil, bad(name)
			}
			floor = uint32(v)
		}
		c.UTXOMinBits[nw] = floor
	}
	c.ResolveHost = func(ctx context.Context, host string) ([]netip.Addr, error) {
		return net.DefaultResolver.LookupNetIP(ctx, "ip", host)
	}
	return c, nil
}

func Target(bits uint32) *big.Int {
	exp := bits >> 24
	mant := bits & 0x007fffff
	if bits&0x00800000 != 0 || mant == 0 {
		return nil
	}
	t := new(big.Int).SetUint64(uint64(mant))
	if exp <= 3 {
		return t.Rsh(t, uint(8*(3-exp)))
	}
	return t.Lsh(t, uint(8*(exp-3)))
}

func loopbackAddr(getenv func(string) string, name string) (string, error) {
	v := getenv(name)
	ap, err := netip.ParseAddrPort(v)
	if err != nil || !ap.Addr().IsLoopback() || ap.Port() == 0 {
		return "", bad(name)
	}
	return v, nil
}

func serviceURL(getenv func(string) string, name string) (*url.URL, error) {
	u, err := url.Parse(getenv(name))
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Path != "" && u.Path != "/") {
		return nil, bad(name)
	}
	ip, err := netip.ParseAddr(u.Hostname())
	if err != nil || !ip.IsLoopback() || u.Port() == "" {
		return nil, bad(name)
	}
	u.Path = ""
	return u, nil
}

func (c *Config) integrationURL(raw string) (*url.URL, error) {
	u, err := url.Parse(raw)
	if err != nil || u.User != nil || u.Fragment != "" || u.Host == "" || u.Opaque != "" {
		return nil, errors.New("url")
	}
	ip, ipErr := netip.ParseAddr(u.Hostname())
	switch c.Env {
	case QA:
		if u.Scheme != "http" || ipErr != nil || !ip.IsLoopback() {
			return nil, errors.New("url")
		}
	case Production:
		if u.Scheme != "https" {
			return nil, errors.New("url")
		}
		host := strings.ToLower(u.Hostname())
		if host == "localhost" || strings.HasSuffix(host, ".localhost") || strings.HasSuffix(host, ".local") ||
			strings.HasSuffix(host, ".internal") || !strings.Contains(host, ".") && ipErr != nil {
			return nil, errors.New("url")
		}
		if ipErr == nil && !PublicAddr(ip) {
			return nil, errors.New("url")
		}
	}
	return u, nil
}

func PublicAddr(ip netip.Addr) bool {
	ip = ip.Unmap()
	if ip.IsLoopback() || ip.IsPrivate() || ip.IsLinkLocalUnicast() || ip.IsLinkLocalMulticast() ||
		ip.IsMulticast() || ip.IsUnspecified() || ip.IsInterfaceLocalMulticast() {
		return false
	}
	for _, p := range []string{"100.64.0.0/10", "192.0.0.0/24", "198.18.0.0/15", "0.0.0.0/8", "240.0.0.0/4", "64:ff9b::/96", "2001:db8::/32", "fc00::/7"} {
		if netip.MustParsePrefix(p).Contains(ip) {
			return false
		}
	}
	return true
}

func sharesHost(a, b []*url.URL) bool {
	for _, x := range a {
		for _, y := range b {
			if strings.EqualFold(x.Hostname(), y.Hostname()) {
				return true
			}
		}
	}
	return false
}

func (c *Config) parseVerifyKeys(raw string) error {
	if raw == "" {
		return bad("DOXLAND_PAY_HMAC_KEYS")
	}
	for item := range strings.SplitSeq(raw, ",") {
		id, hexKey, ok := strings.Cut(strings.TrimSpace(item), ":")
		if !ok || !keyIDPattern.MatchString(id) {
			return bad("DOXLAND_PAY_HMAC_KEYS")
		}
		if _, dup := c.VerifyKeys[id]; dup {
			return bad("DOXLAND_PAY_HMAC_KEYS")
		}
		k, err := secret(hexKey)
		if err != nil {
			return bad("DOXLAND_PAY_HMAC_KEYS")
		}
		c.VerifyKeys[id] = k
	}
	return nil
}

func (c *Config) checkDistinct() error {
	all := [][]byte{c.CoreKey, c.TgKey, c.AddressKey, c.CursorKey}
	for _, k := range c.VerifyKeys {
		all = append(all, k)
	}
	seen := map[string]struct{}{}
	for _, k := range all {
		if _, dup := seen[string(k)]; dup {
			return bad("DOXLAND_PAY_HMAC_KEYS")
		}
		seen[string(k)] = struct{}{}
	}
	return nil
}

func (c *Config) parsePins(raw string) error {
	if strings.TrimSpace(raw) == "" {
		return nil
	}
	for item := range strings.SplitSeq(raw, ",") {
		item = strings.TrimSpace(item)
		if m := pinPattern.FindStringSubmatch(item); m != nil {
			nw, ok := registry.NetworkByCode(m[2])
			if !ok || (m[1] == "xpub") != (nw.Family == registry.UTXO) {
				return bad("DOXLAND_PAY_PINS")
			}
			c.Pins[m[1]+":"+m[2]] = m[3]
			continue
		}
		if m := tokenPinRegexp.FindStringSubmatch(item); m != nil {
			if _, ok := c.Registry.Asset(m[1]); !ok {
				return bad("DOXLAND_PAY_PINS")
			}
			c.Pins["token:"+m[1]] = m[2]
			continue
		}
		return bad("DOXLAND_PAY_PINS")
	}
	return nil
}

func secret(s string) ([]byte, error) {
	if !hexKeyPattern.MatchString(s) {
		return nil, errors.New("secret")
	}
	return hex.DecodeString(s)
}

func boolVar(getenv func(string) string, name string) (bool, error) {
	switch getenv(name) {
	case "true":
		return true, nil
	case "false":
		return false, nil
	}
	return false, bad(name)
}

func intRange(getenv func(string) string, name string, lo, hi, def int) (int, error) {
	raw := getenv(name)
	if raw == "" {
		if def < 0 {
			return 0, bad(name)
		}
		return def, nil
	}
	v, err := strconv.Atoi(raw)
	if err != nil || strconv.Itoa(v) != raw || v < lo || v > hi {
		return 0, bad(name)
	}
	return v, nil
}

func (c *Config) CheckResolved(ctx context.Context) error {
	if c.Env != Production {
		return nil
	}
	check := func(u *url.URL, name string) error {
		if _, err := netip.ParseAddr(u.Hostname()); err == nil {
			return nil
		}
		addrs, err := c.ResolveHost(ctx, u.Hostname())
		if err != nil || len(addrs) == 0 {
			return bad(name)
		}
		for _, a := range addrs {
			if !PublicAddr(a) {
				return bad(name)
			}
		}
		return nil
	}
	for nw, lists := range c.RPC {
		for i, list := range lists {
			for _, u := range list {
				if err := check(u, "DOXLAND_PAY_RPC_"+strings.ToUpper(nw)+"_"+string(rune('A'+i))); err != nil {
					return err
				}
			}
		}
	}
	for s, u := range c.PriceURLs {
		if err := check(u, "DOXLAND_PAY_PRICE_"+strings.ToUpper(s)+"_URL"); err != nil {
			return err
		}
	}
	return nil
}

func (c *Config) DialControl() func(network, address string, conn syscall.RawConn) error {
	env := c.Env
	return func(network, address string, _ syscall.RawConn) error {
		ap, err := netip.ParseAddrPort(address)
		if err != nil {
			return fmt.Errorf("dial refused")
		}
		ip := ap.Addr().Unmap()
		if env == QA && !ip.IsLoopback() {
			return fmt.Errorf("dial refused")
		}
		if env == Production && !PublicAddr(ip) {
			return fmt.Errorf("dial refused")
		}
		return nil
	}
}

func MigrateURL(getenv func(string) string) (string, error) {
	v := getenv("DOXLAND_PAY_MIGRATE_DATABASE_URL")
	if !strings.HasPrefix(v, "postgres://") && !strings.HasPrefix(v, "postgresql://") {
		return "", bad("DOXLAND_PAY_MIGRATE_DATABASE_URL")
	}
	return v, nil
}

func CheckURL(getenv func(string) string) (string, error) {
	switch Env(getenv("DOXLAND_ENV")) {
	case QA, Production:
	default:
		return "", bad("DOXLAND_ENV")
	}
	v := getenv("DOXLAND_PAY_DATABASE_URL")
	if !strings.HasPrefix(v, "postgres://") && !strings.HasPrefix(v, "postgresql://") {
		return "", bad("DOXLAND_PAY_DATABASE_URL")
	}
	return v, nil
}

func SocketPath(p string) (string, error) {
	if len(p) < 2 || len(p) > 107 || p[0] != '/' || strings.ContainsAny(p, "\x00\n") || strings.Contains(p, "/../") ||
		strings.Contains(p, "/./") || strings.Contains(p, "//") || strings.HasSuffix(p, "/") || strings.HasSuffix(p, "/..") {
		return "", errors.New("invalid socket path")
	}
	return p, nil
}
