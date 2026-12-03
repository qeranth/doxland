use std::collections::HashMap;

use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Store;
use crate::channel;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::{DirectoryState, mark_dirty};
use crate::types::{FeedCause, InvalidValue, Role, UserId, Username};

pub const DIRECTORY_LOOKUP_MAX: usize = 500;
pub const DIRECTORY_VERSION_MAX: i64 = 1 << 62;

pub(crate) const CURRENT: &str =
    "SELECT state, version FROM user_directory WHERE user_id = $1 FOR UPDATE";
pub(crate) const UPSERT: &str = "INSERT INTO user_directory AS d (user_id, username, state, joined_at, \
     version, role) VALUES ($1, $2, $3, $4, $5, COALESCE($6, 'user')) ON CONFLICT (user_id) DO UPDATE SET \
     username = EXCLUDED.username, state = EXCLUDED.state, joined_at = EXCLUDED.joined_at, \
     version = EXCLUDED.version, role = COALESCE($6, d.role), updated_at = now() \
     WHERE d.version < EXCLUDED.version RETURNING d.version";
pub(crate) const VERSION: &str = "SELECT version FROM user_directory WHERE user_id = $1";
pub(crate) const UNFOLLOW_BANNED: &str = "DELETE FROM follows WHERE follower_id = $1 OR followed_id = $1 \
     RETURNING CASE WHEN follower_id = $1 THEN followed_id ELSE follower_id END";
pub(crate) const ENTRIES: &str = "SELECT user_id, username, state, joined_at FROM user_directory \
     WHERE user_id = ANY($1)";
pub(crate) const BY_NAME: &str = "SELECT user_id, username, state, joined_at FROM user_directory \
     WHERE username = $1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryPush {
    pub user_id: UserId,
    pub username: Username,
    pub state: DirectoryState,
    pub joined_at: OffsetDateTime,
    pub version: i64,
    pub role: Option<Role>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryApply {
    pub applied: bool,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub user_id: UserId,
    pub username: Username,
    pub state: DirectoryState,
    pub joined_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
pub(crate) struct EntryRow {
    user_id: Uuid,
    username: String,
    state: String,
    joined_at: OffsetDateTime,
}

impl EntryRow {
    pub(crate) fn into_entry(self) -> StoreResult<DirectoryEntry> {
        Ok(DirectoryEntry {
            user_id: UserId(self.user_id),
            username: Username::parse(&self.username).map_err(|_| db::corrupt_row("username"))?,
            state: DirectoryState::parse(&self.state)
                .map_err(|_| db::corrupt_row("directory state"))?,
            joined_at: self.joined_at,
        })
    }
}

pub(crate) async fn entries_on(
    conn: &mut PgConnection,
    users: &[UserId],
) -> StoreResult<HashMap<UserId, DirectoryEntry>> {
    let mut ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    ids.sort();
    ids.dedup();
    if ids.len() > DIRECTORY_LOOKUP_MAX {
        return Err(StoreError::Invalid(InvalidValue("users")));
    }
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<EntryRow> = sqlx::query_as(ENTRIES)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        let entry = row.into_entry()?;
        out.insert(entry.user_id, entry);
    }
    Ok(out)
}

fn check(push: &DirectoryPush) -> StoreResult<()> {
    if !(1..=DIRECTORY_VERSION_MAX).contains(&push.version) {
        return Err(StoreError::Invalid(InvalidValue("version")));
    }
    if push.joined_at > OffsetDateTime::now_utc() + time::Duration::minutes(5) {
        return Err(StoreError::Invalid(InvalidValue("joined_at")));
    }
    Ok(())
}

impl Store {
    pub async fn directory_push(&self, push: &DirectoryPush) -> StoreResult<DirectoryApply> {
        self.timed("directory_push", async {
            check(push)?;
            let mut tx = self.begin().await?;
            let before: Option<(String, i64)> = sqlx::query_as(CURRENT)
                .bind(push.user_id.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            let applied = sqlx::query_scalar::<_, i64>(UPSERT)
                .bind(push.user_id.0)
                .bind(push.username.as_str())
                .bind(push.state.as_str())
                .bind(push.joined_at)
                .bind(push.version)
                .bind(push.role.map(Role::as_str))
                .fetch_optional(&mut *tx)
                .await;
            let applied = match applied {
                Ok(applied) => applied,
                Err(error) if db::unique_violation(&error, &["user_directory_username"]) => {
                    return Err(StoreError::Conflict("duplicate"));
                }
                Err(error) => return Err(db::db(error)),
            };
            let Some(version) = applied else {
                let version: i64 = sqlx::query_scalar(VERSION)
                    .bind(push.user_id.0)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                return Ok(DirectoryApply {
                    applied: false,
                    version,
                });
            };
            let was = before
                .map(|(state, _)| DirectoryState::parse(&state))
                .transpose()
                .map_err(|_| db::corrupt_row("directory state"))?;
            if was != Some(push.state) && (was.is_some() || push.state == DirectoryState::Banned) {
                if push.state == DirectoryState::Banned {
                    let others: Vec<Uuid> = sqlx::query_scalar(UNFOLLOW_BANNED)
                        .bind(push.user_id.0)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(db::db)?;
                    let mut touched: Vec<UserId> = others.into_iter().map(UserId).collect();
                    touched.push(push.user_id);
                    mark_dirty(&mut tx, &touched).await?;
                }
                channel::append_user(&mut tx, push.user_id, FeedCause::Ban).await?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(DirectoryApply {
                applied: true,
                version,
            })
        })
        .await
    }

    pub async fn directory_entries(
        &self,
        users: &[UserId],
    ) -> StoreResult<HashMap<UserId, DirectoryEntry>> {
        self.timed("directory_entries", async {
            let mut conn = self.acquire().await?;
            entries_on(&mut conn, users).await
        })
        .await
    }

    pub async fn directory_by_name(&self, name: &str) -> StoreResult<Option<DirectoryEntry>> {
        self.timed("directory_by_name", async {
            let Ok(name) = Username::parse(name) else {
                return Ok(None);
            };
            let mut conn = self.acquire().await?;
            let row: Option<EntryRow> = sqlx::query_as(BY_NAME)
                .bind(name.as_str())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            row.map(EntryRow::into_entry).transpose()
        })
        .await
    }
}
