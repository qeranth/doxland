mod keys;
mod membership;
pub(crate) mod moderation;
mod pastes;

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
use crate::keys::{self as sealing, Keys};
use crate::types::{InvalidValue, UserId, Username};

pub use keys::{Bootstrap, CrewIdentity, Epoch, Rotation};
pub use membership::{
    AccountCrew, AccountInvite, Invite, KeyMaterial, NewCrew, PendingRequest, on_ban, on_block,
};
pub use moderation::{
    CrewModAction, CrewReason, STAFF_PAGE_MAX, ScanTarget, StaffCrew, StaffFilter, SweepReport,
    valid_prefix,
};
pub use pastes::{CrewBinding, CrewEntry, CrewPaste, PasteMode, bind_paste, refresh_entry};

pub const MEMBERS_MAX: i64 = 100;
pub const ADMINS_MAX: i64 = 5;
pub const PAGE_MAX: u32 = 30;
pub const PASTES_MAX: i64 = 1_000;
pub const INVITE_DAYS: i64 = 7;
pub const REQUEST_DAYS: i64 = 14;
pub const HOLD_DAYS: i64 = 30;
pub const TAG_HOLD_DAYS: i64 = 30;
pub const STAFF_TAG_HOLD_DAYS: i64 = 90;
pub const TAG_CHANGE_DAYS: i64 = 30;
pub const CREATE_EVERY_DAYS: i64 = 30;
pub const NEW_ACCOUNT_DAYS: i64 = 7;
pub const ROTATE_DAYS: i64 = 30;
pub const INVITES_PER_DAY: i32 = 20;
pub const REQUESTS_PER_DAY: i32 = 10;
pub const RENAMES_PER_DAY: i32 = 10;
pub const LOG_MAX: i64 = 20_000;
pub const ENTRY_LEN: usize = 231;
pub const EPOCH_LEN: usize = 130;
pub const LINK_LEN: usize = 60;
pub const GRANT_LEN: usize = 89;
pub const KEY_LEN: usize = 69;
pub const PASTE_ENTRY_LEN: usize = 586;
pub(crate) const CREW_LOCK: i32 = 7141;
pub(crate) const MEMBER_LOCK: i32 = 7142;
type ViewerRow = (Option<String>, bool, bool, bool, bool, bool, bool, bool);

const CREWS: &str = "core.crews";

const BY_TAG: &str = "SELECT crew_id, tag, name_sealed, description_sealed, text_v, text_state, state, \
     join_policy, owner_id, members, key_epoch, rotation_due, log_head, epoch_since, tag_changed_at, \
     membership_v, created_at, succession_due FROM crews WHERE tag = $1";
const BY_ID: &str = "SELECT crew_id, tag, name_sealed, description_sealed, text_v, text_state, state, \
     join_policy, owner_id, members, key_epoch, rotation_due, log_head, epoch_since, tag_changed_at, \
     membership_v, created_at, succession_due FROM crews WHERE crew_id = $1";
const BY_ID_LOCK: &str = "SELECT crew_id, tag, name_sealed, description_sealed, text_v, text_state, state, \
     join_policy, owner_id, members, key_epoch, rotation_due, log_head, epoch_since, tag_changed_at, \
     membership_v, created_at, succession_due FROM crews WHERE crew_id = $1 FOR UPDATE";
const ROLE_OF: &str = "SELECT crew_id, role FROM crew_members WHERE user_id = $1";
const MEMBER_IDS: &str =
    "SELECT user_id FROM crew_members WHERE crew_id = $1 ORDER BY user_id LIMIT $2";
const VIEWER: &str = "SELECT \
     (SELECT role FROM crew_members WHERE user_id = $2 AND crew_id = $1), \
     EXISTS (SELECT 1 FROM crew_invites WHERE crew_id = $1 AND user_id = $2 AND expires_at > now()), \
     EXISTS (SELECT 1 FROM crew_requests WHERE crew_id = $1 AND user_id = $2 AND expires_at > now()), \
     EXISTS (SELECT 1 FROM crew_members WHERE user_id = $2), \
     EXISTS (SELECT 1 FROM crew_requests WHERE user_id = $2 AND expires_at > now()), \
     EXISTS (SELECT 1 FROM crew_holds WHERE crew_id = $1 AND user_id = $2 AND until > now()), \
     EXISTS (SELECT 1 FROM crew_keys WHERE crew_id = $1 AND user_id = $2 AND epoch = $3), \
     EXISTS (SELECT 1 FROM crew_grants WHERE crew_id = $1 AND user_id = $2)";
const MEMBERS: &str = "SELECT m.user_id, d.username, m.role, m.joined_day FROM crew_members m \
     JOIN user_directory d ON d.user_id = m.user_id WHERE m.crew_id = $1 \
     AND ($2::text IS NULL OR (CASE m.role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, m.user_id) \
          > (CASE $2 WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, $3::uuid)) \
     ORDER BY CASE m.role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, m.user_id LIMIT $4";
const INVITES: &str = "SELECT i.user_id, d.username, i.invited_by, i.signed, i.expires_at FROM crew_invites i \
     JOIN user_directory d ON d.user_id = i.user_id WHERE i.crew_id = $1 AND i.expires_at > now() \
     ORDER BY i.created_at, i.user_id LIMIT 100";
const REQUESTS: &str = "SELECT r.user_id, d.username, r.expires_at FROM crew_requests r \
     JOIN user_directory d ON d.user_id = r.user_id WHERE r.crew_id = $1 AND r.expires_at > now() \
     ORDER BY r.created_at, r.user_id LIMIT 100";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewRole {
    Member,
    Admin,
    Owner,
}

impl CrewRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            CrewRole::Owner => "owner",
            CrewRole::Admin => "admin",
            CrewRole::Member => "member",
        }
    }

    pub fn parse(value: &str) -> Result<CrewRole, InvalidValue> {
        match value {
            "owner" => Ok(CrewRole::Owner),
            "admin" => Ok(CrewRole::Admin),
            "member" => Ok(CrewRole::Member),
            _ => Err(InvalidValue("crew role")),
        }
    }

    pub const fn manages(self) -> bool {
        matches!(self, CrewRole::Owner | CrewRole::Admin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinPolicy {
    Anyone,
    Invite,
}

impl JoinPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            JoinPolicy::Anyone => "anyone",
            JoinPolicy::Invite => "invite",
        }
    }

    pub fn parse(value: &str) -> Result<JoinPolicy, InvalidValue> {
        match value {
            "anyone" => Ok(JoinPolicy::Anyone),
            "invite" => Ok(JoinPolicy::Invite),
            _ => Err(InvalidValue("join policy")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextState {
    Checking,
    Clear,
    Held,
}

impl TextState {
    pub const fn as_str(self) -> &'static str {
        match self {
            TextState::Checking => "checking",
            TextState::Clear => "clear",
            TextState::Held => "held",
        }
    }

    pub(crate) fn parse(value: &str) -> StoreResult<TextState> {
        match value {
            "checking" => Ok(TextState::Checking),
            "clear" => Ok(TextState::Clear),
            "held" => Ok(TextState::Held),
            _ => Err(db::corrupt_row("crew text state")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrewState {
    Active,
    Hidden,
}

impl CrewState {
    pub const fn as_str(self) -> &'static str {
        match self {
            CrewState::Active => "active",
            CrewState::Hidden => "hidden",
        }
    }

    pub(crate) fn parse(value: &str) -> StoreResult<CrewState> {
        match value {
            "active" => Ok(CrewState::Active),
            "hidden" => Ok(CrewState::Hidden),
            _ => Err(db::corrupt_row("crew state")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    Reserved,
    TagTaken,
    TagHeld,
    NameInvalid,
    AlreadyMember,
    NotMember,
    Forbidden,
    Full,
    CannotInvite,
    RequestHeld,
    OwnerMustTransfer,
    CreateLimit,
    TooNew,
    RotationDue,
    EpochConflict,
    LogConflict,
    NotFound,
    Gone,
    Limit,
    TagLocked,
    Duplicate,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::Reserved => "crew_reserved",
            Refusal::TagTaken => "crew_tag_taken",
            Refusal::TagHeld => "crew_tag_held",
            Refusal::NameInvalid => "crew_name_invalid",
            Refusal::AlreadyMember => "crew_already_member",
            Refusal::NotMember => "crew_not_member",
            Refusal::Forbidden => "crew_forbidden",
            Refusal::Full => "crew_full",
            Refusal::CannotInvite => "crew_cannot_invite",
            Refusal::RequestHeld => "crew_request_held",
            Refusal::OwnerMustTransfer => "crew_owner_must_transfer",
            Refusal::CreateLimit => "crew_create_limit",
            Refusal::TooNew => "crew_too_new",
            Refusal::RotationDue => "crew_rotation_due",
            Refusal::EpochConflict => "crew_epoch_conflict",
            Refusal::LogConflict => "crew_log_conflict",
            Refusal::NotFound => "not_found",
            Refusal::Gone => "crew_gone",
            Refusal::Limit => "crew_limit",
            Refusal::TagLocked => "crew_tag_locked",
            Refusal::Duplicate => "duplicate_report",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("crew refused: {0}")]
    Refused(Refusal),
}

pub(crate) fn refused(refusal: Refusal) -> StoreError {
    metrics::counter!("doxland_core_crews_total", "action" => "refused", "code" => refusal.code())
        .increment(1);
    StoreError::Crew(Error::Refused(refusal))
}

pub(crate) fn counted(action: &'static str) {
    metrics::counter!("doxland_core_crews_total", "action" => action, "code" => "ok").increment(1);
}

#[derive(Clone, PartialEq, Eq)]
pub struct Crew {
    pub crew_id: Uuid,
    pub tag: String,
    pub name: String,
    pub description: String,
    pub text_v: i32,
    pub text_state: TextState,
    pub state: CrewState,
    pub join_policy: JoinPolicy,
    pub owner_id: UserId,
    pub members: i16,
    pub key_epoch: i32,
    pub rotation_due: bool,
    pub log_head: i64,
    pub epoch_since: OffsetDateTime,
    pub tag_changed_at: Option<OffsetDateTime>,
    pub membership_v: i64,
    pub created_at: OffsetDateTime,
    pub succession_due: bool,
}

impl fmt::Debug for Crew {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Crew")
            .field("crew_id", &self.crew_id)
            .field("tag", &self.tag)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub role: Option<CrewRole>,
    pub invited: bool,
    pub requested: bool,
    pub in_a_crew: bool,
    pub can_ask: bool,
    pub has_key: bool,
    pub has_grant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub user_id: UserId,
    pub username: Username,
    pub role: CrewRole,
    pub joined_day: Date,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberPage {
    pub items: Vec<Member>,
    pub next: Option<(CrewRole, Uuid)>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct CrewRow {
    pub(crate) crew_id: Uuid,
    pub(crate) tag: String,
    pub(crate) name_sealed: Vec<u8>,
    pub(crate) description_sealed: Option<Vec<u8>>,
    pub(crate) text_v: i32,
    pub(crate) text_state: String,
    pub(crate) state: String,
    pub(crate) join_policy: String,
    pub(crate) owner_id: Uuid,
    pub(crate) members: i16,
    pub(crate) key_epoch: i32,
    pub(crate) rotation_due: bool,
    pub(crate) log_head: i64,
    pub(crate) epoch_since: OffsetDateTime,
    pub(crate) tag_changed_at: Option<OffsetDateTime>,
    pub(crate) membership_v: i64,
    pub(crate) created_at: OffsetDateTime,
    pub(crate) succession_due: bool,
}

pub(crate) fn crew_ref(crew: Uuid) -> String {
    crew.hyphenated().to_string()
}

pub(crate) async fn crew_key(
    keys: &Keys,
    conn: &mut PgConnection,
    crew: Uuid,
) -> StoreResult<DataKey> {
    keys.object_key_or_create(conn, Domain::CREW, &crew_ref(crew))
        .await
}

pub(crate) fn seal_texts(
    dek: &DataKey,
    crew: Uuid,
    version: i32,
    name: &str,
    description: &str,
) -> StoreResult<(Vec<u8>, Option<Vec<u8>>)> {
    let row = crew_ref(crew);
    let version = u32::try_from(version).map_err(|_| InvalidValue("version"))?;
    let name = sealing::seal_text(
        dek,
        Purpose::CREW_NAME,
        &Binding::new(CREWS, "name", &row, version),
        name,
    )?
    .ok_or(InvalidValue("crew name"))?;
    let description = sealing::seal_text(
        dek,
        Purpose::CREW_DESCRIPTION,
        &Binding::new(CREWS, "description", &row, version),
        description,
    )?;
    Ok((name, description))
}

impl CrewRow {
    pub(crate) fn open(self, dek: &DataKey) -> StoreResult<Crew> {
        let row = crew_ref(self.crew_id);
        let version = u32::try_from(self.text_v).map_err(|_| db::corrupt_row("crew text"))?;
        let name = sealing::open_text(
            Some(dek),
            Purpose::CREW_NAME,
            &Binding::new(CREWS, "name", &row, version),
            Some(&self.name_sealed),
        )?;
        let description = sealing::open_text(
            Some(dek),
            Purpose::CREW_DESCRIPTION,
            &Binding::new(CREWS, "description", &row, version),
            self.description_sealed.as_deref(),
        )?;
        Ok(Crew {
            crew_id: self.crew_id,
            tag: self.tag,
            name,
            description,
            text_v: self.text_v,
            text_state: TextState::parse(&self.text_state)?,
            state: CrewState::parse(&self.state)?,
            join_policy: JoinPolicy::parse(&self.join_policy)
                .map_err(|_| db::corrupt_row("join policy"))?,
            owner_id: UserId(self.owner_id),
            members: self.members,
            key_epoch: self.key_epoch,
            rotation_due: self.rotation_due,
            log_head: self.log_head,
            epoch_since: self.epoch_since,
            tag_changed_at: self.tag_changed_at,
            membership_v: self.membership_v,
            created_at: self.created_at,
            succession_due: self.succession_due,
        })
    }
}

pub(crate) async fn locked(conn: &mut PgConnection, crew: Uuid) -> StoreResult<CrewRow> {
    let row: Option<CrewRow> = sqlx::query_as(BY_ID_LOCK)
        .bind(crew)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    row.ok_or_else(|| refused(Refusal::NotFound))
}

pub(crate) async fn role_of(
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<Option<(Uuid, CrewRole)>> {
    let row: Option<(Uuid, String)> = sqlx::query_as(ROLE_OF)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    row.map(|(crew, role)| {
        CrewRole::parse(&role)
            .map(|role| (crew, role))
            .map_err(|_| db::corrupt_row("crew role"))
    })
    .transpose()
}

pub(crate) async fn role_in(
    conn: &mut PgConnection,
    crew: Uuid,
    user: UserId,
) -> StoreResult<Option<CrewRole>> {
    Ok(role_of(conn, user)
        .await?
        .filter(|(found, _)| *found == crew)
        .map(|(_, role)| role))
}

pub(crate) async fn bump(conn: &mut PgConnection, crew: Uuid) -> StoreResult<()> {
    sqlx::query(
        "UPDATE crews SET membership_v = membership_v + 1, \
         members = (SELECT count(*) FROM crew_members WHERE crew_id = $1) WHERE crew_id = $1",
    )
    .bind(crew)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct Crews<'a> {
    store: &'a Store,
}

impl<'a> Crews<'a> {
    pub(crate) fn new(store: &'a Store) -> Crews<'a> {
        Crews { store }
    }

    pub(crate) fn store(self) -> &'a Store {
        self.store
    }

    async fn opened(
        &self,
        conn: &mut PgConnection,
        row: Option<CrewRow>,
    ) -> StoreResult<Option<Crew>> {
        let Some(row) = row else {
            return Ok(None);
        };
        let Some(dek) = self
            .store
            .keys()
            .object_key(conn, Domain::CREW, &crew_ref(row.crew_id))
            .await?
        else {
            return Err(db::corrupt_row("crew key"));
        };
        row.open(&dek).map(Some)
    }

    pub async fn by_tag(&self, tag: &str) -> StoreResult<Option<Crew>> {
        if !valid_tag(tag) {
            return Ok(None);
        }
        self.store
            .timed("crews.by_tag", async {
                let mut conn = self.store.acquire().await?;
                let row: Option<CrewRow> = sqlx::query_as(BY_TAG)
                    .bind(tag)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                self.opened(&mut conn, row).await
            })
            .await
    }

    pub async fn by_id(&self, crew: Uuid) -> StoreResult<Option<Crew>> {
        self.store
            .timed("crews.by_id", async {
                let mut conn = self.store.acquire().await?;
                let row: Option<CrewRow> = sqlx::query_as(BY_ID)
                    .bind(crew)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(db::db)?;
                self.opened(&mut conn, row).await
            })
            .await
    }

    pub async fn member_ids(&self, crew: Uuid) -> StoreResult<Vec<UserId>> {
        self.store
            .timed("crews.member_ids", async {
                let mut conn = self.store.acquire().await?;
                let ids: Vec<Uuid> = sqlx::query_scalar(MEMBER_IDS)
                    .bind(crew)
                    .bind(MEMBERS_MAX)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                Ok(ids.into_iter().map(UserId).collect())
            })
            .await
    }

    pub async fn membership(&self, user: UserId) -> StoreResult<Option<(Uuid, CrewRole)>> {
        self.store
            .timed("crews.membership", async {
                let mut conn = self.store.acquire().await?;
                role_of(&mut conn, user).await
            })
            .await
    }

    pub async fn viewer(&self, crew: &Crew, user: UserId) -> StoreResult<Viewer> {
        self.store
            .timed("crews.viewer", async {
                let mut conn = self.store.acquire().await?;
                let (role, invited, requested, in_a_crew, asking, held, has_key, has_grant): ViewerRow =
                    sqlx::query_as(VIEWER)
                        .bind(crew.crew_id)
                        .bind(user.0)
                        .bind(crew.key_epoch)
                        .fetch_one(&mut *conn)
                        .await
                        .map_err(db::db)?;
                let role = role
                    .as_deref()
                    .map(CrewRole::parse)
                    .transpose()
                    .map_err(|_| db::corrupt_row("crew role"))?;
                let can_ask = role.is_none()
                    && !in_a_crew
                    && !asking
                    && !held
                    && !invited
                    && crew.join_policy == JoinPolicy::Anyone
                    && crew.state == CrewState::Active
                    && i64::from(crew.members) < MEMBERS_MAX;
                Ok(Viewer {
                    role,
                    invited,
                    requested,
                    in_a_crew,
                    can_ask,
                    has_key,
                    has_grant,
                })
            })
            .await
    }

    pub async fn members(
        &self,
        crew: Uuid,
        after: Option<(CrewRole, Uuid)>,
        limit: u32,
    ) -> StoreResult<MemberPage> {
        let limit = i64::from(limit.clamp(1, PAGE_MAX));
        self.store
            .timed("crews.members", async {
                let mut conn = self.store.acquire().await?;
                let rows: Vec<(Uuid, String, String, Date)> = sqlx::query_as(MEMBERS)
                    .bind(crew)
                    .bind(after.map(|(role, _)| role.as_str()))
                    .bind(after.map(|(_, user)| user))
                    .bind(limit + 1)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > limit;
                let mut items = Vec::with_capacity(rows.len());
                for (user, name, role, joined_day) in
                    rows.into_iter().take(usize::try_from(limit).unwrap_or(0))
                {
                    items.push(Member {
                        user_id: UserId(user),
                        username: Username::parse(&name)
                            .map_err(|_| db::corrupt_row("username"))?,
                        role: CrewRole::parse(&role).map_err(|_| db::corrupt_row("crew role"))?,
                        joined_day,
                    });
                }
                let next = items
                    .last()
                    .filter(|_| more)
                    .map(|member| (member.role, member.user_id.0));
                Ok(MemberPage { items, next })
            })
            .await
    }

    pub async fn pending(&self, crew: Uuid) -> StoreResult<(Vec<Invite>, Vec<PendingRequest>)> {
        self.store
            .timed("crews.pending", async {
                let mut conn = self.store.acquire().await?;
                let invites: Vec<(Uuid, String, Uuid, bool, OffsetDateTime)> =
                    sqlx::query_as(INVITES)
                        .bind(crew)
                        .fetch_all(&mut *conn)
                        .await
                        .map_err(db::db)?;
                let requests: Vec<(Uuid, String, OffsetDateTime)> = sqlx::query_as(REQUESTS)
                    .bind(crew)
                    .fetch_all(&mut *conn)
                    .await
                    .map_err(db::db)?;
                let invites = invites
                    .into_iter()
                    .map(|(user, name, by, signed, expires_at)| {
                        Ok(Invite {
                            user_id: UserId(user),
                            username: Username::parse(&name)
                                .map_err(|_| db::corrupt_row("username"))?,
                            invited_by: UserId(by),
                            signed,
                            expires_at,
                        })
                    })
                    .collect::<StoreResult<Vec<Invite>>>()?;
                let requests = requests
                    .into_iter()
                    .map(|(user, name, expires_at)| {
                        Ok(PendingRequest {
                            user_id: UserId(user),
                            username: Username::parse(&name)
                                .map_err(|_| db::corrupt_row("username"))?,
                            expires_at,
                        })
                    })
                    .collect::<StoreResult<Vec<PendingRequest>>>()?;
                Ok((invites, requests))
            })
            .await
    }
}

pub fn valid_tag(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    (2..=5).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_follow_the_pattern() {
        for good in ["ab", "ink", "a1b2c", "zz9"] {
            assert!(valid_tag(good), "{good}");
        }
        for bad in ["a", "abcdef", "1ab", "Ab", "a-b", "a b", "", "ab\u{0}", "ı"] {
            assert!(!valid_tag(bad), "{bad:?}");
        }
    }

    #[test]
    fn roles_order_and_parse() {
        assert!(CrewRole::Owner > CrewRole::Admin && CrewRole::Admin > CrewRole::Member);
        for role in [CrewRole::Owner, CrewRole::Admin, CrewRole::Member] {
            assert_eq!(CrewRole::parse(role.as_str()), Ok(role));
        }
        assert!(CrewRole::Admin.manages() && !CrewRole::Member.manages());
        assert!(JoinPolicy::parse("closed").is_err());
    }
}
