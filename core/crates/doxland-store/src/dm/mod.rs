mod delivery;
mod devices;
mod reports;
pub(crate) mod retention;
mod send;
mod threads;
mod waits;

use std::fmt;

use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use doxland_seal::{DataKey, Domain};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, Keys};
use crate::types::{InvalidValue, UserId};

pub use delivery::{Copy, PendingCopies};
pub(crate) use devices::own_device;
pub use devices::{BUNDLES_MAX, BundleTarget};
pub use devices::{Bundle, DeviceRow, IdentityRow, NewDevice, NewIdentity, Prekey};
pub use reports::{EvidenceItem, NewMessageReport};
pub use retention::PruneReport;
pub(crate) use send::guard_positions;
pub use send::{Delivery, Envelope, NewSend, Position, SendOutcome, Sent};
pub use threads::{
    Access, Conversation, Peer, Reach, Readiness, Unread, close_account, close_pair,
};
pub use waits::WaitNotice;

pub const DEVICES_MAX: usize = 5;
pub const ENVELOPES_MAX: usize = 9;
pub const PREKEY_UPLOAD_MAX: usize = 100;
pub const PREKEYS_STORED_MAX: i64 = 100;
pub const PAGE_MAX: u32 = 30;
pub const PENDING_MAX: i64 = 100;
pub const ACK_MAX: usize = 100;
pub const POSITIONS_PER_PAIR: i64 = 8;
pub const STARTS_PER_DAY: i32 = 10;
pub const NEW_ACCOUNT_STARTS_PER_DAY: i32 = 3;
pub const NEW_ACCOUNT_DAYS: i64 = 7;
pub const HOLD_DAYS: i64 = 30;
pub const COPY_DAYS: i64 = 30;
pub const PHOTO_DAYS: i64 = 30;
pub const ACKED_KEEP_MINUTES: i64 = 10;
pub const SEND_KEEP_HOURS: i64 = 24;
pub const PREVIOUS_IDENTITY_DAYS: i64 = 30;
pub const WAIT_DAYS: i64 = 7;
pub const WAIT_NOTICES_PER_DAY: i16 = 5;
pub const PHOTOS_MAX: usize = 4;
pub const REPORT_ITEMS_MAX: usize = 10;
pub const IDENTITY_LEN: usize = 254;
pub const ROSTER_MIN_LEN: usize = 182;
pub const ROSTER_MAX_LEN: usize = 518;
pub const PREKEY_LEN: usize = 102;
pub const ENVELOPE_MIN_LEN: usize = 27;
pub const ENVELOPE_MAX_LEN: usize = 22_042;

const IDENTITIES: &str = "core.dm_identities";
const COPIES: &str = "core.dm_copies";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Everyone,
    Following,
    Friends,
    Nobody,
}

impl Who {
    pub const DEFAULT: Who = Who::Everyone;
    pub const ALL: [Who; 4] = [Who::Everyone, Who::Following, Who::Friends, Who::Nobody];

    pub const fn as_str(self) -> &'static str {
        match self {
            Who::Everyone => "everyone",
            Who::Following => "following",
            Who::Friends => "friends",
            Who::Nobody => "nobody",
        }
    }

    pub fn parse(value: &str) -> Result<Who, InvalidValue> {
        Who::ALL
            .into_iter()
            .find(|who| who.as_str() == value)
            .ok_or(InvalidValue("who"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConvState {
    Request,
    Open,
    Declined,
    Closed,
}

impl ConvState {
    pub const fn as_str(self) -> &'static str {
        match self {
            ConvState::Request => "request",
            ConvState::Open => "open",
            ConvState::Declined => "declined",
            ConvState::Closed => "closed",
        }
    }

    pub(crate) fn parse(value: &str) -> StoreResult<ConvState> {
        match value {
            "request" => Ok(ConvState::Request),
            "open" => Ok(ConvState::Open),
            "declined" => Ok(ConvState::Declined),
            "closed" => Ok(ConvState::Closed),
            _ => Err(db::corrupt_row("conversation state")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    NotAllowed,
    RequestPending,
    DevicesChanged,
    StateReused,
    DeviceRemoved,
    DevicesFull,
    Limit,
    VersionConflict,
    NoIdentity,
    IdentityExists,
    NotFound,
    KeysFull,
    DuplicateReport,
    DeviceConflict,
    PrekeyServed,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::NotAllowed => "dm_not_allowed",
            Refusal::RequestPending => "dm_request_pending",
            Refusal::DevicesChanged => "dm_devices_changed",
            Refusal::StateReused => "dm_state_reused",
            Refusal::DeviceRemoved => "dm_device_removed",
            Refusal::DevicesFull => "dm_devices_full",
            Refusal::Limit => "dm_limit",
            Refusal::VersionConflict => "version_conflict",
            Refusal::NoIdentity => "dm_no_identity",
            Refusal::IdentityExists => "dm_identity_exists",
            Refusal::NotFound => "not_found",
            Refusal::KeysFull => "dm_keys_full",
            Refusal::DuplicateReport => "duplicate_report",
            Refusal::DeviceConflict => "dm_device_conflict",
            Refusal::PrekeyServed => "dm_prekey_served",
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
    #[error("message refused: {0}")]
    Refused(Refusal),
    #[error("devices changed")]
    DevicesChanged {
        sender_roster: Option<i32>,
        recipient_roster: Option<i32>,
    },
    #[error("ratchet position reused")]
    StateReused { device: Uuid },
}

impl Error {
    pub fn refusal(&self) -> Refusal {
        match self {
            Error::Refused(refusal) => *refusal,
            Error::DevicesChanged { .. } => Refusal::DevicesChanged,
            Error::StateReused { .. } => Refusal::StateReused,
        }
    }
}

pub(crate) fn refused(refusal: Refusal) -> StoreError {
    metrics::counter!("doxland_store_dm_refusals_total", "code" => refusal.code()).increment(1);
    StoreError::Dm(Error::Refused(refusal))
}

#[derive(Debug, Clone, Copy)]
pub struct Dm<'a> {
    store: &'a Store,
}

impl<'a> Dm<'a> {
    pub(crate) fn new(store: &'a Store) -> Dm<'a> {
        Dm { store }
    }

    pub(crate) fn store(self) -> &'a Store {
        self.store
    }
}

pub(crate) fn minute(at: OffsetDateTime) -> OffsetDateTime {
    at.replace_second(0)
        .and_then(|at| at.replace_nanosecond(0))
        .unwrap_or(at)
}

pub(crate) fn utc_day(at: OffsetDateTime) -> Date {
    at.to_offset(time::UtcOffset::UTC).date()
}

pub(crate) fn pair(a: UserId, b: UserId) -> (Uuid, Uuid) {
    if a.0 < b.0 { (a.0, b.0) } else { (b.0, a.0) }
}

pub(crate) fn conversation_ref(conv: Uuid) -> String {
    conv.hyphenated().to_string()
}

pub(crate) fn copy_row(conv: Uuid, seq: i64, device: Uuid) -> String {
    format!("{}/{seq}/{}", conv.hyphenated(), device.hyphenated())
}

pub(crate) async fn conversation_key(
    keys: &Keys,
    conn: &mut PgConnection,
    conversation: Uuid,
) -> StoreResult<DataKey> {
    keys.object_key_or_create(conn, Domain::CONVERSATION, &conversation_ref(conversation))
        .await
}

pub(crate) fn seal_copy(
    dek: &DataKey,
    conv: Uuid,
    seq: i64,
    device: Uuid,
    envelope: &[u8],
    meta: &[u8],
) -> StoreResult<(Vec<u8>, Vec<u8>)> {
    let row = copy_row(conv, seq, device);
    let sealed = keys::seal_bytes(
        dek,
        Purpose::DM_COPY,
        &Binding::new(COPIES, "envelope", &row, 0),
        envelope,
    )?;
    let meta = keys::seal_bytes(
        dek,
        Purpose::DM_COPY_META,
        &Binding::new(COPIES, "meta", &row, 0),
        meta,
    )?;
    Ok((sealed, meta))
}

pub(crate) fn open_copy(
    dek: &DataKey,
    conv: Uuid,
    seq: i64,
    device: Uuid,
    envelope: &[u8],
    meta: &[u8],
) -> StoreResult<(Vec<u8>, Vec<u8>)> {
    let row = copy_row(conv, seq, device);
    let opened = keys::open_bytes(
        dek,
        Purpose::DM_COPY,
        &Binding::new(COPIES, "envelope", &row, 0),
        envelope,
    )?;
    let meta = keys::open_bytes(
        dek,
        Purpose::DM_COPY_META,
        &Binding::new(COPIES, "meta", &row, 0),
        meta,
    )?;
    Ok((opened, meta))
}

pub(crate) fn seal_identity(
    dek: &DataKey,
    user: UserId,
    version: u32,
    identity: &[u8],
) -> StoreResult<Vec<u8>> {
    let row = user.0.hyphenated().to_string();
    keys::seal_bytes(
        dek,
        Purpose::DM_IDENTITY,
        &Binding::new(IDENTITIES, "identity", &row, version),
        identity,
    )
}

pub(crate) fn open_identity(
    dek: &DataKey,
    user: UserId,
    version: u32,
    sealed: &[u8],
) -> StoreResult<Vec<u8>> {
    let row = user.0.hyphenated().to_string();
    keys::open_bytes(
        dek,
        Purpose::DM_IDENTITY,
        &Binding::new(IDENTITIES, "identity", &row, version),
        sealed,
    )
}

pub(crate) fn seal_roster(
    dek: &DataKey,
    user: UserId,
    version: u32,
    roster: &[u8],
) -> StoreResult<Vec<u8>> {
    let row = user.0.hyphenated().to_string();
    keys::seal_bytes(
        dek,
        Purpose::DM_ROSTER,
        &Binding::new(IDENTITIES, "roster", &row, version),
        roster,
    )
}

pub(crate) fn open_roster(
    dek: &DataKey,
    user: UserId,
    version: u32,
    sealed: &[u8],
) -> StoreResult<Vec<u8>> {
    let row = user.0.hyphenated().to_string();
    keys::open_bytes(
        dek,
        Purpose::DM_ROSTER,
        &Binding::new(IDENTITIES, "roster", &row, version),
        sealed,
    )
}

pub(crate) fn version(value: i32) -> StoreResult<u32> {
    u32::try_from(value).map_err(|_| db::corrupt_row("version"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_stable() {
        for (refusal, code) in [
            (Refusal::NotAllowed, "dm_not_allowed"),
            (Refusal::RequestPending, "dm_request_pending"),
            (Refusal::DevicesChanged, "dm_devices_changed"),
            (Refusal::StateReused, "dm_state_reused"),
            (Refusal::DeviceRemoved, "dm_device_removed"),
            (Refusal::DevicesFull, "dm_devices_full"),
            (Refusal::Limit, "dm_limit"),
            (Refusal::VersionConflict, "version_conflict"),
        ] {
            assert_eq!(refusal.code(), code);
        }
        for who in Who::ALL {
            assert_eq!(Who::parse(who.as_str()), Ok(who));
        }
        assert_eq!(Who::DEFAULT, Who::Everyone);
        assert!(Who::parse("friends_only").is_err());
        assert_eq!(Refusal::DeviceConflict.code(), "dm_device_conflict");
        assert_eq!(Refusal::PrekeyServed.code(), "dm_prekey_served");
    }

    #[test]
    fn pairs_order_their_members() {
        let a = UserId(Uuid::from_u128(1));
        let b = UserId(Uuid::from_u128(2));
        assert_eq!(pair(a, b), pair(b, a));
        assert_eq!(pair(a, b).0, a.0);
    }

    #[test]
    fn minutes_drop_seconds() {
        let at = time::macros::datetime!(2026-11-08 10:11:12.5 UTC);
        assert_eq!(minute(at), time::macros::datetime!(2026-11-08 10:11:00 UTC));
        assert_eq!(utc_day(at), time::macros::date!(2026 - 11 - 08));
    }
}
