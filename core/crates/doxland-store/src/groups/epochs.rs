use std::collections::{BTreeSet, HashMap};

use doxland_seal::registry::Purpose;
use sqlx::PgConnection;
use uuid::Uuid;

use super::members::{
    CopyTarget, EPOCH_TABLE, LOG_TABLE, STATE_TABLE, active, bump_window, check_copies, devices_of,
    hold, member_of, open_invitee_devices, outcome, roster, store_copies,
};
use super::{
    EPOCH_LEN, Error, Family, GROUP_LOCK, GroupRow, Groups, KeyCopy, MEMBER_LIST_MAX, MemberState,
    Membership, ROTATIONS_PER_HOUR, Refusal, Role, STATE_LEN, STATES_PER_DAY, copy_tags, counted,
    gid_ref, group_key, open_record, refused, seal_record, unique_users,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::media::MessagePhoto;
use crate::types::{InvalidValue, UserId};

const HAS_EPOCH: &str = "SELECT EXISTS (SELECT 1 FROM group_epochs WHERE group_id = $1 AND e = $2)";
const CREW_HEAD: &str = "SELECT log_head - 1 FROM crews WHERE crew_id = $1";
const INSERT_EPOCH: &str = "INSERT INTO group_epochs (group_id, e, record) VALUES ($1, $2, $3)";
const INSERT_STATE: &str =
    "INSERT INTO group_states (group_id, e, state_version, record) VALUES ($1, $2, $3, $4)";
const ROTATED: &str = "UPDATE groups SET epoch = $2, rotation_due = false, epoch_since = now(), \
     activity_min = date_trunc('minute', now()) WHERE group_id = $1";
const OLD_STATES: &str = "DELETE FROM group_states WHERE group_id = $1 AND (e < $2 - 1 OR (e = $2 AND state_version < $3))";
const OLD_HOLDERS: &str = "DELETE FROM group_holders WHERE group_tag = ANY($1) AND e < $2";
const STATE_SET: &str = "UPDATE groups SET state_version = $2, activity_min = date_trunc('minute', now()) \
     WHERE group_id = $1 AND state_version = $3";
const LOG: &str =
    "SELECT seq, entry FROM group_log WHERE group_id = $1 AND seq > $2 ORDER BY seq LIMIT $3";
const EPOCHS: &str =
    "SELECT e, record FROM group_epochs WHERE group_id = $1 AND e > $2 ORDER BY e LIMIT $3";
const LATEST_STATE: &str = "SELECT e, state_version, record FROM group_states WHERE group_id = $1 \
     ORDER BY e DESC, state_version DESC LIMIT 1";
const STATE_AT: &str = "SELECT e, state_version, record FROM group_states WHERE group_id = $1 \
     AND state_version = $2 ORDER BY e DESC LIMIT 1";
const AVATAR: &str = "SELECT att_id, variant FROM group_photos WHERE group_id = $1 AND seq = 0 \
     ORDER BY variant";
pub const LOG_PAGE_MAX: i64 = 500;
pub const EPOCH_PAGE_MAX: i64 = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRotation {
    pub group_id: Uuid,
    pub rotator: UserId,
    pub rotator_device: Uuid,
    pub e: i32,
    pub log_head: i64,
    pub record: Vec<u8>,
    pub members: Vec<UserId>,
    pub excluded: Vec<UserId>,
    pub state: Option<Vec<u8>>,
    pub devices: Vec<Uuid>,
    pub copies: Vec<KeyCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvatarChange {
    Keep,
    Remove,
    Replace(MessagePhoto),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewState {
    pub group_id: Uuid,
    pub editor: UserId,
    pub e: i32,
    pub state_version: i32,
    pub record: Vec<u8>,
    pub avatar: AvatarChange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEpoch {
    pub e: i32,
    pub record: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredState {
    pub e: i32,
    pub state_version: i32,
    pub record: Vec<u8>,
}

fn rotation_shaped(rotation: &NewRotation) -> bool {
    let mut listed = rotation.members.clone();
    listed.extend_from_slice(&rotation.excluded);
    rotation.e >= 1
        && rotation.log_head >= 0
        && !rotation.rotator_device.is_nil()
        && (EPOCH_LEN + 18..=EPOCH_LEN + MEMBER_LIST_MAX).contains(&rotation.record.len())
        && !rotation.members.is_empty()
        && rotation.members.contains(&rotation.rotator)
        && unique_users(&listed)
        && rotation
            .state
            .as_ref()
            .is_none_or(|state| state.len() == STATE_LEN)
        && rotation.devices.len() <= super::DEVICES_MAX
        && rotation.copies.len() <= 2 * super::DEVICES_MAX
}

async fn head_of(conn: &mut PgConnection, row: &GroupRow) -> StoreResult<i64> {
    match (row.family, row.crew_id) {
        (Family::Crew, Some(crew)) => sqlx::query_scalar(CREW_HEAD)
            .bind(crew)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db),
        _ => Ok(row.log_head),
    }
}

pub(crate) async fn next_epoch(conn: &mut PgConnection, row: &GroupRow) -> StoreResult<i32> {
    let present: bool = sqlx::query_scalar(HAS_EPOCH)
        .bind(row.group_id)
        .bind(row.epoch)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if present {
        row.epoch
            .checked_add(1)
            .ok_or_else(|| db::corrupt_row("epoch"))
    } else {
        Ok(row.epoch)
    }
}

pub(crate) async fn set_avatar(
    store: &crate::Store,
    conn: &mut PgConnection,
    group: Uuid,
    editor: UserId,
    change: &AvatarChange,
) -> StoreResult<u64> {
    let dropped = match change {
        AvatarChange::Keep => return Ok(0),
        AvatarChange::Remove | AvatarChange::Replace(_) => {
            crate::media::drop_group_avatar(conn, group).await?
        }
    };
    if let AvatarChange::Replace(photo) = change {
        crate::media::bind_group_photos(
            store,
            conn,
            group,
            0,
            editor,
            std::slice::from_ref(photo),
            None,
        )
        .await?;
    }
    counted(
        "avatar",
        if matches!(change, AvatarChange::Remove) {
            "removed"
        } else {
            "set"
        },
    );
    Ok(dropped)
}

async fn checked_rotation(
    store: &crate::Store,
    tx: &mut PgConnection,
    row: &GroupRow,
    rotation: &NewRotation,
) -> StoreResult<HashMap<Uuid, UserId>> {
    if next_epoch(tx, row).await? != rotation.e || head_of(tx, row).await? != rotation.log_head {
        return Err(refused(Refusal::EpochConflict));
    }
    let people = roster(store, tx, row).await?;
    let current: BTreeSet<UserId> = people
        .iter()
        .filter(|m| m.state == MemberState::Member)
        .map(|m| m.user)
        .collect();
    let listed: BTreeSet<UserId> = rotation
        .members
        .iter()
        .chain(&rotation.excluded)
        .copied()
        .collect();
    if listed != current {
        return Err(refused(Refusal::EpochConflict));
    }
    if !bump_window(tx, row.group_id, "rotations", "hour", 1, ROTATIONS_PER_HOUR).await? {
        return Err(refused(Refusal::Limit));
    }
    let mut owners: HashMap<Uuid, UserId> = devices_of(tx, &rotation.members)
        .await?
        .into_iter()
        .collect();
    let recipients: BTreeSet<Uuid> = owners
        .keys()
        .filter(|device| **device != rotation.rotator_device)
        .copied()
        .collect();
    let claimed: BTreeSet<Uuid> = rotation.devices.iter().copied().collect();
    if claimed != recipients || claimed.len() != rotation.devices.len() {
        return Err(StoreError::Group(Error::DevicesChanged {
            rosters: Vec::new(),
        }));
    }
    let invitees = open_invitee_devices(tx, &people, rotation.rotator).await?;
    check_copies(
        &rotation.copies,
        &recipients,
        &invitees.keys().copied().collect(),
        row.family == Family::Group,
    )?;
    owners.extend(invitees);
    Ok(owners)
}

async fn store_epoch(
    store: &crate::Store,
    tx: &mut PgConnection,
    row: &GroupRow,
    rotation: &NewRotation,
) -> StoreResult<()> {
    let dek = group_key(store, tx, row.group_id).await?;
    let gid = gid_ref(row.group_id);
    let record = seal_record(
        &dek,
        Purpose::GROUP_EPOCH,
        EPOCH_TABLE,
        "record",
        &format!("{gid}/{}", rotation.e),
        &rotation.record,
    )?;
    sqlx::query(INSERT_EPOCH)
        .bind(row.group_id)
        .bind(rotation.e)
        .bind(&record)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            if db::unique_violation(&error, &["group_epochs_pkey"]) {
                refused(Refusal::EpochConflict)
            } else {
                db::db(error)
            }
        })?;
    if let Some(state) = &rotation.state {
        let sealed = seal_record(
            &dek,
            Purpose::GROUP_STATE,
            STATE_TABLE,
            "record",
            &format!("{gid}/{}/{}", rotation.e, row.state_version),
            state,
        )?;
        sqlx::query(INSERT_STATE)
            .bind(row.group_id)
            .bind(rotation.e)
            .bind(row.state_version)
            .bind(&sealed)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
        sqlx::query(OLD_STATES)
            .bind(row.group_id)
            .bind(rotation.e)
            .bind(row.state_version)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

impl Groups<'_> {
    pub async fn avatar(&self, group: Uuid) -> StoreResult<Vec<([u8; 16], i16)>> {
        self.store()
            .timed("groups.avatar", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(Vec<u8>, i16)> = sqlx::query_as(AVATAR)
                    .bind(group)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                rows.into_iter()
                    .map(|(att, variant)| {
                        <[u8; 16]>::try_from(att.as_slice())
                            .map(|att| (att, variant))
                            .map_err(|_| db::corrupt_row("att id"))
                    })
                    .collect()
            })
            .await
    }

    pub async fn rotate(&self, rotation: &NewRotation) -> StoreResult<GroupRow> {
        if !rotation_shaped(rotation) {
            return Err(InvalidValue("rotation").into());
        }
        let result = self
            .store()
            .timed("groups.rotate", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, rotation.group_id).await?;
                let row = active(&mut tx, rotation.group_id, true).await?;
                crate::dm::own_device(&mut tx, rotation.rotator, rotation.rotator_device)
                    .await
                    .map_err(|_| refused(Refusal::DeviceRemoved))?;
                let me = member_of(&mut tx, &tags, &row, rotation.rotator).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                if (row.family == Family::Group) != rotation.state.is_some() {
                    return Err(InvalidValue("rotation state").into());
                }
                let owners = checked_rotation(store, &mut tx, &row, rotation).await?;
                store_epoch(store, &mut tx, &row, rotation).await?;
                store_copies(
                    store,
                    &mut tx,
                    &tags,
                    &CopyTarget {
                        group: row.group_id,
                        epoch: rotation.e,
                        sender: rotation.rotator_device,
                        owners: &owners,
                    },
                    &rotation.copies,
                )
                .await?;
                if row.family == Family::Group {
                    hold(
                        &mut tx,
                        &tags,
                        row.group_id,
                        rotation.e,
                        rotation.rotator_device,
                    )
                    .await?;
                }
                sqlx::query(OLD_HOLDERS)
                    .bind(copy_tags(&tags, row.group_id))
                    .bind(rotation.e)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                sqlx::query(ROTATED)
                    .bind(row.group_id)
                    .bind(rotation.e)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let row = active(&mut tx, row.group_id, false).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(row)
            })
            .await;
        counted("rotate", outcome(&result));
        result
    }

    pub async fn put_state(&self, state: &NewState) -> StoreResult<GroupRow> {
        if state.record.len() != STATE_LEN || state.e < 1 || state.state_version < 2 {
            return Err(InvalidValue("group state").into());
        }
        let result = self
            .store()
            .timed("groups.state_put", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, state.group_id).await?;
                let row = active(&mut tx, state.group_id, true).await?;
                if row.family != Family::Group {
                    return Err(refused(Refusal::NotFound));
                }
                let me = member_of(&mut tx, &tags, &row, state.editor).await?;
                let Some(me) = me.filter(|m| m.state == MemberState::Member) else {
                    return Err(refused(Refusal::NotFound));
                };
                if me.role < Role::Admin {
                    return Err(refused(Refusal::Forbidden));
                }
                if row.rotation_due {
                    return Err(refused(Refusal::RotationDue));
                }
                if state.e != row.epoch || state.state_version != row.state_version + 1 {
                    return Err(refused(Refusal::StateConflict));
                }
                if !bump_window(&mut tx, row.group_id, "states", "day", 1, STATES_PER_DAY).await? {
                    return Err(refused(Refusal::Limit));
                }
                let dek = group_key(store, &mut tx, row.group_id).await?;
                let sealed = seal_record(
                    &dek,
                    Purpose::GROUP_STATE,
                    STATE_TABLE,
                    "record",
                    &format!(
                        "{}/{}/{}",
                        gid_ref(row.group_id),
                        state.e,
                        state.state_version
                    ),
                    &state.record,
                )?;
                sqlx::query(INSERT_STATE)
                    .bind(row.group_id)
                    .bind(state.e)
                    .bind(state.state_version)
                    .bind(&sealed)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                let moved = sqlx::query(STATE_SET)
                    .bind(row.group_id)
                    .bind(state.state_version)
                    .bind(row.state_version)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?
                    .rows_affected();
                if moved != 1 {
                    return Err(refused(Refusal::StateConflict));
                }
                sqlx::query(OLD_STATES)
                    .bind(row.group_id)
                    .bind(state.e)
                    .bind(state.state_version)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
                set_avatar(store, &mut tx, row.group_id, state.editor, &state.avatar).await?;
                let row = active(&mut tx, row.group_id, false).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(row)
            })
            .await;
        counted("state", outcome(&result));
        result
    }

    pub async fn facts(&self, group: Uuid) -> StoreResult<(GroupRow, Vec<Membership>)> {
        self.store()
            .timed("groups.facts", async {
                let mut conn = self.store().acquire().await?;
                let row = active(&mut conn, group, false).await?;
                let people = roster(self.store(), &mut conn, &row).await?;
                Ok((row, people))
            })
            .await
    }

    pub async fn membership(
        &self,
        group: Uuid,
        user: UserId,
    ) -> StoreResult<Option<(GroupRow, Membership)>> {
        self.store()
            .timed("groups.membership", async {
                let tags = self.store().keys().tag_set().await?;
                let mut conn = self.store().acquire().await?;
                let Some(row) = super::members::load(&mut conn, group, false).await? else {
                    return Ok(None);
                };
                if !row.active() {
                    return Ok(None);
                }
                Ok(member_of(&mut conn, &tags, &row, user)
                    .await?
                    .map(|member| (row, member)))
            })
            .await
    }

    pub async fn log(
        &self,
        group: Uuid,
        after: Option<i64>,
        limit: i64,
    ) -> StoreResult<Vec<(i64, Vec<u8>)>> {
        let limit = limit.clamp(1, LOG_PAGE_MAX);
        self.store()
            .timed("groups.log", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(LOG)
                    .bind(group)
                    .bind(after.unwrap_or(-1))
                    .bind(limit)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                if rows.is_empty() {
                    return Ok(rows);
                }
                let dek = group_key(self.store(), &mut conn, group).await?;
                let gid = gid_ref(group);
                rows.into_iter()
                    .map(|(seq, sealed)| {
                        let entry = open_record(
                            &dek,
                            Purpose::GROUP_LOG,
                            LOG_TABLE,
                            "entry",
                            &format!("{gid}/{seq}"),
                            &sealed,
                        )?;
                        Ok((seq, entry))
                    })
                    .collect()
            })
            .await
    }

    pub async fn epochs(
        &self,
        group: Uuid,
        after: Option<i32>,
        limit: i64,
    ) -> StoreResult<Vec<StoredEpoch>> {
        let limit = limit.clamp(1, EPOCH_PAGE_MAX);
        self.store()
            .timed("groups.epochs", async {
                let mut conn = self.store().acquire().await?;
                let rows: Vec<(i32, Vec<u8>)> = sqlx::query_as(EPOCHS)
                    .bind(group)
                    .bind(after.unwrap_or(0))
                    .bind(limit)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                if rows.is_empty() {
                    return Ok(Vec::new());
                }
                let dek = group_key(self.store(), &mut conn, group).await?;
                let gid = gid_ref(group);
                rows.into_iter()
                    .map(|(e, sealed)| {
                        let record = open_record(
                            &dek,
                            Purpose::GROUP_EPOCH,
                            EPOCH_TABLE,
                            "record",
                            &format!("{gid}/{e}"),
                            &sealed,
                        )?;
                        Ok(StoredEpoch { e, record })
                    })
                    .collect()
            })
            .await
    }

    pub async fn state(
        &self,
        group: Uuid,
        version: Option<i32>,
    ) -> StoreResult<Option<StoredState>> {
        self.store()
            .timed("groups.state", async {
                let mut conn = self.store().acquire().await?;
                let found: Option<(i32, i32, Vec<u8>)> = match version {
                    Some(version) => sqlx::query_as(STATE_AT).bind(group).bind(version),
                    None => sqlx::query_as(LATEST_STATE).bind(group),
                }
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
                let Some((e, state_version, sealed)) = found else {
                    return Ok(None);
                };
                let dek = group_key(self.store(), &mut conn, group).await?;
                let record = open_record(
                    &dek,
                    Purpose::GROUP_STATE,
                    STATE_TABLE,
                    "record",
                    &format!("{}/{e}/{state_version}", gid_ref(group)),
                    &sealed,
                )?;
                Ok(Some(StoredState {
                    e,
                    state_version,
                    record,
                }))
            })
            .await
    }
}
