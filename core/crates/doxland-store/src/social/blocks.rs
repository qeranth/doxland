use std::collections::HashSet;

use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::social::directory::entries_on;
use crate::social::follows::RelatedUser;
use crate::social::{BLOCK_TARGET, DIRECTORY_LOCK, IdSealer, SealPlace, SocialKeys, mark_dirty};
use crate::types::{InvalidValue, Keyset, Page, PageRequest, UserId};

pub const BLOCKS_MAX: i64 = 1000;

pub(crate) const ANY_TAG: &str = "SELECT pair_tag FROM blocks WHERE pair_tag = ANY($1)";
pub(crate) const COUNT: &str = "SELECT count(*) FROM blocks WHERE blocker_id = $1";
pub(crate) const INSERT: &str = "INSERT INTO blocks (pair_tag, blocker_id, blocked_sealed, tag_v) \
     VALUES ($1, $2, $3, $4) ON CONFLICT (pair_tag) DO NOTHING";
pub(crate) const DELETE: &str = "DELETE FROM blocks WHERE blocker_id = $1 AND pair_tag = ANY($2)";
pub(crate) const UNFOLLOW_PAIR: &str = "DELETE FROM follows WHERE (follower_id = $1 AND followed_id = $2) \
     OR (follower_id = $2 AND followed_id = $1)";
pub(crate) const LIST: &str = "SELECT pair_tag, blocked_sealed, tag_v, created_at FROM blocks \
     WHERE blocker_id = $1 AND ($2::timestamptz IS NULL OR (created_at, pair_tag) < ($2, $3::bytea)) \
     ORDER BY created_at DESC, pair_tag DESC LIMIT $4";
pub(crate) const USER_EXISTS: &str =
    "SELECT EXISTS (SELECT 1 FROM user_directory WHERE user_id = $1)";

pub(crate) fn place(blocker: UserId, pair: &[u8; 32], version: u16) -> (String, u32) {
    (
        format!("{}/{}", blocker.0.hyphenated(), hex::encode(pair)),
        u32::from(version),
    )
}

pub(crate) async fn existing_tags(
    conn: &mut PgConnection,
    tags: &[Vec<u8>],
) -> StoreResult<HashSet<Vec<u8>>> {
    if tags.is_empty() {
        return Ok(HashSet::new());
    }
    let found: Vec<Vec<u8>> = sqlx::query_scalar(ANY_TAG)
        .bind(tags)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(found.into_iter().collect())
}

pub(crate) async fn blocked_by(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    blocker: UserId,
    actor: UserId,
) -> StoreResult<bool> {
    if blocker == actor {
        return Ok(false);
    }
    let tags: Vec<Vec<u8>> = keys
        .all()
        .iter()
        .map(|k| k.block_pair(blocker, actor).to_vec())
        .collect();
    Ok(!existing_tags(conn, &tags).await?.is_empty())
}

pub(crate) async fn blocked_either(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    a: UserId,
    b: UserId,
) -> StoreResult<bool> {
    if a == b {
        return Ok(false);
    }
    let mut tags = Vec::with_capacity(keys.all().len() * 2);
    for k in keys.all() {
        tags.push(k.block_pair(a, b).to_vec());
        tags.push(k.block_pair(b, a).to_vec());
    }
    Ok(!existing_tags(conn, &tags).await?.is_empty())
}

pub(crate) async fn blockers_of(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    candidates: &[UserId],
    actor: UserId,
) -> StoreResult<HashSet<UserId>> {
    let mut tags = Vec::new();
    let mut owners = Vec::new();
    for candidate in candidates.iter().filter(|c| **c != actor) {
        for k in keys.all() {
            tags.push(k.block_pair(*candidate, actor).to_vec());
            owners.push(*candidate);
        }
    }
    let found = existing_tags(conn, &tags).await?;
    Ok(tags
        .iter()
        .zip(owners)
        .filter(|(tag, _)| found.contains(*tag))
        .map(|(_, owner)| owner)
        .collect())
}

pub(crate) async fn blocked_by_viewer(
    conn: &mut PgConnection,
    keys: &SocialKeys,
    viewer: UserId,
    others: &[UserId],
) -> StoreResult<HashSet<UserId>> {
    let mut tags = Vec::new();
    let mut targets = Vec::new();
    for other in others.iter().filter(|o| **o != viewer) {
        for k in keys.all() {
            tags.push(k.block_pair(viewer, *other).to_vec());
            targets.push(*other);
        }
    }
    let found = existing_tags(conn, &tags).await?;
    Ok(tags
        .iter()
        .zip(targets)
        .filter(|(tag, _)| found.contains(*tag))
        .map(|(_, target)| target)
        .collect())
}

fn after(page: &PageRequest) -> StoreResult<(Option<OffsetDateTime>, Option<Vec<u8>>)> {
    match &page.after {
        None => Ok((None, None)),
        Some(keyset) => {
            let tag = hex::decode(&keyset.id).map_err(|_| InvalidValue("cursor"))?;
            if tag.len() != 32 {
                return Err(StoreError::Invalid(InvalidValue("cursor")));
            }
            Ok((Some(keyset.at), Some(tag)))
        }
    }
}

type BlockRow = (Vec<u8>, Vec<u8>, i16, OffsetDateTime);

impl Store {
    pub async fn block_user(
        &self,
        keys: &SocialKeys,
        sealer: &IdSealer,
        blocker: UserId,
        target: UserId,
        on: bool,
    ) -> StoreResult<bool> {
        self.timed("block_user", async {
            if blocker == target {
                return Err(StoreError::Field {
                    field: "user_id",
                    code: "self",
                });
            }
            let mut tx = self.begin().await?;
            db::xact_lock_for(&mut tx, DIRECTORY_LOCK, blocker.0).await?;
            let exists: bool = sqlx::query_scalar(USER_EXISTS)
                .bind(target.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if !exists {
                return Err(StoreError::NotFound);
            }
            let tags: Vec<Vec<u8>> = keys
                .all()
                .iter()
                .map(|k| k.block_pair(blocker, target).to_vec())
                .collect();
            if !on {
                sqlx::query(DELETE)
                    .bind(blocker.0)
                    .bind(&tags)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                tx.commit().await.map_err(db::db)?;
                return Ok(false);
            }
            if !existing_tags(&mut tx, &tags).await?.is_empty() {
                tx.commit().await.map_err(db::db)?;
                return Ok(true);
            }
            let count: i64 = sqlx::query_scalar(COUNT)
                .bind(blocker.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if count >= BLOCKS_MAX {
                return Err(StoreError::Conflict("block_limit"));
            }
            let current = keys.current();
            let pair = current.block_pair(blocker, target);
            let (row, version) = place(blocker, &pair, current.version());
            let record = sealer.seal(
                &SealPlace {
                    purpose: BLOCK_TARGET,
                    table: "core.blocks",
                    column: "blocked_sealed",
                    row: &row,
                    version,
                },
                target.0,
            )?;
            sqlx::query(INSERT)
                .bind(pair.as_slice())
                .bind(blocker.0)
                .bind(&record)
                .bind(current.tag_v())
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            sqlx::query(UNFOLLOW_PAIR)
                .bind(blocker.0)
                .bind(target.0)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            mark_dirty(&mut tx, &[blocker, target]).await?;
            crate::dm::close_pair(&mut tx, blocker, target).await?;
            crate::crews::on_block(&mut tx, blocker, target).await?;
            crate::friends::on_block(&mut tx, self, blocker, target).await?;
            tx.commit().await.map_err(db::db)?;
            Ok(true)
        })
        .await
    }

    pub async fn blocks_of(
        &self,
        sealer: &IdSealer,
        blocker: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<RelatedUser>> {
        self.timed("blocks_of", async {
            let limit = db::limit(page.limit);
            let (at, tag) = after(page)?;
            let mut conn = self.acquire().await?;
            let rows: Vec<BlockRow> = sqlx::query_as(LIST)
                .bind(blocker.0)
                .bind(at)
                .bind(tag)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let more = rows.len() > limit;
            let rows: Vec<BlockRow> = rows.into_iter().take(limit).collect();
            let next = if more {
                rows.last().map(|(tag, _, _, at)| Keyset {
                    at: *at,
                    id: hex::encode(tag),
                })
            } else {
                None
            };
            let mut opened = Vec::with_capacity(rows.len());
            for (tag, sealed, version, since) in rows {
                let pair: [u8; 32] = tag
                    .as_slice()
                    .try_into()
                    .map_err(|_| db::corrupt_row("pair tag"))?;
                let version = u16::try_from(version).map_err(|_| db::corrupt_row("tag version"))?;
                let (row, version) = place(blocker, &pair, version);
                let target = sealer.open(
                    &SealPlace {
                        purpose: BLOCK_TARGET,
                        table: "core.blocks",
                        column: "blocked_sealed",
                        row: &row,
                        version,
                    },
                    &sealed,
                )?;
                opened.push((UserId(target), since));
            }
            let ids: Vec<UserId> = opened.iter().map(|(user, _)| *user).collect();
            let entries = entries_on(&mut conn, &ids).await?;
            let items = opened
                .into_iter()
                .filter_map(|(user, since)| {
                    entries.get(&user).map(|entry| RelatedUser {
                        user_id: user,
                        username: entry.username.clone(),
                        since,
                    })
                })
                .collect();
            Ok(Page { items, next })
        })
        .await
    }

    pub async fn has_blocked(
        &self,
        keys: &SocialKeys,
        blocker: UserId,
        other: UserId,
    ) -> StoreResult<bool> {
        self.timed("has_blocked", async {
            let mut conn = self.acquire().await?;
            blocked_by(&mut conn, keys, blocker, other).await
        })
        .await
    }
}
