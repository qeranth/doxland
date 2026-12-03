use std::collections::BTreeSet;

use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::crew::{
    Action, CREW_KEY_LEN, ENTRY_LEN, EPOCH_LEN, GRANT_LEN, LINK_LEN, LogEntry, crew_key_epoch,
};
use doxland_store::UserId;
use doxland_store::crews::{Refusal, Rotation};
use http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::verify;
use super::{crew_by_tag, refusal_error};
use crate::crypto::b64url;
use crate::dm::wire::{bytes, crypto_error, done, id_bytes, object, uuid_member};
use crate::error::{ApiError, json_response};
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, traced};
use crate::state::AppState;

fn user(call: &Call) -> Result<UserId, ApiError> {
    call.ctx.user_id().ok_or_else(ApiError::forbidden)
}

async fn member_crew(
    st: &AppState,
    call: &Call,
    tag: &str,
) -> Result<(doxland_store::crews::Crew, UserId), ApiError> {
    let me = user(call)?;
    let (crew, viewer) = crew_by_tag(st, &call.ctx, tag).await?;
    if viewer.and_then(|v| v.role).is_none() {
        return Err(refusal_error(Refusal::NotMember));
    }
    Ok((crew, me))
}

pub async fn log(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let after = match call.query.take("after") {
        None => None,
        Some(text) => Some(
            text.parse::<i64>()
                .ok()
                .filter(|seq| *seq >= 0 && seq.to_string() == text)
                .ok_or_else(ApiError::bad_request)?,
        ),
    };
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let (crew, _) = member_crew(&st, &call, &tag).await?;
    let entries = traced(&st).crews().log(crew.crew_id, after).await?;
    let items: Vec<String> = entries.iter().map(|(_, entry)| b64url(entry)).collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"entries": items, "head": crew.log_head, "more": i64::try_from(entries.len()).unwrap_or(0) >= 2_000}),
    ))
}

pub async fn append(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let (crew, me) = member_crew(&st, &call, &tag).await?;
    let mut obj = object(&call.body)?;
    let entry = bytes(&mut obj, "entry", ENTRY_LEN, ENTRY_LEN)?;
    done(&obj)?;
    let mut state = verify::state(&st, crew.crew_id, None).await?;
    let seq = i64::try_from(state.next_seq).map_err(|_| ApiError::internal())?;
    let applied: LogEntry = state.apply(&entry).map_err(crypto_error)?;
    if applied.actor != id_bytes(me) {
        return Err(crypto_error(doxland_messages::Error::CrewLog));
    }
    if applied.action == Action::Create {
        let pinned = verify::keys_of(&st, me).await?;
        let owner_keys = pinned.zip(applied.keys).is_some_and(|(pinned, keys)| {
            keys.aik == pinned.aik
                && keys.aek == pinned.aek
                && keys.aik_version == pinned.aik_version
        });
        if crew.owner_id != me || !owner_keys {
            return Err(crypto_error(doxland_messages::Error::CrewLog));
        }
    }
    traced(&st)
        .crews()
        .append(
            crew.crew_id,
            me,
            seq,
            &entry,
            applied.action == Action::Succeed,
        )
        .await?;
    Ok(json_response(StatusCode::CREATED, &json!({"seq": seq})))
}

pub async fn epochs(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let (crew, _) = member_crew(&st, &call, &tag).await?;
    let found = traced(&st).crews().epochs(crew.crew_id).await?;
    let items: Vec<Value> = found
        .iter()
        .map(|epoch| json!({"epoch": epoch.epoch, "record": b64url(&epoch.record), "link": epoch.link.as_deref().map(b64url)}))
        .collect();
    let missing = traced(&st)
        .crews()
        .missing_keys(crew.crew_id, crew.key_epoch)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "epochs": items,
            "key_epoch": crew.key_epoch,
            "rotation_due": crew.rotation_due,
            "membership_v": crew.membership_v,
            "missing": missing.iter().map(|user| user.0).collect::<Vec<Uuid>>(),
        }),
    ))
}

pub async fn rotate(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let (crew, me) = member_crew(&st, &call, &tag).await?;
    let mut obj = object(&call.body)?;
    let record = bytes(&mut obj, "record", EPOCH_LEN, EPOCH_LEN)?;
    let link = match obj.get("link") {
        None | Some(Value::Null) => {
            obj.remove("link");
            None
        }
        Some(_) => Some(bytes(&mut obj, "link", LINK_LEN, LINK_LEN)?),
    };
    let own = bytes(&mut obj, "own", CREW_KEY_LEN, CREW_KEY_LEN)?;
    let membership_v = match obj.remove("membership_v") {
        Some(Value::Number(n)) => n.as_i64().filter(|v| *v >= 1),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("membership_v", "invalid"))?;
    let grant_items = match obj.remove("grants") {
        Some(Value::Array(items)) if items.len() <= 100 => items,
        _ => return Err(ApiError::field("grants", "invalid")),
    };
    done(&obj)?;
    let (verified, state) = verify::epoch(&st, crew.crew_id, &record, me).await?;
    let epoch = i32::try_from(verified.epoch).map_err(|_| ApiError::field("record", "invalid"))?;
    if epoch != crew.key_epoch + 1 || (epoch > 1 && link.is_none() && !verified.linked) {
        return Err(refusal_error(Refusal::EpochConflict));
    }
    if verified.linked != link.is_some() {
        return Err(crypto_error(doxland_messages::Error::CrewEpoch));
    }
    if crew_key_epoch(&own).map_err(crypto_error)? != verified.epoch {
        return Err(crypto_error(doxland_messages::Error::CrewKey));
    }
    let mut grants = Vec::with_capacity(grant_items.len());
    let mut seen = BTreeSet::new();
    for item in grant_items {
        let Value::Object(mut map) = item else {
            return Err(ApiError::field("grants", "invalid"));
        };
        let user = uuid_member(&mut map, "user")?;
        let grant = bytes(&mut map, "grant", GRANT_LEN, GRANT_LEN)?;
        done(&map)?;
        verify::grant(&grant, epoch)?;
        if !seen.insert(user) || user == me.0 {
            return Err(ApiError::field("grants", "invalid"));
        }
        grants.push((UserId(user), grant));
    }
    let (current_v, eligible) = traced(&st).crews().eligible(crew.crew_id).await?;
    if membership_v > current_v {
        return Err(refusal_error(Refusal::EpochConflict));
    }
    let mut wanted = BTreeSet::new();
    for person in eligible.iter().filter(|person| **person != me) {
        let Some(member) = state.members.get(person.0.as_bytes()) else {
            continue;
        };
        let current = verify::keys_of(&st, *person).await?;
        if current.is_some_and(|keys| keys.aik_version == member.keys.aik_version) {
            wanted.insert(person.0);
        }
    }
    if seen != wanted {
        return Err(refusal_error(Refusal::EpochConflict));
    }
    metrics::counter!(
        "doxland_core_crew_rotations_total",
        "view" => if membership_v == current_v { "current" } else { "earlier" }
    )
    .increment(1);
    traced(&st)
        .crews()
        .rotate(
            crew.crew_id,
            me,
            &Rotation {
                epoch,
                record,
                link,
                grants,
                own,
                membership_v: current_v,
            },
        )
        .await?;
    Ok(json_response(StatusCode::CREATED, &json!({"epoch": epoch})))
}

pub async fn grant(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::CrewWrite).await?;
    let (crew, me) = member_crew(&st, &call, &tag).await?;
    let mut obj = object(&call.body)?;
    let user = uuid_member(&mut obj, "user")?;
    let epoch = match obj.remove("epoch") {
        Some(Value::Number(n)) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("epoch", "invalid"))?;
    let grant = bytes(&mut obj, "grant", GRANT_LEN, GRANT_LEN)?;
    done(&obj)?;
    verify::grant(&grant, epoch)?;
    let state = verify::state(&st, crew.crew_id, None).await?;
    let member = state
        .members
        .get(user.as_bytes())
        .ok_or_else(|| refusal_error(Refusal::Forbidden))?;
    let current = verify::keys_of(&st, UserId(user)).await?;
    if current.is_none_or(|keys| keys.aik_version != member.keys.aik_version) {
        return Err(refusal_error(Refusal::Forbidden));
    }
    traced(&st)
        .crews()
        .grant(crew.crew_id, me, UserId(user), epoch, &grant)
        .await?;
    Ok(json_response(StatusCode::CREATED, &json!({"ok": true})))
}

async fn mine(st: &AppState, call: &Call, tag: &str, grants: bool) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(st, &call.ctx, Class::DmFetch).await?;
    let (crew, me) = member_crew(st, call, tag).await?;
    let traced = traced(st);
    let crews = traced.crews();
    let rows = if grants {
        crews.grants_mine(crew.crew_id, me).await?
    } else {
        crews.keys_mine(crew.crew_id, me).await?
    };
    let items: Vec<Value> = rows
        .iter()
        .map(|(_, value)| Value::String(b64url(value)))
        .collect();
    let mut out = serde_json::Map::new();
    out.insert(
        if grants { "grants" } else { "keys" }.to_owned(),
        Value::Array(items),
    );
    Ok(json_response(StatusCode::OK, &Value::Object(out)))
}

pub async fn grants_mine(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    mine(&st, &call, &tag, true).await
}

pub async fn keys_mine(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    mine(&st, &call, &tag, false).await
}

pub async fn put_key(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let (crew, me) = member_crew(&st, &call, &tag).await?;
    let mut obj = object(&call.body)?;
    let epoch = match obj.remove("epoch") {
        Some(Value::Number(n)) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("epoch", "invalid"))?;
    let key = bytes(&mut obj, "key", CREW_KEY_LEN, CREW_KEY_LEN)?;
    done(&obj)?;
    if i64::from(crew_key_epoch(&key).map_err(crypto_error)?) != i64::from(epoch) {
        return Err(crypto_error(doxland_messages::Error::CrewKey));
    }
    traced(&st)
        .crews()
        .put_mine(crew.crew_id, me, epoch, &key)
        .await?;
    Ok(json_response(StatusCode::OK, &json!({})))
}

pub async fn chat(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let me = user(&call)?;
    let (crew, viewer) = crew_by_tag(&st, &call.ctx, &tag).await?;
    if viewer.and_then(|v| v.role).is_none() {
        return Err(ApiError::not_found());
    }
    let group = traced(&st).groups().crew_chat(crew.crew_id).await?;
    crate::groups::forget_unread(&[me]).await;
    Ok(json_response(
        StatusCode::OK,
        &json!({"gid": crate::groups::gid_text(group)}),
    ))
}

pub async fn identities(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    limit_actor(&st, &call.ctx, Class::DmFetch).await?;
    let (crew, me) = member_crew(&st, &call, &tag).await?;
    let found = traced(&st).crews().identities(crew.crew_id, me).await?;
    let items: Vec<Value> = found
        .iter()
        .map(|item| json!({"user": item.user_id.0, "username": item.username.as_str(), "aik_version": item.aik_version, "dxid": b64url(&item.dxid), "state": item.state}))
        .collect();
    Ok(json_response(StatusCode::OK, &json!({"identities": items})))
}
