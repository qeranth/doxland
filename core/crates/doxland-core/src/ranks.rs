use std::collections::{HashMap, HashSet};
use std::time::Duration;

use doxland_store::{
    Expiry, RANK_LOOKUP_MAX, Rank, Store, StoreError, Tier, TierCaps, TierRule, UserId,
};
use moka::future::Cache;
use serde::Serialize;

use crate::ratelimit::Quota;
use crate::state::AppState;
use crate::styles::UserRefOut;

pub const CACHE_ENTRIES: u64 = 16_384;
pub const CACHE_TTL: Duration = Duration::from_secs(30);

const fn quota(q: u32, w: u32, b: u32) -> Quota {
    Quota { q, w, b }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ApiQuotas {
    pub paste_create: Quota,
    pub paste_read: Quota,
    pub list: Quota,
    pub search: Quota,
    pub paste_edit: Quota,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierLimits {
    pub caps: &'static TierCaps,
    pub paste_create: Quota,
    pub paste_create_nopow: Option<Quota>,
    pub paste_edit: Option<Quota>,
    pub api: Option<ApiQuotas>,
}

impl TierLimits {
    pub fn tier(&self) -> Tier {
        self.caps.tier
    }

    pub fn pow(&self) -> bool {
        self.paste_create_nopow.is_some()
    }
}

pub const LIMITS: [TierLimits; 4] = [
    TierLimits {
        caps: &doxland_store::TIERS[0],
        paste_create: quota(20, 3600, 5),
        paste_create_nopow: Some(quota(4, 3600, 2)),
        paste_edit: None,
        api: None,
    },
    TierLimits {
        caps: &doxland_store::TIERS[1],
        paste_create: quota(60, 3600, 10),
        paste_create_nopow: Some(quota(10, 3600, 3)),
        paste_edit: Some(quota(60, 3600, 10)),
        api: Some(ApiQuotas {
            paste_create: quota(120, 3600, 20),
            paste_read: quota(600, 60, 120),
            list: quota(120, 60, 40),
            search: quota(30, 60, 10),
            paste_edit: quota(60, 3600, 10),
        }),
    },
    TierLimits {
        caps: &doxland_store::TIERS[2],
        paste_create: quota(150, 3600, 25),
        paste_create_nopow: None,
        paste_edit: Some(quota(90, 3600, 15)),
        api: Some(ApiQuotas {
            paste_create: quota(300, 3600, 40),
            paste_read: quota(900, 60, 180),
            list: quota(180, 60, 60),
            search: quota(45, 60, 15),
            paste_edit: quota(90, 3600, 15),
        }),
    },
    TierLimits {
        caps: &doxland_store::TIERS[3],
        paste_create: quota(300, 3600, 50),
        paste_create_nopow: None,
        paste_edit: Some(quota(120, 3600, 20)),
        api: Some(ApiQuotas {
            paste_create: quota(600, 3600, 60),
            paste_read: quota(1200, 60, 240),
            list: quota(240, 60, 80),
            search: quota(60, 60, 20),
            paste_edit: quota(120, 3600, 20),
        }),
    },
];

pub fn limits(tier: Tier) -> &'static TierLimits {
    match tier {
        Tier::Guest => &LIMITS[0],
        Tier::User => &LIMITS[1],
        Tier::Rich => &LIMITS[2],
        Tier::Elite => &LIMITS[3],
    }
}

pub fn refused(rule: TierRule) {
    metrics::counter!("doxland_core_tier_refusals_total", "rule" => rule.as_str()).increment(1);
}

pub fn shown(rank: Rank) -> Option<&'static str> {
    rank.shown().map(Rank::as_str)
}

#[derive(Debug, Serialize)]
pub struct TierOut {
    tier: &'static str,
    content_bytes: usize,
    expiries: Vec<&'static str>,
    default_expiry: &'static str,
    pow: &'static str,
    paste_create: Quota,
    paste_create_nopow: Option<Quota>,
    paste_edit: Option<Quota>,
    revisions: i32,
    collections: i64,
    collection_items: i64,
    api: Option<ApiQuotas>,
    bio_chars: usize,
    pins: usize,
}

impl TierOut {
    pub fn new(limits: &TierLimits) -> TierOut {
        let caps = limits.caps;
        TierOut {
            tier: caps.tier.as_str(),
            content_bytes: caps.content_bytes,
            expiries: caps.expiries.iter().map(|expiry| expiry.as_str()).collect(),
            default_expiry: caps.default_expiry.as_str(),
            pow: if limits.pow() { "required" } else { "none" },
            paste_create: limits.paste_create,
            paste_create_nopow: limits.paste_create_nopow,
            paste_edit: limits.paste_edit,
            revisions: caps.revisions,
            collections: caps.collections,
            collection_items: caps.collection_items,
            api: limits.api,
            bio_chars: caps.bio_chars,
            pins: caps.pins,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TiersOut {
    tiers: Vec<TierOut>,
}

pub fn tiers() -> TiersOut {
    TiersOut {
        tiers: LIMITS.iter().map(TierOut::new).collect(),
    }
}

pub fn allowed_expiries(tier: Tier) -> Vec<&'static str> {
    tier.caps()
        .expiries
        .iter()
        .map(|expiry| expiry.as_str())
        .collect()
}

pub fn offered(tier: Tier, expiry: Expiry) -> bool {
    tier.caps().offers(expiry)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ranks {
    ranks: HashMap<UserId, Rank>,
    refs: HashMap<UserId, UserRefOut>,
}

impl Ranks {
    pub fn none() -> Ranks {
        Ranks::default()
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (UserId, Rank)>) -> Ranks {
        Ranks {
            ranks: pairs.into_iter().collect(),
            refs: HashMap::new(),
        }
    }

    #[must_use]
    pub fn with_refs(mut self, refs: HashMap<UserId, UserRefOut>) -> Ranks {
        self.refs = refs;
        self
    }

    pub fn of(&self, user: Option<UserId>) -> Option<&'static str> {
        user.and_then(|user| self.ranks.get(&user).copied())
            .and_then(shown)
    }

    pub fn rank(&self, user: UserId) -> Rank {
        self.ranks.get(&user).copied().unwrap_or(Rank::None)
    }

    pub fn user_ref(&self, user: Option<UserId>) -> Option<&UserRefOut> {
        user.and_then(|user| self.refs.get(&user))
    }
}

#[derive(Debug)]
pub struct RankCache {
    entries: Cache<UserId, Rank>,
    refs: Cache<UserId, UserRefOut>,
}

impl Default for RankCache {
    fn default() -> RankCache {
        RankCache {
            entries: Cache::builder()
                .max_capacity(CACHE_ENTRIES)
                .time_to_live(CACHE_TTL)
                .build(),
            refs: Cache::builder()
                .max_capacity(CACHE_ENTRIES)
                .time_to_live(CACHE_TTL)
                .build(),
        }
    }
}

impl RankCache {
    pub async fn lookup(&self, store: &Store, users: &[UserId]) -> Result<Ranks, StoreError> {
        let wanted: HashSet<UserId> = users.iter().copied().collect();
        let mut found = HashMap::with_capacity(wanted.len());
        let mut missing = Vec::new();
        for user in wanted {
            if let Some(rank) = self.entries.get(&user).await {
                found.insert(user, rank);
            } else {
                missing.push(user);
            }
        }
        record("hit", found.len());
        record("miss", missing.len());
        for chunk in missing.chunks(RANK_LOOKUP_MAX) {
            for (user, rank) in store.user_ranks(chunk).await? {
                self.entries.insert(user, rank).await;
                found.insert(user, rank);
            }
        }
        Ok(Ranks::from_pairs(found))
    }

    pub async fn refs(&self, st: &AppState, users: &[UserId]) -> HashMap<UserId, UserRefOut> {
        let wanted: HashSet<UserId> = users.iter().copied().collect();
        let mut found = HashMap::with_capacity(wanted.len());
        let mut missing = Vec::new();
        for user in wanted {
            if let Some(user_ref) = self.refs.get(&user).await {
                found.insert(user, user_ref);
            } else {
                missing.push(user);
            }
        }
        record_refs("hit", found.len());
        record_refs("miss", missing.len());
        if missing.is_empty() {
            return found;
        }
        let fetched = crate::styles::refs(st, &missing).await;
        for user in missing {
            if let Some(user_ref) = fetched.get(user) {
                self.refs.insert(user, user_ref.clone()).await;
                found.insert(user, user_ref.clone());
            }
        }
        found
    }

    pub async fn display(&self, store: &Store, users: &[UserId]) -> Ranks {
        match self.lookup(store, users).await {
            Ok(ranks) => ranks,
            Err(error) => {
                tracing::warn!(
                    code = "rank_lookup_failed",
                    error = %error,
                    "ranks are shown as none for this response"
                );
                Ranks::none()
            }
        }
    }

    pub async fn tier(&self, store: &Store, user: UserId) -> Tier {
        match self.lookup(store, &[user]).await {
            Ok(ranks) => ranks.rank(user).tier(),
            Err(error) => {
                tracing::warn!(
                    code = "rank_lookup_failed",
                    error = %error,
                    "the rate class falls back to the user tier"
                );
                Tier::User
            }
        }
    }

    pub async fn exact(&self, store: &Store, user: UserId) -> Result<Rank, StoreError> {
        let rank = store
            .user_ranks(&[user])
            .await?
            .get(&user)
            .copied()
            .unwrap_or(Rank::None);
        self.entries.insert(user, rank).await;
        Ok(rank)
    }

    pub async fn invalidate(&self, user: UserId) {
        self.entries.invalidate(&user).await;
    }

    pub async fn forget_refs(&self, users: &[UserId]) {
        for user in users {
            self.refs.invalidate(user).await;
        }
    }
}

fn record_refs(result: &'static str, count: usize) {
    if count > 0 {
        metrics::counter!("doxland_core_user_ref_cache_total", "result" => result)
            .increment(u64::try_from(count).unwrap_or(u64::MAX));
    }
}

fn record(result: &'static str, count: usize) {
    if count > 0 {
        metrics::counter!("doxland_core_rank_cache_total", "result" => result)
            .increment(u64::try_from(count).unwrap_or(u64::MAX));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn forgotten_refs_are_fetched_again_and_others_stay() {
        let cache = RankCache::default();
        let (kept, forgotten) = (
            UserId(uuid::Uuid::from_u128(1)),
            UserId(uuid::Uuid::from_u128(2)),
        );
        let user_ref = UserRefOut {
            username: "ayla".to_owned(),
            rank: None,
            role: "user",
            style: None,
            crew: None,
        };
        for user in [kept, forgotten] {
            cache.refs.insert(user, user_ref.clone()).await;
        }
        cache.forget_refs(&[forgotten]).await;
        assert!(cache.refs.get(&kept).await.is_some());
        assert!(cache.refs.get(&forgotten).await.is_none());
        cache.forget_refs(&[]).await;
        assert!(cache.refs.get(&kept).await.is_some());
    }

    #[test]
    fn the_table_follows_the_spec() {
        let guest = limits(Tier::Guest);
        assert_eq!(guest.caps.content_bytes, 524_288);
        assert_eq!(guest.paste_create, quota(20, 3600, 5));
        assert_eq!(guest.paste_create_nopow, Some(quota(4, 3600, 2)));
        assert!(guest.api.is_none() && guest.paste_edit.is_none());
        let user = limits(Tier::User);
        assert_eq!(user.caps.content_bytes, 1_048_576);
        assert_eq!(user.caps.default_expiry, Expiry::OneYear);
        assert!(!user.caps.offers(Expiry::Never));
        assert_eq!(user.paste_create_nopow, Some(quota(10, 3600, 3)));
        assert_eq!(
            (user.caps.collections, user.caps.collection_items),
            (20, 100)
        );
        let rich = limits(Tier::Rich);
        assert_eq!(rich.caps.content_bytes, 1_572_864);
        assert!(rich.caps.offers(Expiry::Never) && !rich.pow());
        assert_eq!(rich.caps.revisions, 50);
        let elite = limits(Tier::Elite);
        assert_eq!(elite.caps.content_bytes, doxland_store::CONTENT_MAX_BYTES);
        assert_eq!(elite.caps.revisions, doxland_store::REVISIONS_MAX);
        assert_eq!(elite.caps.collections, doxland_store::COLLECTIONS_MAX);
        assert_eq!(
            elite.caps.collection_items,
            doxland_store::COLLECTION_ITEMS_MAX
        );
        assert_eq!((elite.caps.bio_chars, elite.caps.pins), (500, 5));
        for (at, tier) in [Tier::Guest, Tier::User, Tier::Rich, Tier::Elite]
            .into_iter()
            .enumerate()
        {
            assert_eq!(LIMITS[at].tier(), tier);
            assert!(LIMITS[at].caps.offers(LIMITS[at].caps.default_expiry));
        }
    }

    #[test]
    fn every_tier_raises_or_keeps_every_limit() {
        for pair in LIMITS.windows(2) {
            let (lower, higher) = (&pair[0], &pair[1]);
            assert!(higher.caps.content_bytes > lower.caps.content_bytes);
            assert!(higher.caps.revisions >= lower.caps.revisions);
            assert!(higher.caps.collections >= lower.caps.collections);
            assert!(higher.caps.collection_items >= lower.caps.collection_items);
            assert!(higher.paste_create.q > lower.paste_create.q);
            assert!(higher.caps.expiries.len() >= lower.caps.expiries.len());
            if let (Some(low), Some(high)) = (lower.api, higher.api) {
                for (a, b) in [
                    (low.paste_create, high.paste_create),
                    (low.paste_read, high.paste_read),
                    (low.list, high.list),
                    (low.search, high.search),
                    (low.paste_edit, high.paste_edit),
                ] {
                    assert!(b.q > a.q && b.b > a.b);
                }
            }
        }
    }

    #[test]
    fn the_json_lists_four_tiers_in_order() {
        let value = serde_json::to_value(tiers()).unwrap();
        let tiers = value["tiers"].as_array().unwrap();
        let names: Vec<&str> = tiers.iter().map(|t| t["tier"].as_str().unwrap()).collect();
        assert_eq!(names, ["guest", "user", "rich", "elite"]);
        assert_eq!(
            tiers[0]["expiries"],
            serde_json::json!(["10m", "1h", "1d", "1w", "1M"])
        );
        assert_eq!(tiers[0]["default_expiry"], "1M");
        assert_eq!(tiers[0]["pow"], "required");
        assert_eq!(
            tiers[0]["paste_create"],
            serde_json::json!({"q": 20, "w": 3600, "b": 5})
        );
        assert!(tiers[0]["api"].is_null());
        assert_eq!(tiers[3]["pow"], "none");
        assert_eq!(tiers[3]["expiries"].as_array().unwrap().len(), 7);
        assert_eq!(tiers[3]["api"]["search"]["q"], 60);
        assert_eq!(tiers[3]["bio_chars"], 500);
        assert_eq!(tiers[3]["pins"], 5);
    }

    #[test]
    fn ranks_show_only_paid_ranks() {
        let user = UserId(uuid::Uuid::now_v7());
        let other = UserId(uuid::Uuid::now_v7());
        let ranks = Ranks::from_pairs([(user, Rank::Elite), (other, Rank::None)]);
        assert_eq!(ranks.of(Some(user)), Some("elite"));
        assert_eq!(ranks.of(Some(other)), None);
        assert_eq!(ranks.of(None), None);
        assert_eq!(ranks.rank(UserId(uuid::Uuid::nil())), Rank::None);
    }
}
