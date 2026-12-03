package config

import (
	"encoding/hex"
	"errors"
	"log/slog"
	"net"
	"net/netip"
	"net/url"
	"regexp"
	"strconv"
)

type Config struct {
	Env         string
	Addr        string
	MetricsAddr string
	CoreURL     *url.URL
	KeyID       string
	Key         []byte
	LogLevel    slog.Level
}

type Error struct {
	Variable string
}

func (e *Error) Error() string {
	return "invalid or missing configuration variable " + e.Variable
}

var (
	keyIDPattern = regexp.MustCompile(`^cards-[0-9]{1,4}$`)
	hexKey       = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

func Load(getenv func(string) string) (*Config, error) {
	c := &Config{}
	switch v := getenv("DOXLAND_ENV"); v {
	case "qa", "production":
		c.Env = v
	default:
		return nil, &Error{"DOXLAND_ENV"}
	}
	var err error
	if c.Addr, err = Loopback(getenv("DOXLAND_CARDS_ADDR")); err != nil {
		return nil, &Error{"DOXLAND_CARDS_ADDR"}
	}
	if c.MetricsAddr, err = Loopback(getenv("DOXLAND_CARDS_METRICS_ADDR")); err != nil || c.MetricsAddr == c.Addr {
		return nil, &Error{"DOXLAND_CARDS_METRICS_ADDR"}
	}
	if c.CoreURL, err = internalURL(getenv("DOXLAND_CARDS_CORE_INTERNAL_URL")); err != nil {
		return nil, &Error{"DOXLAND_CARDS_CORE_INTERNAL_URL"}
	}
	c.KeyID = getenv("INTERNAL_HMAC_KEY_ID")
	if !keyIDPattern.MatchString(c.KeyID) {
		return nil, &Error{"INTERNAL_HMAC_KEY_ID"}
	}
	key := getenv("INTERNAL_HMAC_KEY")
	if !hexKey.MatchString(key) {
		return nil, &Error{"INTERNAL_HMAC_KEY"}
	}
	if c.Key, err = hex.DecodeString(key); err != nil || allZero(c.Key) {
		return nil, &Error{"INTERNAL_HMAC_KEY"}
	}
	switch v := getenv("DOXLAND_CARDS_LOG"); v {
	case "", "info":
		c.LogLevel = slog.LevelInfo
	case "warn":
		c.LogLevel = slog.LevelWarn
	case "error":
		c.LogLevel = slog.LevelError
	case "debug":
		if c.Env == "production" {
			return nil, &Error{"DOXLAND_CARDS_LOG"}
		}
		c.LogLevel = slog.LevelDebug
	default:
		return nil, &Error{"DOXLAND_CARDS_LOG"}
	}
	return c, nil
}

func allZero(b []byte) bool {
	for _, v := range b {
		if v != 0 {
			return false
		}
	}
	return true
}

func Loopback(s string) (string, error) {
	host, port, err := net.SplitHostPort(s)
	if err != nil {
		return "", err
	}
	ip, err := netip.ParseAddr(host)
	if err != nil || !ip.IsLoopback() || ip.Zone() != "" {
		return "", errors.New("not a loopback address")
	}
	n, err := strconv.Atoi(port)
	if err != nil || n < 1 || n > 65535 || strconv.Itoa(n) != port {
		return "", errors.New("invalid port")
	}
	return s, nil
}

func internalURL(s string) (*url.URL, error) {
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Path != "" && u.Path != "/") {
		return nil, errors.New("invalid url")
	}
	if _, err := Loopback(u.Host); err != nil {
		return nil, err
	}
	u.Path = ""
	return u, nil
}
