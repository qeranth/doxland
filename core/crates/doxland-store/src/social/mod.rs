pub(crate) mod badges;
pub(crate) mod banners;
pub(crate) mod blocks;
pub(crate) mod cards;
pub(crate) mod contests;
pub(crate) mod directory;
pub(crate) mod discovery;
pub(crate) mod erase;
pub(crate) mod follows;
pub mod mentions;
pub(crate) mod milestones;
pub(crate) mod notifications;
#[cfg(test)]
mod plans;
pub(crate) mod reactions;
pub(crate) mod retention;
pub(crate) mod similar;
pub(crate) mod user_stats;
pub(crate) mod weekly;

use std::fmt;

use doxland_seal::tags::{CoreIds, ReactionTarget as ReactorTarget};
use doxland_seal::{Binding, DataKey, Domain, Purpose as SealPurpose};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime, Weekday};
use uuid::Uuid;

use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::types::{InvalidValue, PasteId, PasteStatus, UserId};

pub use crate::comments::{CommentView, PostedComment, THREAD_DEPTH_MAX, Threaded};
pub use badges::BadgeAward;
pub use banners::{
    BANNER_COLUMNS_MAX, BANNER_LINES_MAX, Banner, BannerProblem, NewBanner, check_banner,
};
pub use cards::{CardPaste, CardUser};
pub use contests::{
    Contest, ContestEntry, ContestMine, ContestSummary, ENTRY_LINES_MAX, EntryOutcome, GALLERY_MAX,
    HeldVote, ModContest, NewEntry, NewVote, THEMES, VOTE_IDS_MAX, VoteOutcome, default_theme,
    entry_closes_at, final_at, opens_at, phase_at, voting_closes_at,
};
pub use directory::{DIRECTORY_VERSION_MAX, DirectoryApply, DirectoryEntry, DirectoryPush};
pub use discovery::{DiscoverHome, HomeContest, SyncReport};
pub use follows::{FollowState, RelatedUser, Relation};
pub use notifications::{
    NoticeActor, NoticeContest, NoticeCrew, NoticePaste, Notification, NotificationPrefs, ReadMark,
    TELEGRAM_LIMIT_MAX, TelegramItem, TelegramPage,
};
pub use reactions::{COUNTS_LOOKUP_MAX, Counts, ReactionState, ReactionTarget};
pub use retention::PruneReport;
pub use similar::{SimilarBatch, SimilaritySig};
pub use user_stats::UserStats;
pub use weekly::{BestItem, BestList, freeze_at};

pub(crate) const DIRECTORY_LOCK: i32 = 7115;
pub(crate) const CONTEST_LOCK: i32 = 7113;
pub(crate) const BADGE_LOCK: i32 = 7114;
pub(crate) const WEEKLY_LOCK: i32 = 7116;

macro_rules! code_enum {
    ($name:ident, $what:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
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

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

code_enum!(ReactionCode, "reaction", {
    Plus => "plus", Lol => "lol", Heart => "heart", Wow => "wow", Hmm => "hmm", Thanks => "thanks",
    Cheer => "cheer", Confused => "confused", Approve => "approve", Ugh => "ugh", Happy => "happy",
    Starry => "starry",
});
code_enum!(NotificationType, "notification type", {
    Comment => "comment", Reply => "reply", Mention => "mention", Reaction => "reaction",
    Follow => "follow", Milestone => "milestone", FollowingPaste => "following_paste",
    FollowingMore => "following_more", Badge => "badge", Contest => "contest",
    Moderation => "moderation", Legacy => "legacy", CrewInvite => "crew_invite",
    CrewRequest => "crew_request", CrewJoined => "crew_joined", CrewRemoved => "crew_removed",
    CrewRole => "crew_role", Today => "today", Photo => "photo", Crew => "crew",
    Message => "message", MessageWaiting => "message_waiting", FriendRequest => "friend_request",
    FriendAccepted => "friend_accepted", GroupInvite => "group_invite", GroupAdded => "group_added",
    GroupRemoved => "group_removed", GroupRole => "group_role", Friend => "friend", Group => "group",
});
code_enum!(NotifyEvent, "notification event", {
    Accepted => "accepted", Refused => "refused", Disqualified => "disqualified", Voting => "voting",
    Place => "place", Hidden => "hidden", Removed => "removed", Restored => "restored",
    Appeal => "appeal", Start => "start", Week => "week", Day => "day",
});
code_enum!(Badge, "badge", {
    FirstPaste => "first_paste", TenPastes => "ten_pastes", Views100 => "views_100",
    Views1000 => "views_1000", WellLiked => "well_liked", AsciiArtist => "ascii_artist",
    Conversation => "conversation", Helpful => "helpful", WeeklyBest => "weekly_best",
    ContestEntrant => "contest_entrant", ContestPodium => "contest_podium",
    ContestWinner => "contest_winner", PasteOfTheDay => "paste_of_the_day",
});
code_enum!(ContestState, "contest state", {
    Scheduled => "scheduled", Entry => "entry", Voting => "voting", Counting => "counting",
    Final => "final",
});
code_enum!(EntryState, "entry state", {
    Pending => "pending", Accepted => "accepted", Rejected => "rejected", Withdrawn => "withdrawn",
    Disqualified => "disqualified",
});
code_enum!(VoteState, "vote state", { Counted => "counted", Held => "held", Void => "void" });
code_enum!(DirectoryState, "directory state", { Active => "active", Banned => "banned" });
code_enum!(Eligibility, "eligibility", {
    Age => "age", Activity => "activity", Banned => "banned", Account => "account",
});

impl ReactionCode {
    pub const FREE: &'static [ReactionCode] = &[
        ReactionCode::Plus,
        ReactionCode::Lol,
        ReactionCode::Heart,
        ReactionCode::Wow,
        ReactionCode::Hmm,
        ReactionCode::Thanks,
    ];

    pub fn premium(self) -> bool {
        !ReactionCode::FREE.contains(&self)
    }

    pub(crate) fn texts(codes: &[ReactionCode]) -> Vec<&'static str> {
        codes.iter().map(|code| code.as_str()).collect()
    }

    pub(crate) fn parse_all(values: &[String]) -> StoreResult<Vec<ReactionCode>> {
        let mut out = Vec::with_capacity(values.len());
        for value in values {
            out.push(ReactionCode::parse(value).map_err(|_| db::corrupt_row("reaction"))?);
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

impl NotificationType {
    pub const SWITCHABLE: &'static [NotificationType] = &[
        NotificationType::Comment,
        NotificationType::Reply,
        NotificationType::Mention,
        NotificationType::Reaction,
        NotificationType::Follow,
        NotificationType::Milestone,
        NotificationType::FollowingPaste,
        NotificationType::Badge,
        NotificationType::Contest,
        NotificationType::Moderation,
        NotificationType::Legacy,
        NotificationType::Crew,
        NotificationType::Today,
        NotificationType::Photo,
        NotificationType::Friend,
        NotificationType::Group,
    ];
    pub const TELEGRAM_DEFAULT: &'static [NotificationType] = &[
        NotificationType::Comment,
        NotificationType::Reply,
        NotificationType::Mention,
        NotificationType::Milestone,
        NotificationType::Contest,
        NotificationType::Moderation,
        NotificationType::Legacy,
        NotificationType::Today,
    ];

    pub(crate) fn switch(self) -> NotificationType {
        match self {
            NotificationType::FollowingMore => NotificationType::FollowingPaste,
            NotificationType::CrewInvite
            | NotificationType::CrewRequest
            | NotificationType::CrewJoined
            | NotificationType::CrewRemoved
            | NotificationType::CrewRole => NotificationType::Crew,
            NotificationType::FriendRequest | NotificationType::FriendAccepted => {
                NotificationType::Friend
            }
            NotificationType::GroupInvite
            | NotificationType::GroupAdded
            | NotificationType::GroupRemoved
            | NotificationType::GroupRole => NotificationType::Group,
            NotificationType::MessageWaiting => NotificationType::Message,
            other => other,
        }
    }
}

impl NotifyEvent {
    pub fn after(status: PasteStatus) -> NotifyEvent {
        match status {
            PasteStatus::Active => NotifyEvent::Restored,
            PasteStatus::Hidden => NotifyEvent::Hidden,
            PasteStatus::Removed | PasteStatus::Deleted => NotifyEvent::Removed,
        }
    }
}

impl Badge {
    pub(crate) fn contest(self) -> bool {
        matches!(
            self,
            Badge::ContestEntrant | Badge::ContestPodium | Badge::ContestWinner
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Week(Date);

impl Week {
    pub fn containing(at: OffsetDateTime) -> Week {
        let date = at.to_offset(time::UtcOffset::UTC).date();
        let back = i64::from(date.weekday().number_days_from_monday());
        Week(date - Duration::days(back))
    }

    pub fn from_monday(date: Date) -> Result<Week, InvalidValue> {
        if date.weekday() == Weekday::Monday {
            Ok(Week(date))
        } else {
            Err(InvalidValue("week"))
        }
    }

    pub fn parse(value: &str) -> Result<Week, InvalidValue> {
        let invalid = InvalidValue("week");
        let (year, week) = value.split_once("-w").ok_or(invalid)?;
        let digits =
            |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_digit());
        if !digits(year, 4) || !digits(week, 2) {
            return Err(invalid);
        }
        let year: i32 = year.parse().map_err(|_| invalid)?;
        let week: u8 = week.parse().map_err(|_| invalid)?;
        Date::from_iso_week_date(year, week, Weekday::Monday)
            .map(Week)
            .map_err(|_| invalid)
    }

    pub fn monday(self) -> Date {
        self.0
    }

    pub fn start(self) -> OffsetDateTime {
        self.0.midnight().assume_utc()
    }

    pub fn end(self) -> OffsetDateTime {
        self.start() + Duration::weeks(1)
    }

    #[must_use]
    pub fn next(self) -> Week {
        Week(self.0 + Duration::weeks(1))
    }

    #[must_use]
    pub fn previous(self) -> Week {
        Week(self.0 - Duration::weeks(1))
    }

    pub fn iso_week(self) -> u8 {
        self.0.iso_week()
    }

    pub fn label(self) -> String {
        let (year, week, _) = self.0.to_iso_week_date();
        format!("{year:04}-w{week:02}")
    }

    pub fn day(self) -> String {
        format!(
            "{:04}-{:02}-{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day()
        )
    }
}

impl fmt::Display for Week {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

#[derive(Clone, Debug)]
pub struct TagKeys(CoreIds);

impl TagKeys {
    pub fn new(ids: CoreIds) -> Result<TagKeys, InvalidValue> {
        if ids.version() == 0 || ids.version() > u32::from(TAG_VERSION_MAX) {
            return Err(InvalidValue("tag keys"));
        }
        Ok(TagKeys(ids))
    }

    pub fn version(&self) -> u16 {
        u16::try_from(self.0.version()).unwrap_or(TAG_VERSION_MAX)
    }

    pub(crate) fn tag_v(&self) -> i16 {
        i16::try_from(self.version()).unwrap_or(i16::MAX)
    }

    pub fn reactor(&self, target: TagTarget<'_>, user: UserId) -> [u8; 32] {
        match target {
            TagTarget::Paste(id) => self
                .0
                .reactor(ReactorTarget::Paste(id.as_str()), user.0.as_bytes()),
            TagTarget::Comment(id) => {
                let id = id.hyphenated().to_string();
                self.0
                    .reactor(ReactorTarget::Comment(&id), user.0.as_bytes())
            }
        }
    }

    pub fn reactor_author(&self, reactor: UserId, author: UserId) -> [u8; 32] {
        self.0
            .reactor_author(reactor.0.as_bytes(), author.0.as_bytes())
    }

    pub fn block_pair(&self, owner: UserId, target: UserId) -> [u8; 32] {
        self.0.block_pair(owner.0.as_bytes(), target.0.as_bytes())
    }

    pub fn vote(&self, week: Week, voter: UserId) -> [u8; 32] {
        self.0.vote(&week.day(), voter.0.as_bytes())
    }
}

pub const TAG_VERSION_MAX: u16 = 32_767;

#[derive(Clone, Debug)]
pub struct SocialKeys {
    versions: Vec<TagKeys>,
}

pub(crate) const TAG_VERSIONS_MAX: usize = 8;

impl SocialKeys {
    pub fn new(current: TagKeys, older: Vec<TagKeys>) -> Result<SocialKeys, InvalidValue> {
        let mut versions = Vec::with_capacity(older.len() + 1);
        versions.push(current);
        versions.extend(older);
        let unique = versions.iter().enumerate().all(|(at, keys)| {
            versions[..at]
                .iter()
                .all(|other| other.version() != keys.version())
        });
        if !unique || versions.len() > TAG_VERSIONS_MAX {
            return Err(InvalidValue("tag keys"));
        }
        Ok(SocialKeys { versions })
    }

    pub(crate) fn current(&self) -> &TagKeys {
        &self.versions[0]
    }

    pub(crate) fn all(&self) -> &[TagKeys] {
        &self.versions
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTarget<'a> {
    Paste(&'a PasteId),
    Comment(Uuid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealPlace<'a> {
    pub purpose: u16,
    pub table: &'static str,
    pub column: &'static str,
    pub row: &'a str,
    pub version: u32,
}

pub const BLOCK_TARGET: u16 = 0x0B01;
pub const CONTEST_VOTER: u16 = 0x0C01;
pub const SEALED_ID_LEN: usize = 67;

pub struct IdSealer {
    key: DataKey,
    purpose: SealPurpose,
}

impl fmt::Debug for IdSealer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdSealer")
            .field("purpose", &self.purpose.id)
            .finish_non_exhaustive()
    }
}

impl IdSealer {
    pub fn blocks(key: DataKey) -> IdSealer {
        IdSealer {
            key,
            purpose: SealPurpose::BLOCK_TARGET,
        }
    }

    pub fn votes(key: DataKey) -> IdSealer {
        IdSealer {
            key,
            purpose: SealPurpose::CONTEST_VOTER,
        }
    }

    fn binding<'a>(&self, place: &'a SealPlace<'_>) -> StoreResult<Binding<'a>> {
        if place.purpose != self.purpose.id {
            return Err(sealing_failed());
        }
        Ok(Binding::new(
            place.table,
            place.column,
            place.row,
            place.version,
        ))
    }

    pub(crate) fn seal(&self, place: &SealPlace<'_>, id: Uuid) -> StoreResult<Vec<u8>> {
        let binding = self.binding(place)?;
        let sealed = doxland_seal::seal(&self.key, self.purpose, &binding, id.as_bytes())
            .map_err(|_| sealing_failed())?;
        if sealed.len() == SEALED_ID_LEN && sealed.starts_with(b"DXS1") {
            Ok(sealed)
        } else {
            Err(sealing_failed())
        }
    }

    pub(crate) fn open(&self, place: &SealPlace<'_>, sealed: &[u8]) -> StoreResult<Uuid> {
        let binding = self.binding(place)?;
        let opened = doxland_seal::open(&self.key, self.purpose, &binding, sealed)
            .map_err(|_| sealing_failed())?;
        Uuid::from_slice(&opened).map_err(|_| sealing_failed())
    }
}

fn sealing_failed() -> StoreError {
    tracing::error!(
        code = "social_seal_failed",
        "a sealed account reference failed"
    );
    db::corrupt_row("sealed reference")
}

impl crate::Store {
    pub async fn social_keys(&self) -> StoreResult<SocialKeys> {
        let versions = self.keys().core_ids_versions().await?;
        let mut tags = Vec::with_capacity(versions.len());
        for ids in versions.iter().take(TAG_VERSIONS_MAX) {
            tags.push(TagKeys::new((**ids).clone()).map_err(StoreError::Invalid)?);
        }
        let mut tags = tags.into_iter();
        let current = tags.next().ok_or(StoreError::Keys)?;
        SocialKeys::new(current, tags.collect()).map_err(StoreError::Invalid)
    }

    pub async fn block_sealer(&self, blocker: UserId) -> StoreResult<IdSealer> {
        let mut conn = self.acquire().await?;
        let key = self
            .keys()
            .object_key_or_create(
                &mut conn,
                Domain::SOCIAL,
                &blocker.0.hyphenated().to_string(),
            )
            .await?;
        Ok(IdSealer::blocks(key))
    }

    pub async fn vote_sealer(&self, week: Week) -> StoreResult<IdSealer> {
        let mut conn = self.acquire().await?;
        let key = self
            .keys()
            .object_key_or_create(&mut conn, Domain::CONTEST, &week.day())
            .await?;
        Ok(IdSealer::votes(key))
    }
}

macro_rules! active_ban {
    ($user:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM banned_actors b WHERE b.kind = 'user' AND b.subject = ",
            $user,
            "::text AND b.lifted_at IS NULL AND (b.expires_at IS NULL OR b.expires_at > now()))"
        )
    };
}
pub(crate) use active_ban;

macro_rules! qualified {
    ($user:literal) => {
        concat!(
            "(EXISTS (SELECT 1 FROM user_directory qd WHERE qd.user_id = ",
            $user,
            " AND qd.state = 'active' AND qd.joined_at <= now() - interval '7 days') AND NOT ",
            $crate::social::active_ban!($user),
            ")"
        )
    };
}
pub(crate) use qualified;

macro_rules! public_paste {
    ($alias:literal) => {
        concat!(
            $alias,
            ".visibility = 'public' AND ",
            $alias,
            ".purpose IS NULL AND NOT ",
            $alias,
            ".encrypted AND NOT ",
            $alias,
            ".burn_after_read AND ",
            $alias,
            ".max_views IS NULL"
        )
    };
}
pub(crate) use public_paste;

pub(crate) const USER_ACTIVE: &str = concat!(
    "SELECT d.state = 'active' AND NOT ",
    active_ban!("d.user_id"),
    " FROM user_directory d WHERE d.user_id = $1"
);
pub(crate) const USER_QUALIFIED: &str = concat!("SELECT ", qualified!("$1::uuid"));
pub(crate) const MARK_DIRTY: &str = "INSERT INTO user_stats AS s (user_id, pastes, views, reactions, \
     followers, following, per_month, top, dirty, computed_at) \
     SELECT d.user_id, 0, 0, 0, 0, 0, array_fill(0, ARRAY[12]), ARRAY[]::text[], true, '2000-01-01 00:00:00+00' \
     FROM user_directory d WHERE d.user_id = ANY($1) \
     ON CONFLICT (user_id) DO UPDATE SET dirty = true WHERE NOT s.dirty";

pub(crate) async fn active_user(conn: &mut PgConnection, user: UserId) -> StoreResult<bool> {
    let active: Option<bool> = sqlx::query_scalar(USER_ACTIVE)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(active == Some(true))
}

pub(crate) async fn qualified_user(conn: &mut PgConnection, user: UserId) -> StoreResult<bool> {
    sqlx::query_scalar(USER_QUALIFIED)
        .bind(user.0)
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn mark_dirty(conn: &mut PgConnection, users: &[UserId]) -> StoreResult<()> {
    let mut ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(MARK_DIRTY)
        .bind(&ids)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) const FORGET_REACTIONS: &str = "DELETE FROM paste_reactions WHERE paste_id = ANY($1)";
pub(crate) const FORGET_COMMENT_REACTIONS: &str =
    "DELETE FROM comment_reactions WHERE paste_id = ANY($1)";
pub(crate) const FORGET_DISCOVERY: &str = "DELETE FROM discovery WHERE paste_id = ANY($1)";
pub(crate) const FORGET_MILESTONES: &str = "DELETE FROM paste_milestones WHERE paste_id = ANY($1)";
pub(crate) const FORGET_NOTIFICATIONS: &str = "DELETE FROM notifications WHERE paste_id = ANY($1)";
pub(crate) const FORGET_FANOUT: &str = "DELETE FROM social_fanout WHERE paste_id = ANY($1)";
pub(crate) const FORGET_ENTRIES: &str = "UPDATE contest_entries e SET state = 'rejected' \
     FROM contests c WHERE c.week = e.week AND e.paste_id = ANY($1) \
     AND e.state IN ('pending', 'accepted') AND c.state <> 'final'";
pub(crate) const FORGET_OWNERS: &str =
    "SELECT DISTINCT owner_id FROM pastes WHERE id = ANY($1) AND owner_id IS NOT NULL";

pub(crate) async fn forget_paste(conn: &mut PgConnection, ids: &[&str]) -> StoreResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    for sql in [
        FORGET_REACTIONS,
        FORGET_COMMENT_REACTIONS,
        FORGET_DISCOVERY,
        FORGET_MILESTONES,
        FORGET_NOTIFICATIONS,
        FORGET_FANOUT,
        FORGET_ENTRIES,
    ] {
        sqlx::query(sql)
            .bind(ids)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    let owners: Vec<Uuid> = sqlx::query_scalar(FORGET_OWNERS)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let owners: Vec<UserId> = owners.into_iter().map(UserId).collect();
    mark_dirty(conn, &owners).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use doxland_seal::PurposeKey;

    fn keys(version: u32, seed: u8) -> TagKeys {
        let key = PurposeKey::from_bytes([seed; 32]).unwrap();
        TagKeys::new(CoreIds::new(&key, version).unwrap()).unwrap()
    }

    #[test]
    fn weeks_parse_iso_labels_and_refuse_everything_else() {
        let week = Week::parse("2026-w45").unwrap();
        assert_eq!(week.day(), "2026-11-02");
        assert_eq!(week.label(), "2026-w45");
        assert_eq!(Week::parse("2020-w53").unwrap().day(), "2020-12-28");
        for bad in [
            "2026-w54",
            "2026-W45",
            "2026-w4",
            "26-w45",
            "2026-w00",
            "2026w45",
            "",
            "2026-w45 ",
        ] {
            assert!(Week::parse(bad).is_err(), "{bad}");
        }
        let monday = week.start();
        assert_eq!(Week::containing(monday), week);
        assert_eq!(
            Week::containing(monday - Duration::nanoseconds(1)),
            week.previous()
        );
        assert_eq!(Week::containing(week.end() - Duration::seconds(1)), week);
        assert!(Week::from_monday(week.monday() + Duration::days(1)).is_err());
    }

    #[test]
    fn tags_are_keyed_separated_by_purpose_and_order() {
        let a = UserId(Uuid::from_u128(1));
        let b = UserId(Uuid::from_u128(2));
        let k = keys(1, 10);
        let other = keys(2, 50);
        assert_eq!(k.block_pair(a, b), k.block_pair(a, b));
        assert_ne!(k.block_pair(a, b), k.block_pair(b, a));
        assert_ne!(k.block_pair(a, b), other.block_pair(a, b));
        assert_ne!(k.reactor_author(a, b), k.block_pair(a, b));
        let id = PasteId::parse("Ab3dE5gH9jK1").unwrap();
        assert_ne!(
            k.reactor(TagTarget::Paste(&id), a),
            k.reactor(TagTarget::Comment(Uuid::from_u128(3)), a)
        );
        let week = Week::parse("2026-w45").unwrap();
        assert_ne!(k.vote(week, a), k.vote(week.next(), a));
        assert_ne!(k.vote(week, a), k.vote(week, b));
    }

    #[test]
    fn social_keys_refuse_duplicate_versions_and_redact() {
        assert!(SocialKeys::new(keys(1, 10), vec![keys(1, 50)]).is_err());
        let both = SocialKeys::new(keys(2, 10), vec![keys(1, 50)]).unwrap();
        assert_eq!(both.current().version(), 2);
        assert_eq!(both.all().len(), 2);
        assert!(format!("{both:?}").contains("redacted"));
        let key = PurposeKey::from_bytes([3; 32]).unwrap();
        assert!(TagKeys::new(CoreIds::new(&key, 0).unwrap()).is_err());
    }

    #[test]
    fn premium_reactions_are_exactly_the_last_six() {
        let premium: Vec<&str> = ReactionCode::ALL
            .iter()
            .filter(|code| code.premium())
            .map(|code| code.as_str())
            .collect();
        assert_eq!(
            premium,
            ["cheer", "confused", "approve", "ugh", "happy", "starry"]
        );
    }
}
