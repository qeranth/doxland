pub(crate) mod crew_chat;
mod epochs;
mod members;
mod messages;
mod moderation;
mod retention;
mod views;

#[cfg(test)]
mod crew_tests;
#[cfg(test)]
mod plans;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fmt;

use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, TagSet};
use crate::social::SEALED_ID_LEN;
use crate::types::{InvalidValue, UserId};

pub use epochs::{AvatarChange, NewRotation, NewState, StoredEpoch, StoredState};
pub(crate) use members::devices_changed;
pub use members::{Applied, Change, LogAppend, NewGroup, on_ban};
pub use messages::{
    CopyItem, CopyPage, GroupDelivery, GroupSend, MessageItem, MessagePage, SentGroup, Unread,
};
pub use moderation::{GroupEvidence, GroupReport, ModGroup, NewGroupReport, SuspensionAction};
pub use retention::PruneReport;

pub const MEMBERS_MAX: i16 = 100;
pub const ADMINS_MAX: i16 = 10;
pub const GROUPS_PER_ACCOUNT: i64 = 200;
pub const CREATES_PER_DAY: i16 = 5;
pub const NEW_ACCOUNT_CREATES_PER_DAY: i16 = 1;
pub const NEW_ACCOUNT_DAYS: i64 = 7;
pub const INVITES_PER_GROUP_DAY: i16 = 20;
pub const INVITES_PER_ACCOUNT_DAY: i16 = 50;
pub const INVITE_DAYS: i64 = 7;
pub const CHANGES_PER_HOUR: i16 = 60;
pub const ROTATIONS_PER_HOUR: i16 = 60;
pub const STATES_PER_DAY: i16 = 20;
pub const MESSAGE_DAYS: i64 = 30;
pub const COPY_DAYS: i64 = 30;
pub const ACKED_KEEP_MINUTES: i64 = 10;
pub const SEND_KEEP_HOURS: i64 = 24;
pub const EPOCH_DAYS: i64 = 30;
pub const REFUSE_DAYS: i64 = 30;
pub const ENDED_KEEP_DAYS: i64 = 30;
pub const LOG_MAX: i64 = 20_000;
pub const PAGE_MAX: u32 = 30;
pub const MESSAGES_PAGE_MAX: i64 = 200;
pub const COPIES_PAGE_MAX: i64 = 200;
pub const ACK_MAX: usize = 200;
pub const REPORT_ITEMS_MAX: usize = 10;
pub const DEVICES_MAX: usize = 500;
pub const LOG_ENTRY_LEN: usize = 231;
pub const EPOCH_LEN: usize = 166;
pub const MEMBER_LIST_MAX: usize = 2 + 100 * 16;
pub const STATE_LEN: usize = 2_105;
pub const COPY_MIN: usize = 43;
pub const COPY_MAX: usize = 2_602;
pub const MESSAGE_MIN: usize = 79;
pub const MESSAGE_MAX: usize = 22_094;
pub const PHOTOS_MAX: usize = 4;
pub(crate) const GROUP_LOCK: i32 = 7160;
pub(crate) const GROUP_USER_LOCK: i32 = 7161;

const MEMBERS_TABLE: &str = "core.group_members";
const USER_GROUPS_TABLE: &str = "core.user_groups";

macro_rules! code {
    ($name:ident, $what:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn parse(value: &str) -> Result<$name, InvalidValue> {
                match value {
                    $($text => Ok($name::$variant),)+
                    _ => Err(InvalidValue($what)),
                }
            }
        }
    };
}

code!(Family, "group family", { Group => "group", Crew => "crew" });
code!(GroupState, "group state", { Active => "active", Deleted => "deleted", Closed => "closed" });
code!(Role, "group role", { Member => "member", Admin => "admin", Owner => "owner" });
code!(MemberState, "group member state", { Member => "member", Invited => "invited" });

impl Family {
    pub const fn byte(self) -> u8 {
        match self {
            Family::Group => 1,
            Family::Crew => 2,
        }
    }

    pub(crate) fn from_db(value: i16) -> StoreResult<Family> {
        match value {
            1 => Ok(Family::Group),
            2 => Ok(Family::Crew),
            _ => Err(db::corrupt_row("group family")),
        }
    }
}

impl Role {
    pub(crate) fn from_crew(role: &str) -> StoreResult<Role> {
        Role::parse(role).map_err(|_| db::corrupt_row("crew role"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    CannotAdd,
    RotationDue,
    EpochConflict,
    StateReused,
    LogConflict,
    StateConflict,
    Full,
    Limit,
    Suspended,
    NotFound,
    Forbidden,
    DuplicateReport,
    DeviceRemoved,
}

impl Refusal {
    pub const ALL: [Refusal; 13] = [
        Refusal::CannotAdd,
        Refusal::RotationDue,
        Refusal::EpochConflict,
        Refusal::StateReused,
        Refusal::LogConflict,
        Refusal::StateConflict,
        Refusal::Full,
        Refusal::Limit,
        Refusal::Suspended,
        Refusal::NotFound,
        Refusal::Forbidden,
        Refusal::DuplicateReport,
        Refusal::DeviceRemoved,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Refusal::CannotAdd => "group_cannot_add",
            Refusal::RotationDue => "group_rotation_due",
            Refusal::EpochConflict => "group_epoch_conflict",
            Refusal::StateReused => "group_state_reused",
            Refusal::LogConflict => "group_log_conflict",
            Refusal::StateConflict => "group_state_conflict",
            Refusal::Full => "group_full",
            Refusal::Limit => "group_limit",
            Refusal::Suspended => "groups_suspended",
            Refusal::NotFound => "not_found",
            Refusal::Forbidden => "forbidden",
            Refusal::DuplicateReport => "duplicate_report",
            Refusal::DeviceRemoved => "dm_device_removed",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("group action refused: {0}")]
    Refused(Refusal),
    #[error("group devices changed")]
    DevicesChanged { rosters: Vec<(Uuid, Option<i32>)> },
}

impl Error {
    pub fn refusal(&self) -> Option<Refusal> {
        match self {
            Error::Refused(refusal) => Some(*refusal),
            Error::DevicesChanged { .. } => None,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Error::Refused(refusal) => refusal.code(),
            Error::DevicesChanged { .. } => "group_devices_changed",
        }
    }
}

pub(crate) fn refused(refusal: Refusal) -> StoreError {
    StoreError::Group(Error::Refused(refusal))
}

pub(crate) fn counted(op: &'static str, outcome: &'static str) {
    metrics::counter!("doxland_core_groups_total", "op" => op, "outcome" => outcome).increment(1);
}

#[derive(Debug, Clone, Copy)]
pub struct Groups<'a> {
    store: &'a Store,
}

impl<'a> Groups<'a> {
    pub(crate) fn new(store: &'a Store) -> Groups<'a> {
        Groups { store }
    }

    pub(crate) fn store(self) -> &'a Store {
        self.store
    }
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct RawGroup {
    group_id: Uuid,
    family: i16,
    crew_id: Option<Uuid>,
    state: String,
    epoch: i32,
    rotation_due: bool,
    log_head: i64,
    state_version: i32,
    members: i16,
    admins: i16,
    next_seq: i64,
    created_day: Date,
    ended_at: Option<OffsetDateTime>,
    activity_min: OffsetDateTime,
    succession_due: bool,
    epoch_since: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRow {
    pub group_id: Uuid,
    pub family: Family,
    pub crew_id: Option<Uuid>,
    pub state: GroupState,
    pub epoch: i32,
    pub rotation_due: bool,
    pub log_head: i64,
    pub state_version: i32,
    pub members: i16,
    pub admins: i16,
    pub next_seq: i64,
    pub created_day: Date,
    pub ended_at: Option<OffsetDateTime>,
    pub activity_min: OffsetDateTime,
    pub succession_due: bool,
    pub epoch_since: OffsetDateTime,
}

impl RawGroup {
    pub(crate) fn into_row(self) -> StoreResult<GroupRow> {
        Ok(GroupRow {
            group_id: self.group_id,
            family: Family::from_db(self.family)?,
            crew_id: self.crew_id,
            state: GroupState::parse(&self.state).map_err(|_| db::corrupt_row("group state"))?,
            epoch: self.epoch,
            rotation_due: self.rotation_due,
            log_head: self.log_head,
            state_version: self.state_version,
            members: self.members,
            admins: self.admins,
            next_seq: self.next_seq,
            created_day: self.created_day,
            ended_at: self.ended_at,
            activity_min: self.activity_min,
            succession_due: self.succession_due,
            epoch_since: self.epoch_since,
        })
    }
}

impl GroupRow {
    pub fn last_seq(&self) -> i64 {
        self.next_seq.saturating_sub(1)
    }

    pub fn active(&self) -> bool {
        self.state == GroupState::Active
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Membership {
    pub user: UserId,
    pub role: Role,
    pub state: MemberState,
    pub joined_day: Date,
    pub invite_expires: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub group: GroupRow,
    pub role: Role,
    pub state: MemberState,
    pub muted: bool,
    pub unread: bool,
    pub crew_tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCopy {
    pub device: Uuid,
    pub envelope: Vec<u8>,
    pub carries_state: bool,
    pub position: crate::dm::Position,
}

pub(crate) fn gid_ref(group: Uuid) -> String {
    group.hyphenated().to_string()
}

pub(crate) fn member_tag(ids: &CoreIds, group: Uuid, user: UserId) -> [u8; 32] {
    ids.group_member(group.as_bytes(), user.0.as_bytes())
}

pub(crate) fn user_group_tag(ids: &CoreIds, user: UserId, group: Uuid) -> [u8; 32] {
    ids.user_group(user.0.as_bytes(), group.as_bytes())
}

pub(crate) fn copy_tags(tags: &TagSet, group: Uuid) -> Vec<Vec<u8>> {
    tags.every(|ids| ids.group_copy(group.as_bytes()))
}

pub(crate) fn cursor_tags(tags: &TagSet, devices: &[Uuid], group: Uuid) -> Vec<Vec<u8>> {
    devices
        .iter()
        .flat_map(|device| tags.every(|ids| ids.group_cursor(device.as_bytes(), group.as_bytes())))
        .collect()
}

pub(crate) async fn group_key(
    store: &Store,
    conn: &mut PgConnection,
    group: Uuid,
) -> StoreResult<DataKey> {
    store
        .keys()
        .object_key_or_create(conn, Domain::GROUP, &gid_ref(group))
        .await
}

pub(crate) async fn social_key(
    store: &Store,
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<DataKey> {
    store
        .keys()
        .object_key_or_create(conn, Domain::SOCIAL, &user.0.hyphenated().to_string())
        .await
}

fn version(tag_v: i16) -> StoreResult<u32> {
    u32::try_from(tag_v).map_err(|_| db::corrupt_row("tag version"))
}

pub(crate) fn seal_member(
    dek: &DataKey,
    group: Uuid,
    tag: &[u8],
    tag_v: i16,
    user: UserId,
) -> StoreResult<Vec<u8>> {
    let row = format!("{}/{}", gid_ref(group), hex::encode(tag));
    let sealed = keys::seal_bytes(
        dek,
        Purpose::GROUP_MEMBER,
        &Binding::new(MEMBERS_TABLE, "member_sealed", &row, version(tag_v)?),
        user.0.as_bytes(),
    )?;
    exact_id(sealed)
}

pub(crate) fn open_member(
    dek: &DataKey,
    group: Uuid,
    tag: &[u8],
    tag_v: i16,
    sealed: &[u8],
) -> StoreResult<UserId> {
    let row = format!("{}/{}", gid_ref(group), hex::encode(tag));
    let opened = keys::open_bytes(
        dek,
        Purpose::GROUP_MEMBER,
        &Binding::new(MEMBERS_TABLE, "member_sealed", &row, version(tag_v)?),
        sealed,
    )?;
    Uuid::from_slice(&opened)
        .map(UserId)
        .map_err(|_| db::corrupt_row("group member"))
}

pub(crate) fn seal_ref(
    dek: &DataKey,
    user: UserId,
    tag: &[u8],
    tag_v: i16,
    group: Uuid,
) -> StoreResult<Vec<u8>> {
    let row = format!("{}/{}", user.0.hyphenated(), hex::encode(tag));
    let sealed = keys::seal_bytes(
        dek,
        Purpose::GROUP_REF,
        &Binding::new(USER_GROUPS_TABLE, "group_sealed", &row, version(tag_v)?),
        group.as_bytes(),
    )?;
    exact_id(sealed)
}

pub(crate) fn open_ref(
    dek: &DataKey,
    user: UserId,
    tag: &[u8],
    tag_v: i16,
    sealed: &[u8],
) -> StoreResult<Uuid> {
    let row = format!("{}/{}", user.0.hyphenated(), hex::encode(tag));
    let opened = keys::open_bytes(
        dek,
        Purpose::GROUP_REF,
        &Binding::new(USER_GROUPS_TABLE, "group_sealed", &row, version(tag_v)?),
        sealed,
    )?;
    Uuid::from_slice(&opened).map_err(|_| db::corrupt_row("group reference"))
}

fn exact_id(sealed: Vec<u8>) -> StoreResult<Vec<u8>> {
    if sealed.len() == SEALED_ID_LEN {
        Ok(sealed)
    } else {
        Err(db::corrupt_row("sealed id"))
    }
}

pub(crate) fn seal_record(
    dek: &DataKey,
    purpose: Purpose,
    table: &'static str,
    column: &'static str,
    row: &str,
    bytes: &[u8],
) -> StoreResult<Vec<u8>> {
    keys::seal_bytes(dek, purpose, &Binding::new(table, column, row, 0), bytes)
}

pub(crate) fn open_record(
    dek: &DataKey,
    purpose: Purpose,
    table: &'static str,
    column: &'static str,
    row: &str,
    sealed: &[u8],
) -> StoreResult<Vec<u8>> {
    keys::open_bytes(dek, purpose, &Binding::new(table, column, row, 0), sealed)
}

pub(crate) fn unique_users(users: &[UserId]) -> bool {
    let mut seen = HashSet::with_capacity(users.len());
    users
        .iter()
        .all(|user| !user.0.is_nil() && seen.insert(*user))
}

pub(crate) fn minute(at: OffsetDateTime) -> OffsetDateTime {
    crate::dm::minute(at)
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn codes_are_stable_and_unique() {
        let mut codes: Vec<&str> = Refusal::ALL.iter().map(|r| r.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Refusal::ALL.len());
        assert_eq!(Refusal::CannotAdd.code(), "group_cannot_add");
        assert_eq!(
            Error::DevicesChanged { rosters: vec![] }.code(),
            "group_devices_changed"
        );
        for family in Family::ALL {
            assert_eq!(
                Family::from_db(i16::from(family.byte())).ok(),
                Some(*family)
            );
            assert_eq!(Family::parse(family.as_str()), Ok(*family));
        }
        assert!(Family::from_db(3).is_err());
        assert!(Role::Owner > Role::Admin && Role::Admin > Role::Member);
        for role in Role::ALL {
            assert_eq!(Role::parse(role.as_str()), Ok(*role));
        }
        assert!(MemberState::parse("refused").is_err());
        assert!(GroupState::parse("hidden").is_err());
    }

    #[test]
    fn users_must_be_distinct_and_real() {
        let a = UserId(Uuid::from_u128(1));
        let b = UserId(Uuid::from_u128(2));
        assert!(unique_users(&[a, b]));
        assert!(!unique_users(&[a, a]));
        assert!(!unique_users(&[UserId(Uuid::nil())]));
        assert!(unique_users(&[]));
    }
}
