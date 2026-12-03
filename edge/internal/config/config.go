package config

import (
	"crypto/sha3"
	"encoding/base32"
	"errors"
	"log/slog"
	"net"
	"net/netip"
	"net/url"
	"slices"
	"strconv"
	"strings"

	"doxland/edge/internal/clientip"
	"doxland/edge/internal/trace"
)

type Config struct {
	Env             string
	Addr            string
	MetricsAddr     string
	WebUpstream     *url.URL
	CoreUpstream    *url.URL
	TgUpstream      *url.URL
	CardsUpstream   *url.URL
	ValkeyURL       string
	TrustedProxies  []netip.Prefix
	OuterProxies    []netip.Prefix
	PublicHost      string
	PublicPort      string
	PublicScheme    string
	OnionHost       string
	HSTS            bool
	LogLevel        slog.Level
	SampleRatio     float64
	OTLPEndpoint    *url.URL
	NavCacheBytes   int64
	NavCacheEntries int
	APISession      bool
	Events          bool
}

type Error struct {
	Variable string
}

func (e *Error) Error() string {
	return "invalid or missing configuration variable " + e.Variable
}

func invalid(name string) error {
	return &Error{Variable: name}
}

func Load(getenv func(string) string) (*Config, error) {
	c := &Config{}
	var err error
	switch v := getenv("DOXLAND_ENV"); v {
	case "qa", "production":
		c.Env = v
	default:
		return nil, invalid("DOXLAND_ENV")
	}
	if c.Addr, err = loopbackAddr(getenv("DOXLAND_EDGE_ADDR")); err != nil {
		return nil, invalid("DOXLAND_EDGE_ADDR")
	}
	if c.MetricsAddr, err = loopbackAddr(getenv("DOXLAND_EDGE_METRICS_ADDR")); err != nil {
		return nil, invalid("DOXLAND_EDGE_METRICS_ADDR")
	}
	if c.Addr == c.MetricsAddr {
		return nil, invalid("DOXLAND_EDGE_METRICS_ADDR")
	}
	if c.WebUpstream, err = upstream(getenv("DOXLAND_EDGE_WEB_UPSTREAM")); err != nil {
		return nil, invalid("DOXLAND_EDGE_WEB_UPSTREAM")
	}
	if c.CoreUpstream, err = upstream(getenv("DOXLAND_EDGE_CORE_UPSTREAM")); err != nil {
		return nil, invalid("DOXLAND_EDGE_CORE_UPSTREAM")
	}
	if raw := getenv("DOXLAND_EDGE_TG_UPSTREAM"); raw != "" {
		if c.TgUpstream, err = upstream(raw); err != nil {
			return nil, invalid("DOXLAND_EDGE_TG_UPSTREAM")
		}
		if c.TgUpstream.Host == c.WebUpstream.Host || c.TgUpstream.Host == c.CoreUpstream.Host {
			return nil, invalid("DOXLAND_EDGE_TG_UPSTREAM")
		}
	}
	if raw := getenv("DOXLAND_EDGE_CARDS_UPSTREAM"); raw != "" {
		if c.CardsUpstream, err = upstream(raw); err != nil {
			return nil, invalid("DOXLAND_EDGE_CARDS_UPSTREAM")
		}
		for _, other := range []*url.URL{c.WebUpstream, c.CoreUpstream, c.TgUpstream} {
			if other != nil && other.Host == c.CardsUpstream.Host {
				return nil, invalid("DOXLAND_EDGE_CARDS_UPSTREAM")
			}
		}
	}
	if c.ValkeyURL, err = valkeyURL(getenv("DOXLAND_EDGE_VALKEY_URL")); err != nil {
		return nil, invalid("DOXLAND_EDGE_VALKEY_URL")
	}
	if c.TrustedProxies, err = clientip.ParseCIDRList(getenv("DOXLAND_EDGE_TRUSTED_PROXIES")); err != nil {
		return nil, invalid("DOXLAND_EDGE_TRUSTED_PROXIES")
	}
	if path := getenv("DOXLAND_EDGE_TRUSTED_PROXIES_FILE"); path != "" {
		if c.OuterProxies, err = clientip.ParseCIDRFile(path); err != nil {
			return nil, invalid("DOXLAND_EDGE_TRUSTED_PROXIES_FILE")
		}
	}
	switch v := getenv("DOXLAND_EDGE_PUBLIC_SCHEME"); v {
	case "http", "https":
		c.PublicScheme = v
	default:
		return nil, invalid("DOXLAND_EDGE_PUBLIC_SCHEME")
	}
	if c.Env == "production" && c.PublicScheme != "https" {
		return nil, invalid("DOXLAND_EDGE_PUBLIC_SCHEME")
	}
	if c.PublicHost, c.PublicPort, err = publicHost(getenv("DOXLAND_EDGE_PUBLIC_HOST"), c.PublicScheme); err != nil {
		return nil, invalid("DOXLAND_EDGE_PUBLIC_HOST")
	}
	if c.OnionHost, err = onionHost(getenv("DOXLAND_EDGE_ONION_HOST"), c.PublicHost); err != nil {
		return nil, invalid("DOXLAND_EDGE_ONION_HOST")
	}
	switch getenv("DOXLAND_EDGE_HSTS") {
	case "true":
		c.HSTS = true
	case "false":
		c.HSTS = false
	default:
		return nil, invalid("DOXLAND_EDGE_HSTS")
	}
	if c.HSTS && c.PublicScheme != "https" {
		return nil, invalid("DOXLAND_EDGE_HSTS")
	}
	switch getenv("DOXLAND_EDGE_LOG") {
	case "error":
		c.LogLevel = slog.LevelError
	case "warn":
		c.LogLevel = slog.LevelWarn
	case "info":
		c.LogLevel = slog.LevelInfo
	case "debug":
		if c.Env == "production" {
			return nil, invalid("DOXLAND_EDGE_LOG")
		}
		c.LogLevel = slog.LevelDebug
	default:
		return nil, invalid("DOXLAND_EDGE_LOG")
	}
	if getenv("IP_PEPPER") != "" {
		return nil, invalid("IP_PEPPER")
	}
	if c.SampleRatio, err = sampleRatio(getenv("DOXLAND_TRACE_SAMPLE_RATIO")); err != nil {
		return nil, invalid("DOXLAND_TRACE_SAMPLE_RATIO")
	}
	if raw := getenv("DOXLAND_OTLP_ENDPOINT"); raw != "" {
		if c.OTLPEndpoint, err = trace.ValidateEndpoint(raw); err != nil {
			return nil, invalid("DOXLAND_OTLP_ENDPOINT")
		}
	}
	if c.APISession, err = switchOn(getenv("DOXLAND_API_SESSION")); err != nil {
		return nil, invalid("DOXLAND_API_SESSION")
	}
	if c.Events, err = switchOn(getenv("DOXLAND_EVENTS")); err != nil {
		return nil, invalid("DOXLAND_EVENTS")
	}
	mb, err := setting(getenv("DOXLAND_EDGE_NAV_CACHE_MB"), defaultNavCacheMB, maxNavCacheMB)
	if err != nil {
		return nil, invalid("DOXLAND_EDGE_NAV_CACHE_MB")
	}
	c.NavCacheBytes = int64(mb) << 20
	if c.NavCacheEntries, err = setting(getenv("DOXLAND_EDGE_NAV_CACHE_ENTRIES"), defaultNavCacheEntries, maxNavCacheEntries); err != nil {
		return nil, invalid("DOXLAND_EDGE_NAV_CACHE_ENTRIES")
	}
	return c, nil
}

const (
	defaultNavCacheMB      = 32
	maxNavCacheMB          = 256
	defaultNavCacheEntries = 4096
	maxNavCacheEntries     = 65536
)

var errSetting = errors.New("invalid setting")

func switchOn(s string) (bool, error) {
	switch s {
	case "", "on":
		return true, nil
	case "off":
		return false, nil
	default:
		return false, errSetting
	}
}

func setting(s string, def, hi int) (int, error) {
	if s == "" {
		return def, nil
	}
	if len(s) > 5 {
		return 0, errSetting
	}
	n, err := strconv.Atoi(s)
	if err != nil || n < 0 || n > hi || strconv.Itoa(n) != s {
		return 0, errSetting
	}
	return n, nil
}

var errRatio = errors.New("invalid ratio")

func sampleRatio(s string) (float64, error) {
	if s == "" {
		return 0, nil
	}
	if len(s) > 16 {
		return 0, errRatio
	}
	for i := 0; i < len(s); i++ {
		if (s[i] < '0' || s[i] > '9') && s[i] != '.' {
			return 0, errRatio
		}
	}
	f, err := strconv.ParseFloat(s, 64)
	if err != nil {
		return 0, errRatio
	}
	if _, err := trace.NewSampler(f); err != nil {
		return 0, errRatio
	}
	return f, nil
}

var errNotLoopback = errors.New("address must be a loopback literal")

func loopbackAddr(s string) (string, error) {
	ap, err := netip.ParseAddrPort(s)
	if err != nil || !ap.Addr().IsLoopback() || ap.Addr().Zone() != "" || ap.Port() == 0 {
		return "", errNotLoopback
	}
	return ap.String(), nil
}

func upstream(s string) (*url.URL, error) {
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" {
		return nil, errNotLoopback
	}
	if u.Path != "" && u.Path != "/" {
		return nil, errNotLoopback
	}
	if _, err := loopbackAddr(u.Host); err != nil {
		return nil, err
	}
	return &url.URL{Scheme: "http", Host: u.Host}, nil
}

func valkeyURL(s string) (string, error) {
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "redis" || u.User == nil || u.User.Username() == "" {
		return "", errNotLoopback
	}
	if pw, ok := u.User.Password(); !ok || pw == "" {
		return "", errNotLoopback
	}
	if _, err := loopbackAddr(u.Host); err != nil {
		return "", err
	}
	db := strings.TrimPrefix(u.Path, "/")
	if n, err := strconv.Atoi(db); err != nil || n < 0 || n > 15 || strconv.Itoa(n) != db {
		return "", errNotLoopback
	}
	if u.RawQuery != "" || u.Fragment != "" {
		return "", errNotLoopback
	}
	return s, nil
}

func publicHost(s, scheme string) (string, string, error) {
	if s == "" || strings.ToLower(s) != s {
		return "", "", errors.New("invalid host")
	}
	host, port := s, ""
	if h, p, err := net.SplitHostPort(s); err == nil {
		host, port = h, p
		n, perr := strconv.Atoi(p)
		if perr != nil || n < 1 || n > 65535 || strconv.Itoa(n) != p {
			return "", "", errors.New("invalid port")
		}
	} else if strings.ContainsAny(s, ":[]") {
		return "", "", errors.New("invalid host")
	}
	if a, err := netip.ParseAddr(host); err == nil {
		if a.Zone() != "" {
			return "", "", errors.New("invalid host")
		}
	} else if !validHostname(host) {
		return "", "", errors.New("invalid host")
	}
	if port == "" {
		port = "80"
		if scheme == "https" {
			port = "443"
		}
	}
	return s, port, nil
}

const (
	onionSuffix   = ".onion"
	onionLabel    = 56
	onionKeyBytes = 32
	onionVersion  = 3
)

var onionEncoding = base32.StdEncoding.WithPadding(base32.NoPadding)

func onionHost(s, public string) (string, error) {
	if s == "" {
		return "", nil
	}
	name := public
	if h, _, err := net.SplitHostPort(public); err == nil {
		name = h
	}
	if !validOnionHost(s) || s == name {
		return "", errors.New("invalid onion host")
	}
	return s, nil
}

func validOnionHost(s string) bool {
	label, ok := strings.CutSuffix(s, onionSuffix)
	if !ok || len(label) != onionLabel || strings.ToLower(label) != label {
		return false
	}
	raw, err := onionEncoding.DecodeString(strings.ToUpper(label))
	if err != nil || len(raw) != onionKeyBytes+3 || raw[onionKeyBytes+2] != onionVersion {
		return false
	}
	sum := sha3.Sum256(slices.Concat([]byte(".onion checksum"), raw[:onionKeyBytes], []byte{onionVersion}))
	return sum[0] == raw[onionKeyBytes] && sum[1] == raw[onionKeyBytes+1]
}

func validHostname(h string) bool {
	if len(h) == 0 || len(h) > 253 {
		return false
	}
	for label := range strings.SplitSeq(h, ".") {
		if len(label) == 0 || len(label) > 63 || label[0] == '-' || label[len(label)-1] == '-' {
			return false
		}
		for _, c := range []byte(label) {
			if (c < 'a' || c > 'z') && (c < '0' || c > '9') && c != '-' {
				return false
			}
		}
	}
	return true
}
