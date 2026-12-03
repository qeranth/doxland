use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::blocks::{blocked_by, blocked_either};
use crate::social::discovery::DISCOVERABLE_SET;
use crate::social::notifications::{Notice, notify};
use crate::social::{
    DIRECTORY_LOCK, NotificationType, SocialKeys, active_ban, active_user, mark_dirty,
};
use crate::types::{Page, PageRequest, UserId, Username};

pub const FOLLOWS_MAX: i64 = 2000;
pub const FANOUT_DAILY: i64 = 20;
pub const FANOUT_PASTES: i64 = 20;

pub(crate) const TARGET_ACTIVE: &str = concat!(
    "SELECT d.state = 'active' AND NOT ",
    active_ban!("d.user_id"),
    " FROM user_directory d WHERE d.user_id = $1 FOR SHARE"
);
pub(crate) const COUNT_FOLLOWING: &str = "SELECT count(*) FROM follows WHERE follower_id = $1";
pub(crate) const INSERT: &str = "INSERT INTO follows (follower_id, followed_id) VALUES ($1, $2) \
     ON CONFLICT DO NOTHING";
pub(crate) const DELETE: &str = "DELETE FROM follows WHERE follower_id = $1 AND followed_id = $2";
pub(crate) const EXISTS: &str =
    "SELECT EXISTS (SELECT 1 FROM follows WHERE follower_id = $1 AND followed_id = $2)";
pub(crate) const FOLLOWERS: &str = "SELECT count(*) FROM follows WHERE followed_id = $1";
pub(crate) const NOTICED: &str = "INSERT INTO follow_notices AS f (follower_id, followed_id) \
     VALUES ($1, $2) ON CONFLICT (follower_id, followed_id) DO UPDATE SET notified_at = now() \
     WHERE f.notified_at <= now() - interval '30 days' RETURNING notified_at";
pub(crate) const LIST_FOLLOWERS: &str = "SELECT f.follower_id, d.username, f.created_at FROM follows f \
     JOIN user_directory d ON d.user_id = f.follower_id WHERE f.followed_id = $1 \
     AND ($2::timestamptz IS NULL OR (f.created_at, f.follower_id) < ($2, $3::uuid)) \
     ORDER BY f.created_at DESC, f.follower_id DESC LIMIT $4";
pub(crate) const LIST_FOLLOWING: &str = "SELECT f.followed_id, d.username, f.created_at FROM follows f \
     JOIN user_directory d ON d.user_id = f.followed_id WHERE f.follower_id = $1 \
     AND ($2::timestamptz IS NULL OR (f.created_at, f.followed_id) < ($2, $3::uuid)) \
     ORDER BY f.created_at DESC, f.followed_id DESC LIMIT $4";

pub(crate) const FANOUT_PENDING: &str = "SELECT paste_id, owner_id, after_id FROM social_fanout \
     WHERE done_at IS NULL ORDER BY queued_at, paste_id LIMIT $1 FOR UPDATE SKIP LOCKED";
pub(crate) const FANOUT_FOLLOWERS: &str = "SELECT follower_id FROM follows WHERE followed_id = $1 \
     AND ($2::uuid IS NULL OR follower_id > $2) ORDER BY follower_id LIMIT $3";
pub(crate) const FANOUT_TODAY: &str = "SELECT count(*) FROM notifications WHERE user_id = $1 \
     AND type = 'following_paste' AND created_at >= $2";
pub(crate) const FANOUT_ADVANCE: &str = "UPDATE social_fanout SET after_id = $2, \
     done_at = CASE WHEN $3 THEN now() END WHERE paste_id = $1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FollowState {
    pub following: bool,
    pub followers: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relation {
    pub following: bool,
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedUser {
    pub user_id: UserId,
    pub username: Username,
    pub since: OffsetDateTime,
}

async fn followers_of(conn: &mut PgConnection, user: UserId) -> StoreResult<i64> {
    sqlx::query_scalar(FOLLOWERS)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

fn related(rows: Vec<(Uuid, String, OffsetDateTime)>) -> StoreResult<Vec<RelatedUser>> {
    rows.into_iter()
        .map(|(user, name, since)| {
            Ok(RelatedUser {
                user_id: UserId(user),
                username: Username::parse(&name).map_err(|_| db::corrupt_row("username"))?,
                since,
            })
        })
        .collect()
}

impl Store {
    pub async fn follow(
        &self,
        keys: &SocialKeys,
        follower: UserId,
        target: UserId,
        on: bool,
    ) -> StoreResult<FollowState> {
        self.timed("follow", async {
            if follower == target {
                return Err(StoreError::Field {
                    field: "user_id",
                    code: "self",
                });
            }
            let mut tx = self.begin().await?;
            db::xact_lock_for(&mut tx, DIRECTORY_LOCK, follower.0).await?;
            let reachable: Option<bool> = sqlx::query_scalar(TARGET_ACTIVE)
                .bind(target.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            if on && reachable != Some(true) {
                return Err(StoreError::NotFound);
            }
            if !on {
                sqlx::query(DELETE)
                    .bind(follower.0)
                    .bind(target.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                mark_dirty(&mut tx, &[follower, target]).await?;
                let followers = followers_of(&mut tx, target).await?;
                tx.commit().await.map_err(db::db)?;
                return Ok(FollowState {
                    following: false,
                    followers,
                });
            }
            if !active_user(&mut tx, follower).await? {
                return Err(StoreError::Refused("banned"));
            }
            if blocked_either(&mut tx, keys, follower, target).await? {
                return Err(StoreError::Refused("blocked"));
            }
            let already: bool = sqlx::query_scalar(EXISTS)
                .bind(follower.0)
                .bind(target.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if !already {
                let count: i64 = sqlx::query_scalar(COUNT_FOLLOWING)
                    .bind(follower.0)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if count >= FOLLOWS_MAX {
                    return Err(StoreError::Conflict("follow_limit"));
                }
                sqlx::query(INSERT)
                    .bind(follower.0)
                    .bind(target.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                mark_dirty(&mut tx, &[follower, target]).await?;
                let noticed: Option<OffsetDateTime> = sqlx::query_scalar(NOTICED)
                    .bind(follower.0)
                    .bind(target.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if noticed.is_some() {
                    let mut notice = Notice::new(target, NotificationType::Follow);
                    notice.actor = Some(follower);
                    notify(&mut tx, notice).await?;
                }
            }
            let followers = followers_of(&mut tx, target).await?;
            tx.commit().await.map_err(db::db)?;
            Ok(FollowState {
                following: true,
                followers,
            })
        })
        .await
    }

    pub async fn fanout_following(&self, budget: i64) -> StoreResult<u64> {
        self.timed("fanout_following", async {
            let mut tx = self.begin().await?;
            let pending: Vec<(String, Uuid, Option<Uuid>)> = sqlx::query_as(FANOUT_PENDING)
                .bind(FANOUT_PASTES)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let ids: Vec<&str> = pending.iter().map(|(paste, _, _)| paste.as_str()).collect();
            let present: Vec<String> = sqlx::query_scalar(DISCOVERABLE_SET)
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let today = OffsetDateTime::now_utc().date().midnight().assume_utc();
            let day = today.date().to_string().replace('-', "");
            let mut left = budget.max(1);
            let mut sent = 0;
            for (paste, owner, after) in pending {
                if left <= 0 {
                    break;
                }
                let listed = present.contains(&paste);
                let followers: Vec<Uuid> = if listed {
                    sqlx::query_scalar(FANOUT_FOLLOWERS)
                        .bind(owner)
                        .bind(after)
                        .bind(left)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(db::db)?
                } else {
                    Vec::new()
                };
                for follower in &followers {
                    let follower = UserId(*follower);
                    let count: i64 = sqlx::query_scalar(FANOUT_TODAY)
                        .bind(follower.0)
                        .bind(today)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    let mut notice = if count >= FANOUT_DAILY {
                        let mut more = Notice::new(follower, NotificationType::FollowingMore);
                        more.group = Some(format!("following_more:{day}"));
                        more
                    } else {
                        let mut one = Notice::new(follower, NotificationType::FollowingPaste);
                        one.paste_id = Some(paste.clone());
                        one
                    };
                    notice.actor = Some(UserId(owner));
                    if notify(&mut tx, notice).await?.is_some() {
                        sent += 1;
                    }
                }
                let fetched = i64::try_from(followers.len()).unwrap_or(i64::MAX);
                let done = !listed || fetched < left;
                left -= fetched;
                sqlx::query(FANOUT_ADVANCE)
                    .bind(&paste)
                    .bind(followers.last().copied().or(after))
                    .bind(done)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(sent)
        })
        .await
    }

    pub async fn followers(
        &self,
        user: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<RelatedUser>> {
        self.timed("followers", self.related_page(LIST_FOLLOWERS, user, page))
            .await
    }

    pub async fn following(
        &self,
        user: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<RelatedUser>> {
        self.timed("following", self.related_page(LIST_FOLLOWING, user, page))
            .await
    }

    async fn related_page(
        &self,
        sql: &'static str,
        user: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<RelatedUser>> {
        let limit = db::limit(page.limit);
        let (at, after) = db::after_uuid(page)?;
        let mut conn = self.acquire().await?;
        let rows: Vec<(Uuid, String, OffsetDateTime)> = sqlx::query_as(sql)
            .bind(user.0)
            .bind(at)
            .bind(after)
            .bind(db::fetch_limit(limit))
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        Ok(db::page(related(rows)?, limit, |r: &RelatedUser| {
            crate::rows::uuid_keyset(r.since, r.user_id.0)
        }))
    }

    pub async fn relation(
        &self,
        keys: &SocialKeys,
        viewer: UserId,
        other: UserId,
    ) -> StoreResult<Relation> {
        self.timed("relation", async {
            let mut conn = self.acquire().await?;
            let following: bool = sqlx::query_scalar(EXISTS)
                .bind(viewer.0)
                .bind(other.0)
                .fetch_one(&mut *conn)
                .await
                .map_err(db::db)?;
            let blocked = blocked_by(&mut conn, keys, viewer, other).await?;
            Ok(Relation { following, blocked })
        })
        .await
    }
}
