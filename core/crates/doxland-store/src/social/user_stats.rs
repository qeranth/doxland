use std::time::Duration as StdDuration;

use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Keys;
use crate::Store;
use crate::db;
use crate::error::StoreResult;
use crate::rows::{PasteRow, metas, paste_columns};
use crate::types::{PasteMeta, UserId};

pub const STALE_AFTER: Duration = Duration::hours(1);
pub const REFRESH_BUDGET: StdDuration = StdDuration::from_millis(50);
pub const REFRESH_BATCH: i64 = 200;
pub const TOP_MAX: usize = 5;

pub(crate) const READ: &str = "SELECT pastes, views, reactions, followers, following, per_month, top, \
     dirty, computed_at FROM user_stats WHERE user_id = $1";
pub(crate) const COMPUTE: &str = "WITH mine AS (SELECT d.paste_id, d.created_at FROM discovery d \
     WHERE d.owner_id = $1), \
     months AS (SELECT generate_series(0, 11) AS back), \
     anchor AS (SELECT date_trunc('month', now() AT TIME ZONE 'UTC') AS month) \
     SELECT (SELECT count(*) FROM mine)::int4, \
     COALESCE((SELECT sum(p.views) FROM mine m JOIN pastes p ON p.id = m.paste_id), 0)::int8, \
     ((SELECT count(*) FROM paste_reactions r JOIN mine m ON m.paste_id = r.paste_id) \
      + (SELECT count(*) FROM comment_reactions r JOIN comments c ON c.id = r.comment_id \
         WHERE c.author_id = $1))::int4, \
     (SELECT count(*) FROM follows WHERE followed_id = $1)::int4, \
     (SELECT count(*) FROM follows WHERE follower_id = $1)::int4, \
     ARRAY(SELECT (SELECT count(*) FROM mine m WHERE (m.created_at AT TIME ZONE 'UTC') >= a.month \
           - make_interval(months => mo.back) AND (m.created_at AT TIME ZONE 'UTC') < a.month \
           - make_interval(months => mo.back - 1))::int4 FROM months mo CROSS JOIN anchor a \
           ORDER BY mo.back DESC), \
     ARRAY(SELECT m.paste_id FROM mine m WHERE EXISTS (SELECT 1 FROM paste_reactions r \
           WHERE r.paste_id = m.paste_id) ORDER BY (SELECT count(DISTINCT r.reactor_tag) \
           FROM paste_reactions r WHERE r.paste_id = m.paste_id AND r.weight > 0) DESC, \
           (SELECT count(DISTINCT r.reactor_tag) FROM paste_reactions r \
           WHERE r.paste_id = m.paste_id) DESC, m.created_at DESC, m.paste_id DESC LIMIT 5)";
pub(crate) const STORE: &str = "INSERT INTO user_stats AS s (user_id, pastes, views, reactions, followers, \
     following, per_month, top, dirty, computed_at) SELECT d.user_id, $2, $3, $4, $5, $6, $7, $8, \
     false, now() FROM user_directory d WHERE d.user_id = $1 ON CONFLICT (user_id) DO UPDATE SET \
     pastes = EXCLUDED.pastes, views = EXCLUDED.views, reactions = EXCLUDED.reactions, \
     followers = EXCLUDED.followers, following = EXCLUDED.following, per_month = EXCLUDED.per_month, \
     top = EXCLUDED.top, dirty = false, computed_at = now()";
pub(crate) const DIRTY: &str = "SELECT user_id FROM user_stats WHERE dirty ORDER BY computed_at, user_id \
     LIMIT $1";
pub(crate) const TOP: &str = concat!(
    "SELECT ",
    paste_columns!(),
    " FROM pastes p JOIN discovery d ON d.paste_id = p.id WHERE p.id = ANY($1) \
     AND p.status = 'active' AND (p.expires_at IS NULL OR p.expires_at > now())"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserStats {
    pub pastes: i32,
    pub views: i64,
    pub reactions: i32,
    pub followers: i32,
    pub following: i32,
    pub per_month: Vec<i32>,
    pub top: Vec<PasteMeta>,
    pub computed_at: Option<OffsetDateTime>,
}

type Computed = (i32, i64, i32, i32, i32, Vec<i32>, Vec<String>);
type Stored = (
    i32,
    i64,
    i32,
    i32,
    i32,
    Vec<i32>,
    Vec<String>,
    bool,
    OffsetDateTime,
);

async fn compute(conn: &mut PgConnection, user: UserId) -> StoreResult<Computed> {
    sqlx::query_as(COMPUTE)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn save(conn: &mut PgConnection, user: UserId, c: &Computed) -> StoreResult<()> {
    sqlx::query(STORE)
        .bind(user.0)
        .bind(c.0)
        .bind(c.1)
        .bind(c.2)
        .bind(c.3)
        .bind(c.4)
        .bind(&c.5)
        .bind(&c.6)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn refresh(conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    let computed = compute(conn, user).await?;
    save(conn, user, &computed).await
}

async fn top_metas(
    keys: &Keys,
    conn: &mut PgConnection,
    ids: &[String],
) -> StoreResult<Vec<PasteMeta>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<PasteRow> = sqlx::query_as(TOP)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut metas = metas(keys, rows).await?;
    metas.sort_by_key(|meta| ids.iter().position(|id| id == meta.id.as_str()));
    metas.truncate(TOP_MAX);
    Ok(metas)
}

async fn fresh(store: &Store, user: UserId) -> StoreResult<Option<Computed>> {
    let mut tx = store.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '50ms'")
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    match compute(&mut tx, user).await {
        Ok(computed) => {
            save(&mut tx, user, &computed).await?;
            tx.commit().await.map_err(db::db)?;
            Ok(Some(computed))
        }
        Err(error) if error.db_kind() == Some(crate::error::DbKind::Deadline) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Store {
    pub async fn user_stats(&self, user: UserId) -> StoreResult<UserStats> {
        self.timed("user_stats", async {
            let mut conn = self.acquire().await?;
            let stored: Option<Stored> = sqlx::query_as(READ)
                .bind(user.0)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            drop(conn);
            let now = OffsetDateTime::now_utc();
            let stale = stored
                .as_ref()
                .is_none_or(|s| s.7 || s.8 < now - STALE_AFTER);
            let refreshed = if stale {
                tokio::time::timeout(REFRESH_BUDGET * 4, fresh(self, user))
                    .await
                    .ok()
                    .transpose()?
                    .flatten()
            } else {
                None
            };
            let (computed, at) = match (refreshed, stored) {
                (Some(computed), _) => (computed, Some(now)),
                (None, Some(s)) => ((s.0, s.1, s.2, s.3, s.4, s.5, s.6), Some(s.8)),
                (None, None) => ((0, 0, 0, 0, 0, vec![0; 12], Vec::new()), None),
            };
            let mut conn = self.acquire().await?;
            let top = top_metas(self.keys(), &mut conn, &computed.6).await?;
            Ok(UserStats {
                pastes: computed.0,
                views: computed.1,
                reactions: computed.2,
                followers: computed.3,
                following: computed.4,
                per_month: computed.5,
                top,
                computed_at: at.filter(|at| at.year() > 2000),
            })
        })
        .await
    }

    pub async fn refresh_user_stats(&self, limit: i64) -> StoreResult<u64> {
        self.timed("refresh_user_stats", async {
            let mut conn = self.acquire().await?;
            let users: Vec<Uuid> = sqlx::query_scalar(DIRTY)
                .bind(limit.clamp(1, REFRESH_BATCH))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let mut done = 0;
            for user in users {
                refresh(&mut conn, UserId(user)).await?;
                done += 1;
            }
            Ok(done)
        })
        .await
    }
}
