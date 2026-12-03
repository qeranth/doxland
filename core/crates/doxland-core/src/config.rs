use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use ipnet::IpNet;
use zeroize::Zeroizing;

use crate::principal::CallerKind;
use crate::secret::{Secret32, SecretString};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Qa,
    Production,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

#[derive(Clone)]
pub struct InternalKey {
    pub id: String,
    pub caller: CallerKind,
    pub key: Secret32,
}

impl fmt::Debug for InternalKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InternalKey")
            .field("id", &self.id)
            .field("caller", &self.caller)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct Secrets {
    pub internal_keys: Vec<InternalKey>,
    pub pow: Secret32,
    pub delete_token_pepper: Secret32,
    pub api_key_pepper: Secret32,
    pub cursor_key: Secret32,
    pub access_token_key: Secret32,
}

impl Secrets {
    pub fn internal_key(&self, id: &str) -> Option<&InternalKey> {
        self.internal_keys.iter().find(|k| k.id == id)
    }
}

pub const CACHE_MB_DEFAULT: u32 = 64;
pub const CACHE_MB_MAX: u32 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtlpEndpoint {
    pub addr: SocketAddr,
    pub authority: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub env: Environment,
    pub public_addr: SocketAddr,
    pub internal_addr: SocketAddr,
    pub metrics_addr: SocketAddr,
    pub database_url: SecretString,
    pub database_max_connections: u32,
    pub valkey_url: SecretString,
    pub blob_dir: PathBuf,
    pub public_base_url: String,
    pub onion_base_url: Option<String>,
    pub trusted_proxies: Vec<IpNet>,
    pub log_level: LogLevel,
    pub cache_mb: u32,
    pub trace_sample_ratio: f64,
    pub otlp_endpoint: Option<OtlpEndpoint>,
    pub secrets: Secrets,
    pub keyd_socket: PathBuf,
    pub page_free_calls: u8,
    pub media: crate::media::MediaConfig,
    pub crew_reserved: Vec<String>,
    pub messages_on: bool,
    pub event_streams_max: usize,
}

pub const EVENT_STREAMS_MAX_LIMIT: usize = 65_536;

fn event_streams(value: &str) -> Option<usize> {
    let canonical = !value.is_empty()
        && value.len() <= 5
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0');
    canonical
        .then(|| value.parse::<usize>().ok())
        .flatten()
        .filter(|n| (1..=EVENT_STREAMS_MAX_LIMIT).contains(n))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("missing or invalid configuration variable {0}")]
pub struct ConfigError(pub &'static str);

impl Config {
    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup<F: Fn(&str) -> Option<String>>(get: F) -> Result<Config, ConfigError> {
        let var = |name: &'static str| {
            get(name)
                .map(Zeroizing::new)
                .filter(|v| !v.is_empty())
                .ok_or(ConfigError(name))
        };
        let env = match var("DOXLAND_ENV")?.as_str() {
            "qa" => Environment::Qa,
            "production" => Environment::Production,
            _ => return Err(ConfigError("DOXLAND_ENV")),
        };
        let (public_addr, internal_addr, metrics_addr) = listeners(&var)?;
        let database_url = var("DOXLAND_CORE_DATABASE_URL")?;
        if !(database_url.starts_with("postgres://") || database_url.starts_with("postgresql://")) {
            return Err(ConfigError("DOXLAND_CORE_DATABASE_URL"));
        }
        let database_max_connections = var("DOXLAND_CORE_DATABASE_MAX_CONNECTIONS")?
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=256).contains(n))
            .ok_or(ConfigError("DOXLAND_CORE_DATABASE_MAX_CONNECTIONS"))?;
        let valkey_url = var("DOXLAND_CORE_VALKEY_URL")?;
        if !valkey_url.starts_with("redis://") || redis::Client::open(valkey_url.as_str()).is_err()
        {
            return Err(ConfigError("DOXLAND_CORE_VALKEY_URL"));
        }
        let blob_dir = PathBuf::from(var("DOXLAND_CORE_BLOB_DIR")?.as_str());
        if !blob_dir.is_absolute() {
            return Err(ConfigError("DOXLAND_CORE_BLOB_DIR"));
        }
        let public_base_url = base_url(&var("DOXLAND_CORE_PUBLIC_BASE_URL")?, env)
            .ok_or(ConfigError("DOXLAND_CORE_PUBLIC_BASE_URL"))?;
        let onion_base_url = onion_base_url(get("DOXLAND_CORE_ONION_HOST"), &public_base_url)?;
        let trusted_proxies = get("DOXLAND_CORE_TRUSTED_PROXIES")
            .map_or(Some(Vec::new()), |v| parse_cidrs(&v))
            .ok_or(ConfigError("DOXLAND_CORE_TRUSTED_PROXIES"))?;
        let log_level = match (var("DOXLAND_CORE_LOG")?.as_str(), env) {
            ("error", _) => LogLevel::Error,
            ("warn", _) => LogLevel::Warn,
            ("info", _) => LogLevel::Info,
            ("debug", Environment::Qa) => LogLevel::Debug,
            _ => return Err(ConfigError("DOXLAND_CORE_LOG")),
        };
        let cache_mb = get("DOXLAND_CORE_CACHE_MB")
            .map_or(Some(CACHE_MB_DEFAULT), |v| cache_mb(&v))
            .ok_or(ConfigError("DOXLAND_CORE_CACHE_MB"))?;
        let trace_sample_ratio = get("DOXLAND_TRACE_SAMPLE_RATIO")
            .map_or(Some(0.0), |v| sample_ratio(&v))
            .ok_or(ConfigError("DOXLAND_TRACE_SAMPLE_RATIO"))?;
        let otlp_endpoint = match get("DOXLAND_OTLP_ENDPOINT").filter(|v| !v.is_empty()) {
            None => None,
            Some(v) => Some(otlp_endpoint(&v).ok_or(ConfigError("DOXLAND_OTLP_ENDPOINT"))?),
        };
        let page_free_calls = get("DOXLAND_PAGE_TOKEN_CALLS")
            .map_or(Some(crate::pages::FREE_CALLS_DEFAULT), |v| page_calls(&v))
            .ok_or(ConfigError("DOXLAND_PAGE_TOKEN_CALLS"))?;
        let (media, crew_reserved) = round_seven(&get)?;
        let messages_on = get("DOXLAND_MESSAGES")
            .map_or(Some(true), |v| switch(&v))
            .ok_or(ConfigError("DOXLAND_MESSAGES"))?;
        let event_streams_max = get("DOXLAND_CORE_EVENT_STREAMS_MAX")
            .map_or(Some(crate::api::events::hub::STREAMS_MAX_DEFAULT), |v| {
                event_streams(&v)
            })
            .ok_or(ConfigError("DOXLAND_CORE_EVENT_STREAMS_MAX"))?;
        let secrets = secrets(&var)?;
        let keyd_socket = PathBuf::from(var("DOXLAND_KEYD_SOCKET")?.as_str());
        if !keyd_socket.is_absolute() || keyd_socket.as_os_str().len() >= 108 {
            return Err(ConfigError("DOXLAND_KEYD_SOCKET"));
        }
        Ok(Config {
            env,
            public_addr,
            internal_addr,
            metrics_addr,
            database_url: SecretString::new(database_url.to_string()),
            database_max_connections,
            valkey_url: SecretString::new(valkey_url.to_string()),
            blob_dir,
            public_base_url,
            onion_base_url,
            trusted_proxies,
            log_level,
            cache_mb,
            trace_sample_ratio,
            otlp_endpoint,
            secrets,
            keyd_socket,
            page_free_calls,
            media,
            crew_reserved,
            messages_on,
            event_streams_max,
        })
    }
}

fn listeners<V>(var: &V) -> Result<(SocketAddr, SocketAddr, SocketAddr), ConfigError>
where
    V: Fn(&'static str) -> Result<Zeroizing<String>, ConfigError>,
{
    let public = loopback_addr(
        &var("DOXLAND_CORE_PUBLIC_ADDR")?,
        "DOXLAND_CORE_PUBLIC_ADDR",
    )?;
    let internal = loopback_addr(
        &var("DOXLAND_CORE_INTERNAL_ADDR")?,
        "DOXLAND_CORE_INTERNAL_ADDR",
    )?;
    let metrics = loopback_addr(
        &var("DOXLAND_CORE_METRICS_ADDR")?,
        "DOXLAND_CORE_METRICS_ADDR",
    )?;
    if public == internal || public == metrics || internal == metrics {
        return Err(ConfigError("DOXLAND_CORE_METRICS_ADDR"));
    }
    Ok((public, internal, metrics))
}

fn switch(value: &str) -> Option<bool> {
    match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn cache_mb(value: &str) -> Option<u32> {
    let canonical = !value.is_empty()
        && value.len() <= 4
        && value.bytes().all(|b| b.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'));
    canonical
        .then(|| value.parse::<u32>().ok())
        .flatten()
        .filter(|mb| *mb <= CACHE_MB_MAX)
}

fn round_seven<F: Fn(&str) -> Option<String>>(
    get: &F,
) -> Result<(crate::media::MediaConfig, Vec<String>), ConfigError> {
    let media = crate::media::MediaConfig::from_lookup(get)?;
    let crew_reserved = get("DOXLAND_CREW_RESERVED_FILE")
        .map_or(Some(Vec::new()), |path| crew_reserved(&path))
        .ok_or(ConfigError("DOXLAND_CREW_RESERVED_FILE"))?;
    Ok((media, crew_reserved))
}

pub const CREW_RESERVED_MAX: usize = 1_000;
const CREW_RESERVED_FILE_MAX: u64 = 256 * 1024;

fn crew_reserved(path: &str) -> Option<Vec<String>> {
    use std::io::Read;
    let path = std::path::Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(CREW_RESERVED_FILE_MAX + 1)
        .read_to_string(&mut text)
        .ok()?;
    if u64::try_from(text.len()).ok()? > CREW_RESERVED_FILE_MAX {
        return None;
    }
    let mut words = Vec::new();
    for line in text.lines() {
        let word = line.trim();
        if word.is_empty() || word.starts_with('#') {
            continue;
        }
        let chars = word.chars().count();
        if !(2..=40).contains(&chars) || word.chars().any(char::is_control) {
            return None;
        }
        words.push(word.to_lowercase());
    }
    (words.len() <= CREW_RESERVED_MAX).then_some(words)
}

fn page_calls(value: &str) -> Option<u8> {
    let canonical = !value.is_empty()
        && value.len() <= 2
        && value.bytes().all(|b| b.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'));
    canonical
        .then(|| value.parse::<u8>().ok())
        .flatten()
        .filter(|calls| *calls <= crate::pages::FREE_CALLS_MAX)
}

fn sample_ratio(value: &str) -> Option<f64> {
    let shaped = !value.is_empty()
        && value.len() <= 16
        && value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && value.bytes().filter(|b| *b == b'.').count() <= 1
        && !value.starts_with('.')
        && !value.ends_with('.');
    shaped
        .then(|| value.parse::<f64>().ok())
        .flatten()
        .filter(|ratio| ratio.is_finite() && (0.0..=1.0).contains(ratio))
}

fn otlp_endpoint(value: &str) -> Option<OtlpEndpoint> {
    let rest = value.strip_prefix("http://")?;
    if value.len() > 256 || rest.contains(['?', '#', '@', '%', '\\']) {
        return None;
    }
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let path = path.trim_end_matches('/');
    let path_valid = path.split('/').skip(1).all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
    });
    let addr = if let Some(v6) = authority.strip_prefix('[') {
        let (ip, port) = v6.split_once("]:")?;
        SocketAddr::new(ip.parse::<IpAddr>().ok()?, port_number(port)?)
    } else {
        let (host, port) = authority.rsplit_once(':')?;
        let ip = if host == "localhost" {
            IpAddr::from([127, 0, 0, 1])
        } else {
            host.parse::<IpAddr>().ok()?
        };
        SocketAddr::new(ip, port_number(port)?)
    };
    (path_valid && addr.ip().is_loopback()).then(|| OtlpEndpoint {
        addr,
        authority: authority.to_owned(),
        path: format!("{path}/v1/traces"),
    })
}

fn port_number(value: &str) -> Option<u16> {
    let canonical = !value.is_empty()
        && value.len() <= 5
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0');
    canonical.then(|| value.parse::<u16>().ok()).flatten()
}

fn secrets<V>(var: &V) -> Result<Secrets, ConfigError>
where
    V: Fn(&'static str) -> Result<Zeroizing<String>, ConfigError>,
{
    let secret = |name: &'static str| {
        var(name).and_then(|v| Secret32::from_hex(&v).ok_or(ConfigError(name)))
    };
    let internal_keys = internal_keys(&var("INTERNAL_HMAC_KEYS")?)?;
    let secrets = Secrets {
        internal_keys,
        pow: secret("POW_SECRET")?,
        delete_token_pepper: secret("DELETE_TOKEN_PEPPER")?,
        api_key_pepper: secret("API_KEY_PEPPER")?,
        cursor_key: secret("CURSOR_KEY")?,
        access_token_key: secret("ACCESS_TOKEN_KEY")?,
    };
    let mut seen: Vec<&Secret32> = secrets.internal_keys.iter().map(|k| &k.key).collect();
    for (name, value) in [
        ("POW_SECRET", &secrets.pow),
        ("DELETE_TOKEN_PEPPER", &secrets.delete_token_pepper),
        ("API_KEY_PEPPER", &secrets.api_key_pepper),
        ("CURSOR_KEY", &secrets.cursor_key),
        ("ACCESS_TOKEN_KEY", &secrets.access_token_key),
    ] {
        if seen.iter().any(|other| other.same_as(value)) {
            return Err(ConfigError(name));
        }
        seen.push(value);
    }
    Ok(secrets)
}

fn internal_keys(value: &str) -> Result<Vec<InternalKey>, ConfigError> {
    const NAME: &str = "INTERNAL_HMAC_KEYS";
    let mut keys: Vec<InternalKey> = Vec::new();
    for item in value.split(',') {
        let (id, hex) = item.split_once(':').ok_or(ConfigError(NAME))?;
        let caller = CallerKind::from_key_id(id).ok_or(ConfigError(NAME))?;
        let key = Secret32::from_hex(hex).ok_or(ConfigError(NAME))?;
        if keys.iter().any(|k| k.id == id || k.key.same_as(&key)) {
            return Err(ConfigError(NAME));
        }
        keys.push(InternalKey {
            id: id.to_owned(),
            caller,
            key,
        });
    }
    Ok(keys)
}

fn loopback_addr(value: &str, name: &'static str) -> Result<SocketAddr, ConfigError> {
    value
        .parse::<SocketAddr>()
        .ok()
        .filter(|addr| addr.ip().is_loopback() && addr.port() != 0)
        .ok_or(ConfigError(name))
}

fn base_url(value: &str, env: Environment) -> Option<String> {
    let ((("https", rest), _) | (("http", rest), Environment::Qa)) =
        (value.split_once("://")?, env)
    else {
        return None;
    };
    let valid = !rest.is_empty()
        && rest.len() <= 253
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'));
    valid.then(|| value.to_owned())
}

const ONION_LABEL: usize = 56;

fn onion_base_url(
    host: Option<String>,
    public_base_url: &str,
) -> Result<Option<String>, ConfigError> {
    let Some(host) = host.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let label = host.strip_suffix(".onion").unwrap_or_default();
    let url = format!("http://{host}");
    let valid = label.len() == ONION_LABEL
        && label.ends_with('d')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
        && url != public_base_url;
    valid
        .then_some(Some(url))
        .ok_or(ConfigError("DOXLAND_CORE_ONION_HOST"))
}

fn parse_cidrs(value: &str) -> Option<Vec<IpNet>> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.parse::<IpNet>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn base() -> HashMap<&'static str, String> {
        let mut vars = HashMap::new();
        vars.insert("DOXLAND_ENV", "qa".to_owned());
        vars.insert("DOXLAND_CORE_PUBLIC_ADDR", "127.0.0.1:21090".to_owned());
        vars.insert("DOXLAND_CORE_INTERNAL_ADDR", "127.0.0.1:21091".to_owned());
        vars.insert("DOXLAND_CORE_METRICS_ADDR", "127.0.0.1:21092".to_owned());
        vars.insert(
            "DOXLAND_CORE_DATABASE_URL",
            "postgres://u:p@127.0.0.1:5432/db".to_owned(),
        );
        vars.insert("DOXLAND_CORE_DATABASE_MAX_CONNECTIONS", "8".to_owned());
        vars.insert(
            "DOXLAND_CORE_VALKEY_URL",
            "redis://u:p@127.0.0.1:6379/0".to_owned(),
        );
        vars.insert("DOXLAND_CORE_BLOB_DIR", "/tmp/doxland-blobs".to_owned());
        vars.insert(
            "DOXLAND_KEYD_SOCKET",
            "/run/doxland-keyd/core.sock".to_owned(),
        );
        vars.insert(
            "DOXLAND_CORE_PUBLIC_BASE_URL",
            "http://127.0.0.1:21080".to_owned(),
        );
        vars.insert("DOXLAND_CORE_TRUSTED_PROXIES", "127.0.0.1/32".to_owned());
        vars.insert("DOXLAND_CORE_LOG", "info".to_owned());
        vars.insert(
            "INTERNAL_HMAC_KEYS",
            format!("web-1:{},scanner-1:{}", "01".repeat(32), "02".repeat(32)),
        );
        for (i, name) in [
            "POW_SECRET",
            "DELETE_TOKEN_PEPPER",
            "API_KEY_PEPPER",
            "CURSOR_KEY",
            "ACCESS_TOKEN_KEY",
        ]
        .into_iter()
        .enumerate()
        {
            vars.insert(name, format!("{:02x}", 0x10 + i).repeat(32));
        }
        vars
    }

    fn load(vars: &HashMap<&'static str, String>) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| vars.get(name).cloned())
    }

    #[test]
    fn accepts_a_complete_configuration() {
        let config = load(&base()).unwrap();
        assert_eq!(
            config.keyd_socket,
            std::path::PathBuf::from("/run/doxland-keyd/core.sock")
        );
        for bad in ["relative/core.sock", &format!("/{}", "s".repeat(110))] {
            let mut vars = base();
            vars.insert("DOXLAND_KEYD_SOCKET", bad.to_owned());
            assert!(load(&vars).is_err(), "{bad}");
        }
        assert_eq!(config.env, Environment::Qa);
        assert_eq!(config.secrets.internal_keys.len(), 2);
        assert_eq!(config.trusted_proxies.len(), 1);
        assert!(!format!("{config:?}").contains("u:p@"));
    }

    #[test]
    fn names_the_offending_variable() {
        let cases: [(&'static str, &str); 9] = [
            ("DOXLAND_CORE_INTERNAL_ADDR", "0.0.0.0:21091"),
            ("DOXLAND_CORE_PUBLIC_ADDR", "192.168.1.1:21090"),
            ("DOXLAND_CORE_DATABASE_MAX_CONNECTIONS", "0"),
            ("DOXLAND_CORE_VALKEY_URL", "http://x"),
            ("DOXLAND_CORE_BLOB_DIR", "relative/dir"),
            ("DOXLAND_CORE_PUBLIC_BASE_URL", "http://example.com/path"),
            ("DOXLAND_CORE_TRUSTED_PROXIES", "not-a-cidr"),
            ("POW_SECRET", "zz"),
            ("INTERNAL_HMAC_KEYS", "admin-1:00"),
        ];
        for (name, value) in cases {
            let mut vars = base();
            vars.insert(name, value.to_owned());
            assert_eq!(load(&vars).unwrap_err(), ConfigError(name), "{name}");
        }
        let mut vars = base();
        vars.remove("CURSOR_KEY");
        assert_eq!(load(&vars).unwrap_err(), ConfigError("CURSOR_KEY"));
        for (name, shared) in [
            ("DOXLAND_CORE_INTERNAL_ADDR", "127.0.0.1:21090"),
            ("DOXLAND_CORE_METRICS_ADDR", "127.0.0.1:21090"),
            ("DOXLAND_CORE_METRICS_ADDR", "127.0.0.1:21091"),
        ] {
            let mut vars = base();
            vars.insert(name, shared.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CORE_METRICS_ADDR"),
                "{name}"
            );
        }
    }

    #[test]
    fn round_two_options_default_and_validate() {
        let config = load(&base()).unwrap();
        assert_eq!(config.cache_mb, CACHE_MB_DEFAULT);
        assert!(config.trace_sample_ratio.abs() < f64::EPSILON);
        assert_eq!(config.otlp_endpoint, None);
        for (value, expected) in [("0", 0), ("1", 1), ("1024", 1024)] {
            let mut vars = base();
            vars.insert("DOXLAND_CORE_CACHE_MB", value.to_owned());
            assert_eq!(load(&vars).unwrap().cache_mb, expected, "{value}");
        }
        for value in ["1025", "-1", "01", "64MB", " 64", "99999"] {
            let mut vars = base();
            vars.insert("DOXLAND_CORE_CACHE_MB", value.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CORE_CACHE_MB"),
                "{value}"
            );
        }
        for (value, expected) in [("0", 0.0), ("1", 1.0), ("0.25", 0.25), ("1.0", 1.0)] {
            let mut vars = base();
            vars.insert("DOXLAND_TRACE_SAMPLE_RATIO", value.to_owned());
            let ratio = load(&vars).unwrap().trace_sample_ratio;
            assert!((ratio - expected).abs() < f64::EPSILON, "{value}");
        }
        for value in ["1.5", "-0.1", "NaN", "inf", ".5", "5.", "1e-3", "0.1.2"] {
            let mut vars = base();
            vars.insert("DOXLAND_TRACE_SAMPLE_RATIO", value.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_TRACE_SAMPLE_RATIO"),
                "{value}"
            );
        }
    }

    #[test]
    fn reserved_crew_words_come_from_a_bounded_file() {
        assert!(load(&base()).unwrap().crew_reserved.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reserved.txt");
        std::fs::write(&path, "# staff words\n\n  Admin \nSupport\n").unwrap();
        let mut vars = base();
        vars.insert(
            "DOXLAND_CREW_RESERVED_FILE",
            path.to_str().unwrap().to_owned(),
        );
        assert_eq!(
            load(&vars).unwrap().crew_reserved,
            vec!["admin".to_owned(), "support".to_owned()]
        );
        let long = "x".repeat(41);
        let many = "ab\n".repeat(CREW_RESERVED_MAX + 1);
        for body in ["a\n", long.as_str(), "bad\u{7}word\n", many.as_str()] {
            std::fs::write(&path, body).unwrap();
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CREW_RESERVED_FILE")
            );
        }
        for missing in [
            dir.path().join("absent.txt").to_str().unwrap().to_owned(),
            "relative.txt".to_owned(),
            dir.path().to_str().unwrap().to_owned(),
        ] {
            vars.insert("DOXLAND_CREW_RESERVED_FILE", missing);
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CREW_RESERVED_FILE")
            );
        }
    }

    #[test]
    fn page_token_calls_default_to_eight_and_stay_in_range() {
        assert_eq!(load(&base()).unwrap().page_free_calls, 8);
        for (value, expected) in [("0", 0), ("1", 1), ("8", 8), ("16", 16)] {
            let mut vars = base();
            vars.insert("DOXLAND_PAGE_TOKEN_CALLS", value.to_owned());
            assert_eq!(load(&vars).unwrap().page_free_calls, expected, "{value}");
        }
        for value in ["17", "-1", "08", "", " 8", "8 ", "100", "x"] {
            let mut vars = base();
            vars.insert("DOXLAND_PAGE_TOKEN_CALLS", value.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_PAGE_TOKEN_CALLS"),
                "{value}"
            );
        }
    }

    #[test]
    fn the_messages_switch_is_on_unless_switched_off_and_refuses_anything_else() {
        let mut vars = base();
        assert!(load(&vars).unwrap().messages_on);
        vars.insert("DOXLAND_MESSAGES", "on".to_owned());
        assert!(load(&vars).unwrap().messages_on);
        vars.insert("DOXLAND_MESSAGES", "off".to_owned());
        assert!(!load(&vars).unwrap().messages_on);
        for bad in ["", "ON", "Off", "1", "true", "on ", " off", "enabled"] {
            vars.insert("DOXLAND_MESSAGES", bad.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_MESSAGES"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_event_stream_cap_defaults_and_refuses_out_of_range_values() {
        let mut vars = base();
        assert_eq!(load(&vars).unwrap().event_streams_max, 4096);
        vars.insert("DOXLAND_CORE_EVENT_STREAMS_MAX", "65536".to_owned());
        assert_eq!(load(&vars).unwrap().event_streams_max, 65_536);
        for bad in ["", "0", "65537", "012", "1e3", "-1", "999999"] {
            vars.insert("DOXLAND_CORE_EVENT_STREAMS_MAX", bad.to_owned());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CORE_EVENT_STREAMS_MAX"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn otlp_endpoints_must_be_loopback_http() {
        let endpoint = otlp_endpoint("http://127.0.0.1:4318").unwrap();
        assert_eq!(endpoint.addr, "127.0.0.1:4318".parse().unwrap());
        assert_eq!(endpoint.path, "/v1/traces");
        assert_eq!(endpoint.authority, "127.0.0.1:4318");
        assert_eq!(
            otlp_endpoint("http://[::1]:4318/otel/").unwrap().path,
            "/otel/v1/traces"
        );
        assert_eq!(
            otlp_endpoint("http://localhost:4318").unwrap().addr,
            "127.0.0.1:4318".parse().unwrap()
        );
        for bad in [
            "https://collector.example:4318",
            "http://collector.example:4318",
            "http://10.0.0.1:4318",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:04318",
            "http://127.0.0.1:4318/a/../b",
            "http://127.0.0.1:4318/a?b",
            "http://user@127.0.0.1:4318",
            "ftp://127.0.0.1:4318",
            "http://127.0.0.1:4318//x",
        ] {
            assert_eq!(otlp_endpoint(bad), None, "{bad}");
        }
        let mut vars = base();
        vars.insert("DOXLAND_OTLP_ENDPOINT", "https://x.example".to_owned());
        assert_eq!(
            load(&vars).unwrap_err(),
            ConfigError("DOXLAND_OTLP_ENDPOINT")
        );
        vars.insert("DOXLAND_OTLP_ENDPOINT", String::new());
        assert_eq!(load(&vars).unwrap().otlp_endpoint, None);
    }

    #[test]
    fn refuses_reused_secrets_and_debug_in_production() {
        let mut vars = base();
        let pow = vars["POW_SECRET"].clone();
        vars.insert("CURSOR_KEY", pow);
        assert_eq!(load(&vars).unwrap_err(), ConfigError("CURSOR_KEY"));

        let mut vars = base();
        vars.insert("DOXLAND_ENV", "production".to_owned());
        vars.insert(
            "DOXLAND_CORE_PUBLIC_BASE_URL",
            "https://doxland.example".to_owned(),
        );
        vars.insert("DOXLAND_CORE_LOG", "debug".to_owned());
        assert_eq!(load(&vars).unwrap_err(), ConfigError("DOXLAND_CORE_LOG"));
        vars.insert("DOXLAND_CORE_LOG", "info".to_owned());
        assert!(load(&vars).is_ok());
        vars.insert(
            "DOXLAND_CORE_PUBLIC_BASE_URL",
            "http://doxland.example".to_owned(),
        );
        assert_eq!(
            load(&vars).unwrap_err(),
            ConfigError("DOXLAND_CORE_PUBLIC_BASE_URL")
        );
    }

    #[test]
    fn the_onion_host_is_optional_and_strict() {
        let onion = "qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion";
        assert_eq!(load(&base()).unwrap().onion_base_url, None);
        let mut vars = base();
        vars.insert("DOXLAND_CORE_ONION_HOST", String::new());
        assert_eq!(load(&vars).unwrap().onion_base_url, None);
        vars.insert("DOXLAND_CORE_ONION_HOST", onion.to_owned());
        assert_eq!(
            load(&vars).unwrap().onion_base_url.as_deref(),
            Some(format!("http://{onion}").as_str())
        );
        for bad in [
            onion.to_uppercase(),
            format!("{onion}."),
            format!("{onion}:80"),
            format!("http://{onion}"),
            format!("www.{onion}"),
            onion[1..].to_owned(),
            format!("{}a.onion", &onion[..55]),
            format!("{}1{}", &onion[..20], &onion[21..]),
            "expyuzz4wqqyqhjn.onion".to_owned(),
            "doxland.example".to_owned(),
        ] {
            let mut vars = base();
            vars.insert("DOXLAND_CORE_ONION_HOST", bad.clone());
            assert_eq!(
                load(&vars).unwrap_err(),
                ConfigError("DOXLAND_CORE_ONION_HOST"),
                "{bad}"
            );
        }
        let mut vars = base();
        vars.insert("DOXLAND_CORE_PUBLIC_BASE_URL", format!("http://{onion}"));
        vars.insert("DOXLAND_CORE_ONION_HOST", onion.to_owned());
        assert_eq!(
            load(&vars).unwrap_err(),
            ConfigError("DOXLAND_CORE_ONION_HOST")
        );
    }
}
