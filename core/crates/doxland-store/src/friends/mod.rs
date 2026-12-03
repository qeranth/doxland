pub(crate) mod graph;
mod retention;

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

use std::fmt;

use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose;
use doxland_seal::tags::CoreIds;
use doxland_seal::{DataKey, Domain};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::keys::{self, TagSet};
use crate::social::SEALED_ID_LEN;
use crate::types::{InvalidValue, UserId};

pub use graph::{FriendItem, RequestItem, erase, on_block};
pub(crate) use graph::{are_friends, group_adds_of, settings_of};
pub use retention::PruneReport;

pub const FRIENDS_MAX: i64 = 1_000;
pub const PENDING_MAX: i64 = 200;
pub const REQUESTS_PER_DAY: i16 = 50;
pub const NEW_ACCOUNT_REQUESTS_PER_DAY: i16 = 10;
pub const NEW_ACCOUNT_DAYS: i64 = 7;
pub const REQUEST_DAYS: i64 = 30;
pub const HOLD_DAYS: i64 = 30;
pub const PAGE_MAX: u32 = 50;
pub const DAILY_KEEP_DAYS: i64 = 2;
pub(crate) const FRIEND_LOCK: i32 = 7150;
pub(crate) const NOTICE_PREFIX: &str = "friend";

const FRIENDS: &str = "core.friends";
const REQUESTS: &str = "core.friend_requests";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requests {
    Everyone,
    Following,
    Nobody,
}

impl Requests {
    pub const fn as_str(self) -> &'static str {
        match self {
            Requests::Everyone => "everyone",
            Requests::Following => "following",
            Requests::Nobody => "nobody",
        }
    }

    pub fn parse(value: &str) -> Result<Requests, InvalidValue> {
        match value {
            "everyone" => Ok(Requests::Everyone),
            "following" => Ok(Requests::Following),
            "nobody" => Ok(Requests::Nobody),
            _ => Err(InvalidValue("friend requests setting")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListVisibility {
    Me,
    Friends,
    Everyone,
}

impl ListVisibility {
    pub const fn as_str(self) -> &'static str {
        match self {
            ListVisibility::Me => "me",
            ListVisibility::Friends => "friends",
            ListVisibility::Everyone => "everyone",
        }
    }

    pub fn parse(value: &str) -> Result<ListVisibility, InvalidValue> {
        match value {
            "me" => Ok(ListVisibility::Me),
            "friends" => Ok(ListVisibility::Friends),
            "everyone" => Ok(ListVisibility::Everyone),
            _ => Err(InvalidValue("friend list setting")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Settings {
    pub requests: Requests,
    pub list: ListVisibility,
    pub group_adds: bool,
}

impl Settings {
    pub const DEFAULT: Settings = Settings {
        requests: Requests::Everyone,
        list: ListVisibility::Me,
        group_adds: true,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    None,
    Sent,
    Received,
    Friends,
}

impl State {
    pub const fn as_str(self) -> &'static str {
        match self {
            State::None => "none",
            State::Sent => "sent",
            State::Received => "received",
            State::Friends => "friends",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Request,
    Cancel,
    Accept,
    Decline,
    Remove,
}

impl Action {
    pub const ALL: [Action; 5] = [
        Action::Request,
        Action::Cancel,
        Action::Accept,
        Action::Decline,
        Action::Remove,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Action::Request => "request",
            Action::Cancel => "cancel",
            Action::Accept => "accept",
            Action::Decline => "decline",
            Action::Remove => "remove",
        }
    }

    pub fn parse(value: &str) -> Result<Action, InvalidValue> {
        Action::ALL
            .into_iter()
            .find(|action| action.as_str() == value)
            .ok_or(InvalidValue("friend action"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Relation {
    pub state: State,
    pub can_request: bool,
    pub list_visible: bool,
    pub count: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    CannotRequest,
    NotFound,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::CannotRequest => "friend_cannot_request",
            Refusal::NotFound => "not_found",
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
    #[error("friend action refused: {0}")]
    Refused(Refusal),
}

impl Error {
    pub fn refusal(&self) -> Refusal {
        match self {
            Error::Refused(refusal) => *refusal,
        }
    }
}

pub(crate) fn refused(refusal: Refusal) -> StoreError {
    metrics::counter!("doxland_core_friends_total", "op" => "check", "outcome" => refusal.code())
        .increment(1);
    StoreError::Friend(Error::Refused(refusal))
}

#[derive(Debug, Clone, Copy)]
pub struct Friends<'a> {
    store: &'a Store,
}

impl<'a> Friends<'a> {
    pub(crate) fn new(store: &'a Store) -> Friends<'a> {
        Friends { store }
    }

    pub(crate) fn store(self) -> &'a Store {
        self.store
    }
}

pub(crate) fn friend_tag(ids: &CoreIds, owner: UserId, other: UserId) -> [u8; 32] {
    ids.friend_pair(owner.0.as_bytes(), other.0.as_bytes())
}

pub(crate) fn request_tag(ids: &CoreIds, requester: UserId, target: UserId) -> [u8; 32] {
    ids.friend_request(requester.0.as_bytes(), target.0.as_bytes())
}

pub(crate) fn friend_tags(tags: &TagSet, owner: UserId, other: UserId) -> Vec<Vec<u8>> {
    tags.every(|ids| friend_tag(ids, owner, other))
}

pub(crate) fn request_tags(tags: &TagSet, requester: UserId, target: UserId) -> Vec<Vec<u8>> {
    tags.every(|ids| request_tag(ids, requester, target))
}

pub(crate) fn notice_keys(tags: &TagSet, requester: UserId, target: UserId) -> Vec<String> {
    request_tags(tags, requester, target)
        .iter()
        .filter_map(|tag| crate::social::notifications::withdraw_key(NOTICE_PREFIX, tag))
        .collect()
}

pub(crate) fn utc_today() -> Date {
    OffsetDateTime::now_utc().date()
}

pub(crate) fn day_after(day: Date, days: i64) -> StoreResult<Date> {
    day.checked_add(Duration::days(days))
        .ok_or_else(|| db::corrupt_row("day"))
}

fn binding<'b>(
    table: &'static str,
    column: &'static str,
    row: &'b str,
    tag_v: i16,
) -> StoreResult<Binding<'b>> {
    let version = u32::try_from(tag_v).map_err(|_| db::corrupt_row("tag version"))?;
    Ok(Binding::new(table, column, row, version))
}

pub(crate) fn row_ref(owner: UserId, tag: &[u8]) -> String {
    format!("{}/{}", owner.0.hyphenated(), hex::encode(tag))
}

pub(crate) async fn social_key(
    store: &Store,
    conn: &mut PgConnection,
    owner: UserId,
) -> StoreResult<DataKey> {
    store
        .keys()
        .object_key_or_create(conn, Domain::SOCIAL, &owner.0.hyphenated().to_string())
        .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sealed {
    Friend,
    Party,
}

impl Sealed {
    const fn place(self) -> (&'static str, &'static str, Purpose) {
        match self {
            Sealed::Friend => (FRIENDS, "friend_sealed", Purpose::FRIEND_TARGET),
            Sealed::Party => (REQUESTS, "party_sealed", Purpose::FRIEND_REQUEST_PARTY),
        }
    }
}

pub(crate) fn seal_user(
    dek: &DataKey,
    kind: Sealed,
    owner: UserId,
    tag: &[u8],
    tag_v: i16,
    user: UserId,
) -> StoreResult<Vec<u8>> {
    let (table, column, purpose) = kind.place();
    let row = row_ref(owner, tag);
    let sealed = keys::seal_bytes(
        dek,
        purpose,
        &binding(table, column, &row, tag_v)?,
        user.0.as_bytes(),
    )?;
    if sealed.len() == SEALED_ID_LEN {
        Ok(sealed)
    } else {
        Err(db::corrupt_row("sealed friend"))
    }
}

pub(crate) fn open_user(
    dek: &DataKey,
    kind: Sealed,
    owner: UserId,
    tag: &[u8],
    tag_v: i16,
    sealed: &[u8],
) -> StoreResult<UserId> {
    if sealed.len() != SEALED_ID_LEN || tag.len() != 32 {
        return Err(db::corrupt_row("sealed friend"));
    }
    let (table, column, purpose) = kind.place();
    let row = row_ref(owner, tag);
    let opened = keys::open_bytes(dek, purpose, &binding(table, column, &row, tag_v)?, sealed)?;
    Uuid::from_slice(&opened)
        .map(UserId)
        .map_err(|_| db::corrupt_row("sealed friend"))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn codes_and_settings_round_trip() {
        for action in Action::ALL {
            assert_eq!(Action::parse(action.as_str()), Ok(action));
        }
        assert!(Action::parse("block").is_err());
        assert!(Action::parse("Request").is_err());
        for value in [Requests::Everyone, Requests::Following, Requests::Nobody] {
            assert_eq!(Requests::parse(value.as_str()), Ok(value));
        }
        for value in [
            ListVisibility::Me,
            ListVisibility::Friends,
            ListVisibility::Everyone,
        ] {
            assert_eq!(ListVisibility::parse(value.as_str()), Ok(value));
        }
        assert!(Requests::parse("friends").is_err());
        assert!(ListVisibility::parse("").is_err());
        assert_eq!(Refusal::CannotRequest.code(), "friend_cannot_request");
        assert_eq!(State::Received.as_str(), "received");
        assert_eq!(
            Settings::DEFAULT,
            Settings {
                requests: Requests::Everyone,
                list: ListVisibility::Me,
                group_adds: true,
            }
        );
    }

    #[test]
    fn rows_name_their_owner_and_tag() {
        let owner = UserId(Uuid::from_u128(7));
        let row = row_ref(owner, &[0xab; 32]);
        assert!(row.starts_with("00000000-0000-0000-0000-000000000007/abab"));
        assert_eq!(row.len(), 36 + 1 + 64);
    }

    #[test]
    fn days_are_checked() {
        let day = time::macros::date!(2026 - 11 - 09);
        assert_eq!(
            day_after(day, 30).unwrap(),
            time::macros::date!(2026 - 12 - 09)
        );
        assert!(day_after(Date::MAX, 1).is_err());
    }
}
