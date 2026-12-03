use std::collections::HashMap;

use doxland_seal::dxs1::Binding;
use doxland_seal::registry::Purpose as SealPurpose;
use doxland_seal::{DataKey, Domain};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::Keys;
use crate::Store;
use crate::db;
use crate::error::{StoreError, StoreResult};
use crate::rows::{PasteRow, paste_columns, unlock_all};
use crate::social::directory::entries_on;
use crate::social::{Badge, NotificationType, NotifyEvent, ReactionCode, Week, public_paste};
use crate::types::{InvalidValue, Keyset, Page, PageRequest, PasteId, UserId, Username};

pub const NOTIFICATIONS_PER_ACCOUNT: i64 = 1000;
pub const UNREAD_COUNT_CAP: i64 = 1000;
pub const TELEGRAM_LIMIT_MAX: u32 = 200;
pub const READ_RETENTION: time::Duration = time::Duration::days(30);
pub const RETENTION: time::Duration = time::Duration::days(90);
pub const DELIVERY_RETENTION: time::Duration = time::Duration::hours(24);
pub const MESSAGE_NOTICE_GAP: time::Duration = time::Duration::minutes(30);

pub(crate) const PREFS: &str =
    "SELECT site, telegram, telegram_linked FROM notification_prefs WHERE user_id = $1";
pub(crate) const RECIPIENT: &str = concat!(
    "SELECT d.state = 'active' AND NOT ",
    crate::social::active_ban!("d.user_id"),
    ", p.site, p.telegram, p.telegram_linked FROM user_directory d \
     LEFT JOIN notification_prefs p ON p.user_id = d.user_id WHERE d.user_id = $1"
);
pub(crate) const INSERT: &str = "INSERT INTO notifications AS n (user_id, type, actor_id, paste_id, \
     comment_id, codes, threshold, badge, week, place, event, count, group_key, read_at, crew_id, att_id, \
     id, actor_sealed) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $16, $17, COALESCE($18, uuidv7()), $19) \
     ON CONFLICT (user_id, group_key) WHERE read_at IS NULL AND group_key IS NOT NULL DO UPDATE SET \
     count = LEAST(n.count + $15, 1000000), \
     codes = CASE WHEN n.codes IS NULL AND EXCLUDED.codes IS NULL THEN NULL \
     ELSE ARRAY(SELECT DISTINCT c FROM unnest(COALESCE(n.codes, ARRAY[]::text[]) \
     || COALESCE(EXCLUDED.codes, ARRAY[]::text[])) AS c ORDER BY 1) END, \
     actor_id = EXCLUDED.actor_id, updated_at = now() \
     RETURNING n.id, (xmax = 0) AS inserted";
pub(crate) const TRIM: &str = "DELETE FROM notifications WHERE id IN (SELECT id FROM notifications \
     WHERE user_id = $1 ORDER BY updated_at DESC, id DESC OFFSET $2 LIMIT 100)";
pub(crate) const PENDING_DELIVERY: &str =
    "SELECT EXISTS (SELECT 1 FROM notify_deliveries WHERE notification_id = $1)";
pub(crate) const DELIVER: &str =
    "INSERT INTO notify_deliveries (notification_id, user_id) VALUES ($1, $2)";
pub(crate) const UPSERT_PREFS: &str = "INSERT INTO notification_prefs AS p (user_id, site, telegram) \
     VALUES ($1, $2, $3) ON CONFLICT (user_id) DO UPDATE SET site = EXCLUDED.site, \
     telegram = EXCLUDED.telegram, updated_at = now() RETURNING telegram_linked";
pub(crate) const LINK: &str = "INSERT INTO notification_prefs AS p (user_id, site, telegram, telegram_linked) \
     SELECT d.user_id, $2, $3, $4 FROM user_directory d WHERE d.user_id = $1 \
     ON CONFLICT (user_id) DO UPDATE SET telegram_linked = EXCLUDED.telegram_linked, updated_at = now() \
     RETURNING user_id";
pub(crate) const DROP_DELIVERIES: &str = "DELETE FROM notify_deliveries WHERE user_id = $1";
macro_rules! notification_columns {
    () => {
        "n.id, n.type, n.actor_id, n.paste_id, n.comment_id, n.codes, n.threshold, n.badge, n.week, \
         n.place, n.event, n.count, n.created_at, n.updated_at, n.read_at, n.crew_id, n.att_id, n.actor_sealed"
    };
}
pub(crate) const LIST: &str = concat!(
    "SELECT ",
    notification_columns!(),
    " FROM notifications n WHERE n.user_id = $1 AND n.type = ANY($2) \
     AND ($3::timestamptz IS NULL OR (n.updated_at, n.id) < ($3, $4::uuid)) \
     ORDER BY n.updated_at DESC, n.id DESC LIMIT $5"
);
pub(crate) const UNREAD: &str = "SELECT count(*) FROM (SELECT 1 FROM notifications \
     WHERE user_id = $1 AND read_at IS NULL AND type = ANY($2) LIMIT $3) AS u";
pub(crate) const UNREAD_ALL: &str = "SELECT count(*) FROM (SELECT 1 FROM notifications \
     WHERE user_id = $1 AND read_at IS NULL LIMIT $2) AS u";
pub(crate) const CREWS: &str =
    "SELECT crew_id, tag FROM crews WHERE crew_id = ANY($1) AND state = 'active'";
pub(crate) const MESSAGE_THROTTLE: &str = "INSERT INTO dm_notices AS m (user_id, notified_at) \
     VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET notified_at = EXCLUDED.notified_at \
     WHERE m.notified_at <= $3 RETURNING m.user_id";
pub(crate) const READ_THROUGH: &str = "UPDATE notifications n SET read_at = now() \
     FROM (SELECT updated_at, id FROM notifications WHERE id = $2 AND user_id = $1) AS t \
     WHERE n.user_id = $1 AND n.read_at IS NULL AND (n.updated_at, n.id) <= (t.updated_at, t.id)";
pub(crate) const READ_ALL: &str =
    "UPDATE notifications SET read_at = now() WHERE user_id = $1 AND read_at IS NULL";
pub(crate) const TELEGRAM: &str = concat!(
    "SELECT d.seq, d.user_id, ",
    notification_columns!(),
    " FROM notify_deliveries d JOIN notifications n ON n.id = d.notification_id \
     WHERE d.seq > $1 ORDER BY d.seq LIMIT $2"
);
pub(crate) const TELEGRAM_TAIL: &str =
    "SELECT COALESCE(max(seq), 0) FROM notify_deliveries WHERE seq > $1";
pub(crate) const ACK: &str = "DELETE FROM notify_deliveries WHERE seq <= $1";
pub(crate) const PASTES: &str = concat!(
    "SELECT ",
    paste_columns!(),
    ", (",
    public_paste!("p"),
    ") AS public_class FROM pastes p WHERE p.id = ANY($1)"
);
pub(crate) const THEMES: &str = "SELECT week, theme FROM contests WHERE week = ANY($1)";
pub(crate) const PASTE_OWNER: &str =
    "SELECT owner_id FROM pastes WHERE id = $1 AND purpose IS NULL";
pub(crate) const MENTIONS_TODAY: &str = "SELECT count(*) FROM notifications \
     WHERE actor_id = $1 AND type = 'mention' AND created_at >= $2";
pub(crate) const WITHDRAW: &str =
    "DELETE FROM notifications WHERE user_id = $1 AND group_key = ANY($2)";
pub(crate) const TELEGRAM_OPTED: &str = "SELECT p.user_id FROM notification_prefs p \
     JOIN user_directory d ON d.user_id = p.user_id \
     WHERE p.user_id = ANY($1) AND p.telegram_linked AND $2 = ANY(p.telegram) AND d.state = 'active'";
pub(crate) const GROUP_THROTTLE: &str = "INSERT INTO group_notices AS g (user_id, notified_at) \
     SELECT u, $2 FROM unnest($1::uuid[]) AS u ON CONFLICT (user_id) DO UPDATE SET notified_at = EXCLUDED.notified_at \
     WHERE g.notified_at <= $3 RETURNING g.user_id";
pub(crate) const ACTOR_TABLE: &str = "core.notifications";
pub(crate) const ACTOR_COLUMN: &str = "actor_sealed";
pub const GROUP_NOTICE_GAP: time::Duration = time::Duration::minutes(30);
pub const GROUP_NOTICE_BATCH_MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPrefs {
    pub site: Vec<NotificationType>,
    pub telegram: Vec<NotificationType>,
    pub telegram_linked: bool,
}

impl NotificationPrefs {
    pub fn defaults() -> NotificationPrefs {
        NotificationPrefs {
            site: NotificationType::SWITCHABLE.to_vec(),
            telegram: NotificationType::TELEGRAM_DEFAULT.to_vec(),
            telegram_linked: false,
        }
    }

    fn from_columns(
        site: Option<Vec<String>>,
        telegram: Option<Vec<String>>,
        linked: Option<bool>,
    ) -> StoreResult<NotificationPrefs> {
        let defaults = NotificationPrefs::defaults();
        Ok(NotificationPrefs {
            site: match site {
                Some(values) => parse_types(&values)?,
                None => defaults.site,
            },
            telegram: match telegram {
                Some(values) => parse_types(&values)?,
                None => defaults.telegram,
            },
            telegram_linked: linked.unwrap_or(false),
        })
    }

    fn site_on(&self, kind: NotificationType) -> bool {
        if ALWAYS_ON_SITE.contains(&kind) {
            return true;
        }
        !TELEGRAM_ONLY.contains(&kind) && self.site.contains(&kind.switch())
    }

    fn telegram_on(&self, kind: NotificationType) -> bool {
        self.telegram_linked && !SITE_ONLY.contains(&kind) && self.telegram.contains(&kind.switch())
    }

    fn listed(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> =
            Vec::with_capacity(self.site.len() + 8 + ALWAYS_ON_SITE.len());
        out.extend(ALWAYS_ON_SITE.iter().map(|kind| kind.as_str()));
        for kind in &self.site {
            match kind {
                NotificationType::Crew => out.extend(
                    [
                        NotificationType::CrewInvite,
                        NotificationType::CrewRequest,
                        NotificationType::CrewJoined,
                        NotificationType::CrewRemoved,
                        NotificationType::CrewRole,
                    ]
                    .map(NotificationType::as_str),
                ),
                NotificationType::FollowingPaste => out.extend([
                    NotificationType::FollowingPaste.as_str(),
                    NotificationType::FollowingMore.as_str(),
                ]),
                NotificationType::Friend => out.extend([
                    NotificationType::FriendRequest.as_str(),
                    NotificationType::FriendAccepted.as_str(),
                ]),
                kind if TELEGRAM_ONLY.contains(kind) => {}
                other => out.push(other.as_str()),
            }
        }
        out
    }

    fn lists_everything(&self) -> bool {
        NotificationType::SWITCHABLE
            .iter()
            .filter(|kind| !TELEGRAM_ONLY.contains(kind))
            .all(|kind| self.site.contains(kind))
    }
}

pub(crate) const TELEGRAM_ONLY: [NotificationType; 2] =
    [NotificationType::Message, NotificationType::Group];
pub(crate) const ALWAYS_ON_SITE: [NotificationType; 5] = [
    NotificationType::MessageWaiting,
    NotificationType::GroupInvite,
    NotificationType::GroupAdded,
    NotificationType::GroupRemoved,
    NotificationType::GroupRole,
];
pub(crate) const SITE_ONLY: [NotificationType; 2] =
    [NotificationType::GroupRemoved, NotificationType::GroupRole];
pub(crate) const SEALED_ACTOR: [NotificationType; 5] = [
    NotificationType::MessageWaiting,
    NotificationType::FriendRequest,
    NotificationType::FriendAccepted,
    NotificationType::GroupInvite,
    NotificationType::GroupAdded,
];

fn parse_types(values: &[String]) -> StoreResult<Vec<NotificationType>> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let kind =
            NotificationType::parse(value).map_err(|_| db::corrupt_row("notification type"))?;
        out.push(kind);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

pub(crate) fn check_types(
    types: &[NotificationType],
    field: &'static str,
) -> StoreResult<Vec<&'static str>> {
    let mut seen = Vec::with_capacity(types.len());
    for kind in types {
        let telegram_only = field == "telegram" && TELEGRAM_ONLY.contains(kind);
        let switchable =
            NotificationType::SWITCHABLE.contains(kind) && !TELEGRAM_ONLY.contains(kind);
        if !(switchable || telegram_only) || seen.contains(kind) {
            return Err(StoreError::Field {
                field,
                code: "invalid",
            });
        }
        seen.push(*kind);
    }
    seen.sort();
    Ok(seen.iter().map(|kind| kind.as_str()).collect())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Notice {
    pub(crate) user: Option<UserId>,
    pub(crate) kind: Option<NotificationType>,
    pub(crate) actor: Option<UserId>,
    pub(crate) paste_id: Option<String>,
    pub(crate) comment_id: Option<Uuid>,
    pub(crate) codes: Option<Vec<ReactionCode>>,
    pub(crate) threshold: Option<i32>,
    pub(crate) badge: Option<Badge>,
    pub(crate) week: Option<Week>,
    pub(crate) place: Option<i16>,
    pub(crate) event: Option<NotifyEvent>,
    pub(crate) count: i32,
    pub(crate) repeat_actor: bool,
    pub(crate) group: Option<String>,
    pub(crate) crew_id: Option<Uuid>,
    pub(crate) att_id: Option<[u8; 16]>,
    pub(crate) id: Option<Uuid>,
    pub(crate) actor_sealed: Option<Vec<u8>>,
}

impl Notice {
    pub(crate) fn new(user: UserId, kind: NotificationType) -> Notice {
        Notice {
            user: Some(user),
            kind: Some(kind),
            count: 1,
            ..Notice::default()
        }
    }
}

pub(crate) async fn recipient_prefs(
    conn: &mut PgConnection,
    user: UserId,
) -> StoreResult<Option<NotificationPrefs>> {
    type Row = (bool, Option<Vec<String>>, Option<Vec<String>>, Option<bool>);
    let row: Option<Row> = sqlx::query_as(RECIPIENT)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match row {
        Some((true, site, telegram, linked)) => Ok(Some(NotificationPrefs::from_columns(
            site, telegram, linked,
        )?)),
        _ => Ok(None),
    }
}

pub(crate) async fn notify(conn: &mut PgConnection, notice: Notice) -> StoreResult<Option<Uuid>> {
    let (Some(user), Some(kind)) = (notice.user, notice.kind) else {
        return Err(StoreError::Invalid(InvalidValue("notification")));
    };
    if notice.actor == Some(user) {
        return Ok(None);
    }
    let Some(prefs) = recipient_prefs(conn, user).await? else {
        return Ok(None);
    };
    let (site, telegram) = (prefs.site_on(kind), prefs.telegram_on(kind));
    if !site && !telegram {
        return Ok(None);
    }
    let codes = notice.codes.as_deref().map(ReactionCode::texts);
    let (id, inserted): (Uuid, bool) = sqlx::query_as(INSERT)
        .bind(user.0)
        .bind(kind.as_str())
        .bind(notice.actor.map(|actor| actor.0))
        .bind(notice.paste_id.as_deref())
        .bind(notice.comment_id)
        .bind(codes)
        .bind(notice.threshold)
        .bind(notice.badge.map(Badge::as_str))
        .bind(notice.week.map(Week::monday))
        .bind(notice.place)
        .bind(notice.event.map(NotifyEvent::as_str))
        .bind(notice.count.max(1))
        .bind(notice.group.as_deref())
        .bind((!site).then(OffsetDateTime::now_utc))
        .bind(if notice.repeat_actor {
            0
        } else {
            notice.count.max(1)
        })
        .bind(notice.crew_id)
        .bind(notice.att_id.as_ref().map(<[u8; 16]>::as_slice))
        .bind(notice.id)
        .bind(notice.actor_sealed.as_deref())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)?;
    if inserted {
        sqlx::query(TRIM)
            .bind(user.0)
            .bind(NOTIFICATIONS_PER_ACCOUNT)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
    }
    if telegram {
        let pending: bool = sqlx::query_scalar(PENDING_DELIVERY)
            .bind(id)
            .fetch_one(&mut *conn)
            .await
            .map_err(db::db)?;
        if !pending {
            sqlx::query(DELIVER)
                .bind(id)
                .bind(user.0)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
        }
    }
    metrics::counter!("doxland_core_notifications_total", "type" => kind.as_str()).increment(1);
    Ok(Some(id))
}

pub(crate) async fn message_notice(
    conn: &mut PgConnection,
    user: UserId,
    now: OffsetDateTime,
) -> StoreResult<bool> {
    let Some(prefs) = recipient_prefs(conn, user).await? else {
        return Ok(false);
    };
    if !prefs.telegram_on(NotificationType::Message) {
        return Ok(false);
    }
    let claimed: Option<Uuid> = sqlx::query_scalar(MESSAGE_THROTTLE)
        .bind(user.0)
        .bind(now)
        .bind(now - MESSAGE_NOTICE_GAP)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if claimed.is_none() {
        metrics::counter!("doxland_core_message_notices_total", "outcome" => "throttled")
            .increment(1);
        return Ok(false);
    }
    let notice = Notice::new(user, NotificationType::Message);
    let sent = notify(conn, notice).await?.is_some();
    metrics::counter!(
        "doxland_core_message_notices_total",
        "outcome" => if sent { "queued" } else { "skipped" }
    )
    .increment(1);
    Ok(sent)
}

pub(crate) fn withdraw_key(prefix: &str, tag: &[u8]) -> Option<String> {
    let valid = (3..=16).contains(&prefix.len())
        && prefix.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    let head = tag.get(..20).filter(|_| valid)?;
    Some(format!("{prefix}:{}", hex::encode(head)))
}

fn actor_binding(id: &str) -> Binding<'_> {
    Binding::new(ACTOR_TABLE, ACTOR_COLUMN, id, 0)
}

pub(crate) async fn notify_sealed(
    store: &Store,
    conn: &mut PgConnection,
    recipient: UserId,
    kind: NotificationType,
    actor: UserId,
    group: Option<String>,
) -> StoreResult<Option<Uuid>> {
    if !SEALED_ACTOR.contains(&kind) {
        return Err(StoreError::Invalid(InvalidValue("notification")));
    }
    if actor == recipient {
        return Ok(None);
    }
    let id = Uuid::now_v7();
    let row = id.hyphenated().to_string();
    let dek = store
        .keys()
        .object_key_or_create(conn, Domain::SOCIAL, &recipient.0.hyphenated().to_string())
        .await?;
    let sealed = crate::keys::seal_bytes(
        &dek,
        SealPurpose::NOTIFICATION_ACTOR,
        &actor_binding(&row),
        actor.0.as_bytes(),
    )?;
    if sealed.len() != crate::social::SEALED_ID_LEN {
        return Err(db::corrupt_row("sealed actor"));
    }
    let mut notice = Notice::new(recipient, kind);
    notice.id = Some(id);
    notice.actor_sealed = Some(sealed);
    notice.group = group;
    notify(conn, notice).await
}

pub(crate) async fn withdraw(
    conn: &mut PgConnection,
    user: UserId,
    keys: &[String],
) -> StoreResult<u64> {
    if keys.is_empty() {
        return Ok(0);
    }
    let removed = sqlx::query(WITHDRAW)
        .bind(user.0)
        .bind(keys)
        .execute(&mut *conn)
        .await
        .map_err(db::db)?
        .rows_affected();
    metrics::counter!("doxland_core_notifications_withdrawn_total").increment(removed);
    Ok(removed)
}

pub(crate) async fn group_notices(
    conn: &mut PgConnection,
    users: &[UserId],
    now: OffsetDateTime,
) -> StoreResult<u64> {
    let mut ids: Vec<Uuid> = users.iter().map(|user| user.0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(GROUP_NOTICE_BATCH_MAX);
    if ids.is_empty() {
        return Ok(0);
    }
    let opted: Vec<Uuid> = sqlx::query_scalar(TELEGRAM_OPTED)
        .bind(&ids)
        .bind(NotificationType::Group.as_str())
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    if opted.is_empty() {
        return Ok(0);
    }
    let claimed: Vec<Uuid> = sqlx::query_scalar(GROUP_THROTTLE)
        .bind(&opted)
        .bind(now)
        .bind(now - GROUP_NOTICE_GAP)
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    let throttled = opted.len().saturating_sub(claimed.len());
    metrics::counter!("doxland_core_group_notices_total", "outcome" => "throttled")
        .increment(u64::try_from(throttled).unwrap_or(u64::MAX));
    let mut queued = 0u64;
    for user in claimed {
        if notify(conn, Notice::new(UserId(user), NotificationType::Group))
            .await?
            .is_some()
        {
            queued += 1;
        }
    }
    metrics::counter!("doxland_core_group_notices_total", "outcome" => "queued").increment(queued);
    Ok(queued)
}

pub(crate) async fn mentions_today(conn: &mut PgConnection, author: UserId) -> StoreResult<i64> {
    let day: Date = OffsetDateTime::now_utc().date();
    sqlx::query_scalar(MENTIONS_TODAY)
        .bind(author.0)
        .bind(day.midnight().assume_utc())
        .fetch_one(&mut *conn)
        .await
        .map_err(db::db)
}

pub(crate) async fn moderated_paste(
    conn: &mut PgConnection,
    paste_id: &str,
    event: NotifyEvent,
) -> StoreResult<()> {
    let owner: Option<Option<Uuid>> = sqlx::query_scalar(PASTE_OWNER)
        .bind(paste_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    if let Some(Some(owner)) = owner {
        let mut notice = Notice::new(UserId(owner), NotificationType::Moderation);
        notice.paste_id = Some(paste_id.to_owned());
        notice.event = Some(event);
        notify(conn, notice).await?;
    }
    Ok(())
}

pub(crate) async fn moderated_comment(
    conn: &mut PgConnection,
    author: UserId,
    paste_id: &str,
    comment_id: Option<Uuid>,
    event: NotifyEvent,
) -> StoreResult<()> {
    let mut notice = Notice::new(author, NotificationType::Moderation);
    notice.paste_id = Some(paste_id.to_owned());
    notice.comment_id = comment_id;
    notice.event = Some(event);
    notify(conn, notice).await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeActor {
    pub user_id: UserId,
    pub username: Option<Username>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct NoticePaste {
    pub id: PasteId,
    pub title: Option<String>,
    pub protected: bool,
    pub own_root: Option<(UserId, [u8; 32])>,
}

impl std::fmt::Debug for NoticePaste {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoticePaste")
            .field("id", &self.id)
            .field("protected", &self.protected)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeCrew {
    pub crew_id: Uuid,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeContest {
    pub week: Week,
    pub theme: Option<String>,
    pub place: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: Uuid,
    pub kind: NotificationType,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub read: bool,
    pub count: i32,
    pub actor: Option<NoticeActor>,
    pub paste: Option<NoticePaste>,
    pub comment_id: Option<Uuid>,
    pub codes: Vec<ReactionCode>,
    pub threshold: Option<i32>,
    pub badge: Option<Badge>,
    pub contest: Option<NoticeContest>,
    pub event: Option<NotifyEvent>,
    pub crew: Option<NoticeCrew>,
    pub att_id: Option<[u8; 16]>,
}

#[derive(sqlx::FromRow)]
struct NotificationRow {
    id: Uuid,
    #[sqlx(rename = "type")]
    kind: String,
    actor_id: Option<Uuid>,
    paste_id: Option<String>,
    comment_id: Option<Uuid>,
    codes: Option<Vec<String>>,
    threshold: Option<i32>,
    badge: Option<String>,
    week: Option<Date>,
    place: Option<i16>,
    event: Option<String>,
    count: i32,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    read_at: Option<OffsetDateTime>,
    crew_id: Option<Uuid>,
    att_id: Option<Vec<u8>>,
    actor_sealed: Option<Vec<u8>>,
}

#[derive(sqlx::FromRow)]
struct TelegramRow {
    seq: i64,
    user_id: Uuid,
    #[sqlx(flatten)]
    notification: NotificationRow,
}

#[derive(sqlx::FromRow)]
struct TitledRow {
    #[sqlx(flatten)]
    paste: PasteRow,
    public_class: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramItem {
    pub seq: i64,
    pub user_id: UserId,
    pub notification: Notification,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramPage {
    pub items: Vec<TelegramItem>,
    pub tail: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadMark {
    Through(Uuid),
    All,
}

type Titled = (Option<String>, bool, Option<(Uuid, [u8; 32])>);

async fn titles(
    keys: &Keys,
    conn: &mut PgConnection,
    rows: &[NotificationRow],
) -> StoreResult<HashMap<String, Titled>> {
    let mut paste_ids: Vec<&str> = rows.iter().filter_map(|r| r.paste_id.as_deref()).collect();
    paste_ids.sort_unstable();
    paste_ids.dedup();
    let mut titled: Vec<TitledRow> = if paste_ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(PASTES)
            .bind(&paste_ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?
    };
    unlock_all(
        keys,
        titled
            .iter_mut()
            .filter(|row| row.public_class)
            .map(|row| &mut row.paste),
    )
    .await?;
    let mut pastes: HashMap<String, Titled> = HashMap::with_capacity(titled.len());
    for row in titled {
        if !row.public_class {
            let root = row.paste.owner_id.zip(row.paste.e2e_root);
            pastes.insert(row.paste.id.clone(), (None, true, root));
            continue;
        }
        let meta = row.paste.into_meta()?;
        let shown = meta.status == crate::types::PasteStatus::Active;
        pastes.insert(
            meta.id.as_str().to_owned(),
            (shown.then_some(meta.title), false, None),
        );
    }
    Ok(pastes)
}

fn sealed_actor(opener: Option<&DataKey>, row: &NotificationRow) -> Option<UserId> {
    let (dek, sealed) = (opener?, row.actor_sealed.as_deref()?);
    let id = row.id.hyphenated().to_string();
    let actor = crate::keys::open_bytes(
        dek,
        SealPurpose::NOTIFICATION_ACTOR,
        &actor_binding(&id),
        sealed,
    )
    .ok()
    .and_then(|bytes| Uuid::from_slice(&bytes).ok());
    if actor.is_none() {
        metrics::counter!("doxland_core_notification_actor_failures_total").increment(1);
    }
    actor.map(UserId)
}

async fn labels(
    conn: &mut PgConnection,
    rows: &[NotificationRow],
) -> StoreResult<(HashMap<Date, String>, HashMap<Uuid, String>)> {
    let mut weeks: Vec<Date> = rows.iter().filter_map(|r| r.week).collect();
    weeks.sort_unstable();
    weeks.dedup();
    let themes: HashMap<Date, String> = if weeks.is_empty() {
        HashMap::new()
    } else {
        sqlx::query_as::<_, (Date, String)>(THEMES)
            .bind(&weeks)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?
            .into_iter()
            .collect()
    };
    let mut crew_ids: Vec<Uuid> = rows.iter().filter_map(|r| r.crew_id).collect();
    crew_ids.sort_unstable();
    crew_ids.dedup();
    let tags: HashMap<Uuid, String> = if crew_ids.is_empty() {
        HashMap::new()
    } else {
        sqlx::query_as::<_, (Uuid, String)>(CREWS)
            .bind(&crew_ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db::db)?
            .into_iter()
            .collect()
    };
    Ok((themes, tags))
}

async fn resolve(
    keys: &Keys,
    conn: &mut PgConnection,
    mut rows: Vec<NotificationRow>,
    viewer: Option<UserId>,
    opener: Option<&DataKey>,
) -> StoreResult<Vec<Notification>> {
    for row in &mut rows {
        if row.actor_sealed.is_some() {
            row.actor_id = sealed_actor(opener, row).map(|actor| actor.0);
        }
    }
    let actors: Vec<UserId> = rows.iter().filter_map(|r| r.actor_id.map(UserId)).collect();
    let names = entries_on(conn, &actors).await?;
    let pastes = titles(keys, conn, &rows).await?;
    let (themes, tags) = labels(conn, &rows).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let kind =
            NotificationType::parse(&row.kind).map_err(|_| db::corrupt_row("notification type"))?;

        let paste = match row.paste_id {
            Some(id) => {
                let (title, protected, root) =
                    pastes.get(&id).cloned().unwrap_or((None, true, None));
                let own_root = root
                    .filter(|(owner, _)| viewer.is_some_and(|viewer| viewer.0 == *owner))
                    .map(|(owner, root)| (UserId(owner), root));
                Some(NoticePaste {
                    id: PasteId::parse(&id).map_err(|_| db::corrupt_row("paste id"))?,
                    title,
                    protected,
                    own_root,
                })
            }
            None => None,
        };
        let contest = match row.week {
            Some(week) => Some(NoticeContest {
                week: Week::from_monday(week).map_err(|_| db::corrupt_row("week"))?,
                theme: themes.get(&week).cloned(),
                place: row.place,
            }),
            None => None,
        };
        out.push(Notification {
            id: row.id,
            kind,
            created_at: row.created_at,
            updated_at: row.updated_at,
            read: row.read_at.is_some(),
            count: row.count,
            actor: row.actor_id.map(|actor| NoticeActor {
                user_id: UserId(actor),
                username: names.get(&UserId(actor)).map(|e| e.username.clone()),
            }),
            paste,
            comment_id: row.comment_id,
            codes: ReactionCode::parse_all(row.codes.as_deref().unwrap_or_default())?,
            threshold: row.threshold,
            badge: row
                .badge
                .as_deref()
                .map(Badge::parse)
                .transpose()
                .map_err(|_| db::corrupt_row("badge"))?,
            contest,
            event: row
                .event
                .as_deref()
                .map(NotifyEvent::parse)
                .transpose()
                .map_err(|_| db::corrupt_row("event"))?,
            crew: row.crew_id.map(|crew_id| NoticeCrew {
                crew_id,
                tag: tags.get(&crew_id).cloned(),
            }),
            att_id: row
                .att_id
                .as_deref()
                .map(<[u8; 16]>::try_from)
                .transpose()
                .map_err(|_| db::corrupt_row("att id"))?,
        });
    }
    Ok(out)
}

async fn prefs_on(conn: &mut PgConnection, user: UserId) -> StoreResult<NotificationPrefs> {
    type Row = (Vec<String>, Vec<String>, bool);
    let row: Option<Row> = sqlx::query_as(PREFS)
        .bind(user.0)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db::db)?;
    match row {
        Some((site, telegram, linked)) => {
            NotificationPrefs::from_columns(Some(site), Some(telegram), Some(linked))
        }
        None => Ok(NotificationPrefs::defaults()),
    }
}

impl Store {
    pub async fn notifications(
        &self,
        user: UserId,
        page: &PageRequest,
    ) -> StoreResult<Page<Notification>> {
        let limit = db::limit(page.limit);
        let (at, after) = db::after_uuid(page)?;
        self.timed("notifications", async {
            let mut conn = self.acquire().await?;
            let prefs = prefs_on(&mut conn, user).await?;
            let rows: Vec<NotificationRow> = sqlx::query_as(LIST)
                .bind(user.0)
                .bind(prefs.listed())
                .bind(at)
                .bind(after)
                .bind(db::fetch_limit(limit))
                .fetch_all(&mut *conn)
                .await
                .map_err(db::db)?;
            let opener = if rows.iter().any(|row| row.actor_sealed.is_some()) {
                self.keys()
                    .object_key(&mut conn, Domain::SOCIAL, &user.0.hyphenated().to_string())
                    .await?
            } else {
                None
            };
            let items = resolve(self.keys(), &mut conn, rows, Some(user), opener.as_ref()).await?;
            Ok(db::page(items, limit, |n: &Notification| Keyset {
                at: n.updated_at,
                id: n.id.hyphenated().to_string(),
            }))
        })
        .await
    }

    pub async fn unread_notifications(&self, user: UserId) -> StoreResult<i64> {
        self.timed("unread_notifications", async {
            let mut conn = self.acquire().await?;
            let prefs = prefs_on(&mut conn, user).await?;
            if prefs.lists_everything() {
                return sqlx::query_scalar(UNREAD_ALL)
                    .bind(user.0)
                    .bind(UNREAD_COUNT_CAP)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(db::db);
            }
            sqlx::query_scalar(UNREAD)
                .bind(user.0)
                .bind(prefs.listed())
                .bind(UNREAD_COUNT_CAP)
                .fetch_one(&mut *conn)
                .await
                .map_err(db::db)
        })
        .await
    }

    pub async fn read_notifications(&self, user: UserId, mark: ReadMark) -> StoreResult<u64> {
        self.timed("read_notifications", async {
            let mut conn = self.acquire().await?;
            let done = match mark {
                ReadMark::Through(id) => {
                    sqlx::query(READ_THROUGH)
                        .bind(user.0)
                        .bind(id)
                        .execute(&mut *conn)
                        .await
                }
                ReadMark::All => sqlx::query(READ_ALL).bind(user.0).execute(&mut *conn).await,
            }
            .map_err(db::db)?;
            Ok(done.rows_affected())
        })
        .await
    }

    pub async fn notification_prefs(&self, user: UserId) -> StoreResult<NotificationPrefs> {
        self.timed("notification_prefs", async {
            let mut conn = self.acquire().await?;
            prefs_on(&mut conn, user).await
        })
        .await
    }

    pub async fn set_notification_prefs(
        &self,
        user: UserId,
        site: &[NotificationType],
        telegram: &[NotificationType],
    ) -> StoreResult<NotificationPrefs> {
        let site_texts = check_types(site, "site")?;
        let telegram_texts = check_types(telegram, "telegram")?;
        self.timed("set_notification_prefs", async {
            let mut tx = self.begin().await?;
            let known: bool = sqlx::query_scalar(crate::social::blocks::USER_EXISTS)
                .bind(user.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            if !known {
                return Err(StoreError::NotFound);
            }
            let linked: bool = sqlx::query_scalar(UPSERT_PREFS)
                .bind(user.0)
                .bind(&site_texts)
                .bind(&telegram_texts)
                .fetch_one(&mut *tx)
                .await
                .map_err(db::db)?;
            tx.commit().await.map_err(db::db)?;
            let mut site = site.to_vec();
            site.sort();
            let mut telegram = telegram.to_vec();
            telegram.sort();
            Ok(NotificationPrefs {
                site,
                telegram,
                telegram_linked: linked,
            })
        })
        .await
    }

    pub async fn set_telegram_link(&self, user: UserId, linked: bool) -> StoreResult<()> {
        let defaults = NotificationPrefs::defaults();
        let site: Vec<&str> = defaults.site.iter().map(|k| k.as_str()).collect();
        let telegram: Vec<&str> = defaults.telegram.iter().map(|k| k.as_str()).collect();
        self.timed("set_telegram_link", async {
            let mut tx = self.begin().await?;
            let found: Option<Uuid> = sqlx::query_scalar(LINK)
                .bind(user.0)
                .bind(&site)
                .bind(&telegram)
                .bind(linked)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db::db)?;
            if found.is_none() {
                return Err(StoreError::NotFound);
            }
            if !linked {
                sqlx::query(DROP_DELIVERIES)
                    .bind(user.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db::db)?;
            }
            tx.commit().await.map_err(db::db)?;
            Ok(())
        })
        .await
    }

    pub async fn telegram_notifications(
        &self,
        after: i64,
        limit: u32,
    ) -> StoreResult<TelegramPage> {
        if after < 0 {
            return Err(StoreError::Invalid(InvalidValue("after")));
        }
        if !(1..=TELEGRAM_LIMIT_MAX).contains(&limit) {
            return Err(StoreError::Invalid(InvalidValue("limit")));
        }
        self.timed("telegram_notifications", async {
            let mut tx = self
                .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await?;
            let rows: Vec<TelegramRow> = sqlx::query_as(TELEGRAM)
                .bind(after)
                .bind(i64::from(limit))
                .fetch_all(&mut *tx)
                .await
                .map_err(db::db)?;
            let tail = if let Some(row) = rows.last() {
                row.seq
            } else {
                let highest: i64 = sqlx::query_scalar(TELEGRAM_TAIL)
                    .bind(after)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db::db)?;
                highest.max(after)
            };
            let mut seqs = Vec::with_capacity(rows.len());
            let mut notifications = Vec::with_capacity(rows.len());
            for row in rows {
                seqs.push((row.seq, UserId(row.user_id)));
                notifications.push(row.notification);
            }
            let resolved = resolve(self.keys(), &mut tx, notifications, None, None).await?;
            tx.commit().await.map_err(db::db)?;
            let items = seqs
                .into_iter()
                .zip(resolved)
                .map(|((seq, user_id), notification)| TelegramItem {
                    seq,
                    user_id,
                    notification,
                })
                .collect();
            Ok(TelegramPage { items, tail })
        })
        .await
    }

    pub async fn ack_telegram_notifications(&self, through: i64) -> StoreResult<u64> {
        if through < 0 {
            return Err(StoreError::Invalid(InvalidValue("through")));
        }
        self.timed("ack_telegram_notifications", async {
            let mut conn = self.acquire().await?;
            let done = sqlx::query(ACK)
                .bind(through)
                .execute(&mut *conn)
                .await
                .map_err(db::db)?;
            Ok(done.rows_affected())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(telegram: &[NotificationType]) -> NotificationPrefs {
        NotificationPrefs {
            site: NotificationType::SWITCHABLE.to_vec(),
            telegram: telegram.to_vec(),
            telegram_linked: true,
        }
    }

    #[test]
    fn round8_notices_reach_the_channels_their_rows_allow() {
        let prefs = linked(&[NotificationType::Group, NotificationType::Friend]);
        for kind in [NotificationType::Group, NotificationType::Message] {
            assert!(!prefs.site_on(kind), "{kind:?} is never an inbox row");
        }
        assert!(prefs.telegram_on(NotificationType::Group));
        for kind in [NotificationType::GroupInvite, NotificationType::GroupAdded] {
            assert!(prefs.site_on(kind) && prefs.telegram_on(kind));
        }
        for kind in SITE_ONLY {
            assert!(prefs.site_on(kind), "{kind:?} always reaches the inbox");
            assert!(!prefs.telegram_on(kind), "{kind:?} never reaches Telegram");
        }
        for kind in [
            NotificationType::FriendRequest,
            NotificationType::FriendAccepted,
        ] {
            assert!(prefs.telegram_on(kind));
        }
        let unlinked = NotificationPrefs {
            telegram_linked: false,
            ..prefs
        };
        assert!(!unlinked.telegram_on(NotificationType::Group));
        let quiet = NotificationPrefs {
            site: Vec::new(),
            ..linked(&[])
        };
        assert!(quiet.site_on(NotificationType::MessageWaiting));
        assert!(!quiet.site_on(NotificationType::FriendRequest));
        assert!(!quiet.telegram_on(NotificationType::GroupAdded));
        assert!(
            SEALED_ACTOR
                .iter()
                .all(|kind| !TELEGRAM_ONLY.contains(kind))
        );
    }
}
