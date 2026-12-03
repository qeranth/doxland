use doxland_seal::Domain;
use sqlx::PgConnection;
use uuid::Uuid;

use super::members::{devices_of, drop_children, forget_devices, start_cursors};
use super::{Groups, Refusal, copy_tags, counted, gid_ref, refused};
use crate::db;
use crate::error::StoreResult;
use crate::keys::TagSet;
use crate::types::UserId;

pub(crate) const CHAT: &str = "SELECT group_id FROM groups WHERE crew_id = $1 AND state = 'active'";
const OPEN: &str = "INSERT INTO groups (family, crew_id, members, admins, rotation_due) \
     SELECT 2, c.crew_id, (SELECT count(*) FROM crew_members m WHERE m.crew_id = c.crew_id), \
     (SELECT count(*) FROM crew_members m WHERE m.crew_id = c.crew_id AND m.role = 'admin'), true \
     FROM crews c WHERE c.crew_id = $1 ON CONFLICT (crew_id) DO NOTHING RETURNING group_id";
const SYNC: &str = "UPDATE groups SET \
     members = (SELECT count(*) FROM crew_members m WHERE m.crew_id = $1), \
     admins = (SELECT count(*) FROM crew_members m WHERE m.crew_id = $1 AND m.role = 'admin'), \
     rotation_due = rotation_due OR $2, \
     activity_min = CASE WHEN $2 THEN date_trunc('minute', now()) ELSE activity_min END \
     WHERE crew_id = $1 AND state = 'active' RETURNING group_id, next_seq - 1";
const ENDED: &str = "UPDATE groups SET state = 'deleted', ended_at = now(), rotation_due = false, \
     succession_due = false, members = 0, admins = 0, tags_left = true WHERE group_id = $1";
pub(crate) const TAGS_LEFT: &str =
    "SELECT group_id FROM groups WHERE tags_left ORDER BY group_id LIMIT $1";
const TAGS_DONE: &str = "UPDATE groups SET tags_left = false WHERE group_id = $1";
const TAGGED: [&str; 4] = [
    "DELETE FROM group_key_copies WHERE group_tag = ANY($1)",
    "DELETE FROM group_send_positions WHERE group_tag = ANY($1)",
    "DELETE FROM group_sends WHERE group_tag = ANY($1)",
    "DELETE FROM group_holders WHERE group_tag = ANY($1)",
];
const BANNED_COPIES: &str = "DELETE FROM group_key_copies WHERE recipient_device IN \
     (SELECT device_id FROM dm_devices WHERE user_id = $1)";
pub const TAGS_LEFT_BATCH: i64 = 200;

pub(crate) async fn chat_of(conn: &mut PgConnection, crew: Uuid) -> StoreResult<Option<Uuid>> {
    sqlx::query_scalar(CHAT)
        .bind(crew)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn open(conn: &mut PgConnection, crew: Uuid) -> StoreResult<Uuid> {
    if let Some(found) = chat_of(conn, crew).await? {
        return Ok(found);
    }
    let created: Option<Uuid> = sqlx::query_scalar(OPEN)
        .bind(crew)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if created.is_some() {
        counted("crew_chat", "opened");
    }
    match created {
        Some(group) => Ok(group),
        None => chat_of(conn, crew)
            .await?
            .ok_or_else(|| refused(Refusal::NotFound)),
    }
}

pub(crate) async fn changed(
    conn: &mut PgConnection,
    crew: Uuid,
    due: bool,
) -> StoreResult<Option<(Uuid, i64)>> {
    let found: Option<(Uuid, i64)> = sqlx::query_as(SYNC)
        .bind(crew)
        .bind(due)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if due && found.is_some() {
        counted("crew_chat", "due");
    }
    Ok(found)
}

async fn devices(conn: &mut PgConnection, user: UserId) -> StoreResult<Vec<Uuid>> {
    Ok(devices_of(conn, &[user])
        .await?
        .into_iter()
        .map(|(device, _)| device)
        .collect())
}

pub(crate) async fn joined(
    conn: &mut PgConnection,
    tags: &TagSet,
    crew: Uuid,
    user: UserId,
) -> StoreResult<()> {
    let Some((chat, last)) = changed(conn, crew, true).await? else {
        return Ok(());
    };
    let own = devices(conn, user).await?;
    forget_devices(conn, tags, &own, chat).await?;
    start_cursors(conn, tags, &own, chat, last).await
}

pub(crate) async fn departed(
    conn: &mut PgConnection,
    tags: Option<&TagSet>,
    crew: Uuid,
    user: UserId,
) -> StoreResult<()> {
    let Some((chat, _)) = changed(conn, crew, true).await? else {
        return Ok(());
    };
    if let Some(tags) = tags {
        let own = devices(conn, user).await?;
        forget_devices(conn, tags, &own, chat).await?;
    }
    Ok(())
}

pub(crate) async fn dissolve(conn: &mut PgConnection, crew: Uuid) -> StoreResult<bool> {
    let Some(chat) = chat_of(conn, crew).await? else {
        return Ok(false);
    };
    crate::media::drop_group_photos(conn, chat).await?;
    drop_children(conn, chat).await?;
    crate::keys::shred(conn, Domain::GROUP, &[gid_ref(chat).as_str()]).await?;
    sqlx::query(ENDED)
        .bind(chat)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    counted("end", "crew_dissolved");
    Ok(true)
}

pub(crate) async fn banned(conn: &mut PgConnection, user: UserId) -> StoreResult<u64> {
    Ok(sqlx::query(BANNED_COPIES)
        .bind(user.0)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected())
}

pub(crate) async fn drop_tagged(
    conn: &mut PgConnection,
    tags: &TagSet,
    group: Uuid,
) -> StoreResult<u64> {
    let group_tags = copy_tags(tags, group);
    let mut dropped = 0;
    for sql in TAGGED {
        dropped += sqlx::query(sql)
            .bind(&group_tags)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?
            .rows_affected();
    }
    Ok(dropped)
}

impl Groups<'_> {
    pub async fn crew_chat(&self, crew: Uuid) -> StoreResult<Uuid> {
        self.store()
            .timed("groups.crew_chat", async {
                let mut tx = self.store().begin().await?;
                let chat = open(&mut tx, crew).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(chat)
            })
            .await
    }

    pub(crate) async fn finish_tags(&self) -> StoreResult<u64> {
        let store = self.store();
        let tags = store.keys().tag_set().await?;
        let mut conn = store.acquire().await?;
        let left: Vec<Uuid> = sqlx::query_scalar(TAGS_LEFT)
            .bind(TAGS_LEFT_BATCH)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?;
        drop(conn);
        let mut dropped = 0;
        for group in left {
            let mut tx = store.begin().await?;
            dropped += drop_tagged(&mut tx, &tags, group).await?;
            sqlx::query(TAGS_DONE)
                .bind(group)
                .execute(&mut *tx)
                .await
                .map_err(db::db)?;
            tx.commit().await.map_err(db::db)?;
        }
        Ok(dropped)
    }
}
