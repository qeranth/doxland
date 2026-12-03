use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::crypto::{b64url, b64url_decode_exact};
use crate::error::ApiError;
use crate::principal::{Ctx, Principal};
use crate::ratelimit::{self, Class, Limiter, Subject};
use crate::state::AppState;

pub const HEADER: &str = "x-doxland-page";
pub const ID_LEN: usize = 16;
pub const ENCODED_LEN: usize = 22;
pub const PREFETCH_SUFFIX: &str = ".p";
pub const PREFETCH_ROUTES: &[&str] = &[
    "/internal/v1/feed/home",
    "/internal/v1/discover/home",
    "/internal/v1/discover/following",
    "/internal/v1/discover/recent",
    "/internal/v1/archive",
    "/internal/v1/search",
    "/internal/v1/trending",
    "/internal/v1/best",
    "/internal/v1/stats",
    "/internal/v1/languages",
    "/internal/v1/live",
    "/internal/v1/today",
    "/internal/v1/today/{date}",
    "/internal/v1/days",
    "/internal/v1/ranks/limits",
    "/internal/v1/account/limits",
    "/internal/v1/account/crew",
    "/internal/v1/notifications/count",
    "/internal/v1/me/counts",
    "/internal/v1/dm/unread",
    "/internal/v1/groups/unread",
    "/internal/v1/users/{id}/profile",
    "/internal/v1/users/{id}/pastes",
    "/internal/v1/users/{id}/collections",
    "/internal/v1/users/{id}/relation",
    "/internal/v1/users/{id}/badges",
    "/internal/v1/users/{id}/followers",
    "/internal/v1/users/{id}/following",
    "/internal/v1/users/{id}/friends",
    "/internal/v1/collections/{collection}",
    "/internal/v1/contests",
    "/internal/v1/contests/current",
    "/internal/v1/contests/{week}",
    "/internal/v1/friends",
    "/internal/v1/friends/requests",
    "/internal/v1/friends/sent",
];
pub const MEMO_TTL: Duration = Duration::from_secs(30);
pub const FREE_CALLS_DEFAULT: u8 = 8;
pub const FREE_CALLS_MAX: u8 = 16;
pub const BOOK_CAPACITY: usize = 65_536;
const TAG_LEN: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PageId([u8; ID_LEN]);

impl fmt::Debug for PageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PageId(redacted)")
    }
}

impl PageId {
    pub fn parse(value: &str) -> Option<PageId> {
        if value.len() != ENCODED_LEN {
            return None;
        }
        let bytes = b64url_decode_exact::<ID_LEN>(value)?;
        (b64url(&bytes) == value).then_some(PageId(bytes))
    }

    pub fn parse_marked(value: &str) -> Option<(PageId, Purpose)> {
        match value.strip_suffix(PREFETCH_SUFFIX) {
            Some(id) => PageId::parse(id).map(|id| (id, Purpose::Prefetch)),
            None => PageId::parse(value).map(|id| (id, Purpose::Navigate)),
        }
    }

    pub fn bytes(&self) -> &[u8; ID_LEN] {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Navigate,
    Prefetch,
}

pub fn prefetchable(read_only: bool, route: Option<&str>) -> bool {
    read_only && route.is_some_and(|route| PREFETCH_ROUTES.contains(&route))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    Anonymous,
    Member,
    Staff,
}

impl Viewer {
    pub fn of(ctx: &Ctx) -> Option<Viewer> {
        match &ctx.principal {
            Principal::Anon => Some(Viewer::Anonymous),
            Principal::User(_) if ctx.is_staff() => Some(Viewer::Staff),
            Principal::User(_) => Some(Viewer::Member),
            Principal::Key(_)
            | Principal::Scanner
            | Principal::Pay
            | Principal::Announcer
            | Principal::Directory
            | Principal::Notifier
            | Principal::Cards => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Viewer::Anonymous => "anonymous",
            Viewer::Member => "user",
            Viewer::Staff => "staff",
        }
    }

    pub const fn class(self, purpose: Purpose) -> Class {
        match (self, purpose) {
            (Viewer::Anonymous | Viewer::Member, Purpose::Navigate) => Class::PageView,
            (Viewer::Staff, Purpose::Navigate) => Class::StaffPageView,
            (Viewer::Anonymous | Viewer::Member, Purpose::Prefetch) => Class::PagePrefetch,
            (Viewer::Staff, Purpose::Prefetch) => Class::StaffPagePrefetch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageGrant {
    pub ordinal: u32,
    pub free: bool,
    pub viewer: Viewer,
    pub purpose: Purpose,
}

impl PageGrant {
    pub fn covers(&self, class: Class) -> bool {
        self.free
            && match class {
                Class::PasteRead | Class::List | Class::Search => true,
                Class::Mod => self.viewer == Viewer::Staff,
                _ => false,
            }
    }
}

pub const fn grants_free(ordinal: u32, read_only: bool, free_calls: u8) -> bool {
    read_only && ordinal >= 1 && ordinal <= 1 + free_calls as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Valkey,
    Local,
}

impl Source {
    const fn label(self) -> &'static str {
        match self {
            Source::Valkey => "valkey",
            Source::Local => "local",
        }
    }
}

#[derive(Debug, Default)]
struct Book {
    calls: HashMap<[u8; TAG_LEN], u32>,
    order: VecDeque<([u8; TAG_LEN], Instant)>,
}

#[derive(Debug)]
pub struct PageBook {
    free_calls: u8,
    capacity: usize,
    ttl: Duration,
    book: Mutex<Book>,
}

impl PageBook {
    pub fn new(free_calls: u8) -> PageBook {
        PageBook::with_limits(free_calls.min(FREE_CALLS_MAX), BOOK_CAPACITY, MEMO_TTL)
    }

    pub fn with_limits(free_calls: u8, capacity: usize, ttl: Duration) -> PageBook {
        PageBook {
            free_calls,
            capacity: capacity.max(1),
            ttl,
            book: Mutex::new(Book::default()),
        }
    }

    pub fn free_calls(&self) -> u8 {
        self.free_calls
    }

    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(book: &mut Book, tag: &[u8; TAG_LEN]) {
        if let Some(calls) = book.calls.remove(tag) {
            metrics::histogram!("doxland_core_page_view_calls").record(f64::from(calls));
        }
    }

    fn expire(&self, book: &mut Book, now: Instant) {
        while let Some((tag, opened)) = book.order.front().copied() {
            if now.saturating_duration_since(opened) < self.ttl {
                break;
            }
            book.order.pop_front();
            PageBook::close(book, &tag);
        }
    }

    pub fn note(&self, tag: [u8; TAG_LEN], now: Instant) -> u32 {
        let mut book = self.lock();
        self.expire(&mut book, now);
        if let Some(calls) = book.calls.get_mut(&tag) {
            *calls = calls.saturating_add(1);
            return *calls;
        }
        while book.calls.len() >= self.capacity {
            let Some((oldest, _)) = book.order.pop_front() else {
                break;
            };
            metrics::counter!("doxland_core_page_book_evicted_total").increment(1);
            PageBook::close(&mut book, &oldest);
        }
        book.calls.insert(tag, 1);
        book.order.push_back((tag, now));
        1
    }

    pub fn sweep(&self, now: Instant) -> usize {
        let mut book = self.lock();
        self.expire(&mut book, now);
        let open = book.calls.len();
        metrics::gauge!("doxland_core_page_book_entries")
            .set(u32::try_from(open).map_or(f64::MAX, f64::from));
        open
    }
}

fn subject_of(ctx: &Ctx) -> Option<Subject> {
    match &ctx.principal {
        Principal::User(user) => Some(Subject::User(user.id)),
        Principal::Anon => ctx.ip.map(Subject::Ip),
        _ => None,
    }
}

async fn ordinal(st: &AppState, tag: [u8; TAG_LEN]) -> (u32, Source) {
    let local = st.pages.note(tag, Instant::now());
    let key = st.valkey.key(&format!("pv:{}", hex::encode(tag)));
    let ttl = st.pages.ttl.as_secs().max(1);
    if let Ok(count) = st.valkey.incr_with_expiry("page_view", &key, ttl).await {
        (
            u32::try_from(count.max(1)).unwrap_or(u32::MAX),
            Source::Valkey,
        )
    } else {
        metrics::counter!("doxland_core_page_memo_fallback_total").increment(1);
        (local, Source::Local)
    }
}

pub async fn admit(
    st: &AppState,
    ctx: &Ctx,
    (page, purpose): (PageId, Purpose),
    read_only: bool,
) -> Result<Option<PageGrant>, ApiError> {
    let (Some(viewer), Some(subject)) = (Viewer::of(ctx), subject_of(ctx)) else {
        return Err(ApiError::forbidden());
    };
    let Ok(ids) = st.store.keys().core_ids().await else {
        metrics::counter!("doxland_core_page_views_unkeyed_total").increment(1);
        return Ok(None);
    };
    let tag = match purpose {
        Purpose::Navigate => ids.page(&subject.key_part(), page.bytes()),
        Purpose::Prefetch => ids.prefetch_page(&subject.key_part(), page.bytes()),
    };
    let (ordinal, source) = ordinal(st, tag).await;
    if ordinal == 1 {
        let class = viewer.class(purpose);
        let limiter = Limiter {
            valkey: &st.valkey,
            local: &st.local_limits,
            actor: ctx.actor_label(),
            tier: doxland_store::Tier::User,
        };
        match ratelimit::check(limiter, class, &subject).await {
            Ok(state) => ctx.rate.record(state),
            Err((error, state)) => {
                ctx.rate.record(state);
                if purpose == Purpose::Prefetch {
                    metrics::counter!("doxland_core_prefetch_total", "outcome" => "limited")
                        .increment(1);
                }
                return Err(error);
            }
        }
        match purpose {
            Purpose::Navigate => metrics::counter!(
                "doxland_core_page_views_total",
                "class" => viewer.label(),
                "source" => source.label()
            )
            .increment(1),
            Purpose::Prefetch => {
                metrics::counter!("doxland_core_prefetch_total", "outcome" => "admitted")
                    .increment(1);
            }
        }
    }
    Ok(Some(PageGrant {
        ordinal,
        free: grants_free(ordinal, read_only, st.pages.free_calls()),
        viewer,
        purpose,
    }))
}

pub fn refuse_prefetch() -> ApiError {
    metrics::counter!("doxland_core_prefetch_total", "outcome" => "refused").increment(1);
    ApiError::prefetch_refused()
}

pub fn covered(ctx: &Ctx, class: Class, subject: &Subject) -> bool {
    let Some(grant) = ctx.page else {
        return false;
    };
    let own = subject_of(ctx).is_some_and(|actor| actor == *subject);
    if own && grant.covers(class) {
        metrics::counter!(
            "doxland_core_page_free_reads_total",
            "class" => class.name(),
            "viewer" => grant.viewer.label()
        )
        .increment(1);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_ids_are_canonical_base64url_of_sixteen_bytes() {
        let id = b64url(&[7u8; ID_LEN]);
        assert_eq!(id.len(), ENCODED_LEN);
        assert_eq!(PageId::parse(&id).map(|p| *p.bytes()), Some([7u8; ID_LEN]));
        let mut uncanonical = id.clone();
        uncanonical.pop();
        uncanonical.push('x');
        assert!(PageId::parse(&uncanonical).is_none());
        for bad in [
            "",
            "short",
            &"A".repeat(21),
            &"A".repeat(23),
            "BwcHBwcHBwcHBwcHBwcHB=",
            "BwcHBwcHBwcHBwcHBwcH+w",
            "BwcHBwcHBwcHBwcHBwcH/w",
            "BwcHBwcHBwcHBwcHBwc HB",
        ] {
            assert!(PageId::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(
            format!("{:?}", PageId::parse(&id).unwrap()),
            "PageId(redacted)"
        );
    }

    #[test]
    fn the_first_call_and_eight_more_reads_are_free_and_writes_never() {
        for ordinal in 1..=9 {
            assert!(grants_free(ordinal, true, FREE_CALLS_DEFAULT), "{ordinal}");
            assert!(
                !grants_free(ordinal, false, FREE_CALLS_DEFAULT),
                "{ordinal}"
            );
        }
        assert!(!grants_free(10, true, FREE_CALLS_DEFAULT));
        assert!(!grants_free(0, true, FREE_CALLS_DEFAULT));
        assert!(grants_free(1, true, 0));
        assert!(!grants_free(2, true, 0));
        assert!(grants_free(17, true, FREE_CALLS_MAX));
        assert!(!grants_free(18, true, FREE_CALLS_MAX));
        assert!(!grants_free(u32::MAX, true, FREE_CALLS_MAX));
    }

    #[test]
    fn grants_cover_only_the_read_classes_and_staff_reads() {
        let grant = |viewer, free| PageGrant {
            ordinal: 2,
            free,
            viewer,
            purpose: Purpose::Navigate,
        };
        for class in [Class::PasteRead, Class::List, Class::Search] {
            assert!(grant(Viewer::Anonymous, true).covers(class));
            assert!(grant(Viewer::Member, true).covers(class));
            assert!(grant(Viewer::Staff, true).covers(class));
            assert!(!grant(Viewer::Member, false).covers(class));
        }
        assert!(grant(Viewer::Staff, true).covers(Class::Mod));
        assert!(!grant(Viewer::Member, true).covers(Class::Mod));
        assert!(!grant(Viewer::Staff, false).covers(Class::Mod));
        for class in [
            Class::PasteCreate,
            Class::CommentCreate,
            Class::Diff,
            Class::NotifyRead,
            Class::React,
            Class::PageView,
            Class::DmSend,
        ] {
            assert!(!grant(Viewer::Staff, true).covers(class));
        }
    }

    #[test]
    fn staff_spend_their_own_page_class() {
        assert_eq!(Viewer::Staff.class(Purpose::Navigate), Class::StaffPageView);
        assert_eq!(Viewer::Member.class(Purpose::Navigate), Class::PageView);
        assert_eq!(
            Viewer::Anonymous.class(Purpose::Navigate).name(),
            "page_view"
        );
        assert_eq!(Viewer::Staff.class(Purpose::Navigate).name(), "page_view");
    }

    #[test]
    fn prefetch_pages_spend_their_own_bucket_and_never_a_page_view() {
        for viewer in [Viewer::Anonymous, Viewer::Member, Viewer::Staff] {
            let class = viewer.class(Purpose::Prefetch);
            assert_eq!(class.name(), "page_prefetch");
            assert_ne!(class, viewer.class(Purpose::Navigate));
        }
        assert_eq!(
            Viewer::Staff.class(Purpose::Prefetch),
            Class::StaffPagePrefetch
        );
        assert_eq!(Viewer::Member.class(Purpose::Prefetch), Class::PagePrefetch);
    }

    #[test]
    fn page_marks_accept_exactly_one_prefetch_suffix() {
        let id = b64url(&[7u8; ID_LEN]);
        assert_eq!(
            PageId::parse_marked(&id).map(|(p, purpose)| (*p.bytes(), purpose)),
            Some(([7u8; ID_LEN], Purpose::Navigate))
        );
        assert_eq!(
            PageId::parse_marked(&format!("{id}.p")).map(|(p, purpose)| (*p.bytes(), purpose)),
            Some(([7u8; ID_LEN], Purpose::Prefetch))
        );
        for bad in [
            format!("{id}.p.p"),
            format!("{id}.P"),
            format!("{id}.q"),
            format!("{id}p"),
            format!("{id}."),
            format!(".p{id}"),
            ".p".to_owned(),
            format!("{}.p", &id[..21]),
        ] {
            assert!(PageId::parse_marked(&bad).is_none(), "{bad}");
        }
        assert!(PageId::parse(&format!("{id}.p")).is_none());
    }

    #[test]
    fn only_listed_reads_may_be_prefetched() {
        assert!(prefetchable(true, Some("/internal/v1/archive")));
        assert!(prefetchable(true, Some("/internal/v1/users/{id}/profile")));
        assert!(!prefetchable(false, Some("/internal/v1/archive")));
        assert!(!prefetchable(true, None));
        for refused in [
            "/internal/v1/pastes/{id}/view",
            "/internal/v1/pastes/{id}/content",
            "/internal/v1/pastes/{id}/consume",
            "/internal/v1/pastes/{id}/revisions/{n}/view",
            "/internal/v1/pastes/{id}/embed",
            "/internal/v1/pastes/{id}/next",
            "/internal/v1/discover/random",
            "/internal/v1/notifications",
            "/internal/v1/dm/pending/{device}",
            "/internal/v1/dm/users/{username}/devices/{id}/bundle",
            "/internal/v1/pow/challenge",
            "/internal/v1/mod/stats",
        ] {
            assert!(!prefetchable(true, Some(refused)), "{refused}");
        }
        let mut seen = std::collections::BTreeSet::new();
        for route in PREFETCH_ROUTES {
            assert!(route.starts_with("/internal/v1/"), "{route}");
            assert!(seen.insert(*route), "{route}");
            assert!(
                !route.contains("/mod/") && !route.contains("/pastes/{id}/"),
                "{route}"
            );
        }
    }

    #[test]
    fn the_book_counts_per_page_and_forgets_after_the_window() {
        let book = PageBook::with_limits(8, 4, Duration::from_secs(30));
        let start = Instant::now();
        assert_eq!(book.note([1; 16], start), 1);
        assert_eq!(book.note([1; 16], start), 2);
        assert_eq!(book.note([2; 16], start), 1);
        assert_eq!(book.sweep(start + Duration::from_secs(29)), 2);
        assert_eq!(book.sweep(start + Duration::from_secs(30)), 0);
        assert_eq!(book.note([1; 16], start + Duration::from_secs(31)), 1);
    }

    #[test]
    fn a_full_book_evicts_the_oldest_page() {
        let book = PageBook::with_limits(8, 2, Duration::from_secs(30));
        let start = Instant::now();
        book.note([1; 16], start);
        book.note([2; 16], start);
        book.note([3; 16], start);
        assert_eq!(book.sweep(start), 2);
        assert_eq!(book.note([1; 16], start), 1);
        assert_eq!(book.note([3; 16], start), 2);
    }

    #[test]
    fn the_free_call_setting_is_capped() {
        assert_eq!(PageBook::new(200).free_calls(), FREE_CALLS_MAX);
        assert_eq!(PageBook::new(0).free_calls(), 0);
        assert_eq!(PageBook::new(8).free_calls(), 8);
    }
}
