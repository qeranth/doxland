use doxland_store::{IpHash, PasteId, Tier, UserId};
use http::{HeaderMap, HeaderName, HeaderValue};
use uuid::Uuid;

use crate::error::ApiError;
use crate::fallback::LocalGcra;
use crate::ranks::{self, ApiQuotas};
use crate::scope;
use crate::valkey::{Gcra, Valkey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    PasteCreate,
    PasteCreateNopow,
    PasteRead,
    PasteDelete,
    CommentCreate,
    ReportCreate,
    ReportCreateNopow,
    Search,
    List,
    PowChallenge,
    ApiKeyCreate,
    Mod,
    PasteEdit,
    PasteConsume,
    Diff,
    CollectionWrite,
    Bookmark,
    AppealCreate,
    AccountErase,
    ProfileWrite,
    React,
    Follow,
    Block,
    NotifyRead,
    ContestWrite,
    PageView,
    StaffPageView,
    PhotoStart,
    Upload,
    DmBundle,
    DmSend,
    DmConversation,
    DmFetch,
    CrewWrite,
    StyleWrite,
    PagePrefetch,
    StaffPagePrefetch,
    FriendWrite,
    GroupWrite,
    GroupFetch,
    GroupBundle,
    ApiList,
    EventsToken,
    EventsStream,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Ip(IpHash),
    User(UserId),
    Key(Uuid),
    Paste(PasteId),
    PasteIp(PasteId, IpHash),
    Conversation(Uuid),
}

impl Subject {
    pub fn key_part(&self) -> String {
        match self {
            Subject::Ip(ip) => format!("ip:{}", ip.to_hex()),
            Subject::User(user) => format!("u:{}", user.0),
            Subject::Key(key) => format!("k:{key}"),
            Subject::Paste(id) => format!("p:{id}"),
            Subject::PasteIp(id, ip) => format!("pi:{id}:{}", ip.to_hex()),
            Subject::Conversation(id) => format!("c:{id}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Quota {
    pub q: u32,
    pub w: u32,
    pub b: u32,
}

const fn quota(q: u32, w: u32, b: u32) -> Quota {
    Quota { q, w, b }
}

const REACT: Quota = quota(120, 3600, 30);
const GRAPH: Quota = quota(60, 3600, 10);
const NOTIFY_READ: Quota = quota(600, 3600, 120);
const CONTEST_WRITE: Quota = quota(30, 3600, 10);
const PAGE_VIEW_ANONYMOUS: Quota = quota(120, 60, 60);
const PAGE_VIEW_ACCOUNT: Quota = quota(240, 60, 120);
const PAGE_VIEW_STAFF: Quota = quota(600, 60, 300);
const PHOTO_START: Quota = quota(120, 3600, 30);
const UPLOAD: Quota = quota(2400, 3600, 200);
const DM_BUNDLE: Quota = quota(30, 3600, 10);
const DM_SEND: Quota = quota(300, 3600, 30);
const DM_CONVERSATION: Quota = quota(30, 60, 30);
const DM_FETCH: Quota = quota(1200, 3600, 120);
const CREW_WRITE: Quota = quota(60, 3600, 10);
const STYLE_WRITE: Quota = quota(30, 3600, 5);
const PAGE_PREFETCH_ANONYMOUS: Quota = quota(60, 60, 30);
const PAGE_PREFETCH_ACCOUNT: Quota = quota(120, 60, 60);
const PAGE_PREFETCH_STAFF: Quota = quota(300, 60, 150);
const FRIEND_WRITE: Quota = quota(60, 3600, 20);
const GROUP_WRITE: Quota = quota(120, 3600, 30);
const GROUP_FETCH: Quota = quota(2400, 3600, 240);
const GROUP_BUNDLE: Quota = quota(600, 3600, 100);
const EVENTS_TOKEN: Quota = quota(30, 60, 10);
const EVENTS_STREAM: Quota = quota(30, 60, 10);

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::PasteCreate => "paste_create",
            Class::PasteCreateNopow => "paste_create_nopow",
            Class::PasteRead => "paste_read",
            Class::PasteDelete => "paste_delete",
            Class::CommentCreate => "comment_create",
            Class::ReportCreate => "report_create",
            Class::ReportCreateNopow => "report_create_nopow",
            Class::Search => "search",
            Class::List => "list",
            Class::PowChallenge => "pow_challenge",
            Class::ApiKeyCreate => "api_key_create",
            Class::Mod => "mod",
            Class::PasteEdit => "paste_edit",
            Class::PasteConsume => "paste_consume",
            Class::Diff => "diff",
            Class::CollectionWrite => "collection_write",
            Class::Bookmark => "bookmark",
            Class::AppealCreate => "appeal_create",
            Class::AccountErase => "account_erase",
            Class::ProfileWrite => "profile_write",
            Class::React => "react",
            Class::Follow => "follow",
            Class::Block => "block",
            Class::NotifyRead => "notify_read",
            Class::ContestWrite => "contest_write",
            Class::PageView | Class::StaffPageView => "page_view",
            Class::PhotoStart => "photo_start",
            Class::Upload => "upload",
            Class::DmBundle => "dm_bundle",
            Class::DmSend => "dm_send",
            Class::DmConversation => "dm_conversation",
            Class::DmFetch => "dm_fetch",
            Class::CrewWrite => "crew_write",
            Class::StyleWrite => "style_write",
            Class::PagePrefetch | Class::StaffPagePrefetch => "page_prefetch",
            Class::FriendWrite => "friend_write",
            Class::GroupWrite => "group_write",
            Class::GroupFetch => "group_fetch",
            Class::GroupBundle => "group_bundle",
            Class::ApiList => "api_list",
            Class::EventsToken => "events_token",
            Class::EventsStream => "events_stream",
        }
    }

    fn keyed(self, api: &ApiQuotas) -> Option<Quota> {
        match self {
            Class::PasteCreate => Some(api.paste_create),
            Class::PasteRead => Some(api.paste_read),
            Class::List => Some(api.list),
            Class::Search => Some(api.search),
            Class::PasteEdit => Some(api.paste_edit),
            _ => None,
        }
    }

    fn tiered(self, subject: &Subject, tier: Tier) -> Option<Quota> {
        let account_tier = if tier == Tier::Guest {
            Tier::User
        } else {
            tier
        };
        let limits = ranks::limits(account_tier);
        match (self, subject) {
            (_, Subject::Key(_)) => limits.api.as_ref().and_then(|api| self.keyed(api)),
            (Class::PasteCreate, Subject::User(_)) => Some(limits.paste_create),
            (Class::PasteCreateNopow, Subject::User(_)) => {
                Some(limits.paste_create_nopow.unwrap_or(limits.paste_create))
            }
            (Class::PasteEdit, Subject::User(_)) => limits.paste_edit,
            (Class::PasteCreate, Subject::Ip(_)) => Some(ranks::limits(Tier::Guest).paste_create),
            (Class::PasteCreateNopow, Subject::Ip(_)) => {
                ranks::limits(Tier::Guest).paste_create_nopow
            }
            _ => None,
        }
    }

    pub fn varies(self, subject: &Subject) -> bool {
        match subject {
            Subject::Key(_) => matches!(
                self,
                Class::PasteCreate
                    | Class::PasteRead
                    | Class::List
                    | Class::Search
                    | Class::PasteEdit
            ),
            Subject::User(_) => matches!(
                self,
                Class::PasteCreate | Class::PasteCreateNopow | Class::PasteEdit
            ),
            Subject::Ip(_)
            | Subject::Paste(_)
            | Subject::PasteIp(..)
            | Subject::Conversation(_) => false,
        }
    }

    pub fn quota(self, subject: &Subject, tier: Tier) -> Quota {
        if let Some(tiered) = self.tiered(subject, tier) {
            return tiered;
        }
        let account = matches!(subject, Subject::User(_) | Subject::Key(_));
        match self {
            Class::PasteCreate | Class::PasteConsume => quota(20, 3600, 5),
            Class::PasteCreateNopow => quota(4, 3600, 2),
            Class::PasteRead if account => quota(1200, 60, 240),
            Class::PasteRead => quota(600, 60, 120),
            Class::PasteDelete | Class::AccountErase | Class::ProfileWrite => quota(30, 3600, 10),
            Class::CommentCreate => quota(30, 3600, 5),
            Class::ReportCreate if account => quota(30, 3600, 10),
            Class::ReportCreate => quota(10, 3600, 3),
            Class::ReportCreateNopow => quota(3, 3600, 2),
            Class::Search | Class::Diff if account => quota(60, 60, 20),
            Class::Search | Class::Diff => quota(30, 60, 10),
            Class::List if account => quota(240, 60, 80),
            Class::List => quota(120, 60, 40),
            Class::PowChallenge => quota(60, 600, 20),
            Class::ApiKeyCreate => quota(10, 86400, 5),
            Class::Mod => quota(1200, 3600, 200),
            Class::PasteEdit => quota(60, 3600, 10),
            Class::CollectionWrite => quota(120, 3600, 30),
            Class::Bookmark => quota(300, 3600, 60),
            Class::AppealCreate => quota(5, 86400, 2),
            Class::React => REACT,
            Class::Follow | Class::Block => GRAPH,
            Class::NotifyRead => NOTIFY_READ,
            Class::ContestWrite => CONTEST_WRITE,
            Class::PageView | Class::ApiList if account => PAGE_VIEW_ACCOUNT,
            Class::PageView | Class::ApiList => PAGE_VIEW_ANONYMOUS,
            Class::StaffPageView => PAGE_VIEW_STAFF,
            Class::PhotoStart => PHOTO_START,
            Class::Upload => UPLOAD,
            Class::DmBundle => DM_BUNDLE,
            Class::DmSend => DM_SEND,
            Class::DmConversation => DM_CONVERSATION,
            Class::DmFetch => DM_FETCH,
            Class::CrewWrite => CREW_WRITE,
            Class::StyleWrite => STYLE_WRITE,
            Class::PagePrefetch if account => PAGE_PREFETCH_ACCOUNT,
            Class::PagePrefetch => PAGE_PREFETCH_ANONYMOUS,
            Class::StaffPagePrefetch => PAGE_PREFETCH_STAFF,
            Class::FriendWrite => FRIEND_WRITE,
            Class::GroupWrite => GROUP_WRITE,
            Class::GroupFetch => GROUP_FETCH,
            Class::GroupBundle => GROUP_BUNDLE,
            Class::EventsToken => EVENTS_TOKEN,
            Class::EventsStream => EVENTS_STREAM,
        }
    }
}

impl Quota {
    pub fn interval_ms(self) -> u64 {
        (u64::from(self.w) * 1000).div_ceil(u64::from(self.q))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateState {
    pub class: &'static str,
    pub quota: Quota,
    pub remaining: u64,
    pub reset_secs: u64,
}

impl RateState {
    pub fn apply(&self, headers: &mut HeaderMap) {
        let policy = format!("\"{}\";q={};w={}", self.class, self.quota.q, self.quota.w);
        let state = format!(
            "\"{}\";r={};t={}",
            self.class, self.remaining, self.reset_secs
        );
        if let (Ok(policy), Ok(state)) = (
            HeaderValue::from_str(&policy),
            HeaderValue::from_str(&state),
        ) {
            headers.insert(HeaderName::from_static("ratelimit-policy"), policy);
            headers.insert(HeaderName::from_static("ratelimit"), state);
        }
    }
}

fn ceil_secs(ms: i64) -> u64 {
    u64::try_from(ms.max(0)).unwrap_or(0).div_ceil(1000)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Valkey,
    Local,
}

pub async fn decide(
    valkey: &Valkey,
    local: &LocalGcra,
    key: &str,
    quota: Quota,
    read_only: bool,
    cost: u32,
) -> Option<(Gcra, Source)> {
    match valkey.gcra(key, quota.interval_ms(), quota.b, cost).await {
        Ok(outcome) => Some((outcome, Source::Valkey)),
        Err(_) if read_only && cost == 1 => Some((
            local.check(key, quota.interval_ms(), quota.b),
            Source::Local,
        )),
        Err(_) => None,
    }
}

fn outcome_state(class: Class, quota: Quota, outcome: Gcra) -> RateState {
    RateState {
        class: class.name(),
        quota,
        remaining: if outcome.allowed {
            u64::try_from(outcome.value_ms.max(0)).unwrap_or(0)
        } else {
            0
        },
        reset_secs: ceil_secs(outcome.reset_ms),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limiter<'a> {
    pub valkey: &'a Valkey,
    pub local: &'a LocalGcra,
    pub actor: &'static str,
    pub tier: Tier,
}

pub async fn check(
    limiter: Limiter<'_>,
    class: Class,
    subject: &Subject,
) -> Result<RateState, (ApiError, RateState)> {
    check_cost(limiter, class, subject, 1).await
}

pub async fn check_cost(
    limiter: Limiter<'_>,
    class: Class,
    subject: &Subject,
    cost: u32,
) -> Result<RateState, (ApiError, RateState)> {
    let key = limiter
        .valkey
        .key(&format!("rl:{}:{}", class.name(), subject.key_part()));
    decide_state(limiter, class, subject, cost, &key).await
}

pub const API_NAMESPACE: &str = "v1";

pub fn api_key_part(class: Class, subject: &Subject) -> String {
    format!("rl:{API_NAMESPACE}:{}:{}", class.name(), subject.key_part())
}

pub async fn check_api(
    limiter: Limiter<'_>,
    class: Class,
    subject: &Subject,
) -> Result<RateState, (ApiError, RateState)> {
    let key = limiter.valkey.key(&api_key_part(class, subject));
    decide_state(limiter, class, subject, 1, &key).await
}

async fn decide_state(
    limiter: Limiter<'_>,
    class: Class,
    subject: &Subject,
    cost: u32,
    key: &str,
) -> Result<RateState, (ApiError, RateState)> {
    let Limiter {
        valkey,
        local,
        actor,
        tier,
    } = limiter;
    let quota = class.quota(subject, tier);
    let Some((outcome, source)) =
        decide(valkey, local, key, quota, scope::read_only(), cost.max(1)).await
    else {
        metrics::counter!("doxland_core_rate_limit_unavailable_total", "class" => class.name())
            .increment(1);
        return Err((
            ApiError::service_unavailable(),
            RateState {
                class: class.name(),
                quota,
                remaining: 0,
                reset_secs: 0,
            },
        ));
    };
    if source == Source::Local {
        metrics::counter!("doxland_core_rate_limit_fallback_total", "class" => class.name())
            .increment(1);
    }
    let state = outcome_state(class, quota, outcome);
    if outcome.allowed {
        Ok(state)
    } else {
        metrics::counter!("doxland_core_rate_limited_total", "class" => class.name(), "actor" => actor)
            .increment(1);
        Err((ApiError::rate_limited(ceil_secs(outcome.value_ms)), state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASSES: [Class; 44] = [
        Class::PasteCreate,
        Class::PasteCreateNopow,
        Class::PasteRead,
        Class::PasteDelete,
        Class::CommentCreate,
        Class::ReportCreate,
        Class::ReportCreateNopow,
        Class::Search,
        Class::List,
        Class::PowChallenge,
        Class::ApiKeyCreate,
        Class::Mod,
        Class::PasteEdit,
        Class::PasteConsume,
        Class::Diff,
        Class::CollectionWrite,
        Class::Bookmark,
        Class::AppealCreate,
        Class::AccountErase,
        Class::ProfileWrite,
        Class::React,
        Class::Follow,
        Class::Block,
        Class::NotifyRead,
        Class::ContestWrite,
        Class::PageView,
        Class::StaffPageView,
        Class::PhotoStart,
        Class::Upload,
        Class::DmBundle,
        Class::DmSend,
        Class::DmConversation,
        Class::DmFetch,
        Class::CrewWrite,
        Class::StyleWrite,
        Class::PagePrefetch,
        Class::StaffPagePrefetch,
        Class::FriendWrite,
        Class::GroupWrite,
        Class::GroupFetch,
        Class::GroupBundle,
        Class::ApiList,
        Class::EventsToken,
        Class::EventsStream,
    ];
    const TIERS: [Tier; 4] = [Tier::Guest, Tier::User, Tier::Rich, Tier::Elite];

    #[test]
    fn every_interval_rounds_towards_the_stricter_rate() {
        let subjects = [
            Subject::Ip(IpHash([1; 16])),
            Subject::User(UserId(Uuid::nil())),
            Subject::Key(Uuid::nil()),
            Subject::Paste(PasteId::parse("Ab3dE5gH9jK1").unwrap()),
        ];
        for class in CLASSES {
            for subject in &subjects {
                for tier in TIERS {
                    let quota = class.quota(subject, tier);
                    let window = u64::from(quota.w) * 1000;
                    let interval = quota.interval_ms();
                    assert!(interval * u64::from(quota.q) >= window, "{}", class.name());
                    assert!(
                        (interval - 1) * u64::from(quota.q) < window,
                        "{}",
                        class.name()
                    );
                    assert!(quota.b >= 1 && quota.b <= quota.q);
                }
            }
        }
        assert_eq!(quota(900, 60, 180).interval_ms(), 67);
        assert_eq!(quota(1200, 60, 240).interval_ms(), 50);
    }

    #[test]
    fn quotas_follow_the_spec_table() {
        let ip = Subject::Ip(IpHash([1; 16]));
        let user = Subject::User(UserId(Uuid::nil()));
        let key = Subject::Key(Uuid::nil());
        let pi = Subject::PasteIp(PasteId::parse("Ab3dE5gH9jK1").unwrap(), IpHash([1; 16]));
        let table = [
            (Class::PasteCreate, &ip, Tier::Guest, quota(20, 3600, 5)),
            (Class::PasteCreateNopow, &ip, Tier::Guest, quota(4, 3600, 2)),
            (Class::PasteCreate, &user, Tier::User, quota(60, 3600, 10)),
            (
                Class::PasteCreateNopow,
                &user,
                Tier::User,
                quota(10, 3600, 3),
            ),
            (Class::PasteCreate, &user, Tier::Rich, quota(150, 3600, 25)),
            (Class::PasteCreate, &user, Tier::Elite, quota(300, 3600, 50)),
            (Class::PasteEdit, &user, Tier::User, quota(60, 3600, 10)),
            (Class::PasteEdit, &user, Tier::Rich, quota(90, 3600, 15)),
            (Class::PasteEdit, &user, Tier::Elite, quota(120, 3600, 20)),
            (Class::PasteCreate, &key, Tier::User, quota(120, 3600, 20)),
            (Class::PasteCreate, &key, Tier::Rich, quota(300, 3600, 40)),
            (Class::PasteCreate, &key, Tier::Elite, quota(600, 3600, 60)),
            (Class::PasteRead, &key, Tier::User, quota(600, 60, 120)),
            (Class::PasteRead, &key, Tier::Rich, quota(900, 60, 180)),
            (Class::PasteRead, &key, Tier::Elite, quota(1200, 60, 240)),
            (Class::List, &key, Tier::User, quota(120, 60, 40)),
            (Class::List, &key, Tier::Rich, quota(180, 60, 60)),
            (Class::List, &key, Tier::Elite, quota(240, 60, 80)),
            (Class::Search, &key, Tier::User, quota(30, 60, 10)),
            (Class::Search, &key, Tier::Rich, quota(45, 60, 15)),
            (Class::Search, &key, Tier::Elite, quota(60, 60, 20)),
            (Class::PasteEdit, &key, Tier::User, quota(60, 3600, 10)),
            (Class::PasteEdit, &key, Tier::Rich, quota(90, 3600, 15)),
            (Class::PasteEdit, &key, Tier::Elite, quota(120, 3600, 20)),
            (Class::PasteRead, &user, Tier::Elite, quota(1200, 60, 240)),
            (Class::Search, &ip, Tier::Guest, quota(30, 60, 10)),
            (Class::Mod, &user, Tier::User, quota(1200, 3600, 200)),
            (Class::ProfileWrite, &user, Tier::Elite, quota(30, 3600, 10)),
            (Class::PasteConsume, &pi, Tier::Guest, quota(20, 3600, 5)),
            (Class::Diff, &ip, Tier::Guest, quota(30, 60, 10)),
            (Class::Diff, &key, Tier::Elite, quota(60, 60, 20)),
            (
                Class::CollectionWrite,
                &user,
                Tier::Rich,
                quota(120, 3600, 30),
            ),
            (Class::Bookmark, &user, Tier::Elite, quota(300, 3600, 60)),
            (Class::AppealCreate, &user, Tier::User, quota(5, 86400, 2)),
            (Class::AccountErase, &user, Tier::User, quota(30, 3600, 10)),
        ];
        for (class, subject, tier, expected) in table {
            assert_eq!(
                class.quota(subject, tier),
                expected,
                "{} {tier}",
                class.name()
            );
        }
    }

    #[test]
    fn only_classes_that_vary_by_rank_differ_between_tiers() {
        let subjects = [
            Subject::Ip(IpHash([1; 16])),
            Subject::User(UserId(Uuid::nil())),
            Subject::Key(Uuid::nil()),
            Subject::Paste(PasteId::parse("Ab3dE5gH9jK1").unwrap()),
        ];
        let mut varying = 0;
        for class in CLASSES {
            for subject in &subjects {
                let quotas: Vec<Quota> = TIERS
                    .iter()
                    .map(|tier| class.quota(subject, *tier))
                    .collect();
                let equal = quotas.windows(2).all(|pair| pair[0] == pair[1]);
                if class.varies(subject) {
                    varying += 1;
                } else {
                    assert!(equal, "{} {subject:?}", class.name());
                }
            }
        }
        assert_eq!(varying, 8);
        let user = Subject::User(UserId(Uuid::nil()));
        for class in [
            Class::Search,
            Class::List,
            Class::PasteRead,
            Class::Mod,
            Class::Bookmark,
        ] {
            assert!(!class.varies(&user), "{}", class.name());
        }
    }

    #[test]
    fn states_report_remaining_only_when_allowed() {
        let allowed = outcome_state(
            Class::Search,
            quota(30, 60, 10),
            Gcra {
                allowed: true,
                value_ms: 7,
                reset_ms: 1999,
            },
        );
        assert_eq!(allowed.remaining, 7);
        assert_eq!(allowed.reset_secs, 2);
        let denied = outcome_state(
            Class::Search,
            quota(30, 60, 10),
            Gcra {
                allowed: false,
                value_ms: 1500,
                reset_ms: -5,
            },
        );
        assert_eq!(denied.remaining, 0);
        assert_eq!(denied.reset_secs, 0);
        assert_eq!(ceil_secs(1001), 2);
        assert_eq!(ceil_secs(i64::MIN), 0);
    }

    #[test]
    fn headers_follow_the_draft_format() {
        let state = RateState {
            class: "paste_create",
            quota: quota(20, 3600, 5),
            remaining: 4,
            reset_secs: 180,
        };
        let mut headers = HeaderMap::new();
        state.apply(&mut headers);
        assert_eq!(headers["ratelimit-policy"], "\"paste_create\";q=20;w=3600");
        assert_eq!(headers["ratelimit"], "\"paste_create\";r=4;t=180");
    }

    #[test]
    fn round_seven_quotas_follow_the_spec_table() {
        let ip = Subject::Ip(IpHash([1; 16]));
        let user = Subject::User(UserId(Uuid::nil()));
        let conversation = Subject::Conversation(Uuid::nil());
        let table = [
            (Class::PageView, &ip, quota(120, 60, 60)),
            (Class::PageView, &user, quota(240, 60, 120)),
            (Class::StaffPageView, &user, quota(600, 60, 300)),
            (Class::PhotoStart, &user, quota(120, 3600, 30)),
            (Class::Upload, &user, quota(2400, 3600, 200)),
            (Class::DmBundle, &user, quota(30, 3600, 10)),
            (Class::DmSend, &user, quota(300, 3600, 30)),
            (Class::DmConversation, &conversation, quota(30, 60, 30)),
            (Class::DmFetch, &user, quota(1200, 3600, 120)),
            (Class::CrewWrite, &user, quota(60, 3600, 10)),
            (Class::StyleWrite, &user, quota(30, 3600, 5)),
        ];
        for (class, subject, expected) in table {
            for tier in TIERS {
                assert_eq!(class.quota(subject, tier), expected, "{}", class.name());
            }
            assert!(!class.varies(subject), "{}", class.name());
        }
        assert_eq!(Class::StaffPageView.name(), Class::PageView.name());
        assert_eq!(conversation.key_part(), format!("c:{}", Uuid::nil()));
    }

    #[test]
    fn social_quotas_follow_the_spec_table() {
        let user = Subject::User(UserId(Uuid::nil()));
        for (class, expected) in [
            (Class::React, quota(120, 3600, 30)),
            (Class::Follow, quota(60, 3600, 10)),
            (Class::Block, quota(60, 3600, 10)),
            (Class::NotifyRead, quota(600, 3600, 120)),
            (Class::ContestWrite, quota(30, 3600, 10)),
        ] {
            for tier in [Tier::User, Tier::Rich, Tier::Elite] {
                assert_eq!(class.quota(&user, tier), expected, "{}", class.name());
            }
            assert!(!class.varies(&user));
        }
    }

    #[test]
    fn round_eight_quotas_follow_the_spec_table() {
        let ip = Subject::Ip(IpHash([1; 16]));
        let user = Subject::User(UserId(Uuid::nil()));
        let table = [
            (Class::PagePrefetch, &ip, quota(60, 60, 30)),
            (Class::PagePrefetch, &user, quota(120, 60, 60)),
            (Class::StaffPagePrefetch, &user, quota(300, 60, 150)),
            (Class::FriendWrite, &user, quota(60, 3600, 20)),
            (Class::GroupWrite, &user, quota(120, 3600, 30)),
            (Class::DmSend, &user, quota(300, 3600, 30)),
            (Class::GroupFetch, &user, quota(2400, 3600, 240)),
            (Class::GroupBundle, &user, quota(600, 3600, 100)),
        ];
        for (class, subject, expected) in table {
            for tier in TIERS {
                assert_eq!(class.quota(subject, tier), expected, "{}", class.name());
            }
            assert!(!class.varies(subject), "{}", class.name());
        }
        assert_eq!(Class::StaffPagePrefetch.name(), "page_prefetch");
        assert_eq!(Class::ApiList.quota(&ip, Tier::Guest), PAGE_VIEW_ANONYMOUS);
        assert_eq!(Class::ApiList.quota(&user, Tier::Elite), PAGE_VIEW_ACCOUNT);
        assert_eq!(
            Class::EventsToken.quota(&ip, Tier::Guest),
            quota(30, 60, 10)
        );
        assert_eq!(
            api_key_part(Class::List, &ip),
            format!("rl:v1:list:ip:{}", "01".repeat(16))
        );
        assert_ne!(
            api_key_part(Class::List, &ip),
            format!("rl:list:{}", ip.key_part())
        );
        assert_eq!(Class::PagePrefetch.name(), "page_prefetch");
        assert_ne!(Class::PagePrefetch.name(), Class::PageView.name());
    }
}
