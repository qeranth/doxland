use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::crew::{Action, ENTRY_LEN};
use doxland_messages::group::GroupLog;
use doxland_messages::group::state::STATE_LEN;
use doxland_messages::identity::DXID_LEN;
use doxland_store::groups::{
    Applied, AvatarChange, LogAppend, MemberState, NewGroup, NewState, Refusal,
};
use doxland_store::{PageRequest, UserId};
use http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use time::Date;
use uuid::Uuid;

use super::verify::{self, RawCopy};
use super::{
    SummaryOut, can_manage, forget_unread, gid_text, path_gid, refusal_error, unread_count, user,
};
use crate::crypto::{b64url, ct_eq, hmac_sha256};
use crate::dm::wire::{
    bytes, crypto_error, done, id_bytes, ids_subkey, object, user_named, uuid_member,
};
use crate::error::{ApiError, json_response};
use crate::ratelimit::Class;
use crate::service::{
    Call, ensure_not_banned, limit_actor, next_cursor, now, page_request, traced,
};
use crate::state::AppState;
use crate::styles::{UserRefOut, refs};
use crate::timefmt::ser_day;

pub const TICKET_MINUTES: i64 = 15;
pub const CREATE_LOG_MAX: usize = 100;
pub const DEVICES_MAX: usize = 500;
pub const COPIES_MAX: usize = 1_000;
pub const MEMBERS_PAGE: usize = 100;
const TICKET_LABEL: &str = "group-reserve";
const CURSOR: &str = "groups";

fn ticket(key: &[u8; 32], me: UserId, group: Uuid, expires: i64) -> [u8; 32] {
    hmac_sha256(
        key,
        &[
            b"doxland-group-reserve-v1\0",
            me.0.as_bytes(),
            group.as_bytes(),
            &expires.to_be_bytes(),
        ],
    )
}

pub async fn reserve(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    done(&object(&call.body)?)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let ids = st.store.keys().core_ids().await?;
    let key = ids_subkey(&st, TICKET_LABEL, ids.version()).await?;
    let group = Uuid::from_bytes(crate::crypto::random_bytes::<16>());
    let expires = now().unix_timestamp() + TICKET_MINUTES * 60;
    let mac = ticket(&key, me, group, expires);
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"gid": gid_text(group), "ticket": b64url(&mac), "expires": expires}),
    ))
}

async fn ticket_ok(
    st: &AppState,
    me: UserId,
    group: Uuid,
    expires: i64,
    mac: &[u8; 32],
) -> Result<bool, ApiError> {
    let at = now().unix_timestamp();
    if expires < at || expires > at + TICKET_MINUTES * 60 {
        return Ok(false);
    }
    for ids in st.store.keys().core_ids_versions().await?.iter().take(2) {
        let key = ids_subkey(st, TICKET_LABEL, ids.version()).await?;
        if ct_eq(&ticket(&key, me, group, expires), mac) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn list_of(
    obj: &mut serde_json::Map<String, Value>,
    key: &'static str,
    max: usize,
) -> Result<Vec<Value>, ApiError> {
    match obj.remove(key) {
        Some(Value::Array(items)) if items.len() <= max => Ok(items),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

pub(crate) fn devices_of(items: &[Value]) -> Result<Vec<Uuid>, ApiError> {
    items
        .iter()
        .map(|value| {
            value
                .as_str()
                .and_then(crate::validate::lowercase_uuid)
                .filter(|id| !id.is_nil())
        })
        .collect::<Option<Vec<Uuid>>>()
        .ok_or_else(|| ApiError::field("devices", "invalid"))
}

pub(crate) fn raw_copies(items: Vec<Value>) -> Result<Vec<RawCopy>, ApiError> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(mut map) = item else {
            return Err(ApiError::field("key_copies", "invalid"));
        };
        let device = uuid_member(&mut map, "device")?;
        let envelope = bytes(
            &mut map,
            "dxgk",
            doxland_store::groups::COPY_MIN,
            doxland_store::groups::COPY_MAX,
        )?;
        let Some(Value::Bool(carries_state)) = map.remove("state") else {
            return Err(ApiError::field("key_copies", "invalid"));
        };
        done(&map)?;
        out.push(RawCopy {
            device,
            envelope,
            carries_state,
        });
    }
    Ok(out)
}

fn avatar_of(obj: &mut serde_json::Map<String, Value>) -> Result<AvatarChange, ApiError> {
    match obj.remove("avatar") {
        None => Ok(AvatarChange::Keep),
        Some(Value::Null) => Ok(AvatarChange::Remove),
        Some(Value::Array(items)) if items.len() == 1 => crate::dm::wire::photos_of(items)?
            .pop()
            .map(AvatarChange::Replace)
            .ok_or_else(|| ApiError::field("avatar", "invalid")),
        Some(_) => Err(ApiError::field("avatar", "invalid")),
    }
}

async fn avatar_out(st: &AppState, group: Uuid) -> Result<Vec<Value>, ApiError> {
    let mut out = Vec::new();
    for (att, code) in traced(st).groups().avatar(group).await? {
        let variant = doxland_media::Variant::from_db_code(code).ok_or_else(ApiError::internal)?;
        out.push(json!({
            "att_id": hex::encode(att),
            "variant": variant.name(),
            "cap": crate::media::group_capability(
                st,
                group,
                att,
                variant,
                crate::media::GroupPhotoKind::Avatar,
            )
            .await?,
        }));
    }
    Ok(out)
}

fn number(obj: &mut serde_json::Map<String, Value>, key: &'static str) -> Result<i64, ApiError> {
    match obj.remove(key) {
        Some(Value::Number(n)) => n.as_i64().ok_or_else(|| ApiError::field(key, "invalid")),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

async fn creation_log(
    st: &AppState,
    group: Uuid,
    me: UserId,
    entries: &[Value],
    subjects: &[UserId],
) -> Result<(Vec<Vec<u8>>, GroupLog), ApiError> {
    let mut log = GroupLog::new(*group.as_bytes());
    let mut stored = Vec::with_capacity(entries.len());
    for (index, value) in entries.iter().enumerate() {
        let entry = value
            .as_str()
            .and_then(|text| crate::dm::wire::decode(text, ENTRY_LEN, ENTRY_LEN))
            .ok_or_else(|| ApiError::field("log", "invalid"))?;
        let applied = log.apply(&entry).map_err(crypto_error)?;
        let expected = if index == 0 {
            (Action::Create, me)
        } else {
            (
                Action::Add,
                *subjects
                    .get(index - 1)
                    .ok_or_else(|| ApiError::field("log", "invalid"))?,
            )
        };
        if applied.action != expected.0
            || applied.actor != id_bytes(me)
            || applied.subject != id_bytes(expected.1)
            || !verify::pinned_current(st, &applied).await?
        {
            return Err(crypto_error(doxland_messages::Error::GroupLog));
        }
        stored.push(entry);
    }
    Ok((stored, log))
}

pub async fn create(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let group = match obj.remove("gid") {
        Some(Value::String(text)) => super::gid(&text),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("gid", "invalid"))?;
    let mac: [u8; 32] = crate::dm::wire::array(&mut obj, "ticket")?;
    let expires = number(&mut obj, "expires")?;
    let device = uuid_member(&mut obj, "device")?;
    let entries = list_of(&mut obj, "log", CREATE_LOG_MAX)?;
    let adds = list_of(&mut obj, "adds", CREATE_LOG_MAX - 1)?;
    let state_bytes = bytes(&mut obj, "state", STATE_LEN, STATE_LEN)?;
    let epoch_bytes = bytes(
        &mut obj,
        "epoch",
        doxland_store::groups::EPOCH_LEN + 18,
        doxland_store::groups::EPOCH_LEN + doxland_store::groups::MEMBER_LIST_MAX,
    )?;
    let devices = devices_of(&list_of(&mut obj, "devices", DEVICES_MAX)?)?;
    let raw = raw_copies(list_of(&mut obj, "key_copies", COPIES_MAX)?)?;
    let avatar = match avatar_of(&mut obj)? {
        AvatarChange::Replace(photo) => Some(photo),
        AvatarChange::Keep => None,
        AvatarChange::Remove => return Err(ApiError::field("avatar", "invalid")),
    };
    done(&obj)?;
    if entries.is_empty() || entries.len() != adds.len() + 1 {
        return Err(ApiError::field("log", "invalid"));
    }
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    if !ticket_ok(&st, me, group, expires, &mac).await? {
        return Err(ApiError::field("ticket", "invalid"));
    }
    let mut subjects = Vec::with_capacity(adds.len());
    for name in &adds {
        let found = match name.as_str() {
            Some(name) => user_named(&st, name).await?,
            None => None,
        };
        subjects.push(found.ok_or_else(|| refusal_error(Refusal::CannotAdd))?);
    }
    let (stored, log) = creation_log(&st, group, me, &entries, &subjects).await?;
    let state = Arc::new(log.state().clone());
    let head = state
        .head_seq()
        .ok_or_else(|| ApiError::field("log", "invalid"))?;
    let (record, members) = verify::split_epoch(&epoch_bytes)?;
    let ids: Vec<doxland_messages::Id> = members.iter().map(|user| id_bytes(*user)).collect();
    let verified = doxland_messages::group::epoch::EpochRecord::verify(
        record,
        group.as_bytes(),
        &ids,
        &state,
        head,
        None,
    )
    .map_err(crypto_error)?;
    if verified.rotator != id_bytes(me) || verified.family != doxland_messages::group::Family::Group
    {
        return Err(crypto_error(doxland_messages::Error::GroupEpoch));
    }
    verify::state(&state_bytes, group, 1, 1)?;
    let copies = verify::copies(&st, group, me, device, raw).await?;
    let wake: Vec<Uuid> = copies.iter().map(|copy| copy.device).collect();
    let row = traced(&st)
        .groups()
        .create(&NewGroup {
            group_id: group,
            creator: me,
            creator_device: device,
            log: stored,
            adds: subjects.clone(),
            state: state_bytes,
            epoch: epoch_bytes,
            epoch_members: members,
            devices,
            copies,
            avatar,
        })
        .await?;
    crate::dm::live::wake(&wake);
    subjects.push(me);
    forget_unread(&subjects).await;
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"gid": gid_text(group), "epoch": row.epoch, "log_head": row.log_head}),
    ))
}

#[derive(Serialize)]
struct PageOut {
    items: Vec<SummaryOut>,
    next: Option<String>,
}

async fn summaries(
    st: &AppState,
    mut call: Call,
    state: MemberState,
) -> Result<Response, ApiError> {
    let me = user(&call)?;
    let purpose = format!("{CURSOR}:{}:{}", state.as_str(), me.0);
    let page: PageRequest = page_request(
        st,
        &mut call.query,
        &purpose,
        doxland_store::groups::PAGE_MAX,
    )?;
    call.query.clone().finish()?;
    if page.limit > doxland_store::groups::PAGE_MAX {
        return Err(ApiError::bad_request());
    }
    limit_actor(st, &call.ctx, Class::GroupFetch).await?;
    let store = traced(st);
    let unread = if state == MemberState::Member {
        store.groups().unread_detail(me).await?.1
    } else {
        HashMap::new()
    };
    let found = store.groups().summaries(me, state, &page, &unread).await?;
    let items: Vec<SummaryOut> = found.items.iter().map(SummaryOut::new).collect();
    Ok(json_response(
        StatusCode::OK,
        &PageOut {
            items,
            next: next_cursor(st, &purpose, found.next.as_ref())?,
        },
    ))
}

pub async fn list(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let state = match call.query.take("state").as_deref() {
        None | Some("member") => MemberState::Member,
        Some("invited") => MemberState::Invited,
        Some(_) => return Err(ApiError::bad_request()),
    };
    summaries(&st, call, state).await
}

pub async fn invites(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    summaries(&st, call, MemberState::Invited).await
}

pub async fn unread(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    let me = user(&call)?;
    call.query.finish()?;
    limit_actor(&st, &call.ctx, Class::NotifyRead).await?;
    let groups = unread_count(&st, me).await?;
    Ok(json_response(StatusCode::OK, &json!({"groups": groups})))
}

pub async fn show(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (_, member) = super::access(&st, group, me, true).await?;
    let store = traced(&st);
    let unread = member.state == MemberState::Member
        && store
            .groups()
            .unread_detail(me)
            .await?
            .1
            .get(&group)
            .copied()
            .unwrap_or(false);
    let (summary, devices_version) = store
        .groups()
        .summary(me, group, unread)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(json_response(
        StatusCode::OK,
        &GroupOut {
            summary: SummaryOut::new(&summary),
            log_head: summary.group.log_head,
            next_seq: summary.group.next_seq,
            devices_version,
        },
    ))
}

#[derive(Serialize)]
struct GroupOut {
    #[serde(flatten)]
    summary: SummaryOut,
    log_head: i64,
    next_seq: i64,
    devices_version: i64,
}

#[derive(Serialize)]
struct MemberOut {
    user: UserRefOut,
    role: &'static str,
    state: &'static str,
    #[serde(serialize_with = "ser_day")]
    joined_day: Date,
}

pub async fn members(
    State(st): State<AppState>,
    Path(text): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let limit = match call.query.take("limit") {
        None => MEMBERS_PAGE,
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MEMBERS_PAGE).contains(n) && n.to_string() == value)
            .ok_or_else(ApiError::bad_request)?,
    };
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (_, member) = super::access(&st, group, me, true).await?;
    let (_, people) = traced(&st).groups().members(group).await?;
    let visible: Vec<_> = people
        .into_iter()
        .filter(|m| m.state == MemberState::Member || can_manage(member.role) || m.user == me)
        .take(limit)
        .collect();
    let ids: Vec<UserId> = visible.iter().map(|m| m.user).collect();
    let named = refs(&st, &ids).await;
    let items: Vec<MemberOut> = visible
        .iter()
        .filter_map(|m| {
            Some(MemberOut {
                user: named.get(m.user)?.clone(),
                role: m.role.as_str(),
                state: m.state.as_str(),
                joined_day: m.joined_day,
            })
        })
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "next": Value::Null}),
    ))
}

pub async fn identities(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    super::access(&st, group, me, true).await?;
    let (_, people) = traced(&st).groups().members(group).await?;
    let ids: Vec<UserId> = people.iter().map(|m| m.user).collect();
    let named = refs(&st, &ids).await;
    let mut items = Vec::with_capacity(people.len());
    for person in &people {
        let Some(identity) = traced(&st).dm().identity(person.user).await? else {
            continue;
        };
        let Some(dxid) = identity.identity.get(..DXID_LEN) else {
            return Err(ApiError::internal());
        };
        items.push(json!({
            "user": person.user.0,
            "username": named.get(person.user).map(|r| r.username.clone()),
            "aik_version": identity.aik_version,
            "dxid": b64url(dxid),
            "roster": identity.roster.as_deref().map(b64url),
            "state": person.state.as_str(),
        }));
    }
    Ok(json_response(StatusCode::OK, &json!({"items": items})))
}

fn after_of(call: &mut Call) -> Result<Option<i64>, ApiError> {
    match call.query.take("after") {
        None => Ok(None),
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|seq| *seq >= 0 && seq.to_string() == text)
            .map(Some)
            .ok_or_else(ApiError::bad_request),
    }
}

pub async fn log(
    State(st): State<AppState>,
    Path(text): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let after = after_of(&mut call)?;
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (row, _) = super::access(&st, group, me, true).await?;
    if row.family != doxland_store::groups::Family::Group {
        return Err(ApiError::not_found());
    }
    let limit = doxland_store::groups::LOG_MAX.min(500);
    let entries = traced(&st).groups().log(group, after, limit).await?;
    let more = i64::try_from(entries.len()).unwrap_or(0) >= limit;
    let items: Vec<Value> = entries
        .iter()
        .map(|(seq, entry)| json!({"seq": seq, "entry": b64url(entry)}))
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"entries": items, "head": row.log_head, "more": more}),
    ))
}

pub async fn append(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let head = number(&mut obj, "head")?;
    let entry = bytes(&mut obj, "entry", ENTRY_LEN, ENTRY_LEN)?;
    let never_again = match obj.remove("never_again") {
        None => false,
        Some(Value::Bool(flag)) => flag,
        Some(_) => return Err(ApiError::field("never_again", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    if row.family != doxland_store::groups::Family::Group {
        return Err(ApiError::not_found());
    }
    if head != row.log_head {
        return Err(refusal_error(Refusal::LogConflict));
    }
    let current = verify::log_state(&st, &row, None).await?;
    let mut next = (*current).clone();
    let applied = next.apply(&entry).map_err(crypto_error)?;
    let change = verify::change_of(&applied, me, never_again)?;
    if matches!(applied.action, Action::Add | Action::Reaffirm)
        && !verify::pinned_current(&st, &applied).await?
    {
        return Err(crypto_error(doxland_messages::Error::GroupLog));
    }
    let (_, people) = traced(&st).groups().facts(group).await?;
    let (seq, outcome) = traced(&st)
        .groups()
        .append(&LogAppend {
            group_id: group,
            actor: me,
            expected_head: head,
            entry,
            change,
        })
        .await?;
    let mut touched: Vec<UserId> = people.iter().map(|m| m.user).collect();
    touched.push(UserId(Uuid::from_bytes(applied.subject)));
    forget_unread(&touched).await;
    let devices: Vec<Uuid> = traced(&st).dm().devices_of_users(&touched).await?;
    crate::dm::live::wake(&devices);
    let applied_out = match outcome {
        Applied::Added { direct } => json!({"kind": "added", "direct": direct}),
        Applied::Removed => json!({"kind": "removed"}),
        Applied::Left => json!({"kind": "left"}),
        Applied::RoleSet => json!({"kind": "role"}),
        Applied::Transferred => json!({"kind": "transferred"}),
        Applied::Succeeded => json!({"kind": "succeeded"}),
        Applied::Reaffirmed => json!({"kind": "reaffirmed"}),
        Applied::Deleted => json!({"kind": "deleted"}),
    };
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"seq": seq, "applied": applied_out}),
    ))
}

pub async fn epochs(
    State(st): State<AppState>,
    Path(text): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let after = after_of(&mut call)?;
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    let after = after
        .map(|value| i32::try_from(value).map_err(|_| ApiError::bad_request()))
        .transpose()?;
    let found = traced(&st).groups().epochs(group, after, 200).await?;
    let items: Vec<Value> = found
        .iter()
        .map(|stored| json!({"e": stored.e, "record": b64url(&stored.record)}))
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "epochs": items,
            "epoch": row.epoch,
            "rotation_due": row.rotation_due,
            "log_head": row.log_head,
        }),
    ))
}

pub async fn state(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (row, _) = super::access(&st, group, me, true).await?;
    let found = traced(&st).groups().state(group, None).await?;
    let state = found.map(|stored| json!({"e": stored.e, "state_version": stored.state_version, "state": b64url(&stored.record)}));
    let avatar = avatar_out(&st, group).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"state": state, "state_version": row.state_version, "epoch": row.epoch, "avatar": avatar}),
    ))
}

pub async fn put_state(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let version = i32::try_from(number(&mut obj, "state_version")?)
        .map_err(|_| ApiError::field("state_version", "invalid"))?;
    let record = bytes(&mut obj, "state", STATE_LEN, STATE_LEN)?;
    let avatar = avatar_of(&mut obj)?;
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let (row, member) = super::access(&st, group, me, false).await?;
    if !can_manage(member.role) {
        return Err(ApiError::forbidden());
    }
    verify::state(&record, group, row.epoch, version)?;
    let saved = traced(&st)
        .groups()
        .put_state(&NewState {
            group_id: group,
            editor: me,
            e: row.epoch,
            state_version: version,
            record,
            avatar,
        })
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"state_version": saved.state_version, "epoch": saved.epoch}),
    ))
}

pub async fn answer(
    State(st): State<AppState>,
    Path((text, answer)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let never_again = match obj.remove("never_again") {
        None => false,
        Some(Value::Bool(flag)) => flag,
        Some(_) => return Err(ApiError::field("never_again", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    let groups = traced(&st);
    match answer.as_str() {
        "join" => {
            if never_again {
                return Err(ApiError::field("never_again", "invalid"));
            }
            ensure_not_banned(&st, &call.ctx).await?;
            let row = groups.groups().join(me, group).await?;
            forget_unread(&[me]).await;
            Ok(json_response(
                StatusCode::OK,
                &json!({"gid": gid_text(group), "rotation_due": row.rotation_due}),
            ))
        }
        "decline" => {
            groups.groups().decline(me, group, never_again).await?;
            Ok(json_response(StatusCode::OK, &json!({})))
        }
        _ => Err(ApiError::not_found()),
    }
}

pub async fn cancel(
    State(st): State<AppState>,
    Path((text, name)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    done(&object(&call.body)?)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    let subject = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    traced(&st)
        .groups()
        .cancel_invite(me, group, subject)
        .await?;
    Ok(json_response(StatusCode::OK, &json!({})))
}

pub async fn act(
    State(st): State<AppState>,
    Path((text, action)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    done(&object(&call.body)?)?;
    let on = match action.as_str() {
        "mute" => true,
        "unmute" => false,
        _ => return Err(ApiError::not_found()),
    };
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    let muted = traced(&st).groups().mute(me, group, on).await?;
    forget_unread(&[me]).await;
    Ok(json_response(StatusCode::OK, &json!({"muted": muted})))
}
