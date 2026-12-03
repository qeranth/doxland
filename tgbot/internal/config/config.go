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
	"strings"
	"time"
)

const (
	EnvQA         = "qa"
	EnvProduction = "production"
	ModePolling   = "polling"
	ModeWebhook   = "webhook"

	productionAPIBase = "https://api.telegram.org"
)

type Key struct {
	ID     string
	Secret []byte
}

type Config struct {
	Env             string
	Addr            string
	MetricsAddr     string
	WebhookAddr     string
	DatabaseURL     string
	MaxConnections  int32
	VerifyKeys      map[string][]byte
	CoreURL         *url.URL
	CoreKey         Key
	PayURL          *url.URL
	PayKey          Key
	BotToken        string
	BotUsername     string
	Mode            string
	Channel         string
	ChannelLocale   string
	PublicBaseURL   string
	PayloadKey      []byte
	TokenPepper     []byte
	CursorKey       []byte
	AnnounceEnabled bool
	StarsEnabled    bool
	LogLevel        slog.Level
	APIBase         *url.URL
	WebhookURL      string
	WebhookSecret   string
	ProbeChatID     int64
	Hold            time.Duration
	Window          time.Duration
	LoginWidget     bool
	KeydSocket      string
	NotifyEnabled   bool
	Messages        bool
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

var (
	botTokenPattern      = regexp.MustCompile(`^[0-9]{5,12}:[A-Za-z0-9_-]{30,64}$`)
	botUsernamePattern   = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9_]{1,28}[Bb][Oo][Tt]$`)
	channelPattern       = regexp.MustCompile(`^(@[A-Za-z][A-Za-z0-9_]{3,31}|-100[0-9]{6,13})$`)
	webhookSecretPattern = regexp.MustCompile(`^[A-Za-z0-9_-]{32,64}$`)
	keyIDPattern         = regexp.MustCompile(`^(web|pay)-[0-9]{1,4}$`)
	ownKeyIDPattern      = regexp.MustCompile(`^tgbot-[0-9]{1,4}$`)
	probeChatPattern     = regexp.MustCompile(`^-?[1-9][0-9]{0,18}$`)
	hexSecret            = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

var Locales = []string{"ar", "bn", "cs", "de", "en", "es", "fa", "fil", "fr", "hi", "id", "it", "ja", "ko", "ms", "nl", "pl",
	"pt-BR", "ro", "ru", "sw", "th", "tr", "uk", "ur", "vi", "zh-CN"}

func IsLocale(s string) bool {
	for _, l := range Locales {
		if l == s {
			return true
		}
	}
	return false
}

func Load(getenv func(string) string) (*Config, error) {
	c := &Config{}
	var err error
	switch v := getenv("DOXLAND_ENV"); v {
	case EnvQA, EnvProduction:
		c.Env = v
	default:
		return nil, invalid("DOXLAND_ENV")
	}
	if c.Addr, err = LoopbackAddr(getenv("DOXLAND_TG_ADDR")); err != nil {
		return nil, invalid("DOXLAND_TG_ADDR")
	}
	if c.MetricsAddr, err = LoopbackAddr(getenv("DOXLAND_TG_METRICS_ADDR")); err != nil || c.MetricsAddr == c.Addr {
		return nil, invalid("DOXLAND_TG_METRICS_ADDR")
	}
	if c.DatabaseURL, err = databaseURL(getenv("DOXLAND_TG_DATABASE_URL")); err != nil {
		return nil, invalid("DOXLAND_TG_DATABASE_URL")
	}
	n, err := strconv.Atoi(getenv("DOXLAND_TG_DATABASE_MAX_CONNECTIONS"))
	if err != nil || n < 2 || n > 20 || strconv.Itoa(n) != getenv("DOXLAND_TG_DATABASE_MAX_CONNECTIONS") {
		return nil, invalid("DOXLAND_TG_DATABASE_MAX_CONNECTIONS")
	}
	c.MaxConnections = int32(n)
	if c.VerifyKeys, err = verifyKeys(getenv("DOXLAND_TG_HMAC_KEYS")); err != nil {
		return nil, invalid("DOXLAND_TG_HMAC_KEYS")
	}
	if c.CoreURL, err = InternalURL(getenv("DOXLAND_TG_CORE_URL")); err != nil {
		return nil, invalid("DOXLAND_TG_CORE_URL")
	}
	if c.CoreKey, err = ownKey(getenv, "DOXLAND_TG_CORE_HMAC_KEY_ID", "DOXLAND_TG_CORE_HMAC_KEY"); err != nil {
		return nil, err
	}
	if c.PayURL, err = InternalURL(getenv("DOXLAND_TG_PAY_URL")); err != nil {
		return nil, invalid("DOXLAND_TG_PAY_URL")
	}
	if c.PayKey, err = ownKey(getenv, "DOXLAND_TG_PAY_HMAC_KEY_ID", "DOXLAND_TG_PAY_HMAC_KEY"); err != nil {
		return nil, err
	}
	c.BotToken = getenv("DOXLAND_TG_BOT_TOKEN")
	if !botTokenPattern.MatchString(c.BotToken) {
		return nil, invalid("DOXLAND_TG_BOT_TOKEN")
	}
	c.BotUsername = getenv("DOXLAND_TG_BOT_USERNAME")
	if !botUsernamePattern.MatchString(c.BotUsername) {
		return nil, invalid("DOXLAND_TG_BOT_USERNAME")
	}
	switch v := getenv("DOXLAND_TG_MODE"); v {
	case ModePolling, ModeWebhook:
		c.Mode = v
	default:
		return nil, invalid("DOXLAND_TG_MODE")
	}
	c.Channel = getenv("DOXLAND_TG_CHANNEL")
	if !channelPattern.MatchString(c.Channel) {
		return nil, invalid("DOXLAND_TG_CHANNEL")
	}
	c.ChannelLocale = getenv("DOXLAND_TG_CHANNEL_LOCALE")
	if !IsLocale(c.ChannelLocale) {
		return nil, invalid("DOXLAND_TG_CHANNEL_LOCALE")
	}
	if c.PublicBaseURL, err = publicBase(getenv("DOXLAND_TG_PUBLIC_BASE_URL"), c.Env); err != nil {
		return nil, invalid("DOXLAND_TG_PUBLIC_BASE_URL")
	}
	if c.PayloadKey, err = secret(getenv("DOXLAND_TG_PAYLOAD_KEY")); err != nil {
		return nil, invalid("DOXLAND_TG_PAYLOAD_KEY")
	}
	if c.TokenPepper, err = secret(getenv("DOXLAND_TG_TOKEN_PEPPER")); err != nil {
		return nil, invalid("DOXLAND_TG_TOKEN_PEPPER")
	}
	if c.CursorKey, err = secret(getenv("DOXLAND_TG_CURSOR_KEY")); err != nil {
		return nil, invalid("DOXLAND_TG_CURSOR_KEY")
	}
	if c.AnnounceEnabled, err = boolean(getenv("DOXLAND_TG_ANNOUNCE_ENABLED")); err != nil {
		return nil, invalid("DOXLAND_TG_ANNOUNCE_ENABLED")
	}
	if c.StarsEnabled, err = boolean(getenv("DOXLAND_TG_STARS_ENABLED")); err != nil {
		return nil, invalid("DOXLAND_TG_STARS_ENABLED")
	}
	if c.LogLevel, err = logLevel(getenv("DOXLAND_TG_LOG"), c.Env); err != nil {
		return nil, invalid("DOXLAND_TG_LOG")
	}
	if c.APIBase, err = apiBase(getenv("DOXLAND_TG_API_BASE"), c.Env); err != nil {
		return nil, invalid("DOXLAND_TG_API_BASE")
	}
	if c.Mode == ModeWebhook {
		if c.WebhookAddr, err = LoopbackAddr(getenv("DOXLAND_TG_WEBHOOK_ADDR")); err != nil || c.WebhookAddr == c.Addr || c.WebhookAddr == c.MetricsAddr {
			return nil, invalid("DOXLAND_TG_WEBHOOK_ADDR")
		}
		if c.WebhookURL, err = webhookURL(getenv("DOXLAND_TG_WEBHOOK_URL"), c.Env); err != nil {
			return nil, invalid("DOXLAND_TG_WEBHOOK_URL")
		}
		c.WebhookSecret = getenv("DOXLAND_TG_WEBHOOK_SECRET")
		if !webhookSecretPattern.MatchString(c.WebhookSecret) {
			return nil, invalid("DOXLAND_TG_WEBHOOK_SECRET")
		}
	}
	if v := getenv("DOXLAND_TG_PROBE_CHAT_ID"); v != "" {
		if !probeChatPattern.MatchString(v) {
			return nil, invalid("DOXLAND_TG_PROBE_CHAT_ID")
		}
		if c.ProbeChatID, err = strconv.ParseInt(v, 10, 64); err != nil {
			return nil, invalid("DOXLAND_TG_PROBE_CHAT_ID")
		}
	}
	if c.Env == EnvProduction && c.AnnounceEnabled && c.ProbeChatID == 0 {
		return nil, invalid("DOXLAND_TG_PROBE_CHAT_ID")
	}
	if c.Hold, err = seconds(getenv("DOXLAND_TG_HOLD_SECONDS"), 120, 30, 3600); err != nil {
		return nil, invalid("DOXLAND_TG_HOLD_SECONDS")
	}
	if c.Window, err = seconds(getenv("DOXLAND_TG_WINDOW_SECONDS"), 6*3600, 3600, 48*3600); err != nil || c.Window <= c.Hold {
		return nil, invalid("DOXLAND_TG_WINDOW_SECONDS")
	}
	if v := getenv("DOXLAND_TG_LOGIN_WIDGET"); v != "" {
		if c.LoginWidget, err = boolean(v); err != nil {
			return nil, invalid("DOXLAND_TG_LOGIN_WIDGET")
		}
	}
	if c.KeydSocket, err = SocketPath(getenv("DOXLAND_KEYD_SOCKET")); err != nil {
		return nil, invalid("DOXLAND_KEYD_SOCKET")
	}
	if c.NotifyEnabled, err = boolean(getenv("DOXLAND_TG_NOTIFY_ENABLED")); err != nil {
		return nil, invalid("DOXLAND_TG_NOTIFY_ENABLED")
	}
	switch getenv("DOXLAND_MESSAGES") {
	case "on":
		c.Messages = true
	case "off":
	default:
		return nil, invalid("DOXLAND_MESSAGES")
	}
	if err := c.distinct(); err != nil {
		return nil, err
	}
	return c, nil
}

type Migrate struct {
	DatabaseURL string
	KeydSocket  string
}

func LoadMigrate(getenv func(string) string) (Migrate, error) {
	u, err := databaseURL(getenv("DOXLAND_TG_MIGRATE_DATABASE_URL"))
	if err != nil {
		return Migrate{}, invalid("DOXLAND_TG_MIGRATE_DATABASE_URL")
	}
	socket, err := SocketPath(getenv("DOXLAND_KEYD_SOCKET"))
	if err != nil {
		return Migrate{}, invalid("DOXLAND_KEYD_SOCKET")
	}
	return Migrate{DatabaseURL: u, KeydSocket: socket}, nil
}

func SocketPath(p string) (string, error) {
	if len(p) < 2 || len(p) > 107 || p[0] != '/' || strings.ContainsAny(p, "\x00\n") || strings.Contains(p, "/../") ||
		strings.Contains(p, "/./") || strings.Contains(p, "//") || strings.HasSuffix(p, "/") {
		return "", errors.New("invalid socket path")
	}
	return p, nil
}

func (c *Config) distinct() error {
	type named struct {
		name  string
		value string
	}
	all := []named{
		{"DOXLAND_TG_CORE_HMAC_KEY", string(c.CoreKey.Secret)},
		{"DOXLAND_TG_PAY_HMAC_KEY", string(c.PayKey.Secret)},
		{"DOXLAND_TG_PAYLOAD_KEY", string(c.PayloadKey)},
		{"DOXLAND_TG_TOKEN_PEPPER", string(c.TokenPepper)},
		{"DOXLAND_TG_CURSOR_KEY", string(c.CursorKey)},
		{"DOXLAND_TG_BOT_TOKEN", c.BotToken},
	}
	if c.WebhookSecret != "" {
		all = append(all, named{"DOXLAND_TG_WEBHOOK_SECRET", c.WebhookSecret})
	}
	for _, id := range sortedKeys(c.VerifyKeys) {
		all = append(all, named{"DOXLAND_TG_HMAC_KEYS", string(c.VerifyKeys[id])})
	}
	for i := range all {
		for j := i + 1; j < len(all); j++ {
			if all[i].value == all[j].value {
				return invalid(all[j].name)
			}
		}
	}
	return nil
}

func sortedKeys(m map[string][]byte) []string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	for i := 1; i < len(out); i++ {
		for j := i; j > 0 && out[j] < out[j-1]; j-- {
			out[j], out[j-1] = out[j-1], out[j]
		}
	}
	return out
}

func ownKey(getenv func(string) string, idVar, keyVar string) (Key, error) {
	id := getenv(idVar)
	if !ownKeyIDPattern.MatchString(id) {
		return Key{}, invalid(idVar)
	}
	s, err := secret(getenv(keyVar))
	if err != nil {
		return Key{}, invalid(keyVar)
	}
	return Key{ID: id, Secret: s}, nil
}

func verifyKeys(raw string) (map[string][]byte, error) {
	if raw == "" {
		return nil, errors.New("empty")
	}
	out := map[string][]byte{}
	for part := range strings.SplitSeq(raw, ",") {
		id, value, ok := strings.Cut(part, ":")
		if !ok || !keyIDPattern.MatchString(id) {
			return nil, errors.New("malformed")
		}
		if _, dup := out[id]; dup {
			return nil, errors.New("duplicate")
		}
		s, err := secret(value)
		if err != nil {
			return nil, err
		}
		out[id] = s
	}
	if len(out) > 16 {
		return nil, errors.New("too many")
	}
	return out, nil
}

func secret(s string) ([]byte, error) {
	if !hexSecret.MatchString(s) {
		return nil, errors.New("malformed secret")
	}
	b, err := hex.DecodeString(s)
	if err != nil {
		return nil, err
	}
	zero := true
	for _, v := range b {
		if v != 0 {
			zero = false
		}
	}
	if zero {
		return nil, errors.New("zero secret")
	}
	return b, nil
}

func boolean(s string) (bool, error) {
	switch s {
	case "true":
		return true, nil
	case "false":
		return false, nil
	}
	return false, errors.New("not a boolean")
}

func seconds(s string, def, lo, hi int) (time.Duration, error) {
	if s == "" {
		return time.Duration(def) * time.Second, nil
	}
	n, err := strconv.Atoi(s)
	if err != nil || strconv.Itoa(n) != s || n < lo || n > hi {
		return 0, errors.New("out of range")
	}
	return time.Duration(n) * time.Second, nil
}

func logLevel(s, env string) (slog.Level, error) {
	switch s {
	case "error":
		return slog.LevelError, nil
	case "warn":
		return slog.LevelWarn, nil
	case "info":
		return slog.LevelInfo, nil
	case "debug":
		if env == EnvProduction {
			return 0, errors.New("debug in production")
		}
		return slog.LevelDebug, nil
	}
	return 0, errors.New("unknown level")
}

func LoopbackAddr(s string) (string, error) {
	host, port, err := net.SplitHostPort(s)
	if err != nil {
		return "", err
	}
	ip, err := netip.ParseAddr(host)
	if err != nil || !ip.IsLoopback() || ip.Zone() != "" {
		return "", errors.New("not a loopback literal")
	}
	p, err := strconv.Atoi(port)
	if err != nil || p < 1 || p > 65535 || strconv.Itoa(p) != port {
		return "", errors.New("bad port")
	}
	return net.JoinHostPort(ip.String(), port), nil
}

func InternalURL(s string) (*url.URL, error) {
	u, err := url.Parse(s)
	if err != nil || u.Scheme != "http" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" ||
		(u.Path != "" && u.Path != "/") || u.ForceQuery {
		return nil, errors.New("not an internal url")
	}
	if _, err := LoopbackAddr(u.Host); err != nil {
		return nil, err
	}
	u.Path = ""
	return u, nil
}

func databaseURL(s string) (string, error) {
	u, err := url.Parse(s)
	if err != nil || (u.Scheme != "postgres" && u.Scheme != "postgresql") || u.User == nil || u.User.Username() == "" {
		return "", errors.New("not a database url")
	}
	return s, nil
}

func publicBase(s, env string) (string, error) {
	u, err := url.Parse(s)
	if err != nil || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" || u.ForceQuery ||
		(u.Path != "" && u.Path != "/") || u.Host == "" {
		return "", errors.New("not a base url")
	}
	switch env {
	case EnvProduction:
		if u.Scheme != "https" || !publicHost(u.Hostname()) {
			return "", errors.New("production base must be public https")
		}
	default:
		if u.Scheme != "http" && u.Scheme != "https" {
			return "", errors.New("bad scheme")
		}
		if !loopbackHost(u.Hostname()) {
			return "", errors.New("qa base must be loopback")
		}
	}
	if p := u.Port(); p != "" {
		n, err := strconv.Atoi(p)
		if err != nil || n < 1 || n > 65535 || strconv.Itoa(n) != p {
			return "", errors.New("bad port")
		}
	}
	return u.Scheme + "://" + strings.ToLower(u.Host), nil
}

func apiBase(s, env string) (*url.URL, error) {
	if s == "" {
		if env == EnvProduction {
			s = productionAPIBase
		} else {
			return nil, errors.New("qa requires an api base")
		}
	}
	u, err := url.Parse(s)
	if err != nil || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" || u.ForceQuery ||
		(u.Path != "" && u.Path != "/") || u.Host == "" {
		return nil, errors.New("not a base url")
	}
	if err := IntegrationURL(u, env); err != nil {
		return nil, err
	}
	u.Path = ""
	return u, nil
}

func IntegrationURL(u *url.URL, env string) error {
	if env == EnvProduction {
		if u.Scheme != "https" || !publicHost(u.Hostname()) {
			return errors.New("production integration urls must be public https")
		}
		return nil
	}
	if u.Scheme != "http" || !loopbackLiteral(u.Hostname()) {
		return errors.New("qa integration urls must be loopback http")
	}
	return nil
}

func webhookURL(s, env string) (string, error) {
	u, err := url.Parse(s)
	if err != nil || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Opaque != "" || u.ForceQuery ||
		u.Path != "/tg/hook" || u.Host == "" {
		return "", errors.New("not a webhook url")
	}
	if env == EnvProduction {
		if u.Scheme != "https" || !publicHost(u.Hostname()) {
			return "", errors.New("production webhook must be public https")
		}
	} else if (u.Scheme != "http" && u.Scheme != "https") || !loopbackLiteral(u.Hostname()) {
		return "", errors.New("qa webhook must be loopback")
	}
	return u.String(), nil
}

func loopbackLiteral(host string) bool {
	ip, err := netip.ParseAddr(host)
	return err == nil && ip.IsLoopback() && ip.Zone() == ""
}

func loopbackHost(host string) bool {
	return loopbackLiteral(host) || strings.EqualFold(host, "localhost")
}

func publicHost(host string) bool {
	h := strings.ToLower(strings.TrimSuffix(host, "."))
	if h == "" || h == "localhost" || strings.HasSuffix(h, ".localhost") || strings.HasSuffix(h, ".local") ||
		strings.HasSuffix(h, ".internal") || strings.HasSuffix(h, ".lan") || strings.HasSuffix(h, ".home.arpa") ||
		strings.HasSuffix(h, ".localdomain") {
		return false
	}
	if ip, err := netip.ParseAddr(h); err == nil {
		return ip.IsGlobalUnicast() && !ip.IsPrivate() && !ip.IsLoopback() && !ip.IsLinkLocalUnicast() &&
			!ip.Is4In6() && ip.Zone() == ""
	}
	if !strings.Contains(h, ".") {
		return false
	}
	for label := range strings.SplitSeq(h, ".") {
		if len(label) == 0 || len(label) > 63 || label[0] == '-' || label[len(label)-1] == '-' {
			return false
		}
		for _, r := range label {
			if !(r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '-') {
				return false
			}
		}
	}
	return true
}
