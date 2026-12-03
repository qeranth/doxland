use doxland_store::social::{
    Notification, NotificationPrefs, NotificationType, ReadMark, TelegramPage,
};
use doxland_store::{Page, PasteId, UserId};
use serde::Serialize;
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::e2e::{Keyring, KeyringOut};
use crate::error::ApiError;
use crate::json::Obj;
use crate::principal::Ctx;
use crate::ranks::Ranks;
use crate::ratelimit::Class;
use crate::service::{QueryParams, limit_actor, next_cursor, page_request, ranks_for, traced};
use crate::state::AppState;
use crate::styles::{Refs, UserRefOut, refs};
use crate::timefmt::ser;
use crate::validate;

pub const INBOX_DEFAULT: u32 = 30;
pub const INBOX_MAX: u32 = 50;
pub const TELEGRAM_DEFAULT: u32 = 100;

#[derive(Debug, Serialize)]
pub struct ActorOut<'a> {
    user_id: Uuid,
    username: Option<&'a str>,
    rank: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct NoticePasteOut<'a> {
    id: Option<&'a str>,
    title: Option<&'a str>,
    protected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    viewer: Option<&'a KeyringOut>,
}

#[derive(Debug, Serialize)]
pub struct NoticeCrewOut<'a> {
    tag: &'a str,
}

#[derive(Debug, Default)]
pub struct Actors {
    ranks: Ranks,
    refs: Refs,
    keyring: Keyring,
}

impl Actors {
    pub fn none() -> Actors {
        Actors {
            ranks: Ranks::none(),
            refs: Refs::default(),
            keyring: Keyring::default(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct NoticeContestOut<'a> {
    week: String,
    theme: Option<&'a str>,
    place: Option<i16>,
}

#[derive(Debug, Serialize)]
pub struct NotificationOut<'a> {
    id: Uuid,
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(serialize_with = "ser")]
    created_at: OffsetDateTime,
    #[serde(serialize_with = "ser")]
    updated_at: OffsetDateTime,
    read: bool,
    count: i32,
    actor: Option<ActorOut<'a>>,
    actor_ref: Option<UserRefOut>,
    paste: Option<NoticePasteOut<'a>>,
    comment_id: Option<Uuid>,
    codes: Vec<&'static str>,
    threshold: Option<i32>,
    badge: Option<&'static str>,
    contest: Option<NoticeContestOut<'a>>,
    event: Option<&'static str>,
    crew: Option<NoticeCrewOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    att_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Inbox,
    Telegram,
}

impl<'a> NotificationOut<'a> {
    pub fn new(n: &'a Notification, actors: &'a Actors, audience: Audience) -> NotificationOut<'a> {
        let ranks = &actors.ranks;
        NotificationOut {
            id: n.id,
            kind: n.kind.as_str(),
            created_at: n.created_at,
            updated_at: n.updated_at,
            read: n.read,
            count: n.count,
            actor: n.actor.as_ref().map(|actor| ActorOut {
                user_id: actor.user_id.0,
                username: actor.username.as_ref().map(doxland_store::Username::as_str),
                rank: actor
                    .username
                    .as_ref()
                    .and_then(|_| ranks.of(Some(actor.user_id))),
            }),
            actor_ref: (audience == Audience::Inbox)
                .then(|| {
                    actors
                        .refs
                        .of(n.actor.as_ref().map(|actor| actor.user_id))
                        .cloned()
                })
                .flatten(),
            paste: n.paste.as_ref().map(|paste| NoticePasteOut {
                id: (audience == Audience::Inbox || !paste.protected).then(|| paste.id.as_str()),
                title: paste.title.as_deref().filter(|_| !paste.protected),
                protected: paste.protected,
                viewer: (audience == Audience::Inbox
                    && paste.protected
                    && paste.own_root.is_some())
                .then(|| actors.keyring.of(&paste.id))
                .flatten(),
            }),
            comment_id: n.comment_id.filter(|_| {
                audience == Audience::Inbox || !n.paste.as_ref().is_some_and(|p| p.protected)
            }),
            codes: n.codes.iter().map(|code| code.as_str()).collect(),
            threshold: n.threshold,
            badge: n.badge.map(doxland_store::social::Badge::as_str),
            contest: n.contest.as_ref().map(|contest| NoticeContestOut {
                week: contest.week.label(),
                theme: contest.theme.as_deref(),
                place: contest.place,
            }),
            event: n.event.map(doxland_store::social::NotifyEvent::as_str),
            crew: n
                .crew
                .as_ref()
                .and_then(|crew| crew.tag.as_deref())
                .map(|tag| NoticeCrewOut { tag }),
            att_id: n
                .att_id
                .filter(|_| audience == Audience::Inbox)
                .map(|att| Uuid::from_bytes(att).simple().to_string()),
        }
    }
}

pub async fn actor_ranks<'a>(
    st: &AppState,
    items: impl IntoIterator<Item = &'a Notification>,
) -> Actors {
    let items: Vec<&Notification> = items.into_iter().collect();
    let users: Vec<UserId> = items
        .iter()
        .filter_map(|n| n.actor.as_ref().map(|a| a.user_id))
        .collect();
    let protected: Vec<(UserId, PasteId, [u8; 32])> = items
        .iter()
        .filter_map(|n| n.paste.as_ref())
        .filter(|paste| paste.protected)
        .filter_map(|paste| {
            paste
                .own_root
                .map(|(owner, root)| (owner, paste.id.clone(), root))
        })
        .collect();
    let viewer = protected.first().map(|(owner, ..)| *owner);
    let pairs: Vec<(PasteId, [u8; 32])> = protected
        .into_iter()
        .filter(|(user, ..)| Some(*user) == viewer)
        .map(|(_, id, root)| (id, root))
        .collect();
    let keyring = async {
        match viewer {
            Some(viewer) => crate::e2e::keyring_of(st, viewer, &pairs).await,
            None => Keyring::default(),
        }
    };
    let (ranks, refs, keyring) =
        tokio::join!(ranks_for(st, users.clone()), refs(st, &users), keyring);
    Actors {
        ranks,
        refs,
        keyring,
    }
}

const SEALED_ACTOR: [NotificationType; 5] = [
    NotificationType::MessageWaiting,
    NotificationType::FriendRequest,
    NotificationType::FriendAccepted,
    NotificationType::GroupInvite,
    NotificationType::GroupAdded,
];

fn shown(n: &Notification) -> bool {
    !SEALED_ACTOR.contains(&n.kind)
        || n.actor
            .as_ref()
            .is_some_and(|actor| actor.username.is_some())
}

pub async fn inbox(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<Notification>, Option<String>), ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::NotifyRead).await?;
    let purpose = format!("inbox:{}", user.0);
    let page = page_request(st, &mut query, &purpose, INBOX_DEFAULT)?;
    query.finish()?;
    if page.limit > INBOX_MAX {
        return Err(ApiError::bad_request());
    }
    let mut result = traced(st).notifications(user, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    let before = result.items.len();
    result.items.retain(shown);
    metrics::counter!("doxland_core_notifications_hidden_total")
        .increment(u64::try_from(before - result.items.len()).unwrap_or(0));
    Ok((result, next))
}

pub async fn unread(st: &AppState, ctx: &Ctx) -> Result<i64, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::NotifyRead).await?;
    Ok(traced(st).unread_notifications(user).await?)
}

pub fn read_mark(body: &[u8]) -> Result<ReadMark, ApiError> {
    let mut obj = Obj::parse(body)?;
    let through = obj.present("through").then(|| obj.string("through"));
    let all = obj.present("all").then(|| obj.boolean("all"));
    let mut problems = obj.finish();
    let mark = match (through, all) {
        (Some(Some(raw)), None) => {
            let id = validate::lowercase_uuid(&raw);
            if id.is_none() {
                problems.add("through", "invalid");
            }
            id.map(ReadMark::Through)
        }
        (None, Some(Some(true))) => Some(ReadMark::All),
        (None, Some(_)) => {
            problems.add("all", "invalid");
            None
        }
        _ => {
            problems.add("through", "required");
            None
        }
    };
    problems.check()?;
    mark.ok_or_else(|| ApiError::field("through", "required"))
}

pub async fn mark_read(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<(), ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::NotifyRead).await?;
    let mark = read_mark(body)?;
    traced(st).read_notifications(user, mark).await?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct PrefsOut {
    site: Vec<&'static str>,
    telegram: Vec<&'static str>,
    telegram_linked: bool,
}

impl PrefsOut {
    pub fn new(prefs: &NotificationPrefs) -> PrefsOut {
        PrefsOut {
            site: prefs.site.iter().map(|kind| kind.as_str()).collect(),
            telegram: prefs.telegram.iter().map(|kind| kind.as_str()).collect(),
            telegram_linked: prefs.telegram_linked,
        }
    }
}

pub async fn prefs(st: &AppState, ctx: &Ctx) -> Result<NotificationPrefs, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::NotifyRead).await?;
    Ok(traced(st).notification_prefs(user).await?)
}

fn types(
    values: Option<Vec<Value>>,
    field: &'static str,
    problems: &mut crate::json::Problems,
) -> Vec<NotificationType> {
    let Some(values) = values else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        match value.as_str().map(NotificationType::parse) {
            Some(Ok(kind))
                if NotificationType::SWITCHABLE.contains(&kind) && !out.contains(&kind) =>
            {
                out.push(kind);
            }
            _ => {
                problems.add(field, "invalid");
                return Vec::new();
            }
        }
    }
    out
}

pub fn parse_prefs(
    body: &[u8],
) -> Result<(Vec<NotificationType>, Vec<NotificationType>), ApiError> {
    let mut obj = Obj::parse(body)?;
    let site = obj.array("site");
    let telegram = obj.array("telegram");
    let mut problems = obj.finish();
    if site.is_none() && !problems.has("site") {
        problems.add("site", "required");
    }
    if telegram.is_none() && !problems.has("telegram") {
        problems.add("telegram", "required");
    }
    let site = types(site, "site", &mut problems);
    let telegram = types(telegram, "telegram", &mut problems);
    problems.check()?;
    Ok((site, telegram))
}

pub async fn set_prefs(
    st: &AppState,
    ctx: &Ctx,
    body: &[u8],
) -> Result<NotificationPrefs, ApiError> {
    let user = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    limit_actor(st, ctx, Class::NotifyRead).await?;
    let (site, telegram) = parse_prefs(body)?;
    Ok(traced(st)
        .set_notification_prefs(user, &site, &telegram)
        .await?)
}

pub async fn link(st: &AppState, body: &[u8]) -> Result<(), ApiError> {
    let mut obj = Obj::parse(body)?;
    let user = obj.string("user_id");
    let linked = obj.boolean("linked");
    let mut problems = obj.finish();
    let user = problems.parse(user, "user_id", "invalid", validate::lowercase_uuid);
    if linked.is_none() && !problems.has("linked") {
        problems.add("linked", "required");
    }
    problems.check()?;
    let (Some(user), Some(linked)) = (user, linked) else {
        return Err(ApiError::field("user_id", "required"));
    };
    traced(st).set_telegram_link(UserId(user), linked).await?;
    Ok(())
}

fn seq(raw: Option<String>) -> Result<i64, ApiError> {
    match raw {
        None => Ok(0),
        Some(raw) => {
            let canonical = !raw.is_empty()
                && raw.len() <= 19
                && raw.bytes().all(|b| b.is_ascii_digit())
                && (raw == "0" || !raw.starts_with('0'));
            canonical
                .then(|| raw.parse::<i64>().ok())
                .flatten()
                .ok_or_else(ApiError::bad_request)
        }
    }
}

pub async fn telegram(st: &AppState, mut query: QueryParams) -> Result<TelegramPage, ApiError> {
    let after = seq(query.take("after"))?;
    let limit = match query.take("limit") {
        None => TELEGRAM_DEFAULT,
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|n| {
                (1..=doxland_store::social::TELEGRAM_LIMIT_MAX).contains(n) && raw == n.to_string()
            })
            .ok_or_else(ApiError::bad_request)?,
    };
    query.finish()?;
    let page = traced(st).telegram_notifications(after, limit).await?;
    metrics::gauge!("doxland_core_notify_backlog").set(f64::from(
        u32::try_from(page.items.len()).unwrap_or(u32::MAX),
    ));
    Ok(page)
}

pub async fn ack(st: &AppState, body: &[u8]) -> Result<(), ApiError> {
    let mut obj = Obj::parse(body)?;
    let through = obj.integer("through");
    let mut problems = obj.finish();
    let through = match through {
        Some(n) if n >= 0 => Some(n),
        Some(_) => {
            problems.add("through", "invalid");
            None
        }
        None => {
            if !problems.has("through") {
                problems.add("through", "required");
            }
            None
        }
    };
    problems.check()?;
    traced(st)
        .ack_telegram_notifications(through.ok_or_else(|| ApiError::field("through", "required"))?)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_marks_name_one_row_or_all() {
        let id = "0192f000-0000-7000-8000-000000000001";
        assert!(matches!(
            read_mark(format!(r#"{{"through":"{id}"}}"#).as_bytes()).unwrap(),
            ReadMark::Through(_)
        ));
        assert_eq!(read_mark(br#"{"all":true}"#).unwrap(), ReadMark::All);
        for bad in [
            &br#"{"all":false}"#[..],
            br"{}",
            br#"{"through":"nope"}"#,
            br#"{"all":true,"through":"0192f000-0000-7000-8000-000000000001"}"#,
        ] {
            assert!(read_mark(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn prefs_accept_only_switchable_types_once() {
        let (site, telegram) =
            parse_prefs(br#"{"site":["comment","reply"],"telegram":[]}"#).unwrap();
        assert_eq!(site, [NotificationType::Comment, NotificationType::Reply]);
        assert!(telegram.is_empty());
        for bad in [
            &br#"{"site":["following_more"],"telegram":[]}"#[..],
            br#"{"site":["comment","comment"],"telegram":[]}"#,
            br#"{"site":["comment"]}"#,
            br#"{"site":[1],"telegram":[]}"#,
        ] {
            assert!(
                parse_prefs(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn sequence_numbers_are_canonical() {
        assert_eq!(seq(None).unwrap(), 0);
        assert_eq!(seq(Some("0".to_owned())).unwrap(), 0);
        assert_eq!(seq(Some("42".to_owned())).unwrap(), 42);
        for bad in ["", "042", "-1", "1e3", "99999999999999999999"] {
            assert!(seq(Some(bad.to_owned())).is_err(), "{bad}");
        }
    }

    fn notice(protected: bool) -> Notification {
        Notification {
            id: Uuid::nil(),
            kind: NotificationType::Comment,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
            read: false,
            count: 1,
            actor: None,
            paste: Some(doxland_store::social::NoticePaste {
                id: doxland_store::PasteId::parse("Ab3dE5gH9jK1").unwrap(),
                title: Some("secret plans".to_owned()),
                protected,
                own_root: None,
            }),
            comment_id: Some(Uuid::nil()),
            codes: Vec::new(),
            threshold: None,
            badge: None,
            contest: None,
            event: None,
            crew: None,
            att_id: None,
        }
    }

    #[test]
    fn protected_pastes_never_leak_a_title_and_telegram_never_sees_their_id() {
        let actors = Actors::none();
        let shown = |n: &Notification, audience| {
            serde_json::to_value(NotificationOut::new(n, &actors, audience)).unwrap()
        };
        let inbox = shown(&notice(true), Audience::Inbox);
        assert_eq!(inbox["paste"]["title"], serde_json::Value::Null);
        assert_eq!(inbox["paste"]["id"], "Ab3dE5gH9jK1");
        let telegram = shown(&notice(true), Audience::Telegram);
        assert_eq!(telegram["paste"]["id"], serde_json::Value::Null);
        assert_eq!(telegram["paste"]["title"], serde_json::Value::Null);
        assert_eq!(telegram["comment_id"], serde_json::Value::Null);
        assert_eq!(telegram["paste"]["protected"], true);
        let public = shown(&notice(false), Audience::Telegram);
        assert_eq!(public["paste"]["title"], "secret plans");
        assert_eq!(public["type"], "comment");
    }

    #[test]
    fn crew_and_photo_notices_name_only_what_their_audience_may_see() {
        let actors = Actors::none();
        let mut invite = notice(false);
        invite.kind = NotificationType::CrewInvite;
        invite.paste = None;
        invite.comment_id = None;
        invite.crew = Some(doxland_store::social::NoticeCrew {
            crew_id: Uuid::nil(),
            tag: Some("ink".to_owned()),
        });
        let telegram =
            serde_json::to_value(NotificationOut::new(&invite, &actors, Audience::Telegram))
                .unwrap();
        assert_eq!(telegram["type"], "crew_invite");
        assert_eq!(telegram["crew"], serde_json::json!({"tag": "ink"}));
        assert_eq!(telegram["actor_ref"], serde_json::Value::Null);
        let mut photo = notice(true);
        photo.kind = NotificationType::Photo;
        photo.att_id = Some([0xAB; 16]);
        let inbox =
            serde_json::to_value(NotificationOut::new(&photo, &actors, Audience::Inbox)).unwrap();
        assert_eq!(inbox["att_id"], "abababababababababababababababab");
        let telegram =
            serde_json::to_value(NotificationOut::new(&photo, &actors, Audience::Telegram))
                .unwrap();
        assert!(telegram.get("att_id").is_none());
    }
}
