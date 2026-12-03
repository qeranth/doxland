use std::collections::{BTreeSet, HashMap};

use doxland_seal::registry::Purpose;
use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{
    CHANGES_PER_HOUR, COPY_DAYS, COPY_MAX, COPY_MIN, CREATES_PER_DAY, Error, Family, GROUP_LOCK,
    GROUP_USER_LOCK, GROUPS_PER_ACCOUNT, GroupRow, GroupState, Groups, INVITE_DAYS,
    INVITES_PER_ACCOUNT_DAY, INVITES_PER_GROUP_DAY, KeyCopy, LOG_ENTRY_LEN, LOG_MAX, MEMBERS_MAX,
    MemberState, Membership, NEW_ACCOUNT_CREATES_PER_DAY, NEW_ACCOUNT_DAYS, REFUSE_DAYS, RawGroup,
    Refusal, Role, STATE_LEN, copy_tags, counted, cursor_tags, gid_ref, group_key, member_tag,
    open_member, open_ref, refused, seal_member, seal_record, seal_ref, social_key, unique_users,
    user_group_tag,
};
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::TagSet;
use crate::social::NotificationType;
use crate::social::notifications::{Notice, notify, notify_sealed};
use crate::types::{InvalidValue, UserId};
use crate::{Store, friends};

const LOAD: &str = "SELECT group_id, family, crew_id, state, epoch, rotation_due, log_head, state_version, members, \
     admins, next_seq, created_day, ended_at, activity_min, succession_due, epoch_since FROM groups WHERE group_id = $1";
const LOAD_LOCKED: &str = "SELECT group_id, family, crew_id, state, epoch, rotation_due, log_head, state_version, members, \
     admins, next_seq, created_day, ended_at, activity_min, succession_due, epoch_since FROM groups WHERE group_id = $1 \
     FOR UPDATE";
const PERSON: &str = concat!(
    "SELECT d.state = 'active' AND NOT ",
    crate::social::active_ban!("d.user_id"),
    ", d.joined_at, EXISTS (SELECT 1 FROM dm_identities i WHERE i.user_id = d.user_id) \
     FROM user_directory d WHERE d.user_id = $1"
);
const SUSPENDED: &str =
    "SELECT EXISTS (SELECT 1 FROM group_suspensions WHERE user_id = $1 AND lifted_at IS NULL)";
const MEMBER_ROWS: &str = "SELECT member_tag, member_sealed, role, state, joined_day, invite_expires, tag_v \
     FROM group_members WHERE group_id = $1";
const MEMBER_ROW: &str = "SELECT member_tag, member_sealed, role, state, joined_day, invite_expires, tag_v \
     FROM group_members WHERE group_id = $1 AND member_tag = ANY($2)";
const CREW_ROSTER: &str = "SELECT user_id, role, joined_day FROM crew_members WHERE crew_id = $1 ORDER BY joined_day, user_id";
const CREW_MEMBER: &str =
    "SELECT role, joined_day FROM crew_members WHERE crew_id = $1 AND user_id = $2";
const DEVICES: &str =
    "SELECT device_id, user_id FROM dm_devices WHERE user_id = ANY($1) ORDER BY device_id";
const OWN_GROUPS: &str = "SELECT count(*) FROM user_groups WHERE user_id = $1 AND state = 'member'";
const USER_GROUP: &str =
    "SELECT state, refused_until FROM user_groups WHERE user_id = $1 AND tag = ANY($2)";
const PUT_USER_GROUP: &str = "INSERT INTO user_groups AS u (user_id, tag, group_sealed, state, muted, \
     refused_until, tag_v) VALUES ($1, $2, $3, $4, false, $5, $6) ON CONFLICT (user_id, tag) DO UPDATE \
     SET group_sealed = EXCLUDED.group_sealed, state = EXCLUDED.state, refused_until = EXCLUDED.refused_until, \
     tag_v = EXCLUDED.tag_v, muted = CASE WHEN EXCLUDED.state = 'member' AND u.state = 'member' \
     THEN u.muted ELSE false END";
const DROP_USER_GROUP: &str = "DELETE FROM user_groups WHERE user_id = $1 AND tag = ANY($2)";
const USER_GROUP_ROWS: &str = "SELECT tag, group_sealed, state, muted, tag_v FROM user_groups \
     WHERE user_id = $1 AND state <> 'refused' LIMIT $2";
const INSERT_GROUP: &str = "INSERT INTO groups (group_id, family, epoch, log_head, state_version, members, \
     admins, next_seq) VALUES ($1, 1, 1, $2, 1, $3, 0, 1) ON CONFLICT (group_id) DO NOTHING RETURNING group_id";
const INSERT_MEMBER: &str = "INSERT INTO group_members (group_id, member_tag, member_sealed, role, state, \
     invite_expires, tag_v) VALUES ($1, $2, $3, $4, $5, $6, $7)";
const SET_MEMBER: &str = "UPDATE group_members SET role = $3, state = $4, invite_expires = $5, \
     joined_day = CASE WHEN state = 'invited' AND $4 = 'member' THEN CURRENT_DATE ELSE joined_day END \
     WHERE group_id = $1 AND member_tag = $2";
const DROP_MEMBER: &str = "DELETE FROM group_members WHERE group_id = $1 AND member_tag = ANY($2)";
const INSERT_LOG: &str = "INSERT INTO group_log (group_id, seq, entry) VALUES ($1, $2, $3)";
const INSERT_EPOCH: &str = "INSERT INTO group_epochs (group_id, e, record) VALUES ($1, $2, $3)";
const INSERT_STATE: &str =
    "INSERT INTO group_states (group_id, e, state_version, record) VALUES ($1, $2, $3, $4)";
const INSERT_COPY: &str = "INSERT INTO group_key_copies (copy_id, recipient_device, group_tag, e, \
     carries_state, envelope, expires_at) VALUES ($1, $2, $3, $4, $5, $6, $7)";
const INSERT_HOLDER: &str = "INSERT INTO group_holders (group_tag, e, device_id) VALUES ($1, $2, $3) \
     ON CONFLICT DO NOTHING";
const START_CURSORS: &str = "INSERT INTO group_cursors (cursor_tag, seq, tag_v) \
     SELECT t, $2, $3 FROM unnest($1::bytea[]) AS t ON CONFLICT (cursor_tag) DO NOTHING";
const DROP_CURSORS: &str = "DELETE FROM group_cursors WHERE cursor_tag = ANY($1)";
const DROP_PENDING: &str = "DELETE FROM group_key_copies WHERE recipient_device = ANY($1) \
     AND group_tag = ANY($2)";
const DAILY: &str = "INSERT INTO group_daily AS d (user_id, day, created, invites) VALUES ($1, CURRENT_DATE, $2, $3) \
     ON CONFLICT (user_id, day) DO UPDATE SET created = d.created + EXCLUDED.created, \
     invites = d.invites + EXCLUDED.invites \
     WHERE d.created + EXCLUDED.created <= $4 AND d.invites + EXCLUDED.invites <= $5 \
     RETURNING created";
const WINDOW: &str = "INSERT INTO group_windows AS w (group_id, kind, start, n) \
     VALUES ($1, $2, date_trunc($3, now()), $4) ON CONFLICT (group_id, kind, start) DO UPDATE \
     SET n = w.n + EXCLUDED.n WHERE w.n + EXCLUDED.n <= $5 RETURNING n";
const COUNTS: &str = "UPDATE groups SET members = $2, admins = $3, rotation_due = rotation_due OR $4, \
     activity_min = date_trunc('minute', now()) WHERE group_id = $1";
const HEAD: &str = "UPDATE groups SET log_head = $2, succession_due = succession_due AND NOT $3 \
     WHERE group_id = $1";
const DUE: &str =
    "UPDATE groups SET rotation_due = true WHERE group_id = ANY($1) AND state = 'active'";
const SUCCESSION: &str =
    "UPDATE groups SET succession_due = true, rotation_due = true WHERE group_id = $1";
const END: &str = "UPDATE groups SET state = $2, ended_at = now(), rotation_due = false, succession_due = false, \
     members = 0, admins = 0 WHERE group_id = $1";
const END_CHILDREN: [&str; 8] = [
    "DELETE FROM group_members WHERE group_id = $1",
    "DELETE FROM group_log WHERE group_id = $1",
    "DELETE FROM group_epochs WHERE group_id = $1",
    "DELETE FROM group_states WHERE group_id = $1",
    "DELETE FROM group_messages WHERE group_id = $1",
    "DELETE FROM group_windows WHERE group_id = $1",
    "DELETE FROM group_volume WHERE group_id = $1",
    "DELETE FROM group_photos WHERE group_id = $1",
];
const MUTE: &str =
    "UPDATE user_groups SET muted = $3 WHERE user_id = $1 AND tag = ANY($2) AND state = 'member'";
const SUCCESSIONS: &str = "SELECT group_id FROM groups WHERE succession_due AND state = 'active' \
     ORDER BY group_id LIMIT $1";
const CREW_OF: &str = "SELECT g.group_id, m.chat_muted FROM crew_members m \
     JOIN groups g ON g.crew_id = m.crew_id AND g.state = 'active' WHERE m.user_id = $1";
const CREW_MUTE: &str =
    "UPDATE crew_members SET chat_muted = $3 WHERE crew_id = $1 AND user_id = $2";

pub(crate) const LOG_TABLE: &str = "core.group_log";
pub(crate) const EPOCH_TABLE: &str = "core.group_epochs";
pub(crate) const STATE_TABLE: &str = "core.group_states";
pub(crate) const COPY_TABLE: &str = "core.group_key_copies";

type UserGroupColumns = (Vec<u8>, Option<Vec<u8>>, String, bool, i16);

type MemberColumns = (
    Vec<u8>,
    Vec<u8>,
    String,
    String,
    time::Date,
    Option<OffsetDateTime>,
    i16,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGroup {
    pub group_id: Uuid,
    pub creator: UserId,
    pub creator_device: Uuid,
    pub log: Vec<Vec<u8>>,
    pub adds: Vec<UserId>,
    pub state: Vec<u8>,
    pub epoch: Vec<u8>,
    pub epoch_members: Vec<UserId>,
    pub devices: Vec<Uuid>,
    pub copies: Vec<KeyCopy>,
    pub avatar: Option<crate::media::MessagePhoto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Add { subject: UserId },
    Remove { subject: UserId },
    Leave { never_again: bool },
    Role { subject: UserId, role: Role },
    Transfer { subject: UserId },
    Succeed,
    Reaffirm { subject: UserId },
    Delete,
}

impl Change {
    const fn op(self) -> &'static str {
        match self {
            Change::Add { .. } => "add",
            Change::Remove { .. } => "remove",
            Change::Leave { .. } => "leave",
            Change::Role { .. } => "role",
            Change::Transfer { .. } => "transfer",
            Change::Succeed => "succeed",
            Change::Reaffirm { .. } => "reaffirm",
            Change::Delete => "delete",
        }
    }

    const fn membership(self) -> bool {
        !matches!(
            self,
            Change::Role { .. } | Change::Transfer { .. } | Change::Delete
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogAppend {
    pub group_id: Uuid,
    pub actor: UserId,
    pub expected_head: i64,
    pub entry: Vec<u8>,
    pub change: Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Added { direct: bool },
    Removed,
    Left,
    RoleSet,
    Transferred,
    Succeeded,
    Reaffirmed,
    Deleted,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Person {
    pub(crate) usable: bool,
    pub(crate) young: bool,
    pub(crate) has_identity: bool,
}

pub(crate) async fn load(
    conn: &mut PgConnection,
    group: Uuid,
    lock: bool,
) -> StoreResult<Option<GroupRow>> {
    let raw: Option<RawGroup> = sqlx::query_as(if lock { LOAD_LOCKED } else { LOAD })
        .bind(group)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    raw.map(RawGroup::into_row).transpose()
}

pub(crate) async fn active(
    conn: &mut PgConnection,
    group: Uuid,
    lock: bool,
) -> StoreResult<GroupRow> {
    match load(conn, group, lock).await? {
        Some(row) if row.active() => Ok(row),
        _ => Err(refused(Refusal::NotFound)),
    }
}

pub(crate) async fn person(conn: &mut PgConnection, user: UserId) -> StoreResult<Option<Person>> {
    let row: Option<(bool, OffsetDateTime, bool)> = sqlx::query_as(PERSON)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(row.map(|(usable, joined, has_identity)| Person {
        usable,
        young: OffsetDateTime::now_utc() - joined < Duration::days(NEW_ACCOUNT_DAYS),
        has_identity,
    }))
}

pub(crate) async fn suspended(conn: &mut PgConnection, user: UserId) -> StoreResult<bool> {
    sqlx::query_scalar(SUSPENDED)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn lock_users(conn: &mut PgConnection, users: &[UserId]) -> StoreResult<()> {
    let mut ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        db::xact_lock_for(conn, GROUP_USER_LOCK, id).await?;
    }
    Ok(())
}

fn membership(user: UserId, columns: &MemberColumns) -> StoreResult<Membership> {
    let (_, _, role, state, joined_day, invite_expires, _) = columns;
    Ok(Membership {
        user,
        role: Role::parse(role).map_err(|_| db::corrupt_row("group role"))?,
        state: MemberState::parse(state).map_err(|_| db::corrupt_row("group member state"))?,
        joined_day: *joined_day,
        invite_expires: *invite_expires,
    })
}

pub(crate) async fn roster(
    store: &Store,
    conn: &mut PgConnection,
    row: &GroupRow,
) -> StoreResult<Vec<Membership>> {
    match (row.family, row.crew_id) {
        (Family::Crew, Some(crew)) => {
            let found: Vec<(Uuid, String, time::Date)> = sqlx::query_as(CREW_ROSTER)
                .bind(crew)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            found
                .into_iter()
                .map(|(user, role, joined_day)| {
                    Ok(Membership {
                        user: UserId(user),
                        role: Role::from_crew(&role)?,
                        state: MemberState::Member,
                        joined_day,
                        invite_expires: None,
                    })
                })
                .collect()
        }
        (Family::Group, None) => {
            let rows: Vec<MemberColumns> = sqlx::query_as(MEMBER_ROWS)
                .bind(row.group_id)
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            if rows.is_empty() {
                return Ok(Vec::new());
            }
            let dek = group_key(store, conn, row.group_id).await?;
            let mut out = Vec::with_capacity(rows.len());
            for columns in &rows {
                let user = open_member(&dek, row.group_id, &columns.0, columns.6, &columns.1)?;
                out.push(membership(user, columns)?);
            }
            Ok(out)
        }
        _ => Err(db::corrupt_row("group family")),
    }
}

pub(crate) async fn member_of(
    conn: &mut PgConnection,
    tags: &TagSet,
    row: &GroupRow,
    user: UserId,
) -> StoreResult<Option<Membership>> {
    match (row.family, row.crew_id) {
        (Family::Crew, Some(crew)) => {
            let found: Option<(String, time::Date)> = sqlx::query_as(CREW_MEMBER)
                .bind(crew)
                .bind(user.0)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            found
                .map(|(role, joined_day)| {
                    Ok(Membership {
                        user,
                        role: Role::from_crew(&role)?,
                        state: MemberState::Member,
                        joined_day,
                        invite_expires: None,
                    })
                })
                .transpose()
        }
        (Family::Group, None) => {
            let wanted = tags.every(|ids| member_tag(ids, row.group_id, user));
            let found: Option<MemberColumns> = sqlx::query_as(MEMBER_ROW)
                .bind(row.group_id)
                .bind(&wanted)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db::db)?;
            let Some(columns) = found else {
                return Ok(None);
            };
            let now = OffsetDateTime::now_utc();
            let current = membership(user, &columns)?;
            if current.state == MemberState::Invited
                && current.invite_expires.is_none_or(|at| at <= now)
            {
                return Ok(None);
            }
            Ok(Some(current))
        }
        _ => Err(db::corrupt_row("group family")),
    }
}

pub(crate) async fn devices_of(
    conn: &mut PgConnection,
    users: &[UserId],
) -> StoreResult<Vec<(Uuid, UserId)>> {
    if users.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(DEVICES)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(rows
        .into_iter()
        .map(|(device, user)| (device, UserId(user)))
        .collect())
}

pub(crate) async fn bump_window(
    conn: &mut PgConnection,
    group: Uuid,
    kind: &'static str,
    unit: &'static str,
    by: i16,
    max: i16,
) -> StoreResult<bool> {
    if by > max {
        return Ok(false);
    }
    let counted: Option<i16> = sqlx::query_scalar(WINDOW)
        .bind(group)
        .bind(kind)
        .bind(unit)
        .bind(by)
        .bind(max)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(counted.is_some())
}

async fn bump_daily(
    conn: &mut PgConnection,
    user: UserId,
    created: i16,
    invites: i16,
    created_max: i16,
) -> StoreResult<bool> {
    if created > created_max || invites > INVITES_PER_ACCOUNT_DAY {
        return Ok(false);
    }
    let counted: Option<i16> = sqlx::query_scalar(DAILY)
        .bind(user.0)
        .bind(created)
        .bind(invites)
        .bind(created_max)
        .bind(INVITES_PER_ACCOUNT_DAY)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(counted.is_some())
}

async fn own_groups(conn: &mut PgConnection, user: UserId) -> StoreResult<i64> {
    sqlx::query_scalar(OWN_GROUPS)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

async fn refused_here(
    conn: &mut PgConnection,
    tags: &TagSet,
    user: UserId,
    group: Uuid,
) -> StoreResult<bool> {
    let wanted = tags.every(|ids| user_group_tag(ids, user, group));
    let rows: Vec<(String, Option<OffsetDateTime>)> = sqlx::query_as(USER_GROUP)
        .bind(user.0)
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let now = OffsetDateTime::now_utc();
    Ok(rows
        .iter()
        .any(|(state, until)| state == "refused" && until.is_none_or(|at| at > now)))
}

pub(crate) async fn put_user_group(
    store: &Store,
    conn: &mut PgConnection,
    tags: &TagSet,
    user: UserId,
    group: Uuid,
    state: &'static str,
    refused_until: Option<OffsetDateTime>,
) -> StoreResult<()> {
    drop_user_group(conn, tags, user, group).await?;
    let tag = user_group_tag(tags.current(), user, group);
    let sealed = if state == "refused" {
        None
    } else {
        let dek = social_key(store, conn, user).await?;
        Some(seal_ref(&dek, user, &tag, tags.current_v(), group)?)
    };
    sqlx::query(PUT_USER_GROUP)
        .bind(user.0)
        .bind(tag.as_slice())
        .bind(sealed)
        .bind(state)
        .bind(refused_until)
        .bind(tags.current_v())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn drop_user_group(
    conn: &mut PgConnection,
    tags: &TagSet,
    user: UserId,
    group: Uuid,
) -> StoreResult<u64> {
    let wanted = tags.every(|ids| user_group_tag(ids, user, group));
    Ok(sqlx::query(DROP_USER_GROUP)
        .bind(user.0)
        .bind(&wanted)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected())
}

pub(crate) async fn start_cursors(
    conn: &mut PgConnection,
    tags: &TagSet,
    devices: &[Uuid],
    group: Uuid,
    seq: i64,
) -> StoreResult<()> {
    if devices.is_empty() {
        return Ok(());
    }
    let current: Vec<Vec<u8>> = devices
        .iter()
        .map(|device| {
            tags.current()
                .group_cursor(device.as_bytes(), group.as_bytes())
                .to_vec()
        })
        .collect();
    sqlx::query(START_CURSORS)
        .bind(&current)
        .bind(seq.max(0))
        .bind(tags.current_v())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn forget_devices(
    conn: &mut PgConnection,
    tags: &TagSet,
    devices: &[Uuid],
    group: Uuid,
) -> StoreResult<()> {
    if devices.is_empty() {
        return Ok(());
    }
    sqlx::query(DROP_CURSORS)
        .bind(cursor_tags(tags, devices, group))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    sqlx::query(DROP_PENDING)
        .bind(devices)
        .bind(copy_tags(tags, group))
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CopyTarget<'a> {
    pub(crate) group: Uuid,
    pub(crate) epoch: i32,
    pub(crate) sender: Uuid,
    pub(crate) owners: &'a HashMap<Uuid, UserId>,
}

pub(crate) async fn store_copies(
    store: &Store,
    conn: &mut PgConnection,
    tags: &TagSet,
    target: &CopyTarget<'_>,
    copies: &[KeyCopy],
) -> StoreResult<()> {
    let CopyTarget {
        group,
        epoch,
        sender: sending_device,
        owners,
    } = *target;
    let positions: Vec<(Uuid, crate::dm::Position)> = copies
        .iter()
        .map(|copy| (copy.device, copy.position))
        .collect();
    if crate::dm::guard_positions(conn, sending_device, &positions)
        .await?
        .is_some()
    {
        return Err(refused(Refusal::StateReused));
    }
    let group_tag = tags.current().group_copy(group.as_bytes());
    let expires = OffsetDateTime::now_utc() + Duration::days(COPY_DAYS);
    let mut keys: HashMap<UserId, DataKey> = HashMap::new();
    for copy in copies {
        if !(COPY_MIN..=COPY_MAX).contains(&copy.envelope.len()) {
            return Err(InvalidValue("key copy").into());
        }
        let owner = *owners.get(&copy.device).ok_or_else(|| {
            StoreError::Group(Error::DevicesChanged {
                rosters: Vec::new(),
            })
        })?;
        let dek = if let Some(dek) = keys.get(&owner) {
            dek.clone()
        } else {
            let dek = social_key(store, conn, owner).await?;
            keys.insert(owner, dek.clone());
            dek
        };
        let copy_id = Uuid::now_v7();
        let row = format!("{}/{}", copy.device.hyphenated(), copy_id.hyphenated());
        let sealed = seal_record(
            &dek,
            Purpose::GROUP_KEY_COPY,
            COPY_TABLE,
            "envelope",
            &row,
            &copy.envelope,
        )?;
        sqlx::query(INSERT_COPY)
            .bind(copy_id)
            .bind(copy.device)
            .bind(group_tag.as_slice())
            .bind(epoch)
            .bind(copy.carries_state)
            .bind(&sealed)
            .bind(expires)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        if copy.carries_state {
            sqlx::query(INSERT_HOLDER)
                .bind(group_tag.as_slice())
                .bind(epoch)
                .bind(copy.device)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
        }
    }
    Ok(())
}

pub(crate) async fn hold(
    conn: &mut PgConnection,
    tags: &TagSet,
    group: Uuid,
    epoch: i32,
    device: Uuid,
) -> StoreResult<()> {
    sqlx::query(INSERT_HOLDER)
        .bind(tags.current().group_copy(group.as_bytes()).as_slice())
        .bind(epoch)
        .bind(device)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn open_invitee_devices(
    conn: &mut PgConnection,
    people: &[Membership],
    actor: UserId,
) -> StoreResult<HashMap<Uuid, UserId>> {
    let may_invite = people
        .iter()
        .any(|m| m.user == actor && m.state == MemberState::Member && m.role >= Role::Admin);
    if !may_invite {
        return Ok(HashMap::new());
    }
    let now = OffsetDateTime::now_utc();
    let invited: Vec<UserId> = people
        .iter()
        .filter(|m| m.state == MemberState::Invited && m.invite_expires.is_some_and(|at| at > now))
        .map(|m| m.user)
        .collect();
    Ok(devices_of(conn, &invited).await?.into_iter().collect())
}

pub(crate) fn check_copies(
    copies: &[KeyCopy],
    recipients: &BTreeSet<Uuid>,
    invitees: &BTreeSet<Uuid>,
    state_copies: bool,
) -> StoreResult<()> {
    let mut seen_state = BTreeSet::new();
    let mut seen_other = BTreeSet::new();
    for copy in copies {
        let to_member = recipients.contains(&copy.device);
        let to_invitee = invitees.contains(&copy.device);
        let fresh = if copy.carries_state {
            to_member && seen_state.insert(copy.device)
        } else {
            (to_member || to_invitee) && seen_other.insert(copy.device)
        };
        if !fresh || !(COPY_MIN..=COPY_MAX).contains(&copy.envelope.len()) {
            return Err(InvalidValue("key copies").into());
        }
    }
    if state_copies && seen_state != *recipients {
        return Err(InvalidValue("key copies").into());
    }
    Ok(())
}

async fn notify_role(
    conn: &mut PgConnection,
    user: UserId,
    kind: NotificationType,
) -> StoreResult<()> {
    notify(conn, Notice::new(user, kind)).await?;
    Ok(())
}

pub(crate) async fn mark_due(conn: &mut PgConnection, groups: &[Uuid]) -> StoreResult<u64> {
    if groups.is_empty() {
        return Ok(0);
    }
    Ok(sqlx::query(DUE)
        .bind(groups)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected())
}

pub(crate) async fn groups_of(
    store: &Store,
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<Vec<(Uuid, MemberState, bool)>> {
    let rows: Vec<UserGroupColumns> = sqlx::query_as(USER_GROUP_ROWS)
        .bind(user.0)
        .bind(GROUPS_PER_ACCOUNT.saturating_mul(4))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let mut out = Vec::with_capacity(rows.len() + 1);
    if !rows.is_empty() {
        let dek = social_key(store, conn, user).await?;
        for (tag, sealed, state, muted, tag_v) in rows {
            let sealed = sealed.ok_or_else(|| db::corrupt_row("group reference"))?;
            let group = open_ref(&dek, user, &tag, tag_v, &sealed)?;
            let state =
                MemberState::parse(&state).map_err(|_| db::corrupt_row("group member state"))?;
            out.push((group, state, muted));
        }
    }
    let chat: Option<(Uuid, bool)> = sqlx::query_as(CREW_OF)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if let Some((chat, muted)) = chat {
        out.push((chat, MemberState::Member, muted));
    }
    Ok(out)
}

pub(crate) async fn drop_children(conn: &mut PgConnection, group: Uuid) -> StoreResult<()> {
    for sql in END_CHILDREN {
        sqlx::query(sql)
            .bind(group)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    Ok(())
}

pub(crate) async fn end_group(
    store: &Store,
    conn: &mut PgConnection,
    row: &GroupRow,
    state: GroupState,
) -> StoreResult<()> {
    let tags = store.keys().tag_set().await?;
    let people = if row.family == Family::Group {
        roster(store, conn, row).await?
    } else {
        Vec::new()
    };
    let users: Vec<UserId> = people.iter().map(|member| member.user).collect();
    let devices: Vec<Uuid> = devices_of(conn, &users)
        .await?
        .into_iter()
        .map(|(device, _)| device)
        .collect();
    for user in &users {
        drop_user_group(conn, &tags, *user, row.group_id).await?;
    }
    if !devices.is_empty() {
        sqlx::query(DROP_CURSORS)
            .bind(cursor_tags(&tags, &devices, row.group_id))
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    crate::media::drop_group_photos(conn, row.group_id).await?;
    super::crew_chat::drop_tagged(conn, &tags, row.group_id).await?;
    drop_children(conn, row.group_id).await?;
    crate::keys::shred(conn, Domain::GROUP, &[gid_ref(row.group_id).as_str()]).await?;
    sqlx::query(END)
        .bind(row.group_id)
        .bind(state.as_str())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    counted("end", state.as_str());
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct Seat {
    user: UserId,
    role: Role,
    state: MemberState,
}

async fn add_member(
    store: &Store,
    conn: &mut PgConnection,
    tags: &TagSet,
    dek: &DataKey,
    group: Uuid,
    seat: Seat,
) -> StoreResult<()> {
    let Seat { user, role, state } = seat;
    let tag = member_tag(tags.current(), group, user);
    let sealed = seal_member(dek, group, &tag, tags.current_v(), user)?;
    let expires = (state == MemberState::Invited)
        .then(|| OffsetDateTime::now_utc() + Duration::days(INVITE_DAYS));
    let inserted = sqlx::query(INSERT_MEMBER)
        .bind(group)
        .bind(tag.as_slice())
        .bind(&sealed)
        .bind(role.as_str())
        .bind(state.as_str())
        .bind(expires)
        .bind(tags.current_v())
        .execute(&mut *conn)
        .await;
    match inserted {
        Ok(_) => {}
        Err(error)
            if db::unique_violation(&error, &["group_members_pkey", "group_members_owner"]) =>
        {
            return Err(refused(Refusal::CannotAdd));
        }
        Err(error) => return Err(db::db(error)),
    }
    put_user_group(store, conn, tags, user, group, state.as_str(), None).await
}

async fn drop_member(
    conn: &mut PgConnection,
    tags: &TagSet,
    group: Uuid,
    user: UserId,
) -> StoreResult<()> {
    let wanted = tags.every(|ids| member_tag(ids, group, user));
    sqlx::query(DROP_MEMBER)
        .bind(group)
        .bind(&wanted)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    drop_user_group(conn, tags, user, group).await?;
    let devices: Vec<Uuid> = devices_of(conn, &[user])
        .await?
        .into_iter()
        .map(|(device, _)| device)
        .collect();
    forget_devices(conn, tags, &devices, group).await
}

async fn set_member(
    conn: &mut PgConnection,
    tags: &TagSet,
    group: Uuid,
    user: UserId,
    role: Role,
    state: MemberState,
) -> StoreResult<()> {
    let wanted = tags.every(|ids| member_tag(ids, group, user));
    let found: Option<MemberColumns> = sqlx::query_as(MEMBER_ROW)
        .bind(group)
        .bind(&wanted)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    let Some(columns) = found else {
        return Err(refused(Refusal::NotFound));
    };
    sqlx::query(SET_MEMBER)
        .bind(group)
        .bind(&columns.0)
        .bind(role.as_str())
        .bind(state.as_str())
        .bind(Option::<OffsetDateTime>::None)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

async fn write_counts(
    conn: &mut PgConnection,
    group: Uuid,
    members: i16,
    admins: i16,
    due: bool,
) -> StoreResult<()> {
    if !(0..=MEMBERS_MAX).contains(&members) || !(0..=super::ADMINS_MAX).contains(&admins) {
        return Err(refused(Refusal::Full));
    }
    sqlx::query(COUNTS)
        .bind(group)
        .bind(members)
        .bind(admins)
        .bind(due)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

fn creation_shaped(new: &NewGroup) -> bool {
    let mut users: Vec<UserId> = new.adds.clone();
    users.push(new.creator);
    !new.group_id.is_nil()
        && !new.creator_device.is_nil()
        && !new.log.is_empty()
        && new.log.len() <= usize::try_from(MEMBERS_MAX).unwrap_or(usize::MAX)
        && new.adds.len() + 1 == new.log.len()
        && new.log.iter().all(|entry| entry.len() == LOG_ENTRY_LEN)
        && new.state.len() == STATE_LEN
        && (super::EPOCH_LEN + 18..=super::EPOCH_LEN + super::MEMBER_LIST_MAX)
            .contains(&new.epoch.len())
        && unique_users(&users)
        && unique_users(&new.epoch_members)
        && new.epoch_members.contains(&new.creator)
        && new.epoch_members.iter().all(|user| users.contains(user))
        && new.devices.len() <= super::DEVICES_MAX
        && new.copies.len() <= 2 * super::DEVICES_MAX
}

async fn creator_of(tx: &mut PgConnection, new: &NewGroup) -> StoreResult<Person> {
    crate::dm::own_device(tx, new.creator, new.creator_device)
        .await
        .map_err(|_| refused(Refusal::DeviceRemoved))?;
    let Some(me) = person(tx, new.creator).await? else {
        return Err(refused(Refusal::NotFound));
    };
    if !me.usable || !me.has_identity {
        return Err(refused(Refusal::Forbidden));
    }
    if suspended(tx, new.creator).await? {
        return Err(refused(Refusal::Suspended));
    }
    if own_groups(tx, new.creator).await? >= GROUPS_PER_ACCOUNT {
        return Err(refused(Refusal::Limit));
    }
    Ok(me)
}

async fn sort_adds(
    tx: &mut PgConnection,
    tags: &TagSet,
    social: &crate::social::SocialKeys,
    new: &NewGroup,
    me: Person,
) -> StoreResult<(Vec<UserId>, Vec<UserId>)> {
    let mut direct = Vec::new();
    let mut invited = Vec::new();
    let adds = friends::group_adds_of(tx, &new.adds).await?;
    for subject in &new.adds {
        let usable = person(tx, *subject)
            .await?
            .is_some_and(|p| p.usable && p.has_identity);
        let friend = friends::are_friends(tx, tags, new.creator, *subject).await?;
        let blocked =
            crate::social::blocks::blocked_either(tx, social, new.creator, *subject).await?;
        if !usable || blocked || (me.young && !friend) {
            return Err(refused(Refusal::CannotAdd));
        }
        if friend && adds.get(subject).copied().unwrap_or(true) {
            if own_groups(tx, *subject).await? >= GROUPS_PER_ACCOUNT {
                return Err(refused(Refusal::CannotAdd));
            }
            direct.push(*subject);
        } else {
            invited.push(*subject);
        }
    }
    let mut members: BTreeSet<UserId> = direct.iter().copied().collect();
    members.insert(new.creator);
    let claimed: BTreeSet<UserId> = new.epoch_members.iter().copied().collect();
    if members != claimed {
        return Err(refused(Refusal::CannotAdd));
    }
    Ok((direct, invited))
}

fn devices_where(
    owners: &HashMap<Uuid, UserId>,
    keep: impl Fn(&Uuid, &UserId) -> bool,
) -> BTreeSet<Uuid> {
    owners
        .iter()
        .filter(|(device, user)| keep(device, user))
        .map(|(device, _)| *device)
        .collect()
}

async fn insert_records(
    store: &Store,
    tx: &mut PgConnection,
    new: &NewGroup,
    members: usize,
) -> StoreResult<DataKey> {
    let head = i64::try_from(new.log.len() - 1).map_err(|_| InvalidValue("log"))?;
    let count = i16::try_from(members).map_err(|_| InvalidValue("members"))?;
    let created: Option<Uuid> = sqlx::query_scalar(INSERT_GROUP)
        .bind(new.group_id)
        .bind(head)
        .bind(count)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db::db)?;
    if created.is_none() {
        return Err(refused(Refusal::LogConflict));
    }
    let dek = group_key(store, tx, new.group_id).await?;
    let gid = gid_ref(new.group_id);
    for (seq, entry) in new.log.iter().enumerate() {
        let sealed = seal_record(
            &dek,
            Purpose::GROUP_LOG,
            LOG_TABLE,
            "entry",
            &format!("{gid}/{seq}"),
            entry,
        )?;
        sqlx::query(INSERT_LOG)
            .bind(new.group_id)
            .bind(i64::try_from(seq).map_err(|_| InvalidValue("log"))?)
            .bind(&sealed)
            .execute(&mut *tx)
            .await
            .map_err(db::db)?;
    }
    let epoch = seal_record(
        &dek,
        Purpose::GROUP_EPOCH,
        EPOCH_TABLE,
        "record",
        &format!("{gid}/1"),
        &new.epoch,
    )?;
    sqlx::query(INSERT_EPOCH)
        .bind(new.group_id)
        .bind(1i32)
        .bind(&epoch)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    let state = seal_record(
        &dek,
        Purpose::GROUP_STATE,
        STATE_TABLE,
        "record",
        &format!("{gid}/1/1"),
        &new.state,
    )?;
    sqlx::query(INSERT_STATE)
        .bind(new.group_id)
        .bind(1i32)
        .bind(1i32)
        .bind(&state)
        .execute(&mut *tx)
        .await
        .map_err(db::db)?;
    Ok(dek)
}

async fn seat_everyone(
    store: &Store,
    tx: &mut PgConnection,
    tags: &TagSet,
    dek: &DataKey,
    new: &NewGroup,
    (direct, invited): (&[UserId], &[UserId]),
) -> StoreResult<()> {
    let owner = std::iter::once((new.creator, Role::Owner, MemberState::Member));
    let joined = direct
        .iter()
        .map(|user| (*user, Role::Member, MemberState::Member));
    let asked = invited
        .iter()
        .map(|user| (*user, Role::Member, MemberState::Invited));
    for (user, role, state) in owner.chain(joined).chain(asked) {
        add_member(
            store,
            tx,
            tags,
            dek,
            new.group_id,
            Seat { user, role, state },
        )
        .await?;
    }
    let invite_count = i16::try_from(invited.len()).unwrap_or(i16::MAX);
    if invite_count > 0
        && !bump_window(
            tx,
            new.group_id,
            "invites",
            "day",
            invite_count,
            INVITES_PER_GROUP_DAY,
        )
        .await?
    {
        return Err(refused(Refusal::Limit));
    }
    Ok(())
}

async fn announce(
    store: &Store,
    tx: &mut PgConnection,
    actor: UserId,
    (direct, invited): (&[UserId], &[UserId]),
) -> StoreResult<()> {
    let added = direct
        .iter()
        .map(|user| (*user, NotificationType::GroupAdded));
    let asked = invited
        .iter()
        .map(|user| (*user, NotificationType::GroupInvite));
    for (user, kind) in added.chain(asked) {
        notify_sealed(store, tx, user, kind, actor, None).await?;
    }
    Ok(())
}

struct Step<'a> {
    tags: &'a TagSet,
    row: &'a GroupRow,
    me: &'a Membership,
    append: &'a LogAppend,
}

async fn add_subject(
    store: &Store,
    tx: &mut PgConnection,
    step: &Step<'_>,
    subject: UserId,
) -> StoreResult<Applied> {
    let Step {
        tags,
        row,
        me,
        append,
    } = *step;
    let group = row.group_id;
    let mut members = row.members;
    let admins = row.admins;
    let admin = me.role >= Role::Admin;
    if !admin {
        return Err(refused(Refusal::Forbidden));
    }
    if suspended(tx, append.actor).await? {
        return Err(refused(Refusal::Suspended));
    }
    lock_users(tx, &[subject]).await?;
    let social = store.social_keys().await?;
    let usable = person(tx, subject)
        .await?
        .is_some_and(|p| p.usable && p.has_identity);
    let blocked = crate::social::blocks::blocked_either(tx, &social, append.actor, subject).await?;
    let present = member_of(tx, tags, row, subject).await?.is_some();
    let refused_here = refused_here(tx, tags, subject, group).await?;
    if !usable || blocked || present || refused_here || subject == append.actor {
        return Err(refused(Refusal::CannotAdd));
    }
    let open = roster(store, tx, row)
        .await?
        .iter()
        .filter(|member| member.state == MemberState::Invited)
        .count();
    if i64::from(members) + i64::try_from(open).unwrap_or(i64::MAX) >= i64::from(MEMBERS_MAX) {
        return Err(refused(Refusal::Full));
    }
    let friend = friends::are_friends(tx, tags, append.actor, subject).await?;
    if !friend && person(tx, append.actor).await?.is_none_or(|p| p.young) {
        return Err(refused(Refusal::CannotAdd));
    }
    let wants = friends::settings_of(tx, subject).await?.group_adds;
    let direct = friend && wants && own_groups(tx, subject).await? < GROUPS_PER_ACCOUNT;
    if !direct
        && (!bump_window(tx, group, "invites", "day", 1, INVITES_PER_GROUP_DAY).await?
            || !bump_daily(tx, append.actor, 0, 1, CREATES_PER_DAY).await?)
    {
        return Err(refused(Refusal::Limit));
    }
    let (state, kind) = if direct {
        (MemberState::Member, NotificationType::GroupAdded)
    } else {
        (MemberState::Invited, NotificationType::GroupInvite)
    };
    let dek = group_key(store, tx, group).await?;
    let seat = Seat {
        user: subject,
        role: Role::Member,
        state,
    };
    add_member(store, tx, tags, &dek, group, seat).await?;
    if direct {
        members += 1;
        let devices: Vec<Uuid> = devices_of(tx, &[subject])
            .await?
            .into_iter()
            .map(|(d, _)| d)
            .collect();
        start_cursors(tx, tags, &devices, group, row.last_seq()).await?;
    }
    write_counts(tx, group, members, admins, true).await?;
    notify_sealed(store, tx, subject, kind, append.actor, None).await?;
    Ok(Applied::Added { direct })
}

async fn remove_subject(
    tx: &mut PgConnection,
    step: &Step<'_>,
    subject: UserId,
) -> StoreResult<Applied> {
    let Step {
        tags,
        row,
        me,
        append,
    } = *step;
    let group = row.group_id;
    let mut members = row.members;
    let mut admins = row.admins;
    let admin = me.role >= Role::Admin;
    if let Some(target) = member_of(tx, tags, row, subject).await? {
        let allowed = match target.state {
            MemberState::Invited => admin,
            MemberState::Member => {
                target.role != Role::Owner && subject != append.actor && me.role > target.role
            }
        };
        if !allowed {
            return Err(refused(Refusal::Forbidden));
        }
        drop_member(tx, tags, group, subject).await?;
        if target.state == MemberState::Member {
            members -= 1;
            if target.role == Role::Admin {
                admins -= 1;
            }
            notify_role(tx, subject, NotificationType::GroupRemoved).await?;
        }
    } else if !admin {
        return Err(refused(Refusal::Forbidden));
    }
    write_counts(tx, group, members, admins, true).await?;
    Ok(Applied::Removed)
}

async fn set_role(
    tx: &mut PgConnection,
    step: &Step<'_>,
    subject: UserId,
    role: Role,
) -> StoreResult<Applied> {
    let Step { tags, row, me, .. } = *step;
    let group = row.group_id;
    let mut admins = row.admins;
    let target = member_of(tx, tags, row, subject).await?;
    let Some(target) = target.filter(|t| t.state == MemberState::Member) else {
        return Err(refused(Refusal::NotFound));
    };
    if me.role != Role::Owner || target.role == Role::Owner || role == Role::Owner {
        return Err(refused(Refusal::Forbidden));
    }
    if target.role != role {
        admins += if role == Role::Admin { 1 } else { -1 };
        if admins > super::ADMINS_MAX {
            return Err(refused(Refusal::Full));
        }
        set_member(tx, tags, group, subject, role, MemberState::Member).await?;
        notify_role(tx, subject, NotificationType::GroupRole).await?;
    }
    write_counts(tx, group, row.members, admins, false).await?;
    Ok(Applied::RoleSet)
}

async fn transfer(tx: &mut PgConnection, step: &Step<'_>, subject: UserId) -> StoreResult<Applied> {
    let Step {
        tags,
        row,
        me,
        append,
    } = *step;
    let group = row.group_id;
    let mut admins = row.admins;
    let target = member_of(tx, tags, row, subject).await?;
    let Some(target) = target.filter(|t| t.state == MemberState::Member) else {
        return Err(refused(Refusal::NotFound));
    };
    if me.role != Role::Owner || subject == append.actor {
        return Err(refused(Refusal::Forbidden));
    }
    if target.role == Role::Member {
        admins += 1;
    }
    if admins > super::ADMINS_MAX {
        return Err(refused(Refusal::Full));
    }
    set_member(
        tx,
        tags,
        group,
        append.actor,
        Role::Admin,
        MemberState::Member,
    )
    .await?;
    set_member(tx, tags, group, subject, Role::Owner, MemberState::Member).await?;
    write_counts(tx, group, row.members, admins, false).await?;
    notify_role(tx, subject, NotificationType::GroupRole).await?;
    Ok(Applied::Transferred)
}

impl Groups<'_> {
    pub async fn create(&self, new: &NewGroup) -> StoreResult<GroupRow> {
        if !creation_shaped(new) {
            return Err(InvalidValue("group").into());
        }
        let result = self
            .store()
            .timed("groups.create", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let social = store.social_keys().await?;
                let mut tx = store.begin().await?;
                let mut everyone = new.adds.clone();
                everyone.push(new.creator);
                lock_users(&mut tx, &everyone).await?;
                let me = creator_of(&mut tx, new).await?;
                let (direct, invited) = sort_adds(&mut tx, &tags, &social, new, me).await?;
                let created_max = if me.young {
                    NEW_ACCOUNT_CREATES_PER_DAY
                } else {
                    CREATES_PER_DAY
                };
                let invite_count = i16::try_from(invited.len()).unwrap_or(i16::MAX);
                if invite_count > INVITES_PER_GROUP_DAY
                    || !bump_daily(&mut tx, new.creator, 1, invite_count, created_max).await?
                {
                    return Err(refused(Refusal::Limit));
                }
                let members: BTreeSet<UserId> = new.epoch_members.iter().copied().collect();
                let member_list: Vec<UserId> = members.iter().copied().collect();
                let owners: HashMap<Uuid, UserId> = devices_of(&mut tx, &member_list)
                    .await?
                    .into_iter()
                    .chain(devices_of(&mut tx, &invited).await?)
                    .collect();
                let recipients = devices_where(&owners, |device, user| {
                    members.contains(user) && *device != new.creator_device
                });
                let invitee_devices = devices_where(&owners, |_, user| invited.contains(user));
                let claimed: BTreeSet<Uuid> = new.devices.iter().copied().collect();
                if claimed != recipients || claimed.len() != new.devices.len() {
                    return Err(StoreError::Group(Error::DevicesChanged {
                        rosters: Vec::new(),
                    }));
                }
                check_copies(&new.copies, &recipients, &invitee_devices, true)?;
                let dek = insert_records(store, &mut tx, new, members.len()).await?;
                seat_everyone(store, &mut tx, &tags, &dek, new, (&direct, &invited)).await?;
                store_copies(
                    store,
                    &mut tx,
                    &tags,
                    &CopyTarget {
                        group: new.group_id,
                        epoch: 1,
                        sender: new.creator_device,
                        owners: &owners,
                    },
                    &new.copies,
                )
                .await?;
                hold(&mut tx, &tags, new.group_id, 1, new.creator_device).await?;
                if let Some(photo) = &new.avatar {
                    super::epochs::set_avatar(
                        store,
                        &mut tx,
                        new.group_id,
                        new.creator,
                        &super::epochs::AvatarChange::Replace(photo.clone()),
                    )
                    .await?;
                }
                let mut all_devices: Vec<Uuid> = recipients.iter().copied().collect();
                all_devices.push(new.creator_device);
                start_cursors(&mut tx, &tags, &all_devices, new.group_id, 0).await?;
                announce(store, &mut tx, new.creator, (&direct, &invited)).await?;
                let row = active(&mut tx, new.group_id, false).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(row)
            })
            .await;
        counted("create", outcome(&result));
        result
    }

    pub async fn append(&self, append: &LogAppend) -> StoreResult<(i64, Applied)> {
        if append.entry.len() != LOG_ENTRY_LEN || append.expected_head < 0 {
            return Err(InvalidValue("log entry").into());
        }
        let op = append.change.op();
        let result = self
            .store()
            .timed("groups.append", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, append.group_id).await?;
                let row = active(&mut tx, append.group_id, true).await?;
                if row.family != Family::Group {
                    return Err(refused(Refusal::NotFound));
                }
                let Some(me) = member_of(&mut tx, &tags, &row, append.actor).await? else {
                    return Err(refused(Refusal::NotFound));
                };
                if me.state != MemberState::Member {
                    return Err(refused(Refusal::NotFound));
                }
                if row.log_head != append.expected_head {
                    return Err(refused(Refusal::LogConflict));
                }
                let seq = append.expected_head + 1;
                if seq >= LOG_MAX {
                    return Err(refused(Refusal::Full));
                }
                if append.change.membership()
                    && !bump_window(
                        &mut tx,
                        row.group_id,
                        "changes",
                        "hour",
                        1,
                        CHANGES_PER_HOUR,
                    )
                    .await?
                {
                    return Err(refused(Refusal::Limit));
                }
                let applied = self.apply(&mut tx, &tags, &row, &me, append).await?;
                if applied != Applied::Deleted {
                    let dek = group_key(store, &mut tx, row.group_id).await?;
                    let sealed = seal_record(
                        &dek,
                        Purpose::GROUP_LOG,
                        LOG_TABLE,
                        "entry",
                        &format!("{}/{seq}", gid_ref(row.group_id)),
                        &append.entry,
                    )?;
                    sqlx::query(INSERT_LOG)
                        .bind(row.group_id)
                        .bind(seq)
                        .bind(&sealed)
                        .execute(&mut *tx)
                        .await
                        .map_err(|error| {
                            if db::unique_violation(&error, &["group_log_pkey"]) {
                                refused(Refusal::LogConflict)
                            } else {
                                db::db(error)
                            }
                        })?;
                    sqlx::query(HEAD)
                        .bind(row.group_id)
                        .bind(seq)
                        .bind(applied == Applied::Succeeded)
                        .execute(&mut *tx)
                        .await
                        .map_err(db::db)?;
                }
                tx.commit().await.map_err(db::db)?;
                Ok((seq, applied))
            })
            .await;
        counted(op, outcome(&result));
        result
    }

    async fn apply(
        &self,
        tx: &mut PgConnection,
        tags: &TagSet,
        row: &GroupRow,
        me: &Membership,
        append: &LogAppend,
    ) -> StoreResult<Applied> {
        let store = self.store();
        let group = row.group_id;
        let mut members = row.members;
        let mut admins = row.admins;
        let admin = me.role >= Role::Admin;
        let step = Step {
            tags,
            row,
            me,
            append,
        };
        match append.change {
            Change::Add { subject } => add_subject(store, tx, &step, subject).await,
            Change::Remove { subject } => remove_subject(tx, &step, subject).await,
            Change::Leave { never_again } => {
                if me.role == Role::Owner {
                    return Err(refused(Refusal::Forbidden));
                }
                drop_member(tx, tags, group, append.actor).await?;
                members -= 1;
                if me.role == Role::Admin {
                    admins -= 1;
                }
                if never_again {
                    put_user_group(store, tx, tags, append.actor, group, "refused", None).await?;
                }
                write_counts(tx, group, members, admins, true).await?;
                Ok(Applied::Left)
            }
            Change::Role { subject, role } => set_role(tx, &step, subject, role).await,
            Change::Transfer { subject } => transfer(tx, &step, subject).await,
            Change::Succeed => {
                if me.role != Role::Owner || !row.succession_due {
                    return Err(refused(Refusal::Forbidden));
                }
                write_counts(tx, group, members, admins, true).await?;
                Ok(Applied::Succeeded)
            }
            Change::Reaffirm { subject } => {
                if member_of(tx, tags, row, subject).await?.is_none() {
                    return Err(refused(Refusal::NotFound));
                }
                if !admin && subject != append.actor {
                    return Err(refused(Refusal::Forbidden));
                }
                write_counts(tx, group, members, admins, true).await?;
                Ok(Applied::Reaffirmed)
            }
            Change::Delete => {
                if me.role != Role::Owner {
                    return Err(refused(Refusal::Forbidden));
                }
                end_group(store, tx, row, GroupState::Deleted).await?;
                Ok(Applied::Deleted)
            }
        }
    }

    pub async fn join(&self, user: UserId, group: Uuid) -> StoreResult<GroupRow> {
        let result = self
            .store()
            .timed("groups.join", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
                lock_users(&mut tx, &[user]).await?;
                let row = active(&mut tx, group, true).await?;
                let invite = member_of(&mut tx, &tags, &row, user).await?;
                if row.family != Family::Group
                    || invite.is_none_or(|m| m.state != MemberState::Invited)
                {
                    return Err(refused(Refusal::NotFound));
                }
                if suspended(&mut tx, user).await? {
                    return Err(refused(Refusal::Suspended));
                }
                if own_groups(&mut tx, user).await? >= GROUPS_PER_ACCOUNT {
                    return Err(refused(Refusal::Limit));
                }
                if row.members >= MEMBERS_MAX {
                    return Err(refused(Refusal::Full));
                }
                if !bump_window(&mut tx, group, "changes", "hour", 1, CHANGES_PER_HOUR).await? {
                    return Err(refused(Refusal::Limit));
                }
                set_member(
                    &mut tx,
                    &tags,
                    group,
                    user,
                    Role::Member,
                    MemberState::Member,
                )
                .await?;
                put_user_group(store, &mut tx, &tags, user, group, "member", None).await?;
                let devices: Vec<Uuid> = devices_of(&mut tx, &[user])
                    .await?
                    .into_iter()
                    .map(|(device, _)| device)
                    .collect();
                start_cursors(&mut tx, &tags, &devices, group, row.last_seq()).await?;
                write_counts(&mut tx, group, row.members + 1, row.admins, true).await?;
                let row = active(&mut tx, group, false).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(row)
            })
            .await;
        counted("join", outcome(&result));
        result
    }

    pub async fn decline(&self, user: UserId, group: Uuid, never_again: bool) -> StoreResult<()> {
        let result = self
            .store()
            .timed("groups.decline", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
                let row = active(&mut tx, group, true).await?;
                let invite = member_of(&mut tx, &tags, &row, user).await?;
                if invite.is_none_or(|m| m.state != MemberState::Invited) {
                    return Err(refused(Refusal::NotFound));
                }
                drop_member(&mut tx, &tags, group, user).await?;
                let until =
                    (!never_again).then(|| OffsetDateTime::now_utc() + Duration::days(REFUSE_DAYS));
                put_user_group(store, &mut tx, &tags, user, group, "refused", until).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await;
        counted("decline", outcome(&result));
        result
    }

    pub async fn cancel_invite(
        &self,
        actor: UserId,
        group: Uuid,
        subject: UserId,
    ) -> StoreResult<()> {
        let result = self
            .store()
            .timed("groups.cancel_invite", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
                let row = active(&mut tx, group, true).await?;
                let me = member_of(&mut tx, &tags, &row, actor).await?;
                if me.is_none_or(|m| m.state != MemberState::Member) {
                    return Err(refused(Refusal::NotFound));
                }
                if me.is_some_and(|m| m.role < Role::Admin) {
                    return Err(refused(Refusal::Forbidden));
                }
                let invite = member_of(&mut tx, &tags, &row, subject).await?;
                if invite.is_none_or(|m| m.state != MemberState::Invited) {
                    return Err(refused(Refusal::NotFound));
                }
                drop_member(&mut tx, &tags, group, subject).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(())
            })
            .await;
        counted("cancel", outcome(&result));
        result
    }

    pub async fn mute(&self, user: UserId, group: Uuid, on: bool) -> StoreResult<bool> {
        self.store()
            .timed("groups.mute", async {
                let tags = self.store().keys().tag_set().await?;
                let mut conn = self.store().acquire().await?;
                let row = active(&mut conn, group, false).await?;
                let changed = match (row.family, row.crew_id) {
                    (Family::Crew, Some(crew)) => sqlx::query(CREW_MUTE)
                        .bind(crew)
                        .bind(user.0)
                        .bind(on)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected(),
                    _ => sqlx::query(MUTE)
                        .bind(user.0)
                        .bind(tags.every(|ids| user_group_tag(ids, user, group)))
                        .bind(on)
                        .execute(&mut *conn)
                        .await
                        .map_err(db::db)?
                        .rows_affected(),
                };
                if changed == 0 {
                    return Err(refused(Refusal::NotFound));
                }
                counted(if on { "mute" } else { "unmute" }, "ok");
                Ok(on)
            })
            .await
    }

    pub async fn succeed(
        &self,
        group: Uuid,
        expected_owner: Option<UserId>,
        successor: UserId,
    ) -> StoreResult<bool> {
        let result = self
            .store()
            .timed("groups.succeed", async {
                let store = self.store();
                let tags = store.keys().tag_set().await?;
                let mut tx = store.begin().await?;
                db::xact_lock_for(&mut tx, GROUP_LOCK, group).await?;
                let row = active(&mut tx, group, true).await?;
                if row.family != Family::Group || !row.succession_due {
                    return Ok(false);
                }
                let people = roster(store, &mut tx, &row).await?;
                if people
                    .iter()
                    .any(|m| m.role == Role::Owner && Some(m.user) != expected_owner)
                {
                    return Ok(false);
                }
                let Some(next) = people
                    .iter()
                    .find(|m| m.user == successor && m.state == MemberState::Member)
                else {
                    return Ok(false);
                };
                let admins = if next.role == Role::Admin {
                    row.admins - 1
                } else {
                    row.admins
                };
                set_member(
                    &mut tx,
                    &tags,
                    group,
                    successor,
                    Role::Owner,
                    MemberState::Member,
                )
                .await?;
                write_counts(&mut tx, group, row.members, admins, true).await?;
                notify_role(&mut tx, successor, NotificationType::GroupRole).await?;
                tx.commit().await.map_err(db::db)?;
                Ok(true)
            })
            .await;
        counted("succession", outcome(&result));
        result
    }

    pub async fn succession_due(&self, limit: i64) -> StoreResult<Vec<Uuid>> {
        self.store()
            .timed("groups.succession_due", async {
                let mut conn = self.store().acquire().await?;
                sqlx::query_scalar(SUCCESSIONS)
                    .bind(limit.clamp(1, 1_000))
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)
            })
            .await
    }
}

pub(crate) fn outcome<T>(result: &StoreResult<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(StoreError::Group(error)) => error.code(),
        Err(_) => "error",
    }
}

pub async fn on_ban(store: &Store, conn: &mut PgConnection, user: UserId) -> StoreResult<()> {
    let tags = store.keys().tag_set().await?;
    super::crew_chat::banned(conn, user).await?;
    let groups = groups_of(store, conn, user).await?;
    for (group, state, _) in groups {
        db::xact_lock_for(conn, GROUP_LOCK, group).await?;
        let Some(row) = load(conn, group, true).await? else {
            continue;
        };
        if !row.active() || row.family != Family::Group {
            continue;
        }
        let Some(member) = member_of(conn, &tags, &row, user).await? else {
            drop_user_group(conn, &tags, user, group).await?;
            continue;
        };
        drop_member(conn, &tags, group, user).await?;
        if state == MemberState::Invited || member.state == MemberState::Invited {
            continue;
        }
        let admins = row.admins - i16::from(member.role == Role::Admin);
        let members = row.members - 1;
        if member.role == Role::Owner {
            let remaining = roster(store, conn, &row)
                .await?
                .into_iter()
                .filter(|m| m.state == MemberState::Member)
                .count();
            if remaining == 0 {
                end_group(store, conn, &row, GroupState::Deleted).await?;
                continue;
            }
            sqlx::query(SUCCESSION)
                .bind(group)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
        }
        write_counts(conn, group, members, admins, true).await?;
    }
    counted("ban", "ok");
    Ok(())
}

pub(crate) async fn devices_changed(
    store: &Store,
    conn: &mut PgConnection,
    user: UserId,
    removed: &[Uuid],
) -> StoreResult<()> {
    let tags = store.keys().tag_set().await?;
    let groups: Vec<Uuid> = groups_of(store, conn, user)
        .await?
        .into_iter()
        .filter(|(_, state, _)| *state == MemberState::Member)
        .map(|(group, _, _)| group)
        .collect();
    for group in &groups {
        if !removed.is_empty() {
            sqlx::query(DROP_CURSORS)
                .bind(cursor_tags(&tags, removed, *group))
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
        }
    }
    let due = mark_due(conn, &groups).await?;
    metrics::counter!("doxland_core_groups_total", "op" => "devices", "outcome" => "due")
        .increment(due);
    Ok(())
}
