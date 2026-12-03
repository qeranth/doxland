use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, Instant};

use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Keys;
use crate::Store;
use crate::channel;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::rows::{PasteRow, metas, paste_columns};
use crate::social::{ContestState, Week, active_ban, mark_dirty};
use crate::types::{
    AnnounceFacts, FACTS_MAX, FEED_LIMIT_MAX, FactsPaste, FeedSubject, Keyset, Page, PageRequest,
    PasteId, PasteMeta, PasteStatus, UserId, VerdictState, Visibility,
};

pub const RECENT_LIMIT_MAX: u32 = 50;
pub const FOLLOWING_SLACK: i64 = 8;
pub const HOME_RECENT: i64 = 10;
pub const HOME_TRENDING: i64 = 5;
const WALK_BATCH: i64 = 100;
const NEXT_TRIES: usize = 3;

macro_rules! shown {
    ($alias:literal) => {
        concat!(
            $alias,
            ".status = 'active' AND ",
            $alias,
            ".visibility = 'public' AND (",
            $alias,
            ".expires_at IS NULL OR ",
            $alias,
            ".expires_at > now())"
        )
    };
}

pub(crate) const CURSOR: &str = "SELECT seq, at FROM social_cursors WHERE name = 'discovery'";
pub(crate) const ADVANCE: &str =
    "UPDATE social_cursors SET seq = $1, at = $2 WHERE name = 'discovery' AND seq = $3";
pub(crate) const OWNER_PASTES: &str = "SELECT id FROM pastes WHERE owner_id = $1 \
     AND status <> 'deleted' AND visibility = 'public' \
     UNION SELECT paste_id FROM discovery WHERE owner_id = $1";
pub(crate) const BANNED_NOW: &str = concat!(
    "SELECT EXISTS (SELECT 1 FROM user_directory d WHERE d.user_id = $1 AND d.state = 'banned') \
     OR ",
    active_ban!("$1::uuid")
);
pub(crate) const DROP_FOLLOWS: &str = "DELETE FROM follows WHERE follower_id = $1 OR followed_id = $1 \
     RETURNING CASE WHEN follower_id = $1 THEN followed_id ELSE follower_id END";
pub(crate) const EXPIRED_BANS: &str = "SELECT DISTINCT subject::uuid FROM banned_actors \
     WHERE kind = 'user' AND lifted_at IS NULL AND expires_at > $1 AND expires_at <= now()";
pub(crate) const DIRECTORY_BANNED: &str =
    "SELECT user_id FROM user_directory WHERE user_id = ANY($1) AND state = 'banned'";
pub(crate) const PRESENT: &str = "SELECT paste_id FROM discovery WHERE paste_id = ANY($1)";
pub(crate) const UPSERT: &str = "INSERT INTO discovery (paste_id, owner_id, created_at, kind) \
     SELECT v.id, v.owner, v.at, v.kind FROM unnest($1::text[], $2::uuid[], $3::timestamptz[], \
     $4::text[]) AS v(id, owner, at, kind) JOIN pastes p ON p.id = v.id ORDER BY v.id \
     ON CONFLICT (paste_id) DO UPDATE SET kind = EXCLUDED.kind";
pub(crate) const REMOVE: &str = "DELETE FROM discovery WHERE paste_id = ANY($1)";
pub(crate) const QUEUE_FANOUT: &str = "INSERT INTO social_fanout (paste_id, owner_id) \
     SELECT v.id, v.owner FROM unnest($1::text[], $2::uuid[]) AS v(id, owner) \
     JOIN pastes p ON p.id = v.id ORDER BY v.id ON CONFLICT (paste_id) DO NOTHING";
pub(crate) const WALK: &str = "SELECT id FROM pastes WHERE status = 'active' AND visibility = 'public' \
     AND ($1::timestamptz IS NULL OR (created_at, id) < ($1, $2::text)) \
     ORDER BY created_at DESC, id DESC LIMIT $3";
pub(crate) const WALK_AT: &str = "SELECT created_at FROM pastes WHERE id = $1";
pub(crate) const STALE: &str = "SELECT paste_id FROM discovery WHERE paste_id <> ALL($1) \
     AND ($2::timestamptz IS NULL OR (created_at, paste_id) < ($2, $3::text)) \
     AND ($4::timestamptz IS NULL OR (created_at, paste_id) >= ($4, $5::text)) LIMIT 1000";
pub(crate) const RECENT: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM discovery d JOIN pastes p ON p.id = d.paste_id WHERE ",
    shown!("p"),
    " AND ($1::timestamptz IS NULL OR (d.created_at, d.paste_id) < ($1, $2::text)) \
     ORDER BY d.created_at DESC, d.paste_id DESC LIMIT $3"
);
pub(crate) const FOLLOWING: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM (SELECT o.paste_id, o.created_at FROM follows f CROSS JOIN LATERAL (\
     SELECT d.paste_id, d.created_at FROM discovery d WHERE d.owner_id = f.followed_id \
     AND ($2::timestamptz IS NULL OR (d.created_at, d.paste_id) < ($2, $3::text)) \
     ORDER BY d.created_at DESC, d.paste_id DESC LIMIT $4) AS o WHERE f.follower_id = $1 \
     ORDER BY o.created_at DESC, o.paste_id DESC LIMIT $4) AS top \
     JOIN pastes p ON p.id = top.paste_id WHERE ",
    shown!("p"),
    " ORDER BY top.created_at DESC, top.paste_id DESC LIMIT $5"
);
pub(crate) const HELD_PHOTOS: &str = "SELECT DISTINCT paste_id FROM photos WHERE paste_id = ANY($1) \
     AND state IN ('pending', 'review', 'blocked')";
pub(crate) const NEXT_OLDER: &str = "SELECT d.paste_id FROM discovery d WHERE (d.created_at, d.paste_id) \
     < (SELECT c.created_at, c.paste_id FROM discovery c WHERE c.paste_id = $1) \
     AND d.paste_id <> ALL($2) ORDER BY d.created_at DESC, d.paste_id DESC LIMIT 1";
pub(crate) const NEWEST: &str = "SELECT paste_id FROM discovery WHERE paste_id <> ALL($1) \
     ORDER BY created_at DESC, paste_id DESC LIMIT 1";
pub(crate) const TRENDING: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM trending t JOIN discovery d ON d.paste_id = t.paste_id JOIN pastes p ON p.id = t.paste_id \
     WHERE ",
    shown!("p"),
    " ORDER BY t.rank LIMIT $1"
);
pub(crate) const CONTEST: &str = "SELECT week, theme, state FROM contests WHERE week = $1";
pub(crate) const DISCOVERABLE_SET: &str = "SELECT paste_id FROM discovery WHERE paste_id = ANY($1)";
pub(crate) const BY_IDS: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p WHERE p.id = ANY($1)"
);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub feed_rows: u64,
    pub evaluated: u64,
    pub added: u64,
    pub removed: u64,
    pub gap: bool,
    pub lag_seconds: i64,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeContest {
    pub week: Week,
    pub theme: String,
    pub state: ContestState,
    pub closes_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverHome {
    pub recent: Vec<PasteMeta>,
    pub trending: Vec<PasteMeta>,
    pub contest: Option<HomeContest>,
}

pub(crate) fn discoverable(facts: &FactsPaste, owner_banned: bool, now: OffsetDateTime) -> bool {
    facts.status == PasteStatus::Active
        && facts.expires_at.is_none_or(|at| at > now)
        && facts.visibility == Visibility::Public
        && !facts.encrypted
        && !facts.has_password
        && !facts.burn_after_read
        && facts.max_views.is_none()
        && facts.purpose.is_none()
        && facts.author.as_ref().is_none_or(|author| !author.banned)
        && !owner_banned
        && !facts.suppressed
        && facts.blocking_flags.is_empty()
        && facts.severe_reports == 0
        && facts.verdict == VerdictState::Clean
}

struct Evaluation {
    added: u64,
    removed: u64,
}

async fn directory_banned(
    conn: &mut PgConnection,
    facts: &[AnnounceFacts],
) -> StoreResult<HashSet<Uuid>> {
    let owners: Vec<Uuid> = facts
        .iter()
        .filter_map(|f| f.paste.as_ref()?.author.as_ref().map(|a| a.user_id.0))
        .collect();
    if owners.is_empty() {
        return Ok(HashSet::new());
    }
    let banned: Vec<Uuid> = sqlx::query_scalar(DIRECTORY_BANNED)
        .bind(&owners)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(banned.into_iter().collect())
}

async fn evaluate(store: &Store, ids: &[PasteId]) -> StoreResult<Evaluation> {
    let mut evaluation = Evaluation {
        added: 0,
        removed: 0,
    };
    for chunk in ids.chunks(FACTS_MAX) {
        let facts = channel::facts(store, chunk).await?;
        let now = OffsetDateTime::now_utc();
        let mut tx = store.begin().await?;
        let banned = directory_banned(&mut tx, &facts).await?;
        let checked: Vec<&str> = facts.iter().map(|item| item.paste_id.as_str()).collect();
        let held: Vec<String> = sqlx::query_scalar(HELD_PHOTOS)
            .bind(&checked)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?;
        let held: HashSet<String> = held.into_iter().collect();
        let mut keep: Vec<(&str, Option<Uuid>, OffsetDateTime, Option<&'static str>)> = Vec::new();
        let mut drop: Vec<&str> = Vec::new();
        for item in &facts {
            match &item.paste {
                Some(paste) => {
                    let owner = paste.author.as_ref().map(|a| a.user_id.0);
                    let owner_banned = owner.is_some_and(|id| banned.contains(&id));
                    if discoverable(paste, owner_banned, now)
                        && !held.contains(item.paste_id.as_str())
                    {
                        keep.push((
                            item.paste_id.as_str(),
                            owner,
                            paste.created_at,
                            paste.kind.map(crate::types::Kind::as_str),
                        ));
                    } else {
                        drop.push(item.paste_id.as_str());
                    }
                }
                None => drop.push(item.paste_id.as_str()),
            }
        }
        let wanted: Vec<&str> = keep.iter().map(|(id, _, _, _)| *id).collect();
        let present: Vec<String> = sqlx::query_scalar(PRESENT)
            .bind(&wanted)
            .fetch_all(&mut *tx)
            .await
            .map_err(db::db)?;
        let present: HashSet<String> = present.into_iter().collect();
        let fresh: Vec<&(&str, Option<Uuid>, OffsetDateTime, Option<&'static str>)> = keep
            .iter()
            .filter(|(id, _, _, _)| !present.contains(*id))
            .collect();
        sqlx::query(UPSERT)
            .bind(&wanted)
            .bind(keep.iter().map(|k| k.1).collect::<Vec<_>>())
            .bind(keep.iter().map(|k| k.2).collect::<Vec<_>>())
            .bind(keep.iter().map(|k| k.3).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        let removed = sqlx::query(REMOVE)
            .bind(&drop)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?
            .rows_affected();
        let admitted: Vec<&str> = fresh.iter().map(|(id, _, _, _)| *id).collect();
        crate::live::record_posted(&mut tx, &admitted).await?;
        let pooled: Vec<(&str, OffsetDateTime)> =
            fresh.iter().map(|(id, _, at, _)| (*id, *at)).collect();
        crate::live::pool_add(&mut tx, &pooled, now).await?;
        let queued: Vec<(&str, Uuid)> = fresh
            .iter()
            .filter_map(|(id, owner, _, _)| owner.map(|owner| (*id, owner)))
            .collect();
        sqlx::query(QUEUE_FANOUT)
            .bind(queued.iter().map(|(id, _)| *id).collect::<Vec<_>>())
            .bind(queued.iter().map(|(_, owner)| *owner).collect::<Vec<_>>())
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        let owners: Vec<UserId> = keep
            .iter()
            .filter_map(|k| k.1.map(UserId))
            .chain(
                facts
                    .iter()
                    .filter(|f| drop.contains(&f.paste_id.as_str()))
                    .filter_map(|f| f.paste.as_ref()?.author.as_ref().map(|a| a.user_id)),
            )
            .collect();
        mark_dirty(&mut tx, &owners).await?;
        tx.commit().await.map_err(db::db)?;
        evaluation.added += u64::try_from(fresh.len()).unwrap_or(0);
        evaluation.removed += removed;
    }
    Ok(evaluation)
}

async fn owner_pastes(conn: &mut PgConnection, user: UserId) -> StoreResult<Vec<PasteId>> {
    let ids: Vec<String> = sqlx::query_scalar(OWNER_PASTES)
        .bind(user.0)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    ids.iter()
        .map(|id| PasteId::parse(id).map_err(|_| db::corrupt_row("paste id")))
        .collect()
}

async fn unfollow_if_banned(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    let banned: bool = sqlx::query_scalar(BANNED_NOW)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if banned {
        let others: Vec<Uuid> = sqlx::query_scalar(DROP_FOLLOWS)
            .bind(user.0)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let mut touched: Vec<UserId> = others.into_iter().map(UserId).collect();
        touched.push(user);
        mark_dirty(conn, &touched).await?;
    }
    Ok(())
}

async fn walk(store: &Store, report: &mut SyncReport) -> StoreResult<()> {
    let mut after: Option<(OffsetDateTime, String)> = None;
    let mut seen: Vec<String> = Vec::new();
    loop {
        let mut conn = store.acquire().await?;
        let ids: Vec<String> = sqlx::query_scalar(WALK)
            .bind(after.as_ref().map(|(at, _)| *at))
            .bind(after.as_ref().map(|(_, id)| id.as_str()))
            .bind(WALK_BATCH)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        let Some(last) = ids.last() else {
            break;
        };
        let at: OffsetDateTime = sqlx::query_scalar(WALK_AT)
            .bind(last)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        let stale: Vec<String> = sqlx::query_scalar(STALE)
            .bind(&ids)
            .bind(after.as_ref().map(|(at, _)| *at))
            .bind(after.as_ref().map(|(_, id)| id.as_str()))
            .bind(at)
            .bind(last)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        drop(conn);
        let parsed: Vec<PasteId> = ids
            .iter()
            .chain(&stale)
            .map(|id| PasteId::parse(id).map_err(|_| db::corrupt_row("paste id")))
            .collect::<StoreResult<_>>()?;
        let done = evaluate(store, &parsed).await?;
        report.evaluated += u64::try_from(parsed.len()).unwrap_or(0);
        report.added += done.added;
        report.removed += done.removed;
        seen.extend(ids.iter().cloned());
        after = Some((at, last.clone()));
        if i64::try_from(ids.len()).unwrap_or(0) < WALK_BATCH {
            break;
        }
    }
    let mut conn = store.acquire().await?;
    let leftover: Vec<String> = sqlx::query_scalar(STALE)
        .bind(&seen)
        .bind(after.as_ref().map(|(at, _)| *at))
        .bind(after.as_ref().map(|(_, id)| id.as_str()))
        .bind(None::<OffsetDateTime>)
        .bind(None::<&str>)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let parsed: Vec<PasteId> = leftover
        .iter()
        .map(|id| PasteId::parse(id).map_err(|_| db::corrupt_row("paste id")))
        .collect::<StoreResult<_>>()?;
    let done = evaluate(store, &parsed).await?;
    report.removed += done.removed;
    Ok(())
}

pub(crate) async fn sync(store: &Store, budget: Duration) -> StoreResult<SyncReport> {
    let started = Instant::now();
    let mut report = SyncReport::default();
    loop {
        let mut conn = store.acquire().await?;
        let (seq, at): (i64, OffsetDateTime) = sqlx::query_as(CURSOR)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        let expired: Vec<Uuid> = sqlx::query_scalar(EXPIRED_BANS)
            .bind(at)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        drop(conn);
        let page = channel::feed(store, seq, FEED_LIMIT_MAX).await?;
        let now = OffsetDateTime::now_utc();
        let mut targets: BTreeSet<PasteId> = BTreeSet::new();
        let mut users: BTreeSet<Uuid> = expired.into_iter().collect();
        for item in &page.items {
            match &item.subject {
                FeedSubject::Paste(id) => {
                    targets.insert(id.clone());
                }
                FeedSubject::User(user) => {
                    users.insert(user.0);
                }
            }
        }
        if !users.is_empty() {
            let mut side = store.begin().await?;
            for user in users.iter().copied().map(UserId) {
                unfollow_if_banned(&mut side, user).await?;
                targets.extend(owner_pastes(&mut side, user).await?);
            }
            side.commit().await.map_err(db::db)?;
        }
        if let Some(oldest) = page.items.first() {
            report.lag_seconds = (now - oldest.at).whole_seconds().max(0);
        }
        if page.gap {
            report.gap = true;
            walk(store, &mut report).await?;
        }
        let ids: Vec<PasteId> = targets.into_iter().collect();
        let done = evaluate(store, &ids).await?;
        report.feed_rows += u64::try_from(page.items.len()).unwrap_or(0);
        report.evaluated += u64::try_from(ids.len()).unwrap_or(0);
        report.added += done.added;
        report.removed += done.removed;
        let mut conn = store.acquire().await?;
        let advanced = sqlx::query(ADVANCE)
            .bind(page.tail.max(seq))
            .bind(now)
            .bind(seq)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
        drop(conn);
        let full = page.items.len() >= usize::try_from(FEED_LIMIT_MAX).unwrap_or(usize::MAX);
        if advanced == 0 || !full {
            break;
        }
        if started.elapsed() >= budget {
            report.more = true;
            break;
        }
    }
    Ok(report)
}

pub(crate) fn after_paste(
    page: &PageRequest,
) -> StoreResult<(Option<OffsetDateTime>, Option<String>)> {
    db::after_paste(page)
}

async fn paste_page(
    keys: &Keys,
    rows: Vec<PasteRow>,
    limit: usize,
) -> StoreResult<Page<PasteMeta>> {
    Ok(db::page(
        metas(keys, rows).await?,
        limit,
        |meta: &PasteMeta| Keyset {
            at: meta.created_at,
            id: meta.id.as_str().to_owned(),
        },
    ))
}

pub(crate) async fn metas_by_ids(
    keys: &Keys,
    conn: &mut PgConnection,
    ids: &[&str],
) -> StoreResult<Vec<PasteMeta>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<PasteRow> = sqlx::query_as(BY_IDS)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut metas = metas(keys, rows).await?;
    metas.sort_by_key(|meta| ids.iter().position(|id| *id == meta.id.as_str()));
    Ok(metas)
}

pub(crate) async fn still_discoverable(store: &Store, id: &PasteId) -> StoreResult<bool> {
    let facts = channel::facts(store, std::slice::from_ref(id)).await?;
    let Some(paste) = facts.into_iter().next().and_then(|f| f.paste) else {
        return Ok(false);
    };
    let mut conn = store.acquire().await?;
    let owner = paste.author.as_ref().map(|a| a.user_id.0);
    let banned = match owner {
        Some(owner) => {
            let found: Vec<Uuid> = sqlx::query_scalar(DIRECTORY_BANNED)
                .bind(vec![owner])
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            !found.is_empty()
        }
        None => false,
    };
    Ok(discoverable(&paste, banned, OffsetDateTime::now_utc()))
}

impl Store {
    pub async fn discovery_sync(&self, budget: Duration) -> StoreResult<SyncReport> {
        self.timed("discovery_sync", sync(self, budget)).await
    }

    pub async fn discover_recent(&self, page: &PageRequest) -> StoreResult<Page<PasteMeta>> {
        let limit = db::limit(page.limit.min(RECENT_LIMIT_MAX));
        let (at, after) = after_paste(page)?;
        self.timed("discover_recent", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<PasteRow> = sqlx::query_as(RECENT)
                .bind(at)
                .bind(after)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            paste_page(self.keys(), rows, limit).await
        })
        .await
    }

    pub async fn discover_following(
        &self,
        user: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<PasteMeta>> {
        let limit = db::limit(page.limit.min(RECENT_LIMIT_MAX));
        let (at, after) = after_paste(page)?;
        self.timed("discover_following", async {
            let mut conn = self.acquire().await?;
            let rows: Vec<PasteRow> = sqlx::query_as(FOLLOWING)
                .bind(user.0)
                .bind(at)
                .bind(after)
                .bind(db::fetch_limit(limit) + FOLLOWING_SLACK)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            paste_page(self.keys(), rows, limit).await
        })
        .await
    }

    pub async fn discover_home(&self, now: OffsetDateTime) -> StoreResult<DiscoverHome> {
        self.timed("discover_home", async {
            let mut tx = self
                .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await?;
            let recent: Vec<PasteRow> = sqlx::query_as(RECENT)
                .bind(None::<OffsetDateTime>)
                .bind(None::<String>)
                .bind(HOME_RECENT)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let trending: Vec<PasteRow> = sqlx::query_as(TRENDING)
                .bind(HOME_TRENDING)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let week = Week::containing(now);
            let contest: Option<(time::Date, String, String)> = sqlx::query_as(CONTEST)
                .bind(week.monday())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            tx.commit().await.map_err(db::db)?;
            let contest = match contest {
                Some((_, theme, state)) => {
                    let state = ContestState::parse(&state)
                        .map_err(|_| db::corrupt_row("contest state"))?;
                    Some(HomeContest {
                        week,
                        theme,
                        closes_at: crate::social::contests::closes_at(week, state),
                        state,
                    })
                }
                None => None,
            };
            Ok(DiscoverHome {
                recent: metas(self.keys(), recent).await?,
                trending: metas(self.keys(), trending).await?,
                contest,
            })
        })
        .await
    }

    pub async fn next_discoverable(&self, from: &PasteId) -> StoreResult<Option<PasteId>> {
        self.timed("next_discoverable", async {
            let mut skipped: Vec<String> = vec![from.as_str().to_owned()];
            for _ in 0..NEXT_TRIES {
                let mut conn = self.acquire().await?;
                let older: Option<String> = sqlx::query_scalar(NEXT_OLDER)
                    .bind(from.as_str())
                    .bind(&skipped)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let found = match older {
                    Some(id) => Some(id),
                    None => sqlx::query_scalar(NEWEST)
                        .bind(&skipped)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(db::db)?,
                };
                drop(conn);
                let Some(found) = found else {
                    return Ok(None);
                };
                let id = PasteId::parse(&found).map_err(|_| db::corrupt_row("paste id"))?;
                if still_discoverable(self, &id).await? {
                    return Ok(Some(id));
                }
                skipped.push(found);
            }
            Ok(None)
        })
        .await
    }

    pub async fn random_discoverable(&self) -> StoreResult<Option<PasteId>> {
        Ok(self.live().random().await?.map(|pick| pick.paste_id))
    }

    pub async fn is_discoverable(&self, id: &PasteId) -> StoreResult<bool> {
        self.timed("is_discoverable", still_discoverable(self, id))
            .await
    }

    pub async fn discoverable_set(&self, ids: &[PasteId]) -> StoreResult<HashSet<PasteId>> {
        if ids.len() > crate::social::reactions::COUNTS_LOOKUP_MAX {
            return Err(StoreError::Invalid(crate::types::InvalidValue("paste_ids")));
        }
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        let wanted: Vec<&str> = ids.iter().map(PasteId::as_str).collect();
        self.timed("discoverable_set", async {
            let mut conn = self.acquire().await?;
            let found: Vec<String> = sqlx::query_scalar(DISCOVERABLE_SET)
                .bind(&wanted)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            found
                .iter()
                .map(|id| PasteId::parse(id).map_err(|_| db::corrupt_row("paste id")))
                .collect()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{FactsAuthor, FlagType, Purpose, Rank, Username};

    fn facts() -> FactsPaste {
        FactsPaste {
            status: PasteStatus::Active,
            visibility: Visibility::Public,
            encrypted: false,
            has_password: false,
            burn_after_read: false,
            max_views: None,
            purpose: None,
            created_at: OffsetDateTime::now_utc(),
            expires_at: None,
            revision: 1,
            title: "notes".to_owned(),
            kind: None,
            lang: None,
            line_count: Some(3),
            size_bytes: Some(30),
            author: Some(FactsAuthor {
                user_id: UserId(Uuid::now_v7()),
                username: Username::parse("ayla_dev").unwrap(),
                rank: Rank::None,
                banned: false,
                restricted: true,
            }),
            creator_ip_hash: None,
            verdict: VerdictState::Clean,
            blocking_flags: Vec::new(),
            open_reports: 2,
            severe_reports: 0,
            suppressed: false,
        }
    }

    #[test]
    fn the_predicate_follows_every_term_of_d() {
        type Change = Box<dyn Fn(&mut FactsPaste)>;
        let now = OffsetDateTime::now_utc();
        assert!(discoverable(&facts(), false, now));
        let cases: Vec<Change> = vec![
            Box::new(|f| f.status = PasteStatus::Hidden),
            Box::new(|f| f.status = PasteStatus::Deleted),
            Box::new(|f| {
                f.expires_at = Some(OffsetDateTime::now_utc() - time::Duration::seconds(1));
            }),
            Box::new(|f| f.visibility = Visibility::Unlisted),
            Box::new(|f| f.encrypted = true),
            Box::new(|f| f.has_password = true),
            Box::new(|f| f.burn_after_read = true),
            Box::new(|f| f.max_views = Some(3)),
            Box::new(|f| f.purpose = Some(Purpose::Bio)),
            Box::new(|f| {
                if let Some(author) = f.author.as_mut() {
                    author.banned = true;
                }
            }),
            Box::new(|f| f.suppressed = true),
            Box::new(|f| f.blocking_flags = vec![FlagType::Spam]),
            Box::new(|f| f.severe_reports = 1),
            Box::new(|f| f.verdict = VerdictState::Pending),
            Box::new(|f| f.verdict = VerdictState::Incomplete),
            Box::new(|f| f.verdict = VerdictState::Flagged),
        ];
        for (at, case) in cases.iter().enumerate() {
            let mut changed = facts();
            case(&mut changed);
            assert!(!discoverable(&changed, false, now), "case {at}");
        }
        assert!(!discoverable(&facts(), true, now));
        let mut anonymous = facts();
        anonymous.author = None;
        assert!(discoverable(&anonymous, false, now));
        let mut later = facts();
        later.expires_at = Some(now + time::Duration::hours(1));
        assert!(discoverable(&later, false, now));
    }
}
