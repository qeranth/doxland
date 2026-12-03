use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::crew::{Action, Role};
use doxland_store::crews::{
    Bootstrap, CrewReason, CrewRole, JoinPolicy, KeyMaterial, NewCrew, Refusal, valid_tag,
};
use doxland_store::{Keyset, Reporter, UserId};
use http::StatusCode;
use serde::Serialize;
use serde_json::{Map, Value, json};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::names::{clean_description, clean_name, name_reserved, tag_reserved};
use super::verify::{self, Expected};
use super::{CrewOut, ViewerOut, crew_by_tag, refusal_error};
use crate::dm::wire::{bytes, done, object, user_named, uuid_member};
use crate::error::{ApiError, json_response};
use crate::model::PasteOut;
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, now, ranks_for, traced};
use crate::state::AppState;
use crate::styles::{UserRefOut, refs};
use crate::timefmt::ser;

const ENTRY: usize = doxland_messages::crew::ENTRY_LEN;
const GRANT: usize = doxland_messages::crew::GRANT_LEN;
const MEMBERS_CURSOR: &str = "crew-members";
const PASTES_CURSOR: &str = "crew-pastes";

fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

fn optional_bytes(
    obj: &mut Map<String, Value>,
    key: &'static str,
    len: usize,
) -> Result<Option<Vec<u8>>, ApiError> {
    match obj.get(key) {
        None | Some(Value::Null) => {
            obj.remove(key);
            Ok(None)
        }
        Some(_) => bytes(obj, key, len, len).map(Some),
    }
}

async fn emit_text(st: &AppState, crew: Uuid, version: i32) {
    let data = json!({"crew_id": crew, "version": version}).to_string();
    let crew_text = crew.hyphenated().to_string();
    let at = crate::timefmt::seconds(now());
    let fields: Vec<(&str, &str)> = vec![
        ("type", "crew.text"),
        ("v", "1"),
        ("crew_id", &crew_text),
        ("at", &at),
        ("data", &data),
    ];
    if st.valkey.publish_events(&[fields]).await.is_ok() {
        metrics::counter!("doxland_core_crews_text_events_total", "outcome" => "sent").increment(1);
    } else {
        metrics::counter!("doxland_core_crews_text_events_total", "outcome" => "deferred")
            .increment(1);
        tracing::warn!(
            code = "crew_text_deferred",
            "the crew text check is retried by crew.sweep"
        );
    }
}

fn texts(obj: &mut Map<String, Value>, extra: &[String]) -> Result<(String, String), ApiError> {
    let name = match obj.remove("name") {
        Some(Value::String(text)) => {
            clean_name(&text).map_err(|code| ApiError::field("name", code))?
        }
        _ => return Err(ApiError::field("name", "required")),
    };
    let description = match obj.remove("description") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => {
            clean_description(&text).map_err(|code| ApiError::field("description", code))?
        }
        Some(_) => return Err(ApiError::field("description", "invalid")),
    };
    if name_reserved(&name, extra) {
        return Err(refusal_error(Refusal::Reserved));
    }
    Ok((name, description))
}

fn policy(obj: &mut Map<String, Value>) -> Result<Option<JoinPolicy>, ApiError> {
    match obj.remove("join_policy") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => JoinPolicy::parse(&text)
            .map(Some)
            .map_err(|_| ApiError::field("join_policy", "invalid")),
        Some(_) => Err(ApiError::field("join_policy", "invalid")),
    }
}

#[derive(Serialize)]
struct ShowOut<'a> {
    crew: CrewOut<'a>,
    viewer: Option<ViewerOut>,
}

pub async fn create(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let crew_id = uuid_member(&mut obj, "crew_id")?;
    let tag = match obj.remove("tag") {
        Some(Value::String(tag)) if valid_tag(&tag) => tag,
        _ => return Err(ApiError::field("tag", "invalid")),
    };
    if tag_reserved(&tag, &st.crew_reserved) {
        return Err(refusal_error(Refusal::Reserved));
    }
    let (name, description) = texts(&mut obj, &st.crew_reserved)?;
    let join_policy = policy(&mut obj)?.unwrap_or(JoinPolicy::Anyone);
    let keys = match obj.remove("keys") {
        None | Some(Value::Null) => None,
        Some(Value::Object(mut map)) => {
            let entry = bytes(&mut map, "entry", ENTRY, ENTRY)?;
            let epoch = bytes(
                &mut map,
                "epoch",
                doxland_messages::crew::EPOCH_LEN,
                doxland_messages::crew::EPOCH_LEN,
            )?;
            let key = bytes(
                &mut map,
                "key",
                doxland_messages::crew::CREW_KEY_LEN,
                doxland_messages::crew::CREW_KEY_LEN,
            )?;
            done(&map)?;
            Some(Bootstrap { entry, epoch, key })
        }
        Some(_) => return Err(ApiError::field("keys", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    crate::service::ensure_not_banned(&st, &call.ctx).await?;
    if let Some(bootstrap) = &keys {
        let mut log = doxland_messages::crew::LogState::new(*crew_id.as_bytes());
        let entry = log
            .apply(&bootstrap.entry)
            .map_err(crate::dm::wire::crypto_error)?;
        let pinned = verify::keys_of(&st, me)
            .await?
            .ok_or_else(|| ApiError::field("keys", "invalid"))?;
        let owner_ok = entry.action == Action::Create
            && entry.actor == *me.0.as_bytes()
            && entry.keys.is_some_and(|k| {
                k.aik == pinned.aik && k.aek == pinned.aek && k.aik_version == pinned.aik_version
            });
        let record = doxland_messages::crew::EpochRecord::verify(&bootstrap.epoch, &log, 0)
            .map_err(crate::dm::wire::crypto_error)?;
        let key_epoch = doxland_messages::crew::crew_key_epoch(&bootstrap.key)
            .map_err(crate::dm::wire::crypto_error)?;
        if !owner_ok || record.epoch != 1 || record.rotator != *me.0.as_bytes() || key_epoch != 1 {
            return Err(crate::dm::wire::crypto_error(
                doxland_messages::Error::CrewLog,
            ));
        }
    }
    traced(&st)
        .crews()
        .create(
            &NewCrew {
                crew_id,
                owner: me,
                tag: tag.clone(),
                name,
                description,
                join_policy,
                keys,
            },
            now(),
        )
        .await?;
    emit_text(&st, crew_id, 1).await;
    super::forget_refs(&st, crew_id, &[]).await;
    let crew = traced(&st)
        .crews()
        .by_id(crew_id)
        .await?
        .ok_or_else(ApiError::internal)?;
    let viewer = traced(&st).crews().viewer(&crew, me).await?;
    Ok(json_response(
        StatusCode::CREATED,
        &ShowOut {
            crew: CrewOut::new(&crew, true),
            viewer: Some(ViewerOut::new(&crew, &viewer)),
        },
    ))
}

pub async fn show(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let (crew, viewer) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let owner = call.ctx.user_id() == Some(crew.owner_id);
    let show_text =
        crew.text_state == doxland_store::crews::TextState::Clear || owner || call.ctx.is_staff();
    Ok(json_response(
        StatusCode::OK,
        &ShowOut {
            crew: CrewOut::new(&crew, show_text),
            viewer: viewer.as_ref().map(|found| ViewerOut::new(&crew, found)),
        },
    ))
}

pub async fn update(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let mut obj = object(&call.body)?;
    let new_tag = match obj.remove("tag") {
        None | Some(Value::Null) => None,
        Some(Value::String(tag)) if valid_tag(&tag) => Some(tag),
        Some(_) => return Err(ApiError::field("tag", "invalid")),
    };
    let join_policy = policy(&mut obj)?;
    let text = if obj.contains_key("name") {
        Some(texts(&mut obj, &st.crew_reserved)?)
    } else {
        None
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let traced = traced(&st);
    let crews = traced.crews();
    if let Some(tag) = new_tag.as_deref().filter(|tag| *tag != crew.tag) {
        if tag_reserved(tag, &st.crew_reserved) {
            return Err(refusal_error(Refusal::Reserved));
        }
        crews.change_tag(crew.crew_id, me, tag, now()).await?;
    }
    if let Some(policy) = join_policy {
        crews.set_policy(crew.crew_id, me, policy).await?;
    }
    if let Some((name, description)) = text {
        let version = crews
            .update_texts(crew.crew_id, me, &name, &description)
            .await?;
        emit_text(&st, crew.crew_id, version).await;
    }
    super::forget_refs(&st, crew.crew_id, &[]).await;
    let crew = crews
        .by_id(crew.crew_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let viewer = crews.viewer(&crew, me).await?;
    Ok(json_response(
        StatusCode::OK,
        &ShowOut {
            crew: CrewOut::new(&crew, true),
            viewer: Some(ViewerOut::new(&crew, &viewer)),
        },
    ))
}

pub async fn delete(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let members = traced(&st).crews().member_ids(crew.crew_id).await?;
    let pastes = traced(&st).crews().delete(crew.crew_id, me).await?;
    st.ranks.forget_refs(&members).await;
    Ok(json_response(
        StatusCode::OK,
        &json!({"deleted": true, "members_only_pastes": pastes}),
    ))
}

#[derive(Serialize)]
struct MemberOut {
    user: Option<UserRefOut>,
    user_id: Uuid,
    role: CrewRole,
    #[serde(serialize_with = "crate::timefmt::ser_day")]
    joined_day: Date,
}

#[derive(Serialize)]
struct PendingOut {
    user: Option<UserRefOut>,
    user_id: Uuid,
    #[serde(serialize_with = "ser")]
    expires_at: OffsetDateTime,
    signed: Option<bool>,
}

#[derive(Serialize)]
struct MembersOut {
    items: Vec<MemberOut>,
    next: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    invites: Option<Vec<PendingOut>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requests: Option<Vec<PendingOut>>,
}

pub async fn members(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let cursor = call.query.take("after").filter(|value| !value.is_empty());
    let limit = match call.query.take("limit") {
        None => doxland_store::crews::PAGE_MAX,
        Some(value) => value
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=doxland_store::crews::PAGE_MAX).contains(limit))
            .ok_or_else(ApiError::bad_request)?,
    };
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::List).await?;
    let (crew, viewer) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let purpose = format!("{MEMBERS_CURSOR}:{}", crew.crew_id);
    let after = match cursor {
        Some(cursor) => {
            let keyset = doxland_store::decode_cursor(&st.cursor_key, &purpose, &cursor)
                .map_err(|_| ApiError::bad_request())?;
            let (role, id) = keyset
                .id
                .split_once('/')
                .ok_or_else(ApiError::bad_request)?;
            Some((
                CrewRole::parse(role).map_err(|_| ApiError::bad_request())?,
                Uuid::parse_str(id).map_err(|_| ApiError::bad_request())?,
            ))
        }
        None => None,
    };
    let traced = traced(&st);
    let crews = traced.crews();
    let page = crews.members(crew.crew_id, after, limit).await?;
    let manages = viewer.and_then(|v| v.role).is_some_and(CrewRole::manages);
    let (invites, requests) = if manages {
        let (invites, requests) = crews.pending(crew.crew_id).await?;
        (Some(invites), Some(requests))
    } else {
        (None, None)
    };
    let mut people: Vec<UserId> = page.items.iter().map(|m| m.user_id).collect();
    people.extend(invites.iter().flatten().map(|i| i.user_id));
    people.extend(requests.iter().flatten().map(|r| r.user_id));
    let named = refs(&st, &people).await;
    let next = page
        .next
        .map(|(role, id)| {
            doxland_store::encode_cursor(
                &st.cursor_key,
                &purpose,
                &Keyset {
                    at: crew.created_at,
                    id: format!("{}/{}", role.as_str(), id.hyphenated()),
                },
            )
            .map_err(|_| ApiError::internal())
        })
        .transpose()?;
    let out = MembersOut {
        items: page
            .items
            .iter()
            .map(|member| MemberOut {
                user: named.get(member.user_id).cloned(),
                user_id: member.user_id.0,
                role: member.role,
                joined_day: member.joined_day,
            })
            .collect(),
        next,
        invites: invites.map(|items| {
            items
                .iter()
                .map(|item| PendingOut {
                    user: named.get(item.user_id).cloned(),
                    user_id: item.user_id.0,
                    expires_at: item.expires_at,
                    signed: Some(item.signed),
                })
                .collect()
        }),
        requests: requests.map(|items| {
            items
                .iter()
                .map(|item| PendingOut {
                    user: named.get(item.user_id).cloned(),
                    user_id: item.user_id.0,
                    expires_at: item.expires_at,
                    signed: None,
                })
                .collect()
        }),
    };
    Ok(json_response(StatusCode::OK, &out))
}

#[derive(Serialize)]
struct CrewPasteOut<'a> {
    paste: PasteOut<'a>,
    mode: &'static str,
    epoch: Option<i32>,
    entry: Option<String>,
    root: Option<String>,
}

pub async fn pastes(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let (crew, viewer) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let purpose = format!("{PASTES_CURSOR}:{}", crew.crew_id);
    let page = crate::service::page_request(
        &st,
        &mut call.query,
        &purpose,
        doxland_store::crews::PAGE_MAX,
    )?;
    call.query.clone().finish()?;
    if page.limit > doxland_store::crews::PAGE_MAX {
        return Err(ApiError::bad_request());
    }
    limit_actor(&st, &call.ctx, Class::List).await?;
    let member = viewer.and_then(|v| v.role).is_some();
    let found = traced(&st)
        .crews()
        .pastes(crew.crew_id, member, page.after.as_ref(), page.limit)
        .await?;
    let ranks = ranks_for(
        &st,
        found
            .items
            .iter()
            .filter_map(|item| item.paste.owner_id)
            .collect(),
    )
    .await;
    let next = crate::service::next_cursor(&st, &purpose, found.next.as_ref())?;
    let items: Vec<CrewPasteOut> = found
        .items
        .iter()
        .map(|item| CrewPasteOut {
            paste: PasteOut::of(&item.paste, &call.ctx, &ranks),
            mode: item.mode.as_str(),
            epoch: item.epoch,
            entry: item.entry.as_deref().map(crate::crypto::b64url),
            root: item
                .entry
                .as_ref()
                .and(item.paste.e2e_root.as_ref())
                .map(|root| crate::crypto::b64url(root)),
        })
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "next": next}),
    ))
}

async fn material(
    st: &AppState,
    crew: Uuid,
    obj: &mut Map<String, Value>,
    expected: Option<Expected>,
    epoch: i32,
) -> Result<KeyMaterial, ApiError> {
    let entry = optional_bytes(obj, "entry", ENTRY)?;
    let grant = optional_bytes(obj, "grant", GRANT)?;
    let entry = match (entry, expected) {
        (Some(entry), Some(expected)) => {
            let (seq, _) = verify::entry(st, crew, &entry, &expected).await?;
            Some((seq, entry))
        }
        (Some(_), None) => return Err(ApiError::field("entry", "invalid")),
        (None, _) => None,
    };
    if let Some(grant) = &grant {
        verify::grant(grant, epoch)?;
    }
    Ok(KeyMaterial {
        entry,
        grant: grant.map(|grant| (epoch, grant)),
    })
}

pub async fn invite(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let mut obj = object(&call.body)?;
    let Some(Value::String(name)) = obj.remove("username") else {
        return Err(ApiError::field("username", "invalid"));
    };
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let refused = || refusal_error(Refusal::CannotInvite);
    let invitee = user_named(&st, &name).await?.ok_or_else(refused)?;
    let keys = material(
        &st,
        crew.crew_id,
        &mut obj,
        Some(Expected {
            action: Action::Add,
            actor: me,
            subject: invitee,
            role: Some(Role::Member),
        }),
        crew.key_epoch,
    )
    .await?;
    done(&obj)?;
    let social = st.store.social_keys().await?;
    traced(&st)
        .crews()
        .invite(crew.crew_id, me, invitee, &keys, &social)
        .await?;
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn cancel_invite(
    State(st): State<AppState>,
    Path((tag, name)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let invitee = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let cancelled = traced(&st)
        .crews()
        .cancel_invite(crew.crew_id, me, invitee)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"cancelled": cancelled}),
    ))
}

pub async fn answer_invite(
    State(st): State<AppState>,
    Path((tag, answer)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let accept = match answer.as_str() {
        "accept" => true,
        "decline" => false,
        _ => return Err(ApiError::not_found()),
    };
    let crew = traced(&st)
        .crews()
        .by_tag(&tag.to_ascii_lowercase())
        .await?
        .ok_or_else(ApiError::not_found)?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    traced(&st)
        .crews()
        .answer_invite(crew.crew_id, me, accept)
        .await?;
    if accept {
        st.ranks.forget_refs(&[me]).await;
    }
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn ask(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let social = st.store.social_keys().await?;
    traced(&st).crews().ask(crew.crew_id, me, &social).await?;
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn answer_request(
    State(st): State<AppState>,
    Path((tag, name, answer)): Path<(String, String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let accept = match answer.as_str() {
        "accept" => true,
        "decline" => false,
        _ => return Err(ApiError::not_found()),
    };
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let requester = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mut obj = if call.body.is_empty() {
        Map::new()
    } else {
        object(&call.body)?
    };
    let keys = if accept {
        material(
            &st,
            crew.crew_id,
            &mut obj,
            Some(Expected {
                action: Action::Add,
                actor: me,
                subject: requester,
                role: Some(Role::Member),
            }),
            crew.key_epoch,
        )
        .await?
    } else {
        KeyMaterial::NONE
    };
    done(&obj)?;
    traced(&st)
        .crews()
        .answer_request(crew.crew_id, me, requester, accept, &keys)
        .await?;
    if accept {
        st.ranks.forget_refs(&[requester]).await;
    }
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

async fn optional_entry(
    st: &AppState,
    crew: Uuid,
    body: &[u8],
    expected: Expected,
) -> Result<Option<(i64, Vec<u8>)>, ApiError> {
    let mut obj = if body.is_empty() {
        Map::new()
    } else {
        object(body)?
    };
    let entry = optional_bytes(&mut obj, "entry", ENTRY)?;
    let rest: Map<String, Value> = obj
        .into_iter()
        .filter(|(key, _)| key != "role" && key != "username")
        .collect();
    done(&rest)?;
    match entry {
        Some(entry) => {
            let (seq, _) = verify::entry(st, crew, &entry, &expected).await?;
            Ok(Some((seq, entry)))
        }
        None => Ok(None),
    }
}

pub async fn leave(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let entry = optional_entry(
        &st,
        crew.crew_id,
        &call.body,
        Expected {
            action: Action::Remove,
            actor: me,
            subject: me,
            role: Some(Role::None),
        },
    )
    .await?;
    traced(&st).crews().leave(crew.crew_id, me, entry).await?;
    st.ranks.forget_refs(&[me]).await;
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn member_action(
    State(st): State<AppState>,
    Path((tag, name, action)): Path<(String, String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let member = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    match action.as_str() {
        "remove" => {
            let entry = optional_entry(
                &st,
                crew.crew_id,
                &call.body,
                Expected {
                    action: Action::Remove,
                    actor: me,
                    subject: member,
                    role: Some(Role::None),
                },
            )
            .await?;
            traced(&st)
                .crews()
                .remove(crew.crew_id, me, member, entry)
                .await?;
            st.ranks.forget_refs(&[member]).await;
        }
        "role" => {
            let body = object(&call.body)?;
            let role = match body.get("role") {
                Some(Value::String(text)) => {
                    CrewRole::parse(text).map_err(|_| ApiError::field("role", "invalid"))?
                }
                _ => return Err(ApiError::field("role", "invalid")),
            };
            let wire_role = match role {
                CrewRole::Admin => Role::Admin,
                CrewRole::Member => Role::Member,
                CrewRole::Owner => return Err(ApiError::field("role", "invalid")),
            };
            let entry = optional_entry(
                &st,
                crew.crew_id,
                &call.body,
                Expected {
                    action: Action::Role,
                    actor: me,
                    subject: member,
                    role: Some(wire_role),
                },
            )
            .await?;
            traced(&st)
                .crews()
                .set_role(crew.crew_id, me, member, role, entry)
                .await?;
        }
        _ => return Err(ApiError::not_found()),
    }
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn transfer(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let body = object(&call.body)?;
    let name = match body.get("username") {
        Some(Value::String(name)) => name.clone(),
        _ => return Err(ApiError::field("username", "invalid")),
    };
    let member = user_named(&st, &name)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let entry = optional_entry(
        &st,
        crew.crew_id,
        &call.body,
        Expected {
            action: Action::Transfer,
            actor: me,
            subject: member,
            role: Some(Role::Owner),
        },
    )
    .await?;
    traced(&st)
        .crews()
        .transfer(crew.crew_id, me, member, entry)
        .await?;
    Ok(json_response(StatusCode::OK, &json!({"ok": true})))
}

pub async fn report(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let crew = traced(&st)
        .crews()
        .by_tag(&tag.to_ascii_lowercase())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let mut obj = object(&call.body)?;
    let reason = match obj.remove("reason") {
        Some(Value::String(text)) => {
            CrewReason::parse(&text).map_err(|_| ApiError::field("reason", "invalid"))?
        }
        _ => return Err(ApiError::field("reason", "invalid")),
    };
    let details = match obj.remove("details") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text,
        Some(_) => return Err(ApiError::field("details", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::ReportCreate).await?;
    let id = traced(&st)
        .crews()
        .report(crew.crew_id, Reporter::User(me), reason, &details)
        .await?;
    Ok(json_response(StatusCode::CREATED, &json!({"report": id})))
}

#[derive(Serialize)]
struct AccountInviteOut {
    crew: Value,
    by: Option<UserRefOut>,
    #[serde(serialize_with = "ser")]
    expires_at: OffsetDateTime,
}

pub async fn account(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let traced = traced(&st);
    let crews = traced.crews();
    let found = crews.account(me).await?;
    let named = refs(
        &st,
        &found
            .invites
            .iter()
            .map(|invite| invite.by)
            .collect::<Vec<_>>(),
    )
    .await;
    let crew = match &found.crew {
        Some((id, tag, role)) => {
            let name = crews.by_id(*id).await?.map(|crew| crew.name);
            json!({"tag": tag, "name": name, "role": role})
        }
        None => Value::Null,
    };
    let mut invites = Vec::with_capacity(found.invites.len());
    for invite in &found.invites {
        let name = crews
            .by_id(invite.crew_id)
            .await?
            .filter(|crew| crew.text_state == doxland_store::crews::TextState::Clear)
            .map(|crew| crew.name);
        invites.push(AccountInviteOut {
            crew: json!({"tag": invite.tag, "name": name}),
            by: named.get(invite.by).cloned(),
            expires_at: invite.expires_at,
        });
    }
    let request = match &found.request {
        Some((id, tag, expires_at)) => {
            let name = crews
                .by_id(*id)
                .await?
                .filter(|crew| crew.text_state == doxland_store::crews::TextState::Clear)
                .map(|crew| crew.name);
            json!({"crew": {"tag": tag, "name": name}, "expires_at": crate::timefmt::seconds(*expires_at)})
        }
        None => Value::Null,
    };
    Ok(json_response(
        StatusCode::OK,
        &json!({"crew": crew, "invites": invites, "request": request, "invites_enabled": found.invites_enabled}),
    ))
}

pub async fn put_account(State(st): State<AppState>, call: Call) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let Some(Value::Bool(enabled)) = obj.remove("invites") else {
        return Err(ApiError::field("invites", "invalid"));
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::ProfileWrite).await?;
    let saved = traced(&st).crews().set_invites(me, enabled).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"invites_enabled": saved}),
    ))
}
