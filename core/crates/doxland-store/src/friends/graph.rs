use std::collections::HashMap;

use sqlx::PgConnection;
use time::{Date, OffsetDateTime, Time};

use super::{
    Action, FRIEND_LOCK, FRIENDS_MAX, Friends, HOLD_DAYS, ListVisibility, NEW_ACCOUNT_DAYS,
    NEW_ACCOUNT_REQUESTS_PER_DAY, PAGE_MAX, PENDING_MAX, REQUEST_DAYS, REQUESTS_PER_DAY, Refusal,
    Relation, Requests, Sealed, Settings, State, day_after, friend_tag, friend_tags, notice_keys,
    open_user, refused, request_tag, request_tags, seal_user, social_key,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::TagSet;
use crate::social::notifications::{notify_sealed, withdraw, withdraw_key};
use crate::social::{NotificationType, SocialKeys};
use crate::types::{InvalidValue, Keyset, Page, PageRequest, UserId};

const PEOPLE: &str = concat!(
    "SELECT d.user_id, d.state = 'active' AND NOT ",
    crate::social::active_ban!("d.user_id"),
    ", d.joined_at FROM user_directory d WHERE d.user_id = ANY($1) FOR SHARE"
);
const SETTINGS: &str = "SELECT requests, list, group_adds FROM friend_settings WHERE user_id = $1";
const PUT_SETTINGS: &str = "INSERT INTO friend_settings AS s (user_id, requests, list, group_adds) \
     SELECT d.user_id, $2, $3, $4 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET requests = EXCLUDED.requests, list = EXCLUDED.list, \
     group_adds = EXCLUDED.group_adds, updated_at = date_trunc('minute', now()) \
     RETURNING s.requests, s.list, s.group_adds";
const FOLLOWS: &str =
    "SELECT EXISTS (SELECT 1 FROM follows WHERE follower_id = $1 AND followed_id = $2)";
const IS_FRIEND: &str =
    "SELECT EXISTS (SELECT 1 FROM friends WHERE owner_id = $1 AND pair_tag = ANY($2))";
const HAS_REQUEST: &str = "SELECT EXISTS (SELECT 1 FROM friend_requests WHERE owner_id = $1 \
     AND pair_tag = ANY($2) AND direction = $3 AND expires_day > CURRENT_DATE)";
const HELD: &str = "SELECT EXISTS (SELECT 1 FROM friend_holds WHERE pair_tag = ANY($1) \
     AND until_day > CURRENT_DATE)";
const COUNT_FRIENDS: &str = "SELECT count(*) FROM friends WHERE owner_id = $1";
const COUNT_PENDING: &str = "SELECT count(*) FROM friend_requests WHERE owner_id = $1 \
     AND direction = 'out' AND expires_day > CURRENT_DATE";
const DAILY: &str = "SELECT requests FROM friend_daily WHERE user_id = $1 AND day = $2";
const COUNT_DAY: &str = "INSERT INTO friend_daily AS d (user_id, day, requests) VALUES ($1, $2, 1) \
     ON CONFLICT (user_id, day) DO UPDATE SET requests = LEAST(d.requests + 1, 1000)";
const PUT_REQUEST: &str = "INSERT INTO friend_requests AS r (owner_id, pair_tag, party_sealed, direction, \
     created_day, expires_day, tag_v) VALUES ($1, $2, $3, $4, $5, $6, $7) \
     ON CONFLICT (owner_id, pair_tag) DO UPDATE SET party_sealed = EXCLUDED.party_sealed, \
     direction = EXCLUDED.direction, created_day = EXCLUDED.created_day, \
     expires_day = EXCLUDED.expires_day, tag_v = EXCLUDED.tag_v";
const DROP_REQUESTS: &str =
    "DELETE FROM friend_requests WHERE owner_id = $1 AND pair_tag = ANY($2)";
const DROP_REQUEST: &str = "DELETE FROM friend_requests WHERE owner_id = $1 AND pair_tag = ANY($2) \
     AND direction = $3";
const PUT_FRIEND: &str = "INSERT INTO friends (owner_id, pair_tag, friend_sealed, since_day, tag_v) \
     VALUES ($1, $2, $3, $4, $5) ON CONFLICT (owner_id, pair_tag) DO NOTHING";
const DROP_FRIENDS: &str = "DELETE FROM friends WHERE owner_id = $1 AND pair_tag = ANY($2)";
const PUT_HOLD: &str = "INSERT INTO friend_holds AS h (pair_tag, until_day, tag_v) VALUES ($1, $2, $3) \
     ON CONFLICT (pair_tag) DO UPDATE SET until_day = GREATEST(h.until_day, EXCLUDED.until_day)";
pub(crate) const LIST_FRIENDS: &str = "SELECT pair_tag, friend_sealed, tag_v, since_day FROM friends \
     WHERE owner_id = $1 AND ($2::date IS NULL OR since_day < $2 OR (since_day = $2 AND pair_tag > $3)) \
     ORDER BY since_day DESC, pair_tag LIMIT $4";
pub(crate) const LIST_REQUESTS: &str = "SELECT pair_tag, party_sealed, tag_v, created_day FROM friend_requests \
     WHERE owner_id = $1 AND direction = $2 AND expires_day > CURRENT_DATE \
     AND ($3::date IS NULL OR created_day < $3 OR (created_day = $3 AND pair_tag > $4)) \
     ORDER BY created_day DESC, pair_tag LIMIT $5";
const EVERY_FRIEND: &str = "SELECT pair_tag, friend_sealed, tag_v FROM friends WHERE owner_id = $1 \
     ORDER BY since_day DESC, pair_tag LIMIT $2";
const EVERY_REQUEST: &str =
    "SELECT pair_tag, party_sealed, tag_v FROM friend_requests WHERE owner_id = $1 LIMIT $2";
const GROUP_ADDS: &str = "SELECT user_id, group_adds FROM friend_settings WHERE user_id = ANY($1)";
const DROP_OTHER_SIDE: &str = "DELETE FROM friends WHERE owner_id = $1 AND pair_tag = ANY($2)";
const DROP_OTHER_REQUEST: &str =
    "DELETE FROM friend_requests WHERE owner_id = $1 AND pair_tag = $2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FriendItem {
    pub user: UserId,
    pub since_day: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestItem {
    pub user: UserId,
    pub created_day: Date,
}

#[derive(Debug, Clone, Copy)]
struct Person {
    usable: bool,
    joined: OffsetDateTime,
}

type TaggedRow = (Vec<u8>, Vec<u8>, i16, Date);
type SealedRow = (Vec<u8>, Vec<u8>, i16);

async fn people(
    conn: &mut PgConnection,
    a: UserId,
    b: UserId,
) -> StoreResult<(Option<Person>, Option<Person>)> {
    let rows: Vec<(uuid::Uuid, bool, OffsetDateTime)> = sqlx::query_as(PEOPLE)
        .bind(vec![a.0, b.0])
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let find = |user: UserId| {
        rows.iter().find(|row| row.0 == user.0).map(|row| Person {
            usable: row.1,
            joined: row.2,
        })
    };
    Ok((find(a), find(b)))
}

async fn lock_pair(conn: &mut PgConnection, a: UserId, b: UserId) -> StoreResult<()> {
    let (first, second) = if a.0 < b.0 { (a, b) } else { (b, a) };
    db::xact_lock_for(conn, FRIEND_LOCK, first.0).await?;
    if first != second {
        db::xact_lock_for(conn, FRIEND_LOCK, second.0).await?;
    }
    Ok(())
}

pub(crate) async fn settings_of(conn: &mut PgConnection, user: UserId) -> StoreResult<Settings> {
    let row: Option<(String, String, bool)> = sqlx::query_as(SETTINGS)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match row {
        None => Ok(Settings::DEFAULT),
        Some((requests, list, group_adds)) => Ok(Settings {
            requests: Requests::parse(&requests).map_err(|_| db::corrupt_row("friend settings"))?,
            list: ListVisibility::parse(&list).map_err(|_| db::corrupt_row("friend settings"))?,
            group_adds,
        }),
    }
}

async fn exists(
    conn: &mut PgConnection,
    sql: &'static str,
    owner: UserId,
    tags: &[Vec<u8>],
) -> StoreResult<bool> {
    sqlx::query_scalar(sql)
        .bind(owner.0)
        .bind(tags)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn are_friends(
    conn: &mut PgConnection,
    tags: &TagSet,
    a: UserId,
    b: UserId,
) -> StoreResult<bool> {
    if a == b {
        return Ok(false);
    }
    exists(conn, IS_FRIEND, a, &friend_tags(tags, a, b)).await
}

async fn has_request(
    conn: &mut PgConnection,
    tags: &TagSet,
    owner: UserId,
    requester: UserId,
    target: UserId,
    direction: &'static str,
) -> StoreResult<bool> {
    sqlx::query_scalar(HAS_REQUEST)
        .bind(owner.0)
        .bind(request_tags(tags, requester, target))
        .bind(direction)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn count(conn: &mut PgConnection, sql: &'static str, owner: UserId) -> StoreResult<i64> {
    sqlx::query_scalar(sql)
        .bind(owner.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn follows(conn: &mut PgConnection, fan: UserId, target: UserId) -> StoreResult<bool> {
    sqlx::query_scalar(FOLLOWS)
        .bind(fan.0)
        .bind(target.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn state_between(
    conn: &mut PgConnection,
    tags: &TagSet,
    me: UserId,
    other: UserId,
) -> StoreResult<State> {
    if are_friends(conn, tags, me, other).await? {
        return Ok(State::Friends);
    }
    if has_request(conn, tags, me, other, me, "in").await? {
        return Ok(State::Received);
    }
    if has_request(conn, tags, me, me, other, "out").await? {
        return Ok(State::Sent);
    }
    Ok(State::None)
}

async fn welcome(
    conn: &mut PgConnection,
    tags: &TagSet,
    social: &SocialKeys,
    requester: UserId,
    target: UserId,
) -> StoreResult<bool> {
    let (Some(me), Some(them)) = people(conn, requester, target).await? else {
        return Ok(false);
    };
    if !me.usable || !them.usable || requester == target {
        return Ok(false);
    }
    if crate::social::blocks::blocked_either(conn, social, requester, target).await? {
        return Ok(false);
    }
    let allowed = match settings_of(conn, target).await?.requests {
        Requests::Everyone => true,
        Requests::Following => follows(conn, target, requester).await?,
        Requests::Nobody => false,
    };
    if !allowed {
        return Ok(false);
    }
    Ok(!sqlx::query_scalar::<_, bool>(HELD)
        .bind(request_tags(tags, requester, target))
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?)
}

async fn within_limits(
    conn: &mut PgConnection,
    requester: UserId,
    now: OffsetDateTime,
) -> StoreResult<bool> {
    let (Some(me), _) = people(conn, requester, requester).await? else {
        return Ok(false);
    };
    if count(conn, COUNT_PENDING, requester).await? >= PENDING_MAX
        || count(conn, COUNT_FRIENDS, requester).await? >= FRIENDS_MAX
    {
        return Ok(false);
    }
    let young = now - me.joined < time::Duration::days(NEW_ACCOUNT_DAYS);
    let cap = if young {
        NEW_ACCOUNT_REQUESTS_PER_DAY
    } else {
        REQUESTS_PER_DAY
    };
    let used: Option<i16> = sqlx::query_scalar(DAILY)
        .bind(requester.0)
        .bind(now.date())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(used.unwrap_or(0) < cap)
}

async fn put_request(
    store: &crate::Store,
    conn: &mut PgConnection,
    tags: &TagSet,
    requester: UserId,
    target: UserId,
    today: Date,
) -> StoreResult<()> {
    let tag = request_tag(tags.current(), requester, target);
    let tag_v = tags.current_v();
    let expires = day_after(today, REQUEST_DAYS)?;
    for (owner, party, direction) in [(requester, target, "out"), (target, requester, "in")] {
        let dek = social_key(store, conn, owner).await?;
        let sealed = seal_user(&dek, Sealed::Party, owner, &tag, tag_v, party)?;
        sqlx::query(PUT_REQUEST)
            .bind(owner.0)
            .bind(tag.as_slice())
            .bind(&sealed)
            .bind(direction)
            .bind(today)
            .bind(expires)
            .bind(tag_v)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

async fn drop_requests(
    conn: &mut PgConnection,
    tags: &TagSet,
    requester: UserId,
    target: UserId,
) -> StoreResult<u64> {
    let request = request_tags(tags, requester, target);
    let mut dropped = 0;
    for owner in [requester, target] {
        dropped += sqlx::query(DROP_REQUESTS)
            .bind(owner.0)
            .bind(&request)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
    }
    withdraw(conn, target, &notice_keys(tags, requester, target)).await?;
    Ok(dropped)
}

async fn befriend(
    store: &crate::Store,
    conn: &mut PgConnection,
    tags: &TagSet,
    a: UserId,
    b: UserId,
    today: Date,
) -> StoreResult<bool> {
    if count(conn, COUNT_FRIENDS, a).await? >= FRIENDS_MAX
        || count(conn, COUNT_FRIENDS, b).await? >= FRIENDS_MAX
    {
        return Ok(false);
    }
    drop_requests(conn, tags, a, b).await?;
    drop_requests(conn, tags, b, a).await?;
    let tag_v = tags.current_v();
    for (owner, other) in [(a, b), (b, a)] {
        let tag = friend_tag(tags.current(), owner, other);
        let dek = social_key(store, conn, owner).await?;
        let sealed = seal_user(&dek, Sealed::Friend, owner, &tag, tag_v, other)?;
        sqlx::query(PUT_FRIEND)
            .bind(owner.0)
            .bind(tag.as_slice())
            .bind(&sealed)
            .bind(today)
            .bind(tag_v)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(true)
}

pub(crate) async fn unfriend(
    conn: &mut PgConnection,
    tags: &TagSet,
    a: UserId,
    b: UserId,
) -> StoreResult<u64> {
    let mut removed = 0;
    for (owner, other) in [(a, b), (b, a)] {
        removed += sqlx::query(DROP_FRIENDS)
            .bind(owner.0)
            .bind(friend_tags(tags, owner, other))
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
    }
    Ok(removed)
}

pub async fn on_block(
    conn: &mut PgConnection,
    store: &crate::Store,
    blocker: UserId,
    target: UserId,
) -> StoreResult<()> {
    if blocker == target {
        return Ok(());
    }
    let tags = store.keys().tag_set().await?;
    let removed = unfriend(conn, &tags, blocker, target).await?;
    drop_requests(conn, &tags, blocker, target).await?;
    drop_requests(conn, &tags, target, blocker).await?;
    metrics::counter!("doxland_core_friends_total", "op" => "block", "outcome" => if removed > 0 { "ended" } else { "none" })
        .increment(1);
    Ok(())
}

pub async fn erase(
    store: &crate::Store,
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<u64> {
    let tags = store.keys().tag_set().await?;
    let Some(dek) = store
        .keys()
        .object_key(
            conn,
            doxland_seal::Domain::SOCIAL,
            &user.0.hyphenated().to_string(),
        )
        .await?
    else {
        return Ok(0);
    };
    let friends: Vec<SealedRow> = sqlx::query_as(EVERY_FRIEND)
        .bind(user.0)
        .bind(FRIENDS_MAX)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut touched = 0;
    for (tag, sealed, tag_v) in friends {
        let other = open_user(&dek, Sealed::Friend, user, &tag, tag_v, &sealed)?;
        touched += sqlx::query(DROP_OTHER_SIDE)
            .bind(other.0)
            .bind(friend_tags(&tags, other, user))
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
    }
    let requests: Vec<SealedRow> = sqlx::query_as(EVERY_REQUEST)
        .bind(user.0)
        .bind(PENDING_MAX.saturating_mul(10))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    for (tag, sealed, tag_v) in requests {
        let other = open_user(&dek, Sealed::Party, user, &tag, tag_v, &sealed)?;
        touched += sqlx::query(DROP_OTHER_REQUEST)
            .bind(other.0)
            .bind(&tag)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
        if let Some(key) = withdraw_key(super::NOTICE_PREFIX, &tag) {
            withdraw(conn, other, &[key]).await?;
        }
    }
    metrics::counter!("doxland_core_friends_total", "op" => "erase", "outcome" => "ok")
        .increment(1);
    Ok(touched)
}

fn after_day(page: &PageRequest) -> StoreResult<(Option<Date>, Option<Vec<u8>>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => {
            let tag = hex::decode(&keyset.id).map_err(|_| InvalidValue("cursor"))?;
            let at = keyset.at.to_offset(time::UtcOffset::UTC);
            if tag.len() != 32 || at.time() != Time::MIDNIGHT || hex::encode(&tag) != keyset.id {
                return Err(StoreError::Invalid(InvalidValue("cursor")));
            }
            Ok((Some(at.date()), Some(tag)))
        }
    }
}

fn keyset(day: Date, tag: &[u8]) -> Keyset {
    Keyset {
        at: day.midnight().assume_utc(),
        id: hex::encode(tag),
    }
}

fn page_limit(page: &PageRequest) -> usize {
    usize::try_from(page.limit.clamp(1, PAGE_MAX)).unwrap_or(1)
}

impl Friends<'_> {
    pub async fn settings(&self, user: UserId) -> StoreResult<Settings> {
        self.store()
            .timed("friends.settings", async {
                let mut conn = self.store().acquire().await?;
                settings_of(&mut conn, user).await
            })
            .await
    }

    pub async fn put_settings(&self, user: UserId, settings: Settings) -> StoreResult<Settings> {
        self.store()
            .timed("friends.settings_put", async {
                let mut conn = self.store().acquire().await?;
                let saved: Option<(String, String, bool)> = sqlx::query_as(PUT_SETTINGS)
                    .bind(user.0)
                    .bind(settings.requests.as_str())
                    .bind(settings.list.as_str())
                    .bind(settings.group_adds)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let Some((requests, list, group_adds)) = saved else {
                    return Err(refused(Refusal::NotFound));
                };
                metrics::counter!("doxland_core_friends_total", "op" => "settings", "outcome" => "ok")
                    .increment(1);
                Ok(Settings {
                    requests: Requests::parse(&requests)
                        .map_err(|_| db::corrupt_row("friend settings"))?,
                    list: ListVisibility::parse(&list)
                        .map_err(|_| db::corrupt_row("friend settings"))?,
                    group_adds,
                })
            })
            .await
    }

    pub async fn act(&self, me: UserId, other: UserId, action: Action) -> StoreResult<State> {
        if me == other {
            return Err(refused(match action {
                Action::Request => Refusal::CannotRequest,
                _ => Refusal::NotFound,
            }));
        }
        let op = action.as_str();
        let result = self
            .store()
            .timed("friends.act", async {
                let tags = self.store().keys().tag_set().await?;
                let social = self.store().social_keys().await?;
                let mut tx = self.store().begin().await?;
                lock_pair(&mut tx, me, other).await?;
                let now = OffsetDateTime::now_utc();
                let today = now.date();
                let state = match action {
                    Action::Request => {
                        self.request(&mut tx, &tags, &social, me, other, now)
                            .await?
                    }
                    Action::Accept => {
                        if !has_request(&mut tx, &tags, me, other, me, "in").await? {
                            return Err(refused(Refusal::NotFound));
                        }
                        if !self
                            .accept(&mut tx, &tags, &social, me, other, today)
                            .await?
                        {
                            return Err(refused(Refusal::CannotRequest));
                        }
                        State::Friends
                    }
                    Action::Decline => {
                        if !has_request(&mut tx, &tags, me, other, me, "in").await? {
                            return Err(refused(Refusal::NotFound));
                        }
                        sqlx::query(DROP_REQUEST)
                            .bind(me.0)
                            .bind(request_tags(&tags, other, me))
                            .bind("in")
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                        sqlx::query(PUT_HOLD)
                            .bind(request_tag(tags.current(), other, me).as_slice())
                            .bind(day_after(today, HOLD_DAYS)?)
                            .bind(tags.current_v())
                            .execute(&mut *tx)
                            .await
                            .map_err(db::db)?;
                        withdraw(&mut tx, me, &notice_keys(&tags, other, me)).await?;
                        state_between(&mut tx, &tags, me, other).await?
                    }
                    Action::Cancel => {
                        if drop_requests(&mut tx, &tags, me, other).await? == 0 {
                            return Err(refused(Refusal::NotFound));
                        }
                        state_between(&mut tx, &tags, me, other).await?
                    }
                    Action::Remove => {
                        if unfriend(&mut tx, &tags, me, other).await? == 0 {
                            return Err(refused(Refusal::NotFound));
                        }
                        State::None
                    }
                };
                tx.commit().await.map_err(db::db)?;
                Ok(state)
            })
            .await;
        let outcome = match &result {
            Ok(state) => state.as_str(),
            Err(StoreError::Friend(error)) => error.refusal().code(),
            Err(_) => "error",
        };
        metrics::counter!("doxland_core_friends_total", "op" => op, "outcome" => outcome)
            .increment(1);
        result
    }

    async fn request(
        &self,
        tx: &mut PgConnection,
        tags: &TagSet,
        social: &SocialKeys,
        me: UserId,
        other: UserId,
        now: OffsetDateTime,
    ) -> StoreResult<State> {
        match state_between(tx, tags, me, other).await? {
            State::Friends => return Ok(State::Friends),
            State::Sent => return Ok(State::Sent),
            State::Received => {
                if self.accept(tx, tags, social, me, other, now.date()).await? {
                    return Ok(State::Friends);
                }
                return Err(refused(Refusal::CannotRequest));
            }
            State::None => {}
        }
        if !welcome(tx, tags, social, me, other).await? || !within_limits(tx, me, now).await? {
            return Err(refused(Refusal::CannotRequest));
        }
        put_request(self.store(), tx, tags, me, other, now.date()).await?;
        sqlx::query(COUNT_DAY)
            .bind(me.0)
            .bind(now.date())
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        let key = withdraw_key(
            super::NOTICE_PREFIX,
            &request_tag(tags.current(), me, other),
        );
        notify_sealed(
            self.store(),
            tx,
            other,
            NotificationType::FriendRequest,
            me,
            key,
        )
        .await?;
        Ok(State::Sent)
    }

    async fn accept(
        &self,
        tx: &mut PgConnection,
        tags: &TagSet,
        social: &SocialKeys,
        me: UserId,
        requester: UserId,
        today: Date,
    ) -> StoreResult<bool> {
        let (Some(mine), Some(theirs)) = people(tx, me, requester).await? else {
            return Ok(false);
        };
        if !mine.usable
            || !theirs.usable
            || crate::social::blocks::blocked_either(tx, social, me, requester).await?
        {
            return Ok(false);
        }
        if !befriend(self.store(), tx, tags, me, requester, today).await? {
            return Ok(false);
        }
        notify_sealed(
            self.store(),
            tx,
            requester,
            NotificationType::FriendAccepted,
            me,
            None,
        )
        .await?;
        Ok(true)
    }

    pub async fn relation(&self, viewer: Option<UserId>, owner: UserId) -> StoreResult<Relation> {
        self.store()
            .timed("friends.relation", async {
                let tags = self.store().keys().tag_set().await?;
                let social = self.store().social_keys().await?;
                let mut conn = self.store().acquire().await?;
                let settings = settings_of(&mut conn, owner).await?;
                let (state, can_request, friend) = match viewer {
                    Some(viewer) if viewer != owner => {
                        let state = state_between(&mut conn, &tags, viewer, owner).await?;
                        let can = state == State::None
                            && welcome(&mut conn, &tags, &social, viewer, owner).await?;
                        (state, can, state == State::Friends)
                    }
                    _ => (State::None, false, false),
                };
                let own = viewer == Some(owner);
                let blocked = match viewer {
                    Some(viewer) if !own => {
                        crate::social::blocks::blocked_either(&mut conn, &social, viewer, owner)
                            .await?
                    }
                    _ => false,
                };
                let list_visible = !blocked
                    && (own
                        || settings.list == ListVisibility::Everyone
                        || (settings.list == ListVisibility::Friends && friend));
                let count = if list_visible {
                    Some(count(&mut conn, COUNT_FRIENDS, owner).await?)
                } else {
                    None
                };
                Ok(Relation {
                    state,
                    can_request,
                    list_visible,
                    count,
                })
            })
            .await
    }

    pub async fn are_friends(&self, a: UserId, b: UserId) -> StoreResult<bool> {
        self.store()
            .timed("friends.are", async {
                let tags = self.store().keys().tag_set().await?;
                let mut conn = self.store().acquire().await?;
                are_friends(&mut conn, &tags, a, b).await
            })
            .await
    }

    pub async fn list(
        &self,
        viewer: Option<UserId>,
        owner: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<FriendItem>> {
        if viewer != Some(owner) && !self.relation(viewer, owner).await?.list_visible {
            return Err(refused(Refusal::NotFound));
        }
        let limit = page_limit(page);
        let (day, tag) = after_day(page)?;
        self.store()
            .timed("friends.list", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<TaggedRow> = sqlx::query_as(LIST_FRIENDS)
                    .bind(owner.0)
                    .bind(day)
                    .bind(tag)
                    .bind(db::fetch_limit(limit))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let dek = social_key(self.store(), &mut conn, owner).await?;
                let mut items = Vec::with_capacity(rows.len());
                let mut keys = Vec::with_capacity(rows.len());
                for (tag, sealed, tag_v, since_day) in &rows {
                    let user = open_user(&dek, Sealed::Friend, owner, tag, *tag_v, sealed)?;
                    items.push(FriendItem {
                        user,
                        since_day: *since_day,
                    });
                    keys.push(keyset(*since_day, tag));
                }
                Ok(paged(items, keys, limit))
            })
            .await
    }

    pub async fn requests(
        &self,
        owner: UserId,
        incoming: bool,
        page: &PageRequest,
    ) -> StoreResult<Page<RequestItem>> {
        let limit = page_limit(page);
        let (day, tag) = after_day(page)?;
        self.store()
            .timed(
                if incoming {
                    "friends.requests_in"
                } else {
                    "friends.requests_out"
                },
                async {
                    let mut conn = self.store().acquire().await?;
                    let rows: Vec<TaggedRow> = sqlx::query_as(LIST_REQUESTS)
                        .bind(owner.0)
                        .bind(if incoming { "in" } else { "out" })
                        .bind(day)
                        .bind(tag)
                        .bind(db::fetch_limit(limit))
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?;
                    let dek = social_key(self.store(), &mut conn, owner).await?;
                    let mut items = Vec::with_capacity(rows.len());
                    let mut keys = Vec::with_capacity(rows.len());
                    for (tag, sealed, tag_v, created_day) in &rows {
                        let user = open_user(&dek, Sealed::Party, owner, tag, *tag_v, sealed)?;
                        items.push(RequestItem {
                            user,
                            created_day: *created_day,
                        });
                        keys.push(keyset(*created_day, tag));
                    }
                    Ok(paged(items, keys, limit))
                },
            )
            .await
    }
}

pub(crate) async fn group_adds_of(
    conn: &mut PgConnection,
    users: &[UserId],
) -> StoreResult<HashMap<UserId, bool>> {
    let ids: Vec<uuid::Uuid> = users.iter().map(|user| user.0).collect();
    let rows: Vec<(uuid::Uuid, bool)> = sqlx::query_as(GROUP_ADDS)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut out: HashMap<UserId, bool> = users
        .iter()
        .map(|user| (*user, Settings::DEFAULT.group_adds))
        .collect();
    out.extend(rows.into_iter().map(|(user, adds)| (UserId(user), adds)));
    Ok(out)
}

fn paged<T>(mut items: Vec<T>, mut keys: Vec<Keyset>, limit: usize) -> Page<T> {
    if items.len() > limit {
        items.truncate(limit);
        keys.truncate(limit);
        Page {
            items,
            next: keys.pop(),
        }
    } else {
        Page { items, next: None }
    }
}
