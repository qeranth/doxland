use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::Mutex;
use std::time::Instant;

use crate::valkey::Gcra;

pub const SHARDS: usize = 64;
pub const GCRA_SUBJECTS_MAX: usize = 131_072;
pub const NONCES_MAX: usize = 200_000;
pub const NONCE_TTL_MS: u64 = 300_000;
pub const REFUSE_NEW_MS: u64 = 1000;
const GCRA_PER_SHARD: usize = GCRA_SUBJECTS_MAX / SHARDS;
const NONCES_PER_SHARD: usize = NONCES_MAX.div_ceil(SHARDS);

#[derive(Debug, Default)]
struct GcraShard {
    tats: HashMap<String, u64>,
    refuse_new_until: u64,
}

#[derive(Debug)]
pub struct LocalGcra {
    shards: Vec<Mutex<GcraShard>>,
    hasher: RandomState,
    started: Instant,
    per_shard: usize,
}

impl Default for LocalGcra {
    fn default() -> LocalGcra {
        LocalGcra::with_capacity(GCRA_PER_SHARD)
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

impl LocalGcra {
    pub fn with_capacity(per_shard: usize) -> LocalGcra {
        LocalGcra {
            shards: (0..SHARDS)
                .map(|_| Mutex::new(GcraShard::default()))
                .collect(),
            hasher: RandomState::new(),
            started: Instant::now(),
            per_shard: per_shard.max(1),
        }
    }

    fn shard(&self, key: &str) -> &Mutex<GcraShard> {
        let index = usize::try_from(self.hasher.hash_one(key) % SHARDS as u64).unwrap_or(0);
        &self.shards[index]
    }

    pub fn check(&self, key: &str, interval_ms: u64, burst: u32) -> Gcra {
        self.check_at(key, interval_ms, burst, elapsed_ms(self.started))
    }

    fn check_at(&self, key: &str, interval_ms: u64, burst: u32, now: u64) -> Gcra {
        let refused = Gcra {
            allowed: false,
            value_ms: signed(REFUSE_NEW_MS),
            reset_ms: signed(REFUSE_NEW_MS),
        };
        let Ok(mut shard) = self.shard(key).lock() else {
            return refused;
        };
        let interval = interval_ms.max(1);
        let stored = shard.tats.get(key).copied();
        if stored.is_none() && shard.tats.len() >= self.per_shard {
            shard.tats.retain(|_, tat| *tat > now);
            if shard.tats.len() >= self.per_shard {
                shard.refuse_new_until = now.saturating_add(REFUSE_NEW_MS);
            }
        }
        if stored.is_none() && shard.refuse_new_until > now {
            return Gcra {
                allowed: false,
                value_ms: signed(shard.refuse_new_until - now),
                reset_ms: signed(shard.refuse_new_until - now),
            };
        }
        let tat = stored.map_or(now, |tat| tat.max(now));
        let new = tat.saturating_add(interval);
        let allow = new.saturating_sub(u64::from(burst).saturating_mul(interval));
        if now < allow {
            return Gcra {
                allowed: false,
                value_ms: signed(allow - now),
                reset_ms: signed(tat - now),
            };
        }
        shard.tats.insert(key.to_owned(), new);
        Gcra {
            allowed: true,
            value_ms: signed((now - allow) / interval),
            reset_ms: signed(new - now),
        }
    }

    pub fn subjects(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| shard.lock().map_or(0, |shard| shard.tats.len()))
            .sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonceOutcome {
    Fresh,
    Replay,
    Full,
}

#[derive(Debug)]
pub struct LocalNonces {
    shards: Vec<Mutex<HashMap<String, u64>>>,
    hasher: RandomState,
    started: Instant,
    per_shard: usize,
}

impl Default for LocalNonces {
    fn default() -> LocalNonces {
        LocalNonces::with_capacity(NONCES_PER_SHARD)
    }
}

impl LocalNonces {
    pub fn with_capacity(per_shard: usize) -> LocalNonces {
        LocalNonces {
            shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect(),
            hasher: RandomState::new(),
            started: Instant::now(),
            per_shard: per_shard.max(1),
        }
    }

    fn shard(&self, key: &str) -> &Mutex<HashMap<String, u64>> {
        let index = usize::try_from(self.hasher.hash_one(key) % SHARDS as u64).unwrap_or(0);
        &self.shards[index]
    }

    pub fn seen(&self, key: &str) -> bool {
        let now = elapsed_ms(self.started);
        self.shard(key).lock().map_or(true, |shard| {
            shard.get(key).is_some_and(|until| *until > now)
        })
    }

    pub fn insert(&self, key: &str) -> NonceOutcome {
        self.insert_at(key, elapsed_ms(self.started))
    }

    fn insert_at(&self, key: &str, now: u64) -> NonceOutcome {
        let Ok(mut shard) = self.shard(key).lock() else {
            return NonceOutcome::Full;
        };
        if shard.get(key).is_some_and(|until| *until > now) {
            return NonceOutcome::Replay;
        }
        if shard.len() >= self.per_shard {
            shard.retain(|_, until| *until > now);
            if shard.len() >= self.per_shard {
                return NonceOutcome::Full;
            }
        }
        shard.insert(key.to_owned(), now.saturating_add(NONCE_TTL_MS));
        NonceOutcome::Fresh
    }

    pub fn len(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| shard.lock().map_or(0, |shard| shard.len()))
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_gcra_matches_the_valkey_script() {
        let gcra = LocalGcra::default();
        let mut allowed = 0;
        for _ in 0..10 {
            if gcra.check_at("ip:a", 100, 5, 1_000).allowed {
                allowed += 1;
            }
        }
        assert_eq!(allowed, 5);
        let denied = gcra.check_at("ip:a", 100, 5, 1_000);
        assert!(!denied.allowed);
        assert_eq!(denied.value_ms, 100);
        assert!(gcra.check_at("ip:a", 100, 5, 1_100).allowed);
        assert!(!gcra.check_at("ip:a", 100, 5, 1_100).allowed);
        let first = gcra.check_at("ip:b", 100, 5, 1_000);
        assert!(first.allowed);
        assert_eq!(first.value_ms, 4);
        assert_eq!(first.reset_ms, 100);
    }

    #[test]
    fn a_full_shard_refuses_new_subjects_for_a_second_but_never_unlimits() {
        let gcra = LocalGcra::with_capacity(2);
        let keys: Vec<String> = (0..10_000).map(|i| format!("ip:{i}")).collect();
        let mut refused_new = None;
        for key in &keys {
            let outcome = gcra.check_at(key, 1_000_000, 1, 5_000);
            if !outcome.allowed {
                refused_new = Some(key.clone());
                assert_eq!(outcome.value_ms, i64::try_from(REFUSE_NEW_MS).unwrap());
                break;
            }
        }
        let refused = refused_new.unwrap();
        assert!(!gcra.check_at(&refused, 1_000_000, 1, 5_500).allowed);
        assert!(gcra.subjects() <= 2 * SHARDS);
        assert!(gcra.check_at(&refused, 1, 1, 1_005_000).allowed);
    }

    #[test]
    fn expired_subjects_are_swept_before_refusing() {
        let gcra = LocalGcra::with_capacity(1);
        let keys: Vec<String> = (0..2_000).map(|i| format!("u:{i}")).collect();
        for key in &keys {
            gcra.check_at(key, 10, 1, 100);
        }
        let later = keys
            .iter()
            .filter(|key| gcra.check_at(key, 10, 1, 10_000).allowed)
            .count();
        assert!(later >= SHARDS / 2, "{later}");
    }

    #[test]
    fn nonces_detect_replays_expire_and_fill_up() {
        let nonces = LocalNonces::with_capacity(1);
        assert_eq!(nonces.insert_at("web-1:a", 0), NonceOutcome::Fresh);
        assert_eq!(nonces.insert_at("web-1:a", 10), NonceOutcome::Replay);
        assert_eq!(
            nonces.insert_at("web-1:a", NONCE_TTL_MS),
            NonceOutcome::Fresh
        );
        let mut full = false;
        for i in 0..10_000 {
            if nonces.insert_at(&format!("web-1:n{i}"), NONCE_TTL_MS + 1) == NonceOutcome::Full {
                full = true;
                break;
            }
        }
        assert!(full);
        assert!(nonces.len() <= SHARDS);
        assert!(!nonces.is_empty());
    }

    #[test]
    fn seen_reports_live_entries_only() {
        let nonces = LocalNonces::default();
        assert!(!nonces.seen("web-1:x"));
        assert_eq!(nonces.insert("web-1:x"), NonceOutcome::Fresh);
        assert!(nonces.seen("web-1:x"));
        assert!(!nonces.seen("web-1:y"));
    }
}
