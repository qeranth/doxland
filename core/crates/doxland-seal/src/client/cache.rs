use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::dxw1::{WRAPPED_LEN, Wrapped};
use crate::keys::{DataKey, EpochKey, PurposeKey};
use crate::registry::{Domain, PurposeKeyId};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DekKey {
    domain: u8,
    reference: String,
    wrapped: [u8; WRAPPED_LEN],
}

impl DekKey {
    pub(crate) fn new(domain: Domain, reference: &str, wrapped: &Wrapped) -> DekKey {
        DekKey {
            domain: domain.id(),
            reference: reference.to_owned(),
            wrapped: *wrapped.as_bytes(),
        }
    }
}

#[derive(Debug)]
struct DekEntry {
    key: DataKey,
    inserted: Instant,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct DekCache {
    entries: HashMap<DekKey, DekEntry>,
    capacity: usize,
    ttl: Duration,
    tick: u64,
}

impl DekCache {
    pub(crate) fn new(capacity: usize, ttl: Duration) -> DekCache {
        DekCache {
            entries: HashMap::with_capacity(capacity.min(1_024)),
            capacity: capacity.max(1),
            ttl,
            tick: 0,
        }
    }

    pub(crate) fn get(&mut self, key: &DekKey, now: Instant) -> Option<DataKey> {
        self.tick += 1;
        let tick = self.tick;
        let ttl = self.ttl;
        let fresh = match self.entries.get_mut(key) {
            Some(entry) if now.saturating_duration_since(entry.inserted) < ttl => {
                entry.used = tick;
                return Some(entry.key.clone());
            }
            Some(_) => false,
            None => return None,
        };
        if !fresh {
            self.entries.remove(key);
        }
        None
    }

    pub(crate) fn insert(&mut self, key: DekKey, value: DataKey, now: Instant) {
        self.tick += 1;
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&key) {
            self.evict(now);
        }
        self.entries.insert(
            key,
            DekEntry {
                key: value,
                inserted: now,
                used: self.tick,
            },
        );
    }

    fn evict(&mut self, now: Instant) {
        let ttl = self.ttl;
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.inserted) < ttl);
        if self.entries.len() < self.capacity {
            return;
        }
        let mut ticks: Vec<u64> = self.entries.values().map(|entry| entry.used).collect();
        ticks.sort_unstable();
        let cut = ticks[(ticks.len() / 8).min(ticks.len() - 1)];
        self.entries.retain(|_, entry| entry.used > cut);
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Debug)]
pub(crate) struct PurposeCache {
    persistent: HashMap<(PurposeKeyId, u32), PurposeKey>,
    current: HashMap<PurposeKeyId, (u32, Instant)>,
    epochs: HashMap<(PurposeKeyId, u32), (EpochKey, u64)>,
    current_ttl: Duration,
}

impl PurposeCache {
    pub(crate) fn new(current_ttl: Duration) -> PurposeCache {
        PurposeCache {
            persistent: HashMap::new(),
            current: HashMap::new(),
            epochs: HashMap::new(),
            current_ttl,
        }
    }

    pub(crate) fn current_version(&self, key: PurposeKeyId, now: Instant) -> Option<u32> {
        self.current
            .get(&key)
            .filter(|(_, at)| now.saturating_duration_since(*at) < self.current_ttl)
            .map(|(version, _)| *version)
    }

    pub(crate) fn persistent(&self, key: PurposeKeyId, version: u32) -> Option<PurposeKey> {
        self.persistent.get(&(key, version)).cloned()
    }

    pub(crate) fn store_persistent(
        &mut self,
        key: PurposeKeyId,
        version: u32,
        value: PurposeKey,
        current: bool,
        now: Instant,
    ) {
        if current {
            self.current.insert(key, (version, now));
        }
        self.persistent.insert((key, version), value);
    }

    pub(crate) fn epoch(
        &mut self,
        key: PurposeKeyId,
        number: u32,
        unix_now: u64,
    ) -> Option<EpochKey> {
        self.epochs
            .retain(|_, (_, not_after)| *not_after > unix_now);
        self.epochs
            .get(&(key, number))
            .map(|(value, _)| value.clone())
    }

    pub(crate) fn store_epoch(
        &mut self,
        key: PurposeKeyId,
        number: u32,
        value: EpochKey,
        not_after: u64,
    ) {
        self.epochs.insert((key, number), (value, not_after));
    }

    pub(crate) fn clear(&mut self) {
        self.persistent.clear();
        self.current.clear();
        self.epochs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxw1::{WrapKey, wrap};
    use crate::keys::Kek;
    use crate::reference::Ref;

    fn wrapped(n: u8) -> Wrapped {
        let key = WrapKey::derive(&Kek::from_bytes([1; 32]).unwrap()).unwrap();
        wrap(
            &key,
            1,
            Domain::PASTE,
            Ref::new("x").unwrap(),
            &DataKey::from_bytes([n.max(1); 32]).unwrap(),
            [n.max(1); 24],
        )
        .unwrap()
    }

    #[test]
    fn entries_expire_and_evict() {
        let start = Instant::now();
        let mut cache = DekCache::new(8, Duration::from_mins(5));
        for n in 1..=8u8 {
            cache.insert(
                DekKey::new(Domain::PASTE, &format!("r{n}"), &wrapped(n)),
                DataKey::from_bytes([n; 32]).unwrap(),
                start,
            );
        }
        let first = DekKey::new(Domain::PASTE, "r1", &wrapped(1));
        assert!(cache.get(&first, start).is_some());
        cache.insert(
            DekKey::new(Domain::PASTE, "r9", &wrapped(9)),
            DataKey::from_bytes([9; 32]).unwrap(),
            start,
        );
        assert!(cache.len() <= 8);
        assert!(cache.get(&first, start).is_some());
        assert!(
            cache
                .get(&first, start + Duration::from_secs(301))
                .is_none()
        );
        assert!(cache.get(&first, start).is_none());
        let other_wrap = DekKey::new(Domain::PASTE, "r2", &wrapped(3));
        assert!(cache.get(&other_wrap, start).is_none());
        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn purpose_and_epoch_keys() {
        let now = Instant::now();
        let mut cache = PurposeCache::new(Duration::from_mins(5));
        cache.store_persistent(
            PurposeKeyId::CoreIds,
            1,
            PurposeKey::from_bytes([1; 32]).unwrap(),
            true,
            now,
        );
        assert_eq!(cache.current_version(PurposeKeyId::CoreIds, now), Some(1));
        assert_eq!(
            cache.current_version(PurposeKeyId::CoreIds, now + Duration::from_secs(301)),
            None
        );
        assert!(cache.persistent(PurposeKeyId::CoreIds, 1).is_some());
        cache.store_epoch(
            PurposeKeyId::Ip,
            20_000,
            EpochKey::from_bytes([2; 32]).unwrap(),
            100,
        );
        assert!(cache.epoch(PurposeKeyId::Ip, 20_000, 99).is_some());
        assert!(cache.epoch(PurposeKeyId::Ip, 20_000, 100).is_none());
        cache.clear();
        assert!(cache.persistent(PurposeKeyId::CoreIds, 1).is_none());
    }
}
