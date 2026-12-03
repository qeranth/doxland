use std::collections::{BTreeSet, HashMap};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use doxland_seal::registry::Purpose;
use serde::Serialize;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::members::{
    COPY_TABLE, CopyTarget, active, check_copies, devices_of, groups_of, load, member_of,
    open_invitee_devices, outcome, roster, start_cursors, store_copies,
};
use super::{
    ACK_MAX, COPIES_PAGE_MAX, Error, Family, GROUP_LOCK, GroupRow, Groups, KeyCopy, MESSAGE_DAYS,
    MESSAGE_MAX, MESSAGE_MIN, MESSAGES_PAGE_MAX, MemberState, PHOTOS_MAX, Refusal, SEND_KEEP_HOURS,
    copy_tags, counted, cursor_tags, gid_ref, group_key, minute, open_record, refused, seal_record,
    social_key, unique_users, user_group_tag,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::TagSet;
use crate::media::MessagePhoto;
use crate::types::{InvalidValue, UserId};

const MESSAGES_TABLE: &str = "core.group_messages";
const REPLAY: &str = "SELECT seq, group_tag FROM group_sends WHERE sending_device = $1 AND client_id = $2 \
     AND expires_at > now()";
const REPLAY_MINUTE: &str = "SELECT minute FROM group_messages WHERE group_id = $1 AND seq = $2";
const HAS_EPOCH: &str = "SELECT EXISTS (SELECT 1 FROM group_epochs WHERE group_id = $1 AND e = $2)";
const ROSTERS: &str = "SELECT user_id, roster_version FROM dm_identities WHERE user_id = ANY($1)";
const POSITION: &str = "SELECT sender_device, group_tag, e, highest_index FROM group_send_positions \
     WHERE session_id = $1 FOR UPDATE";
const PUT_POSITION: &str = "INSERT INTO group_send_positions AS p (session_id, sender_device, group_tag, e, \
     highest_index) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (session_id) DO UPDATE \
     SET highest_index = EXCLUDED.highest_index WHERE p.highest_index < EXCLUDED.highest_index";
const INSERT_MESSAGE: &str = "INSERT INTO group_messages (group_id, seq, envelope, meta, photos, minute, \
     expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7)";
const ADVANCE: &str =
    "UPDATE groups SET next_seq = $2 + 1, activity_min = $3 WHERE group_id = $1 AND next_seq = $2";
const VOLUME: &str = "INSERT INTO group_volume AS v (group_id, day, messages) VALUES ($1, $2, 1) \
     ON CONFLICT (group_id, day) DO UPDATE SET messages = LEAST(v.messages + 1, 10000000)";
const INSERT_SEND: &str = "INSERT INTO group_sends (sending_device, client_id, group_tag, seq, expires_at) \
     VALUES ($1, $2, $3, $4, $5)";
const CURSOR: &str = "SELECT cursor_tag, seq FROM group_cursors WHERE cursor_tag = ANY($1)";
const CATCH_UP: &str = "UPDATE group_cursors SET seq = $3 WHERE cursor_tag = ANY($1) AND seq = $2";
const MOVE_CURSOR: &str =
    "UPDATE group_cursors SET seq = GREATEST(seq, $2) WHERE cursor_tag = ANY($1)";
pub(crate) const FETCH: &str = "SELECT seq, envelope, meta, photos, minute FROM group_messages WHERE group_id = $1 \
     AND seq > $2 AND expires_at > now() ORDER BY seq LIMIT $3";
const PHOTOS: &str = "SELECT seq, att_id, variant FROM group_photos WHERE group_id = $1 AND seq = ANY($2) \
     AND (expires_at IS NULL OR expires_at > now()) ORDER BY seq, att_id, variant";
pub(crate) const COPIES: &str = "SELECT copy_id, e, carries_state, envelope FROM group_key_copies \
     WHERE recipient_device = $1 AND acked_at IS NULL AND expires_at > now() ORDER BY copy_id LIMIT $2";
const ACK: &str = "UPDATE group_key_copies SET acked_at = now() WHERE recipient_device = $1 \
     AND acked_at IS NULL AND copy_id = ANY($2)";
const MUTED: &str =
    "SELECT tag FROM user_groups WHERE user_id = ANY($1) AND tag = ANY($2) AND muted";
const CREW_MUTED: &str =
    "SELECT user_id FROM crew_members WHERE crew_id = $1 AND user_id = ANY($2) AND chat_muted";
const NEXT_SEQS: &str =
    "SELECT group_id, next_seq FROM groups WHERE group_id = ANY($1) AND state = 'active'";
const HOLDERS: &str = "SELECT device_id FROM group_holders WHERE group_tag = ANY($1) AND e = $2";

type MessageColumns = (i64, Vec<u8>, Vec<u8>, i16, OffsetDateTime);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSend {
    pub group_id: Uuid,
    pub sender: UserId,
    pub sender_device: Uuid,
    pub client_id: Uuid,
    pub e: i32,
    pub devices: Vec<Uuid>,
    pub excluded: Vec<UserId>,
    pub copies: Vec<KeyCopy>,
    pub dxgm: Vec<u8>,
    pub c_f: [u8; 32],
    pub session_id: [u8; 32],
    pub index: u32,
    pub photos: Vec<MessagePhoto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupDelivery {
    pub sender_user: Uuid,
    pub sender_device: Uuid,
    pub group: Uuid,
    pub family: u8,
    pub e: u32,
    pub seq: u64,
    pub minute: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentGroup {
    pub seq: i64,
    pub minute: OffsetDateTime,
    pub replayed: bool,
    pub devices: Vec<Uuid>,
    pub notices: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageItem {
    pub seq: i64,
    pub minute: OffsetDateTime,
    pub envelope: Vec<u8>,
    pub meta: Vec<u8>,
    pub photos: Vec<([u8; 16], i16)>,
    pub slots: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub items: Vec<MessageItem>,
    pub cursor: i64,
    pub last_seq: i64,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem {
    pub id: Uuid,
    pub e: i32,
    pub carries_state: bool,
    pub envelope: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyPage {
    pub items: Vec<CopyItem>,
    pub more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Unread {
    pub groups: i64,
}

#[derive(Serialize)]
struct Meta<'a> {
    c_f: &'a str,
    e: i32,
    from_device: Uuid,
    from_user: Uuid,
    index: u32,
    minute: i64,
    rt: &'a str,
    session_id: &'a str,
}

fn send_shaped(send: &GroupSend) -> bool {
    let slots = send.photos.len();
    send.e >= 1
        && !send.client_id.is_nil()
        && !send.sender_device.is_nil()
        && (MESSAGE_MIN..=MESSAGE_MAX).contains(&send.dxgm.len())
        && send.c_f.iter().any(|b| *b != 0)
        && send.session_id.iter().any(|b| *b != 0)
        && matches!(slots, 0 | 1 | 2 | 4)
        && slots <= PHOTOS_MAX
        && unique_users(&send.excluded)
        && send.devices.len() <= super::DEVICES_MAX
        && send.copies.len() <= super::DEVICES_MAX
}

async fn rosters(conn: &mut PgConnection, users: &[UserId]) -> StoreResult<StoreError> {
    let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(ROSTERS)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let found: HashMap<Uuid, i32> = rows.into_iter().collect();
    Ok(StoreError::Group(Error::DevicesChanged {
        rosters: ids.iter().map(|id| (*id, found.get(id).copied())).collect(),
    }))
}

async fn guard(conn: &mut PgConnection, tags: &TagSet, send: &GroupSend) -> StoreResult<()> {
    let found: Option<(Uuid, Vec<u8>, i32, i64)> = sqlx::query_as(POSITION)
        .bind(send.session_id.as_slice())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let index = i64::from(send.index);
    let group_tags = copy_tags(tags, send.group_id);
    if let Some((device, tag, e, highest)) = found {
        let bound = device == send.sender_device && e == send.e && group_tags.contains(&tag);
        if !bound || index <= highest {
            return Err(refused(Refusal::StateReused));
        }
    }
    sqlx::query(PUT_POSITION)
        .bind(send.session_id.as_slice())
        .bind(send.sender_device)
        .bind(
            tags.current()
                .group_copy(send.group_id.as_bytes())
                .as_slice(),
        )
        .bind(send.e)
        .bind(index)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn replayed(
    conn: &mut PgConnection,
    tags: &TagSet,
    send: &GroupSend,
) -> StoreResult<Option<SentGroup>> {
    let found: Option<(i64, Vec<u8>)> = sqlx::query_as(REPLAY)
        .bind(send.sender_device)
        .bind(send.client_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some((seq, tag)) = found else {
        return Ok(None);
    };
    if !copy_tags(tags, send.group_id).contains(&tag) {
        return Err(InvalidValue("client id").into());
    }
    let at: Option<OffsetDateTime> = sqlx::query_scalar(REPLAY_MINUTE)
        .bind(send.group_id)
        .bind(seq)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(Some(SentGroup {
        seq,
        minute: at.unwrap_or_else(|| minute(OffsetDateTime::now_utc())),
        replayed: true,
        devices: Vec::new(),
        notices: 0,
    }))
}

async fn cursor_of(
    conn: &mut PgConnection,
    tags: &TagSet,
    devices: &[Uuid],
    group: Uuid,
) -> StoreResult<Option<i64>> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(CURSOR)
        .bind(cursor_tags(tags, devices, group))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(rows.into_iter().map(|(_, seq)| seq).max())
}

async fn muted_users(
    conn: &mut PgConnection,
    tags: &TagSet,
    users: &[UserId],
    group: Uuid,
) -> StoreResult<BTreeSet<UserId>> {
    let mut wanted = Vec::with_capacity(users.len() * 2);
    let mut owners = Vec::with_capacity(users.len() * 2);
    for user in users {
        for tag in tags.every(|ids| user_group_tag(ids, *user, group)) {
            wanted.push(tag);
            owners.push(*user);
        }
    }
    let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    let found: Vec<Vec<u8>> = sqlx::query_scalar(MUTED)
        .bind(&ids)
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(wanted
        .iter()
        .zip(owners)
        .filter(|(tag, _)| found.contains(tag))
        .map(|(_, user)| user)
        .collect())
}

async fn recipients_of(
    store: &crate::Store,
    tx: &mut PgConnection,
    row: &GroupRow,
    send: &GroupSend,
) -> StoreResult<(Vec<UserId>, HashMap<Uuid, UserId>)> {
    let people = roster(store, tx, row).await?;
    let members: Vec<UserId> = people
        .iter()
        .filter(|m| m.state == MemberState::Member)
        .map(|m| m.user)
        .collect();
    if send
        .excluded
        .iter()
        .any(|user| !members.contains(user) || *user == send.sender)
    {
        return Err(rosters(tx, &members).await?);
    }
    let recipients: Vec<UserId> = members
        .iter()
        .filter(|user| !send.excluded.contains(user))
        .copied()
        .collect();
    let mut owners: HashMap<Uuid, UserId> =
        devices_of(tx, &recipients).await?.into_iter().collect();
    let wanted: BTreeSet<Uuid> = owners
        .keys()
        .filter(|device| **device != send.sender_device)
        .copied()
        .collect();
    let claimed: BTreeSet<Uuid> = send.devices.iter().copied().collect();
    if wanted != claimed || claimed.len() != send.devices.len() {
        return Err(rosters(tx, &recipients).await?);
    }
    let invitees = open_invitee_devices(tx, &people, send.sender).await?;
    check_copies(
        &send.copies,
        &wanted,
        &invitees.keys().copied().collect(),
        false,
    )?;
    owners.extend(invitees);
    Ok((recipients, owners))
}

fn meta_of(
    row: &GroupRow,
    send: &GroupSend,
    seq: i64,
    at: OffsetDateTime,
    tag: &(dyn Fn(&GroupDelivery) -> [u8; 32] + Sync),
) -> StoreResult<Vec<u8>> {
    let delivery = GroupDelivery {
        sender_user: send.sender.0,
        sender_device: send.sender_device,
        group: row.group_id,
        family: row.family.byte(),
        e: u32::try_from(send.e).map_err(|_| InvalidValue("epoch"))?,
        seq: u64::try_from(seq).map_err(|_| db::corrupt_row("seq"))?,
        minute: u64::try_from(at.unix_timestamp()).map_err(|_| db::corrupt_row("minute"))?,
    };
    let c_f = URL_SAFE_NO_PAD.encode(send.c_f);
    let rt = URL_SAFE_NO_PAD.encode(tag(&delivery));
    let session = URL_SAFE_NO_PAD.encode(send.session_id);
    Ok(serde_json::to_vec(&Meta {
        c_f: &c_f,
        e: send.e,
        from_device: send.sender_device,
        from_user: send.sender.0,
        index: send.index,
        minute: at.unix_timestamp(),
        rt: &rt,
        session_id: &session,
    })
    .map_err(|_| InvalidValue("meta"))?)
}

async fn muted_of(
    tx: &mut PgConnection,
    tags: &TagSet,
    row: &GroupRow,
    others: &[UserId],
) -> StoreResult<BTreeSet<UserId>> {
    match row.crew_id {
        None => muted_users(tx, tags, others, row.group_id).await,
        Some(crew) => {
            let ids: Vec<Uuid> = others.iter().map(|user| user.0).collect();
            let found: Vec<Uuid> = sqlx::query_scalar(CREW_MUTED)
                .bind(crew)
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            Ok(found.into_iter().map(UserId).collect())
        }
    }
}

async fn record_message(
    store: &crate::Store,
    tx: &mut PgConnection,
    tags: &TagSet,
    row: &GroupRow,
    send: &GroupSend,
    meta: &[u8],
    now: OffsetDateTime,
) -> StoreResult<()> {
    let seq = row.next_seq;
    let at = minute(now);
    let expires = now + Duration::days(MESSAGE_DAYS);
    let dek = group_key(store, tx, row.group_id).await?;
    let message_row = format!("{}/{seq}", gid_ref(row.group_id));
    let envelope = seal_record(
        &dek,
        Purpose::GROUP_MESSAGE,
        MESSAGES_TABLE,
        "envelope",
        &message_row,
        &send.dxgm,
    )?;
    let meta = seal_record(
        &dek,
        Purpose::GROUP_MESSAGE_META,
        MESSAGES_TABLE,
        "meta",
        &message_row,
        meta,
    )?;
    sqlx::query(INSERT_MESSAGE)
        .bind(row.group_id)
        .bind(seq)
        .bind(&envelope)
        .bind(&meta)
        .bind(i16::try_from(send.photos.len()).map_err(|_| InvalidValue("photos"))?)
        .bind(at)
        .bind(expires)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    if !send.photos.is_empty() {
        crate::media::bind_group_photos(
            store,
            tx,
            row.group_id,
            seq,
            send.sender,
            &send.photos,
            Some(expires),
        )
        .await?;
    }
    let moved = sqlx::query(ADVANCE)
        .bind(row.group_id)
        .bind(seq)
        .bind(at)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?
        .rows_affected();
    if moved != 1 {
        return Err(refused(Refusal::EpochConflict));
    }
    sqlx::query(VOLUME)
        .bind(row.group_id)
        .bind(now.date())
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    sqlx::query(INSERT_SEND)
        .bind(send.sender_device)
        .bind(send.client_id)
        .bind(
            tags.current()
                .group_copy(row.group_id.as_bytes())
                .as_slice(),
        )
        .bind(seq)
        .bind(now + Duration::hours(SEND_KEEP_HOURS))
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    Ok(())
}

impl Groups<'_> {
    pub async fn send(
        &self,
        send: &GroupSend,
        tag: &(dyn Fn(&GroupDelivery) -> [u8; 32] + Sync),
    ) -> StoreResult<SentGroup> {
        if !send_shaped(send) {
            return Err(InvalidValue("group message").into());
        }
        let result = self
            .store()
            .timed("groups.send", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let now = OffsetDateTime::now_utc();
                let mut tx = store.begin().await?;
                crate::dm::own_device(&mut tx, send.sender, send.sender_device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                if let Some(done) = replayed(&mut tx, &tags, send).await? {
                    tx.commit().await.map_err(db::db)?;
                    return Ok(done);
                }
                db::xact_lock_for(&mut tx, GROUP_LOCK, send.group_id).await?;
                let row = active(&mut tx, send.group_id, true).await?;
                let me = member_of(&mut tx, &tags, &row, send.sender).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                let has_epoch: bool = sqlx::query_scalar(HAS_EPOCH)
                    .bind(row.group_id)
                    .bind(row.epoch)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                if row.rotation_due || !has_epoch || send.e != row.epoch {
                    return Err(refused(Refusal::RotationDue));
                }
                let (recipients, owners) = recipients_of(store, &mut tx, &row, send).await?;
                guard(&mut tx, &tags, send).await?;
                let seq = row.next_seq;
                let at = minute(now);
                let meta = meta_of(&row, send, seq, at, tag)?;
                record_message(store, &mut tx, &tags, &row, send, &meta, now).await?;
                store_copies(
                    store,
                    &mut tx,
                    &tags,
                    &CopyTarget {
                        group: row.group_id,
                        epoch: row.epoch,
                        sender: send.sender_device,
                        owners: &owners,
                    },
                    &send.copies,
                )
                .await?;
                sqlx::query(CATCH_UP)
                    .bind(cursor_tags(&tags, &[send.sender_device], row.group_id))
                    .bind(seq - 1)
                    .bind(seq)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let others: Vec<UserId> = recipients
                    .iter()
                    .filter(|user| **user != send.sender)
                    .copied()
                    .collect();
                let muted = muted_of(&mut tx, &tags, &row, &others).await?;
                let listeners: Vec<UserId> = others
                    .into_iter()
                    .filter(|user| !muted.contains(user))
                    .collect();
                let notices =
                    crate::social::notifications::group_notices(&mut tx, &listeners, now).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(SentGroup {
                    seq,
                    minute: at,
                    replayed: false,
                    devices: owners
                        .iter()
                        .filter(|(device, user)| {
                            !muted.contains(user) || **device == send.sender_device
                        })
                        .map(|(device, _)| *device)
                        .collect(),
                    notices,
                })
            })
            .await;
        counted("send", outcome(&result));
        result
    }

    pub async fn messages(
        &self,
        user: UserId,
        device: Uuid,
        group: Uuid,
        after: Option<i64>,
        limit: i64,
    ) -> StoreResult<MessagePage> {
        if after.is_some_and(|seq| seq < 0) {
            return Err(InvalidValue("after").into());
        }
        let limit = limit.clamp(1, MESSAGES_PAGE_MAX);
        self.store()
            .timed("groups.messages", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                crate::dm::own_device(&mut tx, user, device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                let row = active(&mut tx, group, false).await?;
                let me = member_of(&mut tx, &tags, &row, user).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                let cursor = if let Some(seq) = cursor_of(&mut tx, &tags, &[device], group).await? {
                    seq
                } else {
                    start_cursors(&mut tx, &tags, &[device], group, row.last_seq()).await?;
                    row.last_seq()
                };
                let rows: Vec<MessageColumns> = sqlx::query_as(FETCH)
                    .bind(group)
                    .bind(after.map_or(cursor, |seq| seq.max(cursor)))
                    .bind(limit + 1)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit;
                let rows: Vec<_> = rows
                    .into_iter()
                    .take(usize::try_from(limit).unwrap_or(0))
                    .collect();
                let dek = group_key(store, &mut tx, group).await?;
                let seqs: Vec<i64> = rows.iter().map(|row| row.0).collect();
                let photos: Vec<(i64, Vec<u8>, i16)> = if rows.iter().any(|row| row.3 > 0) {
                    sqlx::query_as(PHOTOS)
                        .bind(group)
                        .bind(&seqs)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(db::db)?
                } else {
                    Vec::new()
                };
                let gid = gid_ref(group);
                let mut items = Vec::with_capacity(rows.len());
                for (seq, envelope, meta, slots, at) in rows {
                    let message_row = format!("{gid}/{seq}");
                    let mut attached = Vec::new();
                    for (_, att, variant) in photos.iter().filter(|photo| photo.0 == seq) {
                        attached.push((
                            <[u8; 16]>::try_from(att.as_slice())
                                .map_err(|_| db::corrupt_row("att id"))?,
                            *variant,
                        ));
                    }
                    items.push(MessageItem {
                        seq,
                        minute: at,
                        envelope: open_record(
                            &dek,
                            Purpose::GROUP_MESSAGE,
                            MESSAGES_TABLE,
                            "envelope",
                            &message_row,
                            &envelope,
                        )?,
                        meta: open_record(
                            &dek,
                            Purpose::GROUP_MESSAGE_META,
                            MESSAGES_TABLE,
                            "meta",
                            &message_row,
                            &meta,
                        )?,
                        photos: attached,
                        slots,
                    });
                }
                tx.commit().await.map_err(db::db)?;
                Ok(MessagePage {
                    items,
                    cursor,
                    last_seq: row.last_seq(),
                    more,
                })
            })
            .await
    }

    pub async fn move_cursor(
        &self,
        user: UserId,
        device: Uuid,
        group: Uuid,
        seq: i64,
    ) -> StoreResult<i64> {
        if seq < 0 {
            return Err(InvalidValue("seq").into());
        }
        self.store()
            .timed("groups.cursor", async {
                let tags = self.store().keys().tag_set().await?;
                let mut tx = self.store().begin().await?;
                crate::dm::own_device(&mut tx, user, device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                let row = active(&mut tx, group, false).await?;
                let me = member_of(&mut tx, &tags, &row, user).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                let target = seq.min(row.last_seq());
                if cursor_of(&mut tx, &tags, &[device], group).await?.is_none() {
                    start_cursors(&mut tx, &tags, &[device], group, target).await?;
                }
                sqlx::query(MOVE_CURSOR)
                    .bind(cursor_tags(&tags, &[device], group))
                    .bind(target)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let now_at = cursor_of(&mut tx, &tags, &[device], group)
                    .await?
                    .unwrap_or(target);
                tx.commit().await.map_err(db::db)?;
                Ok(now_at)
            })
            .await
    }

    pub async fn copies(&self, user: UserId, device: Uuid, limit: i64) -> StoreResult<CopyPage> {
        let limit = limit.clamp(1, COPIES_PAGE_MAX);
        self.store()
            .timed("groups.copies", async {
                let store = self.store();
                let mut conn = store.acquire().await?;
                crate::dm::own_device(&mut conn, user, device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                let rows: Vec<(Uuid, i32, bool, Vec<u8>)> = sqlx::query_as(COPIES)
                    .bind(device)
                    .bind(limit + 1)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit;
                if rows.is_empty() {
                    return Ok(CopyPage {
                        items: Vec::new(),
                        more,
                    });
                }
                let dek = social_key(store, &mut conn, user).await?;
                let mut items = Vec::with_capacity(rows.len());
                for (id, e, carries_state, sealed) in
                    rows.into_iter().take(usize::try_from(limit).unwrap_or(0))
                {
                    let row = format!("{}/{}", device.hyphenated(), id.hyphenated());
                    items.push(CopyItem {
                        id,
                        e,
                        carries_state,
                        envelope: open_record(
                            &dek,
                            Purpose::GROUP_KEY_COPY,
                            COPY_TABLE,
                            "envelope",
                            &row,
                            &sealed,
                        )?,
                    });
                }
                Ok(CopyPage { items, more })
            })
            .await
    }

    pub async fn ack_copies(&self, user: UserId, device: Uuid, ids: &[Uuid]) -> StoreResult<u64> {
        if ids.is_empty() || ids.len() > ACK_MAX || ids.iter().any(Uuid::is_nil) {
            return Err(InvalidValue("ids").into());
        }
        self.store()
            .timed("groups.ack", async {
                let mut conn = self.store().acquire().await?;
                crate::dm::own_device(&mut conn, user, device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                Ok(sqlx::query(ACK)
                    .bind(device)
                    .bind(ids)
                    .execute(&mut *conn)
                    .await
                    .map_err(db::db)?
                    .rows_affected())
            })
            .await
    }

    pub async fn unread(&self, user: UserId) -> StoreResult<Unread> {
        self.unread_detail(user).await.map(|(unread, _)| unread)
    }

    pub async fn unread_detail(&self, user: UserId) -> StoreResult<(Unread, HashMap<Uuid, bool>)> {
        self.store()
            .timed("groups.unread", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut conn = store.acquire().await?;
                let groups: Vec<Uuid> = groups_of(store, &mut conn, user)
                    .await?
                    .into_iter()
                    .filter(|(_, state, muted)| *state == MemberState::Member && !muted)
                    .map(|(group, _, _)| group)
                    .collect();
                if groups.is_empty() {
                    return Ok((Unread::default(), HashMap::new()));
                }
                let devices: Vec<Uuid> = devices_of(&mut conn, &[user])
                    .await?
                    .into_iter()
                    .map(|(device, _)| device)
                    .collect();
                let heads: Vec<(Uuid, i64)> = sqlx::query_as(NEXT_SEQS)
                    .bind(&groups)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let mut wanted = Vec::new();
                let mut owners = Vec::new();
                for (group, _) in &heads {
                    for tag in cursor_tags(&tags, &devices, *group) {
                        wanted.push(tag);
                        owners.push(*group);
                    }
                }
                let rows: Vec<(Vec<u8>, i64)> = if wanted.is_empty() {
                    Vec::new()
                } else {
                    sqlx::query_as(CURSOR)
                        .bind(&wanted)
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?
                };
                let found: HashMap<Vec<u8>, i64> = rows.into_iter().collect();
                let mut seen: HashMap<Uuid, i64> = HashMap::new();
                for (tag, group) in wanted.iter().zip(owners) {
                    if let Some(seq) = found.get(tag) {
                        let best = seen.entry(group).or_insert(0);
                        *best = (*best).max(*seq);
                    }
                }
                let detail: HashMap<Uuid, bool> = heads
                    .iter()
                    .map(|(group, next)| (*group, seen.get(group).copied().unwrap_or(0) < next - 1))
                    .collect();
                let count = detail.values().filter(|unread| **unread).count();
                Ok((
                    Unread {
                        groups: i64::try_from(count).unwrap_or(i64::MAX),
                    },
                    detail,
                ))
            })
            .await
    }

    pub async fn lacking(
        &self,
        user: UserId,
        group: Uuid,
        excluded: &[UserId],
    ) -> StoreResult<Vec<(Uuid, UserId)>> {
        self.store()
            .timed("groups.lacking", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut conn = store.acquire().await?;
                let Some(row) = load(&mut conn, group, false)
                    .await?
                    .filter(GroupRow::active)
                else {
                    return Err(refused(Refusal::NotFound));
                };
                let me = member_of(&mut conn, &tags, &row, user).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) || row.family != Family::Group
                {
                    return Err(refused(Refusal::NotFound));
                }
                let members: Vec<UserId> = roster(store, &mut conn, &row)
                    .await?
                    .into_iter()
                    .filter(|m| m.state == MemberState::Member && !excluded.contains(&m.user))
                    .map(|m| m.user)
                    .collect();
                let holders: Vec<Uuid> = sqlx::query_scalar(HOLDERS)
                    .bind(copy_tags(&tags, group))
                    .bind(row.epoch)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(devices_of(&mut conn, &members)
                    .await?
                    .into_iter()
                    .filter(|(device, _)| !holders.contains(device))
                    .collect())
            })
            .await
    }
}
