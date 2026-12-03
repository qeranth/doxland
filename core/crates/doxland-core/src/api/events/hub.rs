use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use doxland_store::{IpHash, PasteId, UserId};
use serde_json::Value;
use tokio::sync::broadcast;
use uuid::Uuid;

use super::topic::Topic;
use crate::crypto::{b64url, b64url_decode_exact, random_bytes};
use crate::error::ApiError;

pub const BUFFER_MAX: usize = 20_000;
pub const BUFFER_AGE: Duration = Duration::from_mins(15);
pub const ACCOUNT_BUFFER_MAX: usize = 512;
pub const PASTE_BUFFER_MAX: usize = 64;
pub const BROADCAST_CAPACITY: usize = 1024;
pub const STREAMS_MAX_DEFAULT: usize = 4096;
pub const STREAMS_PER_TOKEN: usize = 2;
pub const STREAMS_PER_ACCOUNT: usize = 8;
pub const STREAMS_PER_ADDRESS: usize = 4;
pub const REFUSED_RETRY_SECS: u64 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audience {
    Account(UserId),
    Device(Uuid),
    Paste(PasteId),
    Live,
    Staff,
    Group { gid: Uuid, members: Arc<[UserId]> },
    Session([u8; 32]),
    Everyone,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub seq: u64,
    pub at: Instant,
    pub name: &'static str,
    pub data: Value,
    pub audience: Audience,
    pub coalesce: Option<String>,
}

impl Event {
    pub fn topic(&self) -> Option<Topic> {
        match &self.audience {
            Audience::Account(_) => Some(Topic::Me),
            Audience::Device(device) => Some(Topic::Device(*device)),
            Audience::Paste(id) => Some(Topic::Paste(id.clone())),
            Audience::Live => Some(Topic::Live),
            Audience::Staff => Some(Topic::Staff),
            Audience::Group { .. } | Audience::Session(_) | Audience::Everyone => None,
        }
    }

    fn scope_key(&self) -> Option<String> {
        match &self.audience {
            Audience::Account(user) => Some(format!("a:{}", user.0)),
            Audience::Device(device) => Some(format!("d:{device}")),
            Audience::Paste(id) => Some(format!("p:{}", id.as_str())),
            Audience::Live => Some("live".to_owned()),
            Audience::Staff => Some("staff".to_owned()),
            Audience::Group { gid, .. } => Some(format!("g:{gid}")),
            Audience::Session(_) | Audience::Everyone => None,
        }
    }

    fn scope_cap(&self) -> usize {
        match &self.audience {
            Audience::Paste(_) => PASTE_BUFFER_MAX,
            _ => ACCOUNT_BUFFER_MAX,
        }
    }
}

#[derive(Debug, Default)]
struct Counts {
    tokens: HashMap<[u8; 16], usize>,
    accounts: HashMap<UserId, usize>,
    addresses: HashMap<IpHash, usize>,
    total: usize,
}

#[derive(Debug)]
struct Buffer {
    events: VecDeque<Arc<Event>>,
    per_scope: HashMap<String, usize>,
    floor: u64,
}

#[derive(Debug)]
pub struct Hub {
    epoch: [u8; 4],
    next: AtomicU64,
    buffer: Mutex<Buffer>,
    sender: broadcast::Sender<Arc<Event>>,
    counts: Mutex<Counts>,
    max: AtomicUsize,
}

#[derive(Debug)]
pub struct Admission {
    hub: Arc<Hub>,
    token: Option<[u8; 16]>,
    account: Option<UserId>,
    address: Option<IpHash>,
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut counts = self
            .hub
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        counts.total = counts.total.saturating_sub(1);
        if let Some(token) = self.token {
            decrement(&mut counts.tokens, &token);
        }
        if let Some(account) = self.account {
            decrement(&mut counts.accounts, &account);
        }
        if let Some(address) = self.address {
            decrement(&mut counts.addresses, &address);
        }
        metrics::gauge!("doxland_core_event_streams", "state" => "open")
            .set(u32::try_from(counts.total).map_or(f64::MAX, f64::from));
    }
}

fn decrement<K: std::hash::Hash + Eq>(map: &mut HashMap<K, usize>, key: &K) {
    if let Some(count) = map.get_mut(key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            map.remove(key);
        }
    }
}

impl Default for Hub {
    fn default() -> Hub {
        Hub::new(STREAMS_MAX_DEFAULT)
    }
}

impl Hub {
    pub fn new(max: usize) -> Hub {
        let (sender, _) = broadcast::channel(BROADCAST_CAPACITY);
        Hub {
            epoch: random_bytes(),
            next: AtomicU64::new(1),
            buffer: Mutex::new(Buffer {
                events: VecDeque::new(),
                per_scope: HashMap::new(),
                floor: 0,
            }),
            sender,
            counts: Mutex::new(Counts::default()),
            max: AtomicUsize::new(max.max(1)),
        }
    }

    pub fn set_max(&self, max: usize) {
        self.max.store(max.max(1), Ordering::Relaxed);
    }

    pub fn max(&self) -> usize {
        self.max.load(Ordering::Relaxed)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Event>> {
        self.sender.subscribe()
    }

    pub fn publish(
        &self,
        name: &'static str,
        data: Value,
        audience: Audience,
        coalesce: Option<String>,
    ) {
        let event = Arc::new(Event {
            seq: self.next.fetch_add(1, Ordering::Relaxed),
            at: Instant::now(),
            name,
            data,
            audience,
            coalesce,
        });
        if event.scope_key().is_some() {
            self.remember(&event);
        }
        metrics::counter!("doxland_core_events_published_total", "type" => name).increment(1);
        if self.sender.send(event).is_err() {
            metrics::counter!("doxland_core_events_dropped_total", "reason" => "no_streams")
                .increment(1);
        }
    }

    fn remember(&self, event: &Arc<Event>) {
        let mut buffer = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        let now = event.at;
        while let Some(front) = buffer.events.front() {
            if buffer.events.len() < BUFFER_MAX && now.duration_since(front.at) < BUFFER_AGE {
                break;
            }
            let Some(oldest) = buffer.events.pop_front() else {
                break;
            };
            buffer.floor = oldest.seq;
            if let Some(key) = oldest.scope_key() {
                decrement(&mut buffer.per_scope, &key);
            }
        }
        if let Some(key) = event.scope_key() {
            let held = buffer.per_scope.get(&key).copied().unwrap_or(0);
            if held >= event.scope_cap() {
                let position = buffer
                    .events
                    .iter()
                    .position(|old| old.scope_key().as_deref() == Some(key.as_str()));
                if let Some(position) = position
                    && let Some(old) = buffer.events.remove(position)
                {
                    buffer.floor = buffer.floor.max(old.seq);
                    decrement(&mut buffer.per_scope, &key);
                }
            }
            *buffer.per_scope.entry(key).or_insert(0) += 1;
        }
        buffer.events.push_back(Arc::clone(event));
    }

    pub fn since(&self, seq: u64) -> Option<Vec<Arc<Event>>> {
        let buffer = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        if seq < buffer.floor || seq >= self.next.load(Ordering::Relaxed) {
            return None;
        }
        Some(
            buffer
                .events
                .iter()
                .filter(|event| event.seq > seq)
                .cloned()
                .collect(),
        )
    }

    pub fn id_of(&self, seq: u64) -> String {
        let mut raw = [0u8; 12];
        raw[..4].copy_from_slice(&self.epoch);
        raw[4..].copy_from_slice(&seq.to_be_bytes());
        b64url(&raw)
    }

    pub fn parse_id(&self, text: &str) -> Option<u64> {
        let raw: [u8; 12] = b64url_decode_exact(text.trim())?;
        if raw[..4] != self.epoch {
            return None;
        }
        let mut seq = [0u8; 8];
        seq.copy_from_slice(&raw[4..]);
        Some(u64::from_be_bytes(seq))
    }

    pub fn admit(
        self: &Arc<Self>,
        token: Option<[u8; 16]>,
        account: Option<UserId>,
        address: Option<IpHash>,
    ) -> Result<Admission, ApiError> {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let refused = counts.total >= self.max()
            || token
                .is_some_and(|t| counts.tokens.get(&t).copied().unwrap_or(0) >= STREAMS_PER_TOKEN)
            || account.is_some_and(|a| {
                counts.accounts.get(&a).copied().unwrap_or(0) >= STREAMS_PER_ACCOUNT
            })
            || address.is_some_and(|a| {
                counts.addresses.get(&a).copied().unwrap_or(0) >= STREAMS_PER_ADDRESS
            });
        if refused {
            metrics::counter!("doxland_core_event_streams_refused_total").increment(1);
            return Err(ApiError::too_many_streams(REFUSED_RETRY_SECS));
        }
        counts.total += 1;
        if let Some(t) = token {
            *counts.tokens.entry(t).or_insert(0) += 1;
        }
        if let Some(a) = account {
            *counts.accounts.entry(a).or_insert(0) += 1;
        }
        if let Some(a) = address {
            *counts.addresses.entry(a).or_insert(0) += 1;
        }
        metrics::gauge!("doxland_core_event_streams", "state" => "open")
            .set(u32::try_from(counts.total).map_or(f64::MAX, f64::from));
        Ok(Admission {
            hub: Arc::clone(self),
            token,
            account,
            address,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn paste(n: u8) -> PasteId {
        PasteId::parse(&format!("Ab3dE5gH9jK{n}")).unwrap()
    }

    #[test]
    fn ids_round_trip_only_within_the_epoch() {
        let hub = Hub::default();
        let id = hub.id_of(42);
        assert_eq!(hub.parse_id(&id), Some(42));
        assert_eq!(Hub::default().parse_id(&id), None);
        for bad in ["", "AAAA", "not an id", &"A".repeat(200)] {
            assert_eq!(hub.parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn resumption_replays_newer_events_and_reports_gaps() {
        let hub = Hub::default();
        hub.publish("paste.comment", json!({}), Audience::Paste(paste(1)), None);
        hub.publish("paste.comment", json!({}), Audience::Paste(paste(1)), None);
        hub.publish("live.item", json!({}), Audience::Live, None);
        let replay = hub.since(1).unwrap();
        assert_eq!(replay.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(hub.since(0).unwrap().len(), 3);
        assert!(hub.since(99).is_none());
        for _ in 0..PASTE_BUFFER_MAX + 5 {
            hub.publish("paste.comment", json!({}), Audience::Paste(paste(2)), None);
        }
        assert!(hub.since(3).is_none());
        let held = hub
            .since(8)
            .unwrap()
            .iter()
            .filter(|e| e.audience == Audience::Paste(paste(2)))
            .count();
        assert_eq!(held, PASTE_BUFFER_MAX);
        assert!(hub.since(7).is_none());
    }

    #[test]
    fn admission_limits_streams_per_token_account_address_and_process() {
        let hub = Arc::new(Hub::new(3));
        let token = [1u8; 16];
        let first = hub.admit(Some(token), None, None).unwrap();
        let second = hub.admit(Some(token), None, None).unwrap();
        assert_eq!(
            hub.admit(Some(token), None, None).unwrap_err().code(),
            "too_many_streams"
        );
        let other = hub.admit(Some([2u8; 16]), None, None).unwrap();
        assert!(hub.admit(Some([3u8; 16]), None, None).is_err());
        drop(first);
        let third = hub.admit(Some(token), None, None).unwrap();
        drop((second, other, third));
        let hub = Arc::new(Hub::default());
        let address = IpHash([7; 16]);
        let held: Vec<_> = (0..STREAMS_PER_ADDRESS)
            .map(|n| {
                hub.admit(Some([u8::try_from(n).unwrap(); 16]), None, Some(address))
                    .unwrap()
            })
            .collect();
        assert!(hub.admit(Some([99; 16]), None, Some(address)).is_err());
        drop(held);
        assert!(hub.admit(Some([99; 16]), None, Some(address)).is_ok());
    }
}
