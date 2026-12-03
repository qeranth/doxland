use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use redis::aio::{ConnectionManager, ConnectionManagerConfig, MultiplexedConnection};
use redis::{
    AsyncConnectionConfig, Cmd, ErrorKind, FromRedisValue, Pipeline, RedisError, Script,
    ScriptInvocation, ServerErrorKind,
};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::scope;
use crate::secret::SecretString;

pub const PREFIX: &str = "doxland:core:";
pub const EVENTS_STREAM: &str = "doxland:events";
pub const EVENTS_MAXLEN: u64 = 100_000;
pub const COMMAND_TIMEOUT: Duration = Duration::from_millis(500);
pub const DOWN_FOR: Duration = Duration::from_secs(2);
pub const PING_EVERY: Duration = Duration::from_secs(1);
pub const RESTORE_MAX_FIELDS: usize = 10_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const BLOCKING_TIMEOUT: Duration = Duration::from_secs(8);

const GCRA: &str = r"
local t = redis.call('TIME')
local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local interval = tonumber(ARGV[1])
local burst = tonumber(ARGV[2])
local cost = tonumber(ARGV[3])
local stored = redis.call('GET', KEYS[1])
local tat = now
if stored then
  tat = math.max(tonumber(stored), now)
end
local new = tat + cost * interval
local allow = new - burst * interval
if now < allow then
  return {0, allow - now, tat - now}
end
redis.call('SET', KEYS[1], new, 'PX', new - now)
return {1, math.floor((now - allow) / interval), new - now}
";

const COUNTER: &str = r"
local n = redis.call('INCR', KEYS[1])
if n == 1 then
  redis.call('EXPIRE', KEYS[1], ARGV[1])
end
return n
";

const VIEW: &str = r"
if redis.call('SET', KEYS[1], '1', 'NX', 'EX', ARGV[2]) then
  redis.call('HINCRBY', KEYS[2], ARGV[1], 1)
  return 1
end
return 0
";

const DRAIN: &str = r"
local entries = redis.call('HGETALL', KEYS[1])
if #entries > 0 then
  redis.call('DEL', KEYS[1])
end
return entries
";

const RESTORE: &str = r"
for i = 1, #ARGV, 2 do
  redis.call('HINCRBY', KEYS[1], ARGV[i], ARGV[i + 1])
end
return #ARGV / 2
";

const TREND: &str = r"
if redis.call('SISMEMBER', KEYS[1], ARGV[1]) == 1 then
  return 1
end
local spent = tonumber(redis.call('GET', KEYS[4]) or '0')
if spent >= tonumber(ARGV[6]) then
  return 4
end
local size = redis.call('SCARD', KEYS[1])
if size == 0 then
  local n = redis.call('INCR', KEYS[2])
  if n == 1 then
    redis.call('EXPIRE', KEYS[2], ARGV[4])
  end
  if n > tonumber(ARGV[3]) then
    return 3
  end
end
if size >= tonumber(ARGV[2]) then
  return 2
end
redis.call('SADD', KEYS[1], ARGV[1])
if size == 0 then
  redis.call('EXPIRE', KEYS[1], ARGV[4])
end
if redis.call('INCR', KEYS[4]) == 1 then
  redis.call('EXPIRE', KEYS[4], ARGV[4])
end
redis.call('HINCRBY', KEYS[3], ARGV[5], 1)
return 0
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracked {
    Added,
    Duplicate,
    Capped,
    GlobalCapped,
    SubjectCapped,
}

impl Tracked {
    pub fn as_str(self) -> &'static str {
        match self {
            Tracked::Added => "added",
            Tracked::Duplicate => "duplicate",
            Tracked::Capped => "capped",
            Tracked::GlobalCapped => "global_capped",
            Tracked::SubjectCapped => "subject_capped",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrendKeys {
    pub set: String,
    pub day_counter: String,
    pub pending: String,
    pub field: String,
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrendCaps {
    pub per_paste: u32,
    pub per_day: u32,
    pub per_subject: u32,
    pub ttl_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("valkey unavailable")]
pub struct ValkeyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gcra {
    pub allowed: bool,
    pub value_ms: i64,
    pub reset_ms: i64,
}

#[derive(Debug)]
pub struct Health {
    started: Instant,
    down_until_ms: AtomicU64,
    reported_up: AtomicBool,
}

impl Default for Health {
    fn default() -> Health {
        Health {
            started: Instant::now(),
            down_until_ms: AtomicU64::new(0),
            reported_up: AtomicBool::new(true),
        }
    }
}

impl Health {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub fn is_up(&self) -> bool {
        self.now_ms() >= self.down_until_ms.load(Ordering::Acquire)
    }

    pub fn mark_down(&self, op: &'static str) {
        let until = self
            .now_ms()
            .saturating_add(u64::try_from(DOWN_FOR.as_millis()).unwrap_or(u64::MAX));
        self.down_until_ms.fetch_max(until, Ordering::AcqRel);
        if self.reported_up.swap(false, Ordering::AcqRel) {
            tracing::warn!(kind = "valkey_down", op, "valkey marked down");
        }
        metrics::gauge!("doxland_core_valkey_up").set(0.0);
    }

    pub fn mark_up(&self) {
        self.down_until_ms.store(0, Ordering::Release);
        if !self.reported_up.swap(true, Ordering::AcqRel) {
            tracing::info!(kind = "valkey_up", "valkey reachable again");
        }
        metrics::gauge!("doxland_core_valkey_up").set(1.0);
    }
}

struct Scripts {
    gcra: Script,
    counter: Script,
    view: Script,
    drain: Script,
    restore: Script,
    trend: Script,
}

#[derive(Clone)]
pub struct Valkey {
    client: redis::Client,
    conn: ConnectionManager,
    prefix: Arc<str>,
    scripts: Arc<Scripts>,
    health: Arc<Health>,
}

impl fmt::Debug for Valkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Valkey")
            .field("prefix", &self.prefix)
            .field("up", &self.health.is_up())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
    Full,
    Deadline,
}

fn command_bound() -> (Duration, Bound) {
    let bound = scope::bounded(COMMAND_TIMEOUT);
    if bound < COMMAND_TIMEOUT {
        (bound, Bound::Deadline)
    } else {
        (COMMAND_TIMEOUT, Bound::Full)
    }
}

impl Valkey {
    pub async fn connect(url: &SecretString, prefix: &str) -> Result<Valkey, ValkeyError> {
        if !prefix.starts_with(PREFIX) || !prefix.ends_with(':') || prefix.len() > 128 {
            return Err(ValkeyError);
        }
        let client = redis::Client::open(url.expose()).map_err(|_| ValkeyError)?;
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(CONNECT_TIMEOUT))
            .set_response_timeout(Some(COMMAND_TIMEOUT))
            .set_number_of_retries(2)
            .set_max_delay(Duration::from_millis(500));
        let conn = ConnectionManager::new_with_config(client.clone(), config)
            .await
            .map_err(|error| {
                log_error("connect", &error);
                ValkeyError
            })?;
        metrics::gauge!("doxland_core_valkey_up").set(1.0);
        let valkey = Valkey {
            client,
            conn,
            prefix: Arc::from(prefix),
            scripts: Arc::new(Scripts {
                gcra: Script::new(GCRA),
                counter: Script::new(COUNTER),
                view: Script::new(VIEW),
                drain: Script::new(DRAIN),
                restore: Script::new(RESTORE),
                trend: Script::new(TREND),
            }),
            health: Arc::new(Health::default()),
        };
        valkey.warm().await;
        Ok(valkey)
    }

    async fn warm(&self) {
        let scripts = [
            &self.scripts.gcra,
            &self.scripts.counter,
            &self.scripts.view,
            &self.scripts.drain,
            &self.scripts.restore,
            &self.scripts.trend,
        ];
        for script in scripts {
            let mut conn = self.conn.clone();
            let loaded = tokio::time::timeout(COMMAND_TIMEOUT, script.load_async(&mut conn)).await;
            if !matches!(loaded, Ok(Ok(_))) {
                metrics::counter!("doxland_core_valkey_errors_total", "op" => "script_load")
                    .increment(1);
                tracing::warn!(
                    kind = "valkey_warm",
                    "a Valkey script could not be loaded ahead of its first use"
                );
                return;
            }
        }
    }

    pub fn key(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.prefix)
    }

    pub fn health(&self) -> &Health {
        &self.health
    }

    pub fn is_up(&self) -> bool {
        self.health.is_up()
    }

    pub async fn blocking_connection(&self) -> Result<MultiplexedConnection, ValkeyError> {
        let config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(CONNECT_TIMEOUT))
            .set_response_timeout(Some(BLOCKING_TIMEOUT));
        self.client
            .get_multiplexed_async_connection_with_config(&config)
            .await
            .map_err(|error| {
                log_error("blocking_connect", &error);
                ValkeyError
            })
    }

    async fn bounded<T, F>(&self, op: &'static str, work: F) -> Result<T, ValkeyError>
    where
        F: Future<Output = Result<T, RedisError>>,
    {
        if !self.health.is_up() {
            metrics::counter!("doxland_core_valkey_skipped_total", "op" => op).increment(1);
            return Err(ValkeyError);
        }
        let (limit, bound) = command_bound();
        let started = Instant::now();
        let outcome = tokio::time::timeout(limit, work).await;
        let elapsed = started.elapsed();
        crate::telemetry::spent_valkey(elapsed);
        metrics::histogram!("doxland_core_valkey_seconds", "op" => op)
            .record(elapsed.as_secs_f64());
        match outcome {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                log_error(op, &error);
                if !answered(&error) && (!error.is_timeout() || bound == Bound::Full) {
                    self.health.mark_down(op);
                }
                Err(ValkeyError)
            }
            Err(_) => {
                metrics::counter!("doxland_core_valkey_errors_total", "op" => op).increment(1);
                if bound == Bound::Full {
                    tracing::warn!(op, kind = "valkey_timeout", "valkey command timed out");
                    self.health.mark_down(op);
                }
                Err(ValkeyError)
            }
        }
    }

    async fn query<T: FromRedisValue>(
        &self,
        op: &'static str,
        cmd: &Cmd,
    ) -> Result<T, ValkeyError> {
        let mut conn = self.conn.clone();
        self.bounded(op, cmd.query_async::<T>(&mut conn)).await
    }

    async fn invoke<T: FromRedisValue>(
        &self,
        op: &'static str,
        invocation: &ScriptInvocation<'_>,
    ) -> Result<T, ValkeyError> {
        let mut conn = self.conn.clone();
        self.bounded(op, invocation.invoke_async::<T>(&mut conn))
            .await
    }

    async fn pipeline<T: FromRedisValue>(
        &self,
        op: &'static str,
        pipe: &Pipeline,
    ) -> Result<T, ValkeyError> {
        let mut conn = self.conn.clone();
        self.bounded(op, pipe.query_async::<T>(&mut conn)).await
    }

    pub async fn probe(&self) -> Result<(), ValkeyError> {
        let mut conn = self.conn.clone();
        let reply = tokio::time::timeout(
            COMMAND_TIMEOUT,
            redis::cmd("PING").query_async::<String>(&mut conn),
        )
        .await;
        match reply {
            Ok(Ok(pong)) if pong == "PONG" => {
                self.health.mark_up();
                Ok(())
            }
            Ok(Ok(_)) => {
                self.health.mark_down("ping");
                Err(ValkeyError)
            }
            Ok(Err(error)) => {
                log_error("ping", &error);
                self.health.mark_down("ping");
                Err(ValkeyError)
            }
            Err(_) => {
                metrics::counter!("doxland_core_valkey_errors_total", "op" => "ping").increment(1);
                self.health.mark_down("ping");
                Err(ValkeyError)
            }
        }
    }

    pub fn spawn_probe(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let this = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PING_EVERY);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        if this.probe().await.is_err() {
                            tracing::debug!(kind = "valkey_probe", "valkey probe failed");
                        }
                    }
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break;
                        }
                    }
                }
            }
        })
    }

    pub async fn ping(&self) -> Result<(), ValkeyError> {
        let reply: String = self.query("ping", &redis::cmd("PING")).await?;
        if reply == "PONG" {
            Ok(())
        } else {
            Err(ValkeyError)
        }
    }

    pub async fn set_nx_ex(
        &self,
        op: &'static str,
        key: &str,
        seconds: u64,
    ) -> Result<bool, ValkeyError> {
        let mut cmd = redis::cmd("SET");
        cmd.arg(key)
            .arg("1")
            .arg("NX")
            .arg("EX")
            .arg(seconds.max(1));
        let reply: Option<String> = self.query(op, &cmd).await?;
        Ok(reply.is_some())
    }

    pub async fn set_nx_exat(
        &self,
        op: &'static str,
        key: &str,
        at_unix: i64,
    ) -> Result<bool, ValkeyError> {
        let mut cmd = redis::cmd("SET");
        cmd.arg(key).arg("1").arg("NX").arg("EXAT").arg(at_unix);
        let reply: Option<String> = self.query(op, &cmd).await?;
        Ok(reply.is_some())
    }

    pub async fn incr_with_expiry(
        &self,
        op: &'static str,
        key: &str,
        seconds: u64,
    ) -> Result<i64, ValkeyError> {
        let mut invocation = self.scripts.counter.prepare_invoke();
        invocation.key(key).arg(seconds.max(1));
        self.invoke(op, &invocation).await
    }

    pub async fn sum_counters(
        &self,
        op: &'static str,
        keys: &[String],
    ) -> Result<i64, ValkeyError> {
        if keys.is_empty() {
            return Ok(0);
        }
        let mut cmd = redis::cmd("MGET");
        for key in keys {
            cmd.arg(key);
        }
        let values: Vec<Option<i64>> = self.query(op, &cmd).await?;
        Ok(values.into_iter().flatten().fold(0i64, i64::saturating_add))
    }

    pub async fn gcra(
        &self,
        key: &str,
        interval_ms: u64,
        burst: u32,
        cost: u32,
    ) -> Result<Gcra, ValkeyError> {
        let mut invocation = self.scripts.gcra.prepare_invoke();
        invocation
            .key(key)
            .arg(interval_ms)
            .arg(burst)
            .arg(cost.max(1));
        let (allowed, value_ms, reset_ms): (i64, i64, i64) =
            self.invoke("gcra", &invocation).await?;
        Ok(Gcra {
            allowed: allowed == 1,
            value_ms,
            reset_ms,
        })
    }

    pub async fn count_view(
        &self,
        seen_key: &str,
        pending_key: &str,
        paste_id: &str,
        ttl: u64,
    ) -> Result<bool, ValkeyError> {
        let mut invocation = self.scripts.view.prepare_invoke();
        invocation
            .key(seen_key)
            .key(pending_key)
            .arg(paste_id)
            .arg(ttl);
        let counted: i64 = self.invoke("view", &invocation).await?;
        Ok(counted == 1)
    }

    pub async fn drain_hash(&self, key: &str) -> Result<Vec<(String, i64)>, ValkeyError> {
        let mut invocation = self.scripts.drain.prepare_invoke();
        invocation.key(key);
        let flat: Vec<String> = self.invoke("views_drain", &invocation).await?;
        let mut out = Vec::with_capacity(flat.len() / 2);
        let mut items = flat.into_iter();
        while let (Some(field), Some(value)) = (items.next(), items.next()) {
            if let Ok(count) = value.parse::<i64>() {
                out.push((field, count));
            }
        }
        Ok(out)
    }

    pub async fn restore_hash(
        &self,
        key: &str,
        entries: &[(String, i64)],
    ) -> Result<(), ValkeyError> {
        for chunk in entries.chunks(RESTORE_MAX_FIELDS) {
            let mut invocation = self.scripts.restore.prepare_invoke();
            invocation.key(key);
            for (field, by) in chunk {
                invocation.arg(field.as_str()).arg(*by);
            }
            let _: i64 = self.invoke("views_restore", &invocation).await?;
        }
        Ok(())
    }

    pub async fn track_unique(
        &self,
        keys: &TrendKeys,
        tag: i64,
        caps: TrendCaps,
    ) -> Result<Tracked, ValkeyError> {
        let mut invocation = self.scripts.trend.prepare_invoke();
        invocation
            .key(&keys.set)
            .key(&keys.day_counter)
            .key(&keys.pending)
            .key(&keys.subject)
            .arg(tag)
            .arg(caps.per_paste)
            .arg(caps.per_day)
            .arg(caps.ttl_secs)
            .arg(&keys.field)
            .arg(caps.per_subject);
        let outcome: i64 = self.invoke("trend", &invocation).await?;
        match outcome {
            0 => Ok(Tracked::Added),
            1 => Ok(Tracked::Duplicate),
            2 => Ok(Tracked::Capped),
            3 => Ok(Tracked::GlobalCapped),
            4 => Ok(Tracked::SubjectCapped),
            _ => Err(ValkeyError),
        }
    }

    pub async fn get_bytes(
        &self,
        op: &'static str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, ValkeyError> {
        let mut cmd = redis::cmd("GET");
        cmd.arg(key);
        self.query(op, &cmd).await
    }

    pub async fn set_bytes_ex(
        &self,
        op: &'static str,
        key: &str,
        value: &[u8],
        seconds: u64,
    ) -> Result<(), ValkeyError> {
        let mut cmd = redis::cmd("SET");
        cmd.arg(key).arg(value).arg("EX").arg(seconds.max(1));
        let _: String = self.query(op, &cmd).await?;
        Ok(())
    }

    pub async fn delete(&self, op: &'static str, key: &str) -> Result<(), ValkeyError> {
        let mut cmd = redis::cmd("DEL");
        cmd.arg(key);
        let _: i64 = self.query(op, &cmd).await?;
        Ok(())
    }

    pub async fn publish_events(
        &self,
        events: &[Vec<(&str, &str)>],
    ) -> Result<Vec<String>, ValkeyError> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for fields in events {
            let cmd = pipe
                .cmd("XADD")
                .arg(EVENTS_STREAM)
                .arg("MAXLEN")
                .arg("~")
                .arg(EVENTS_MAXLEN)
                .arg("*");
            for (name, value) in fields {
                cmd.arg(*name).arg(*value);
            }
        }
        let ids: Vec<String> = self.pipeline("xadd", &pipe).await?;
        if ids.len() == events.len() {
            Ok(ids)
        } else {
            Err(ValkeyError)
        }
    }
}

fn answered(error: &RedisError) -> bool {
    matches!(
        error.kind(),
        ErrorKind::UnexpectedReturnType
            | ErrorKind::Server(
                ServerErrorKind::ResponseError
                    | ServerErrorKind::ExecAbort
                    | ServerErrorKind::NoScript
                    | ServerErrorKind::NoPerm
            )
    )
}

fn log_error(op: &'static str, error: &RedisError) {
    metrics::counter!("doxland_core_valkey_errors_total", "op" => op).increment(1);
    let code: Option<String> = error.code().map(|c| {
        c.chars()
            .filter(char::is_ascii_uppercase)
            .take(16)
            .collect()
    });
    tracing::warn!(op, kind = ?error.kind(), code = code.as_deref(), timeout = error.is_timeout(), "valkey error");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_the_server_answered_never_mark_valkey_down() {
        let refused =
            RedisError::from((ErrorKind::Server(ServerErrorKind::NoPerm), "no permission"));
        assert!(answered(&refused));
        let script = RedisError::from((ErrorKind::Server(ServerErrorKind::ResponseError), "bad"));
        assert!(answered(&script));
        let io = RedisError::from(std::io::Error::other("reset"));
        assert!(!answered(&io));
        let loading =
            RedisError::from((ErrorKind::Server(ServerErrorKind::BusyLoading), "loading"));
        assert!(!answered(&loading));
    }

    #[test]
    fn health_goes_down_for_a_while_and_comes_back() {
        let health = Health::default();
        assert!(health.is_up());
        health.mark_down("test");
        assert!(!health.is_up());
        health.mark_up();
        assert!(health.is_up());
        health.mark_down("test");
        health.mark_down("again");
        assert!(!health.is_up());
    }

    #[test]
    fn health_expires_after_the_down_window() {
        let health = Health::default();
        health.mark_down("test");
        health
            .down_until_ms
            .store(health.now_ms().saturating_sub(1), Ordering::Release);
        assert!(health.is_up());
    }

    #[tokio::test]
    async fn command_bounds_follow_the_request_deadline() {
        assert_eq!(command_bound(), (COMMAND_TIMEOUT, Bound::Full));
        let short = scope::Scope::new(
            Duration::from_millis(100),
            crate::trace::SpanContext::root(false),
            &http::Method::GET,
        );
        scope::enter(short, async {
            let (limit, bound) = command_bound();
            assert!(limit <= Duration::from_millis(100));
            assert_eq!(bound, Bound::Deadline);
        })
        .await;
    }
}
