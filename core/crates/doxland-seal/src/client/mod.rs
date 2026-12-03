mod cache;

use core::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::dxw1::{WRAPPED_LEN, Wrapped};
use crate::error::SealError;
use crate::keys::{DataKey, EpochKey, KEY_LEN, PurposeKey};
use crate::proto::{
    self, FRAME_MAX, HEADER_LEN, Hello, LENGTH_LEN, NEW_DEK_LEN, Op, PURPOSE_KEY_LEN,
    REWRAP_ITEM_LEN, Status, UNWRAP_ITEM_LEN, Writer,
};
use crate::reference::Ref;
use crate::registry::{Domain, Principal, PurposeKeyId};
use cache::{DekCache, DekKey, PurposeCache};

pub const POLL_INTERVAL: Duration = Duration::from_secs(10);
pub const PROBE_GAP: Duration = Duration::from_secs(1);
pub const GRACE: Duration = Duration::from_mins(2);
pub const DEK_TTL: Duration = Duration::from_mins(5);
pub const CURRENT_TTL: Duration = Duration::from_mins(5);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
pub const QUEUE_WAIT: Duration = Duration::from_secs(1);
pub const BACKOFF_FIRST: Duration = Duration::from_millis(25);
pub const BACKOFF_MAX: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cause {
    Missing,
    Refused,
    Denied,
    Timeout,
    Reset,
    Backoff,
    Queue,
    Other,
}

impl Cause {
    pub const ALL: [Cause; 8] = [
        Cause::Missing,
        Cause::Refused,
        Cause::Denied,
        Cause::Timeout,
        Cause::Reset,
        Cause::Backoff,
        Cause::Queue,
        Cause::Other,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Cause::Missing => "missing",
            Cause::Refused => "refused",
            Cause::Denied => "denied",
            Cause::Timeout => "timeout",
            Cause::Reset => "reset",
            Cause::Backoff => "backoff",
            Cause::Queue => "queue",
            Cause::Other => "other",
        }
    }

    pub fn of(kind: io::ErrorKind) -> Cause {
        match kind {
            io::ErrorKind::NotFound => Cause::Missing,
            io::ErrorKind::ConnectionRefused => Cause::Refused,
            io::ErrorKind::PermissionDenied => Cause::Denied,
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Cause::Timeout,
            io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected => Cause::Reset,
            _ => Cause::Other,
        }
    }

    const fn marks_unreachable(self) -> bool {
        !matches!(self, Cause::Queue | Cause::Backoff)
    }
}

pub trait Observer: Send + Sync + 'static {
    fn request(&self, op: Op, elapsed: Duration, status: Result<Status, KeydError>);
    fn state(&self, state: KeydState, keyring_revision: u64);
    fn unreachable(&self, op: Op, cause: Cause) {
        let _ = (op, cause);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fault {
    error: KeydError,
    cause: Option<Cause>,
}

impl Fault {
    const fn cut(cause: Cause) -> Fault {
        Fault {
            error: KeydError::Unreachable,
            cause: Some(cause),
        }
    }

    fn io(error: &io::Error) -> Fault {
        Fault::cut(Cause::of(error.kind()))
    }
}

impl From<KeydError> for Fault {
    fn from(error: KeydError) -> Fault {
        Fault { error, cause: None }
    }
}

#[derive(Debug, Default)]
struct Backoff {
    failures: u32,
    until: Option<Instant>,
}

pub fn backoff_delay(failures: u32, jitter: u16) -> Duration {
    if failures == 0 {
        return Duration::ZERO;
    }
    let doublings = (failures - 1).min(16);
    let full = BACKOFF_FIRST
        .saturating_mul(1u32 << doublings)
        .min(BACKOFF_MAX);
    let half = full / 2;
    half + half.mul_f64(f64::from(jitter) / f64::from(u16::MAX))
}

#[derive(Clone)]
pub struct KeydConfig {
    pub socket: PathBuf,
    pub principal: Principal,
    pub dek_cache: usize,
    pub connections: usize,
    pub observer: Option<Arc<dyn Observer>>,
}

impl KeydConfig {
    pub fn new(socket: PathBuf, principal: Principal) -> KeydConfig {
        KeydConfig {
            socket,
            principal,
            dek_cache: match principal {
                Principal::Core => 10_000,
                _ => 2_000,
            },
            connections: 8,
            observer: None,
        }
    }
}

impl fmt::Debug for KeydConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeydConfig")
            .field("socket", &self.socket)
            .field("principal", &self.principal)
            .field("dek_cache", &self.dek_cache)
            .field("connections", &self.connections)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeydState {
    Unreachable,
    Sealed,
    Unsealed,
}

impl KeydState {
    pub const fn gauge(self) -> u8 {
        match self {
            KeydState::Unreachable => 0,
            KeydState::Sealed => 1,
            KeydState::Unsealed => 2,
        }
    }

    const fn from_gauge(value: u8) -> KeydState {
        match value {
            1 => KeydState::Sealed,
            2 => KeydState::Unsealed,
            _ => KeydState::Unreachable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeydError {
    Sealed,
    Unreachable,
    Status(Status),
    Protocol,
    Seal(SealError),
}

impl KeydError {
    pub const fn code(self) -> &'static str {
        match self {
            KeydError::Sealed => "sealed",
            KeydError::Unreachable => "unreachable",
            KeydError::Status(status) => status.code(),
            KeydError::Protocol => "protocol",
            KeydError::Seal(error) => error.code(),
        }
    }
}

impl fmt::Display for KeydError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "key service: {}", self.code())
    }
}

impl std::error::Error for KeydError {}

impl From<SealError> for KeydError {
    fn from(error: SealError) -> Self {
        KeydError::Seal(error)
    }
}

pub type KeydResult<T> = Result<T, KeydError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeydSnapshot {
    pub state: KeydState,
    pub keyring_revision: u64,
    pub revision_went_down: bool,
    pub current_gen: u32,
    pub ip_epoch: u32,
    pub cache_epoch: u32,
    pub cached_keys: usize,
    pub wipes: u64,
    pub connect_failures: u32,
}

struct Inner {
    config: KeydConfig,
    idle: Mutex<Vec<UnixStream>>,
    permits: Semaphore,
    poll: tokio::sync::Mutex<Option<UnixStream>>,
    next_id: AtomicU32,
    state: AtomicU8,
    revision: AtomicU64,
    revision_max: AtomicU64,
    current_gen: AtomicU32,
    epochs: AtomicU64,
    last_ok: Mutex<Option<Instant>>,
    deks: Mutex<DekCache>,
    purposes: Mutex<PurposeCache>,
    wipes: AtomicU64,
    backoff: Mutex<Backoff>,
    probe: tokio::sync::Notify,
}

#[derive(Clone)]
pub struct Keyd {
    inner: Arc<Inner>,
}

impl fmt::Debug for Keyd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keyd")
            .field("config", &self.inner.config)
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

async fn exchange(stream: &mut UnixStream, request: &[u8]) -> Result<Zeroizing<Vec<u8>>, Fault> {
    stream
        .write_all(request)
        .await
        .map_err(|error| Fault::io(&error))?;
    let mut prefix = [0u8; LENGTH_LEN];
    stream
        .read_exact(&mut prefix)
        .await
        .map_err(|error| Fault::io(&error))?;
    let len = proto::frame_len(prefix).map_err(|_| KeydError::Protocol)?;
    let mut body = Zeroizing::new(vec![0u8; len]);
    stream
        .read_exact(&mut body)
        .await
        .map_err(|error| Fault::io(&error))?;
    Ok(body)
}

async fn bounded_exchange(
    stream: &mut UnixStream,
    request: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Fault> {
    tokio::time::timeout(REQUEST_TIMEOUT, exchange(stream, request))
        .await
        .map_err(|_| Fault::cut(Cause::Timeout))?
}

impl Keyd {
    pub fn new(config: KeydConfig) -> Keyd {
        let permits = Semaphore::new(config.connections.max(1));
        let deks = DekCache::new(config.dek_cache, DEK_TTL);
        Keyd {
            inner: Arc::new(Inner {
                config,
                idle: Mutex::new(Vec::new()),
                permits,
                poll: tokio::sync::Mutex::new(None),
                next_id: AtomicU32::new(1),
                state: AtomicU8::new(KeydState::Unreachable.gauge()),
                revision: AtomicU64::new(0),
                revision_max: AtomicU64::new(0),
                current_gen: AtomicU32::new(0),
                epochs: AtomicU64::new(0),
                last_ok: Mutex::new(None),
                deks: Mutex::new(deks),
                purposes: Mutex::new(PurposeCache::new(CURRENT_TTL)),
                wipes: AtomicU64::new(0),
                backoff: Mutex::new(Backoff::default()),
                probe: tokio::sync::Notify::new(),
            }),
        }
    }

    pub fn principal(&self) -> Principal {
        self.inner.config.principal
    }

    pub fn state(&self) -> KeydState {
        KeydState::from_gauge(self.inner.state.load(Ordering::Acquire))
    }

    pub fn serving(&self) -> bool {
        self.usable().is_ok()
    }

    pub fn snapshot(&self) -> KeydSnapshot {
        let epochs = self.inner.epochs.load(Ordering::Acquire);
        KeydSnapshot {
            state: self.state(),
            keyring_revision: self.inner.revision.load(Ordering::Acquire),
            revision_went_down: self.inner.revision.load(Ordering::Acquire)
                < self.inner.revision_max.load(Ordering::Acquire),
            current_gen: self.inner.current_gen.load(Ordering::Acquire),
            ip_epoch: u32::try_from(epochs >> 32).unwrap_or(0),
            cache_epoch: u32::try_from(epochs & u64::from(u32::MAX)).unwrap_or(0),
            cached_keys: lock(&self.inner.deks).len(),
            wipes: self.inner.wipes.load(Ordering::Acquire),
            connect_failures: lock(&self.inner.backoff).failures,
        }
    }

    pub fn wipe(&self) {
        lock(&self.inner.deks).clear();
        lock(&self.inner.purposes).clear();
        self.inner.wipes.fetch_add(1, Ordering::AcqRel);
    }

    fn usable(&self) -> KeydResult<()> {
        match self.state() {
            KeydState::Unsealed => Ok(()),
            KeydState::Sealed => Err(self.refuse(KeydError::Sealed)),
            KeydState::Unreachable => {
                let recent = lock(&self.inner.last_ok).is_some_and(|at| at.elapsed() < GRACE);
                if recent {
                    Ok(())
                } else {
                    Err(self.refuse(KeydError::Unreachable))
                }
            }
        }
    }

    fn refuse(&self, error: KeydError) -> KeydError {
        self.inner.probe.notify_one();
        error
    }

    pub async fn probe_wanted(&self) {
        self.inner.probe.notified().await;
    }

    fn set_state(&self, state: KeydState) {
        let previous = self.inner.state.swap(state.gauge(), Ordering::AcqRel);
        if state == KeydState::Sealed && previous != KeydState::Sealed.gauge() {
            self.wipe();
        }
        if let Some(observer) = &self.inner.config.observer {
            observer.state(state, self.inner.revision.load(Ordering::Acquire));
        }
    }

    fn apply_hello(&self, hello: &Hello) {
        self.inner
            .revision
            .store(hello.keyring_revision, Ordering::Release);
        self.inner
            .revision_max
            .fetch_max(hello.keyring_revision, Ordering::AcqRel);
        self.inner
            .current_gen
            .store(hello.current_gen, Ordering::Release);
        self.inner.epochs.store(
            (u64::from(hello.ip_epoch) << 32) | u64::from(hello.cache_epoch),
            Ordering::Release,
        );
        *lock(&self.inner.last_ok) = Some(Instant::now());
        self.set_state(if hello.unsealed {
            KeydState::Unsealed
        } else {
            KeydState::Sealed
        });
    }

    fn unreachable(&self) {
        let expired = lock(&self.inner.last_ok).is_none_or(|at| at.elapsed() >= GRACE);
        if self.state() != KeydState::Unreachable {
            self.inner
                .state
                .store(KeydState::Unreachable.gauge(), Ordering::Release);
            if let Some(observer) = &self.inner.config.observer {
                observer.state(
                    KeydState::Unreachable,
                    self.inner.revision.load(Ordering::Acquire),
                );
            }
        }
        if expired {
            self.wipe();
        }
    }

    fn next_id(&self) -> u32 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed).max(1)
    }

    fn backing_off(&self, now: Instant) -> bool {
        lock(&self.inner.backoff)
            .until
            .is_some_and(|until| now < until)
    }

    fn connected(&self) {
        let mut backoff = lock(&self.inner.backoff);
        backoff.failures = 0;
        backoff.until = None;
    }

    fn refused_connect(&self, now: Instant) {
        let jitter = crate::random_array::<2>().map_or(u16::MAX, u16::from_be_bytes);
        let mut backoff = lock(&self.inner.backoff);
        backoff.failures = backoff.failures.saturating_add(1);
        backoff.until = Some(now + backoff_delay(backoff.failures, jitter));
    }

    async fn connect(&self, probing: bool) -> Result<UnixStream, Fault> {
        let now = Instant::now();
        if !probing && self.backing_off(now) {
            return Err(Fault::cut(Cause::Backoff));
        }
        let connected = tokio::time::timeout(
            REQUEST_TIMEOUT,
            UnixStream::connect(&self.inner.config.socket),
        )
        .await;
        match connected {
            Ok(Ok(stream)) => {
                self.connected();
                Ok(stream)
            }
            Ok(Err(error)) => {
                self.refused_connect(now);
                Err(Fault::io(&error))
            }
            Err(_) => {
                self.refused_connect(now);
                Err(Fault::cut(Cause::Timeout))
            }
        }
    }

    fn observe_fault(&self, op: Op, fault: Fault) {
        let Some(cause) = fault.cause else {
            return;
        };
        if let Some(observer) = &self.inner.config.observer {
            observer.unreachable(op, cause);
        }
        if cause.marks_unreachable() {
            self.unreachable();
        }
    }

    async fn call(&self, op: Op, id: u32, request: &[u8]) -> KeydResult<Zeroizing<Vec<u8>>> {
        let started = Instant::now();
        let result = self.call_inner(id, request).await;
        if let Some(observer) = &self.inner.config.observer {
            let status = match &result {
                Ok(body) => proto::parse_response(body)
                    .map(|(status, _, _)| status)
                    .map_err(|_| KeydError::Protocol),
                Err(fault) => Err(fault.error),
            };
            observer.request(op, started.elapsed(), status);
        }
        result.map_err(|fault| {
            self.observe_fault(op, fault);
            fault.error
        })
    }

    async fn call_inner(&self, id: u32, request: &[u8]) -> Result<Zeroizing<Vec<u8>>, Fault> {
        let _permit = tokio::time::timeout(QUEUE_WAIT, self.inner.permits.acquire())
            .await
            .map_err(|_| Fault::cut(Cause::Queue))?
            .map_err(|_| Fault::cut(Cause::Queue))?;
        let pooled = lock(&self.inner.idle).pop();
        let (stream, body) = self.round_trip(pooled, request, false).await?;
        let (status, answer, _) = proto::parse_response(&body).map_err(|_| KeydError::Protocol)?;
        if answer != id {
            return Err(KeydError::Protocol.into());
        }
        if !matches!(status, Status::Denied | Status::Malformed) {
            lock(&self.inner.idle).push(stream);
        }
        Ok(body)
    }

    async fn round_trip(
        &self,
        pooled: Option<UnixStream>,
        request: &[u8],
        probing: bool,
    ) -> Result<(UnixStream, Zeroizing<Vec<u8>>), Fault> {
        if let Some(mut stream) = pooled {
            match bounded_exchange(&mut stream, request).await {
                Ok(body) => return Ok((stream, body)),
                Err(fault)
                    if fault.error == KeydError::Unreachable
                        && fault.cause != Some(Cause::Timeout) => {}
                Err(fault) => return Err(fault),
            }
        }
        let mut stream = self.connect(probing).await?;
        let body = bounded_exchange(&mut stream, request).await?;
        Ok((stream, body))
    }

    fn check(&self, body: &[u8], expected_len: Option<usize>) -> KeydResult<()> {
        let (status, _, fields) = proto::parse_response(body).map_err(|_| KeydError::Protocol)?;
        match status {
            Status::Ok => {}
            Status::Sealed => {
                self.set_state(KeydState::Sealed);
                return Err(self.refuse(KeydError::Sealed));
            }
            other => return Err(KeydError::Status(other)),
        }
        match expected_len {
            Some(len) if fields.len() != len => Err(KeydError::Protocol),
            _ => Ok(()),
        }
    }

    pub async fn hello(&self) -> KeydResult<Hello> {
        let id = self.next_id();
        let mut request = vec![0u8; LENGTH_LEN + HEADER_LEN];
        let len = Writer::request(&mut request, Op::Hello, id)
            .finish()
            .map_err(|_| KeydError::Protocol)?;
        request.truncate(len);
        let mut guard = self.inner.poll.lock().await;
        let pooled = guard.take();
        let started = Instant::now();
        let exchanged = self.round_trip(pooled, &request, true).await;
        let (stream, body) = match exchanged {
            Ok((stream, body)) => (Some(stream), Ok(body)),
            Err(fault) => (None, Err(fault)),
        };
        let outcome = body.and_then(|body| {
            let (status, answer, fields) =
                proto::parse_response(&body).map_err(|_| KeydError::Protocol)?;
            if status != Status::Ok || answer != id {
                return Err(KeydError::Protocol.into());
            }
            Hello::parse(fields).map_err(|_| Fault::from(KeydError::Protocol))
        });
        if let Some(observer) = &self.inner.config.observer {
            observer.request(
                Op::Hello,
                started.elapsed(),
                outcome.map(|_| Status::Ok).map_err(|fault| fault.error),
            );
        }
        match outcome {
            Ok(hello) => {
                *guard = stream;
                drop(guard);
                self.apply_hello(&hello);
                Ok(hello)
            }
            Err(fault) => {
                drop(guard);
                if let (Some(observer), Some(cause)) = (&self.inner.config.observer, fault.cause) {
                    observer.unreachable(Op::Hello, cause);
                }
                self.unreachable();
                Err(fault.error)
            }
        }
    }

    pub async fn new_dek(&self, domain: Domain, reference: &str) -> KeydResult<(DataKey, Wrapped)> {
        if self.state() != KeydState::Unsealed {
            return Err(self.refuse(match self.state() {
                KeydState::Sealed => KeydError::Sealed,
                _ => KeydError::Unreachable,
            }));
        }
        let reference = Ref::new(reference)?;
        let id = self.next_id();
        let mut request = vec![0u8; LENGTH_LEN + HEADER_LEN + 2 + reference.as_bytes().len()];
        let mut writer = Writer::request(&mut request, Op::NewDek, id);
        writer.u8(domain.id());
        writer.reference(reference);
        let len = writer.finish().map_err(|_| KeydError::Protocol)?;
        request.truncate(len);
        let body = self.call(Op::NewDek, id, &request).await?;
        self.check(&body, Some(NEW_DEK_LEN))?;
        let fields = &body[HEADER_LEN..];
        let dek = DataKey::from_slice(&fields[..KEY_LEN])?;
        let wrapped = Wrapped::parse(&fields[KEY_LEN..])?;
        lock(&self.inner.deks).insert(
            DekKey::new(domain, reference.as_str(), &wrapped),
            dek.clone(),
            Instant::now(),
        );
        Ok((dek, wrapped))
    }

    pub async fn unwrap(
        &self,
        domain: Domain,
        reference: &str,
        wrapped: &Wrapped,
    ) -> KeydResult<DataKey> {
        let mut found = self.unwrap_many(&[(domain, reference, *wrapped)]).await?;
        found.pop().ok_or(KeydError::Protocol)?
    }

    pub async fn unwrap_many(
        &self,
        items: &[(Domain, &str, Wrapped)],
    ) -> KeydResult<Vec<KeydResult<DataKey>>> {
        self.usable()?;
        let now = Instant::now();
        let mut out: Vec<Option<KeydResult<DataKey>>> = Vec::with_capacity(items.len());
        let mut missing = Vec::new();
        {
            let mut cache = lock(&self.inner.deks);
            for (index, (domain, reference, wrapped)) in items.iter().enumerate() {
                if let Some(key) = cache.get(&DekKey::new(*domain, reference, wrapped), now) {
                    out.push(Some(Ok(key)));
                } else {
                    out.push(None);
                    missing.push(index);
                }
            }
        }
        if !missing.is_empty() && self.state() != KeydState::Unsealed {
            return Err(self.refuse(KeydError::Unreachable));
        }
        for chunk in chunks(items, &missing)? {
            let answers = self.unwrap_chunk(items, &chunk).await?;
            let mut cache = lock(&self.inner.deks);
            for (index, answer) in chunk.into_iter().zip(answers) {
                if let Ok(key) = &answer {
                    let (domain, reference, wrapped) = &items[index];
                    cache.insert(DekKey::new(*domain, reference, wrapped), key.clone(), now);
                }
                out[index] = Some(answer);
            }
        }
        out.into_iter()
            .map(|answer| answer.ok_or(KeydError::Protocol))
            .collect()
    }

    async fn batch_call(
        &self,
        op: Op,
        items: &[(Domain, &str, Wrapped)],
        chunk: &[usize],
        item_len: usize,
    ) -> KeydResult<Zeroizing<Vec<u8>>> {
        let id = self.next_id();
        let size = LENGTH_LEN
            + HEADER_LEN
            + 2
            + chunk
                .iter()
                .map(|index| 2 + items[*index].1.len() + WRAPPED_LEN)
                .sum::<usize>();
        let mut request = vec![0u8; size];
        let mut writer = Writer::request(&mut request, op, id);
        writer.u16(u16::try_from(chunk.len()).map_err(|_| KeydError::Protocol)?);
        for index in chunk {
            let (domain, reference, wrapped) = &items[*index];
            writer.u8(domain.id());
            writer.reference(Ref::new(reference)?);
            writer.bytes(wrapped.as_bytes());
        }
        let len = writer.finish().map_err(|_| KeydError::Protocol)?;
        request.truncate(len);
        let body = self.call(op, id, &request).await?;
        self.check(&body, Some(chunk.len() * item_len))?;
        Ok(body)
    }

    async fn unwrap_chunk(
        &self,
        items: &[(Domain, &str, Wrapped)],
        chunk: &[usize],
    ) -> KeydResult<Vec<KeydResult<DataKey>>> {
        let body = self
            .batch_call(Op::Unwrap, items, chunk, UNWRAP_ITEM_LEN)
            .await?;
        body[HEADER_LEN..]
            .chunks_exact(UNWRAP_ITEM_LEN)
            .map(|item| {
                let status = Status::from_byte(item[0]).ok_or(KeydError::Protocol)?;
                Ok(match status {
                    Status::Ok => DataKey::from_slice(&item[1..]).map_err(KeydError::from),
                    other => Err(KeydError::Status(other)),
                })
            })
            .collect()
    }

    pub async fn rewrap(
        &self,
        items: &[(Domain, &str, Wrapped)],
    ) -> KeydResult<Vec<KeydResult<Wrapped>>> {
        if self.state() != KeydState::Unsealed {
            return Err(self.refuse(KeydError::Unreachable));
        }
        let all: Vec<usize> = (0..items.len()).collect();
        let mut out = Vec::with_capacity(items.len());
        for chunk in chunks(items, &all)? {
            let body = self
                .batch_call(Op::Rewrap, items, &chunk, REWRAP_ITEM_LEN)
                .await?;
            for item in body[HEADER_LEN..].chunks_exact(REWRAP_ITEM_LEN) {
                let status = Status::from_byte(item[0]).ok_or(KeydError::Protocol)?;
                out.push(match status {
                    Status::Ok => Wrapped::parse(&item[1..]).map_err(KeydError::from),
                    other => Err(KeydError::Status(other)),
                });
            }
        }
        Ok(out)
    }

    async fn fetch_purpose(
        &self,
        key: PurposeKeyId,
        version: u32,
    ) -> KeydResult<(u32, Zeroizing<[u8; KEY_LEN]>, u64)> {
        let id = self.next_id();
        let mut request = vec![0u8; LENGTH_LEN + HEADER_LEN + 5];
        let mut writer = Writer::request(&mut request, Op::PurposeKey, id);
        writer.u8(key.id());
        writer.u32(version);
        let len = writer.finish().map_err(|_| KeydError::Protocol)?;
        request.truncate(len);
        let body = self.call(Op::PurposeKey, id, &request).await?;
        self.check(&body, Some(PURPOSE_KEY_LEN))?;
        let fields = &body[HEADER_LEN..];
        let got = u32::from_be_bytes([fields[0], fields[1], fields[2], fields[3]]);
        let mut secret = Zeroizing::new([0u8; KEY_LEN]);
        secret.copy_from_slice(&fields[4..4 + KEY_LEN]);
        let not_after = u64::from_be_bytes(
            fields[4 + KEY_LEN..]
                .try_into()
                .map_err(|_| KeydError::Protocol)?,
        );
        if version != 0 && got != version {
            return Err(KeydError::Protocol);
        }
        Ok((got, secret, not_after))
    }

    pub async fn purpose_key(
        &self,
        key: PurposeKeyId,
        version: u32,
    ) -> KeydResult<(u32, PurposeKey)> {
        self.usable()?;
        if key.epoch().is_some() {
            return Err(KeydError::Seal(SealError::WrongPurpose));
        }
        let now = Instant::now();
        {
            let cache = lock(&self.inner.purposes);
            let wanted = if version == 0 {
                cache.current_version(key, now)
            } else {
                Some(version)
            };
            if let Some(found) = wanted.and_then(|v| cache.persistent(key, v).map(|k| (v, k))) {
                return Ok(found);
            }
        }
        if self.state() != KeydState::Unsealed {
            return Err(self.refuse(KeydError::Unreachable));
        }
        let (got, secret, _) = self.fetch_purpose(key, version).await?;
        let value = PurposeKey::from_bytes(*secret)?;
        lock(&self.inner.purposes).store_persistent(key, got, value.clone(), version == 0, now);
        Ok((got, value))
    }

    pub async fn epoch_key(&self, key: PurposeKeyId, number: u32) -> KeydResult<EpochKey> {
        self.usable()?;
        if key.epoch().is_none() || number == 0 {
            return Err(KeydError::Seal(SealError::WrongPurpose));
        }
        let unix = unix_now();
        if let Some(found) = lock(&self.inner.purposes).epoch(key, number, unix) {
            return Ok(found);
        }
        if self.state() != KeydState::Unsealed {
            return Err(self.refuse(KeydError::Unreachable));
        }
        let (_, secret, not_after) = self.fetch_purpose(key, number).await?;
        let value = EpochKey::from_bytes(*secret)?;
        lock(&self.inner.purposes).store_epoch(key, number, value.clone(), not_after);
        Ok(value)
    }

    pub async fn gen_usage(&self, generation: u32, domain: Domain, rows: u64) -> KeydResult<()> {
        let id = self.next_id();
        let mut request = vec![0u8; LENGTH_LEN + HEADER_LEN + 13];
        let mut writer = Writer::request(&mut request, Op::GenUsage, id);
        writer.u32(generation);
        writer.u8(domain.id());
        writer.u64(rows);
        let len = writer.finish().map_err(|_| KeydError::Protocol)?;
        request.truncate(len);
        let body = self.call(Op::GenUsage, id, &request).await?;
        self.check(&body, Some(0))
    }
}

fn chunks(items: &[(Domain, &str, Wrapped)], indices: &[usize]) -> KeydResult<Vec<Vec<usize>>> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    let mut size = HEADER_LEN + 2;
    for index in indices {
        let reference = Ref::new(items[*index].1)?;
        let len = proto::item_len(reference);
        if !current.is_empty() && (current.len() == proto::BATCH_MAX || size + len > FRAME_MAX) {
            out.push(core::mem::take(&mut current));
            size = HEADER_LEN + 2;
        }
        current.push(*index);
        size += len;
    }
    if !current.is_empty() {
        out.push(current);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxw1::{WrapKey, wrap};
    use crate::keys::Kek;

    #[test]
    fn chunks_respect_count_and_frame_limits() {
        let key = WrapKey::derive(&Kek::from_bytes([1; 32]).unwrap()).unwrap();
        let long = "x".repeat(64);
        let wrapped = wrap(
            &key,
            1,
            Domain::PASTE,
            Ref::new(&long).unwrap(),
            &DataKey::from_bytes([2; 32]).unwrap(),
            [3; 24],
        )
        .unwrap();
        let items: Vec<(Domain, &str, Wrapped)> = (0..600)
            .map(|_| (Domain::PASTE, long.as_str(), wrapped))
            .collect();
        let all: Vec<usize> = (0..600).collect();
        let parts = chunks(&items, &all).unwrap();
        assert_eq!(parts.iter().map(Vec::len).sum::<usize>(), 600);
        for part in &parts {
            assert!(part.len() <= proto::BATCH_MAX);
            let size = HEADER_LEN + 2 + part.len() * (2 + 64 + WRAPPED_LEN);
            assert!(size <= FRAME_MAX, "{size}");
        }
        let short: Vec<(Domain, &str, Wrapped)> = (0..600)
            .map(|_| (Domain::PASTE, "AbCdEfGh1234", wrapped))
            .collect();
        let parts = chunks(&short, &all).unwrap();
        assert_eq!(parts[0].len(), proto::BATCH_MAX);
        let bad = vec![(Domain::PASTE, "bad ref", wrapped)];
        assert!(chunks(&bad, &[0]).is_err());
    }

    #[derive(Default)]
    struct Causes(Mutex<Vec<(Op, Cause)>>);

    impl Observer for Causes {
        fn request(&self, _: Op, _: Duration, _: Result<Status, KeydError>) {}

        fn state(&self, _: KeydState, _: u64) {}

        fn unreachable(&self, op: Op, cause: Cause) {
            lock(&self.0).push((op, cause));
        }
    }

    fn observed(socket: PathBuf, connections: usize) -> (Keyd, Arc<Causes>) {
        let causes = Arc::new(Causes::default());
        let mut config = KeydConfig::new(socket, Principal::Core);
        config.connections = connections;
        let observer: Arc<dyn Observer> = causes.clone();
        config.observer = Some(observer);
        (Keyd::new(config), causes)
    }

    fn reachable_recently(keyd: &Keyd) {
        *lock(&keyd.inner.last_ok) = Some(Instant::now());
    }

    #[test]
    fn causes_name_the_io_failure() {
        assert_eq!(Cause::of(io::ErrorKind::NotFound), Cause::Missing);
        assert_eq!(Cause::of(io::ErrorKind::ConnectionRefused), Cause::Refused);
        assert_eq!(Cause::of(io::ErrorKind::PermissionDenied), Cause::Denied);
        assert_eq!(Cause::of(io::ErrorKind::TimedOut), Cause::Timeout);
        assert_eq!(Cause::of(io::ErrorKind::BrokenPipe), Cause::Reset);
        assert_eq!(Cause::of(io::ErrorKind::UnexpectedEof), Cause::Reset);
        assert_eq!(Cause::of(io::ErrorKind::OutOfMemory), Cause::Other);
        let labels: std::collections::HashSet<_> = Cause::ALL.iter().map(|c| c.label()).collect();
        assert_eq!(labels.len(), Cause::ALL.len());
        assert!(!Cause::Queue.marks_unreachable());
        assert!(!Cause::Backoff.marks_unreachable());
        assert!(Cause::Refused.marks_unreachable());
    }

    #[test]
    fn backoff_doubles_with_jitter_up_to_its_cap() {
        assert_eq!(backoff_delay(0, u16::MAX), Duration::ZERO);
        assert_eq!(backoff_delay(1, u16::MAX), BACKOFF_FIRST);
        assert_eq!(backoff_delay(1, 0), BACKOFF_FIRST / 2);
        assert_eq!(backoff_delay(2, u16::MAX), BACKOFF_FIRST * 2);
        for failures in 1..64 {
            for jitter in [0, 1, u16::MAX / 2, u16::MAX] {
                let delay = backoff_delay(failures, jitter);
                assert!(delay <= BACKOFF_MAX, "{failures} {jitter}");
                assert!(delay >= BACKOFF_FIRST / 2, "{failures} {jitter}");
            }
        }
        assert_eq!(backoff_delay(u32::MAX, u16::MAX), BACKOFF_MAX);
    }

    #[tokio::test]
    async fn a_missing_socket_backs_off_instead_of_hammering() {
        let dir = tempfile::tempdir().unwrap();
        let (keyd, causes) = observed(dir.path().join("keyd.sock"), 4);
        reachable_recently(&keyd);
        let first = keyd.gen_usage(1, Domain::PASTE, 0).await;
        assert_eq!(first, Err(KeydError::Unreachable));
        let second = keyd.gen_usage(1, Domain::PASTE, 0).await;
        assert_eq!(second, Err(KeydError::Unreachable));
        assert_eq!(keyd.snapshot().connect_failures, 1);
        assert_eq!(
            lock(&causes.0).as_slice(),
            &[
                (Op::GenUsage, Cause::Missing),
                (Op::GenUsage, Cause::Backoff)
            ]
        );
        assert_eq!(keyd.hello().await.err(), Some(KeydError::Unreachable));
        assert_eq!(keyd.snapshot().connect_failures, 2);
        assert_eq!(lock(&causes.0).last(), Some(&(Op::Hello, Cause::Missing)));
    }

    #[tokio::test]
    async fn a_silent_key_service_times_out_and_bounds_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyd.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let holder = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                held.push(stream);
            }
        });
        let (keyd, causes) = observed(path, 1);
        reachable_recently(&keyd);
        let started = Instant::now();
        let (one, two) = tokio::join!(
            keyd.gen_usage(1, Domain::PASTE, 0),
            keyd.gen_usage(1, Domain::PASTE, 0)
        );
        assert_eq!(one, Err(KeydError::Unreachable));
        assert_eq!(two, Err(KeydError::Unreachable));
        assert!(started.elapsed() < REQUEST_TIMEOUT + QUEUE_WAIT + Duration::from_secs(1));
        let mut seen: Vec<Cause> = lock(&causes.0).iter().map(|(_, cause)| *cause).collect();
        seen.sort_by_key(|cause| cause.label());
        assert_eq!(seen, [Cause::Queue, Cause::Timeout]);
        holder.abort();
    }

    #[tokio::test]
    async fn unreachable_socket_fails_closed() {
        let keyd = Keyd::new(KeydConfig::new(
            PathBuf::from("/nonexistent/doxland-keyd.sock"),
            Principal::Core,
        ));
        assert_eq!(keyd.state(), KeydState::Unreachable);
        assert_eq!(keyd.hello().await.err(), Some(KeydError::Unreachable));
        assert_eq!(
            keyd.new_dek(Domain::PASTE, "AbCdEfGh1234").await.err(),
            Some(KeydError::Unreachable)
        );
        assert_eq!(
            keyd.purpose_key(PurposeKeyId::CoreIds, 0).await.err(),
            Some(KeydError::Unreachable)
        );
        assert!(keyd.snapshot().wipes >= 1);
        let text = format!("{keyd:?}");
        assert!(text.contains("Unreachable"));
    }

    #[tokio::test]
    async fn a_socket_without_a_listener_is_refused_and_backs_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyd.sock");
        drop(tokio::net::UnixListener::bind(&path).unwrap());
        let (keyd, causes) = observed(path, 2);
        reachable_recently(&keyd);
        let started = Instant::now();
        assert_eq!(
            keyd.gen_usage(1, Domain::PASTE, 0).await,
            Err(KeydError::Unreachable)
        );
        assert_eq!(
            keyd.gen_usage(1, Domain::PASTE, 0).await,
            Err(KeydError::Unreachable)
        );
        assert_eq!(
            keyd.new_dek(Domain::PASTE, "AbCdEfGh1234").await.err(),
            Some(KeydError::Unreachable),
            "new keys only from a service seen unsealed"
        );
        assert!(started.elapsed() < REQUEST_TIMEOUT);
        assert_eq!(
            lock(&causes.0).as_slice(),
            &[
                (Op::GenUsage, Cause::Refused),
                (Op::GenUsage, Cause::Backoff)
            ]
        );
        assert_eq!(keyd.state(), KeydState::Unreachable);
        assert_eq!(keyd.snapshot().connect_failures, 1);
    }

    #[tokio::test]
    async fn a_socket_the_service_may_not_open_is_denied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let closed = dir.path().join("closed");
        std::fs::create_dir(&closed).unwrap();
        let path = closed.join("keyd.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (keyd, causes) = observed(path, 1);
        let refused = keyd.hello().await;
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
        drop(listener);
        assert_eq!(refused.err(), Some(KeydError::Unreachable));
        let seen: Vec<Cause> = lock(&causes.0).iter().map(|(_, cause)| *cause).collect();
        let privileged = seen.is_empty();
        assert!(privileged || seen == [Cause::Denied], "{seen:?}");
    }

    #[tokio::test]
    async fn a_service_that_hangs_up_mid_answer_is_a_reset_and_the_pool_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keyd.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let closer = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut prefix = [0u8; LENGTH_LEN];
                if stream.read_exact(&mut prefix).await.is_ok() {
                    let _ = stream.write_all(&[0, 0]).await;
                }
            }
        });
        let (keyd, causes) = observed(path, 1);
        reachable_recently(&keyd);
        let started = Instant::now();
        assert_eq!(
            keyd.gen_usage(1, Domain::PASTE, 0).await,
            Err(KeydError::Unreachable)
        );
        assert!(started.elapsed() < REQUEST_TIMEOUT);
        assert_eq!(lock(&causes.0).as_slice(), &[(Op::GenUsage, Cause::Reset)]);
        assert_eq!(keyd.snapshot().connect_failures, 0);
        assert!(
            keyd.serving(),
            "a reset within the grace period keeps serving"
        );
        assert!(lock(&keyd.inner.idle).is_empty());
        closer.abort();
    }

    #[tokio::test]
    async fn queue_and_backoff_never_mark_the_service_unreachable() {
        let dir = tempfile::tempdir().unwrap();
        let (keyd, causes) = observed(dir.path().join("keyd.sock"), 1);
        keyd.inner
            .state
            .store(KeydState::Unsealed.gauge(), Ordering::Release);
        reachable_recently(&keyd);
        keyd.refused_connect(Instant::now());
        assert_eq!(
            keyd.gen_usage(1, Domain::PASTE, 0).await,
            Err(KeydError::Unreachable)
        );
        assert_eq!(
            lock(&causes.0).as_slice(),
            &[(Op::GenUsage, Cause::Backoff)]
        );
        assert_eq!(keyd.state(), KeydState::Unsealed);
        let held = keyd.inner.permits.acquire().await.unwrap();
        let started = Instant::now();
        assert_eq!(
            keyd.gen_usage(1, Domain::PASTE, 0).await,
            Err(KeydError::Unreachable)
        );
        let waited = started.elapsed();
        assert!(waited >= QUEUE_WAIT && waited < QUEUE_WAIT + Duration::from_millis(500));
        assert_eq!(lock(&causes.0).last(), Some(&(Op::GenUsage, Cause::Queue)));
        assert_eq!(keyd.state(), KeydState::Unsealed);
        drop(held);
    }

    #[tokio::test]
    async fn a_local_refusal_asks_the_poller_for_a_probe_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (keyd, _) = observed(dir.path().join("keyd.sock"), 1);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), keyd.probe_wanted())
                .await
                .is_err()
        );
        keyd.inner
            .state
            .store(KeydState::Sealed.gauge(), Ordering::Release);
        assert_eq!(
            keyd.new_dek(Domain::PASTE, "AbCdEfGh1234")
                .await
                .map(|_| ()),
            Err(KeydError::Sealed)
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), keyd.probe_wanted())
                .await
                .is_ok()
        );
        keyd.inner
            .state
            .store(KeydState::Unreachable.gauge(), Ordering::Release);
        *lock(&keyd.inner.last_ok) = None;
        assert_eq!(
            keyd.epoch_key(PurposeKeyId::Ip, 1).await.map(|_| ()),
            Err(KeydError::Unreachable)
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), keyd.probe_wanted())
                .await
                .is_ok()
        );
        assert_eq!(POLL_INTERVAL, Duration::from_secs(10));
    }
}
