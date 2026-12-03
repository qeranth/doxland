use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::group::message::MESSAGE_MAX;
use doxland_messages::group::report::{GroupDelivery as WireDelivery, report_tag};
use doxland_messages::group::state::STATE_LEN;
use doxland_store::UserId;
use doxland_store::groups::{Family, GroupDelivery, GroupSend, NewRotation, Refusal};
use http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::manage::{devices_of, raw_copies};
use super::verify;
use super::{forget_unread, gid_text, path_gid, refusal_error, user};
use crate::crypto::{b64url, hmac_sha256};
use crate::dm::wire::{array, bytes, done, ids_subkey, object, photos_of, uuid_member};
use crate::error::{ApiError, json_response};
use crate::http::UuidPath;
use crate::media::{GroupPhotoKind, group_capability};
use crate::ratelimit::{Class, Subject};
use crate::service::{Call, ensure_not_banned, limit, limit_actor, traced};
use crate::state::AppState;

pub const PHOTOS_MAX: usize = 4;
pub const MESSAGES_LIMIT_DEFAULT: i64 = 100;
const SENDER_LABEL: &str = "group-sender";

fn number(obj: &mut serde_json::Map<String, Value>, key: &'static str) -> Result<i64, ApiError> {
    match obj.remove(key) {
        Some(Value::Number(n)) => n.as_i64().ok_or_else(|| ApiError::field(key, "invalid")),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

fn list(
    obj: &mut serde_json::Map<String, Value>,
    key: &'static str,
    max: usize,
) -> Result<Vec<Value>, ApiError> {
    match obj.remove(key) {
        Some(Value::Array(items)) if items.len() <= max => Ok(items),
        None if key == "photos" => Ok(Vec::new()),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

pub async fn rotate(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let device = uuid_member(&mut obj, "device")?;
    let record = bytes(
        &mut obj,
        "record",
        doxland_store::groups::EPOCH_LEN + 18,
        doxland_store::groups::EPOCH_LEN + doxland_store::groups::MEMBER_LIST_MAX,
    )?;
    let state = match obj.get("state") {
        None | Some(Value::Null) => {
            obj.remove("state");
            None
        }
        Some(_) => Some(bytes(&mut obj, "state", STATE_LEN, STATE_LEN)?),
    };
    let devices = devices_of(&list(&mut obj, "devices", super::manage::DEVICES_MAX)?)?;
    let raw = raw_copies(list(&mut obj, "key_copies", super::manage::COPIES_MAX)?)?;
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::GroupWrite).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    let verified = verify::epoch(&st, &row, &record, me).await?;
    let e =
        i32::try_from(verified.record.epoch).map_err(|_| ApiError::field("record", "invalid"))?;
    if let Some(state) = &state {
        verify::state(state, group, e, row.state_version)?;
    }
    let (_, people) = traced(&st).groups().facts(group).await?;
    let at_seq =
        i64::try_from(verified.record.log_seq).map_err(|_| ApiError::field("record", "invalid"))?;
    let at = verify::log_state(&st, &row, Some(at_seq)).await?;
    let expected = verify::recipients(&st, &at, &people).await?;
    let mut listed = verified.members.clone();
    listed.sort_by_key(|user| user.0);
    if listed != expected.members {
        return Err(refusal_error(Refusal::EpochConflict));
    }
    let copies = verify::copies(&st, group, me, device, raw).await?;
    let wake: Vec<Uuid> = copies.iter().map(|copy| copy.device).collect();
    let rotated = traced(&st)
        .groups()
        .rotate(&NewRotation {
            group_id: group,
            rotator: me,
            rotator_device: device,
            e,
            log_head: at_seq,
            record,
            members: verified.members,
            excluded: expected.excluded,
            state,
            devices,
            copies,
        })
        .await?;
    crate::dm::live::wake(&wake);
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"epoch": rotated.epoch, "gid": gid_text(group)}),
    ))
}

async fn sender_subject(st: &AppState, group: Uuid, me: UserId) -> Result<Subject, ApiError> {
    let ids = st.store.keys().core_ids().await?;
    let key = ids_subkey(st, SENDER_LABEL, ids.version()).await?;
    let mac = hmac_sha256(
        &key,
        &[
            b"doxland-group-sender-v1\0",
            group.as_bytes(),
            me.0.as_bytes(),
        ],
    );
    let mut id = [0u8; 16];
    id.copy_from_slice(&mac[..16]);
    Ok(Subject::Conversation(Uuid::from_bytes(id)))
}

pub async fn send(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let client_id = uuid_member(&mut obj, "client_id")?;
    let device = uuid_member(&mut obj, "device")?;
    let e = i32::try_from(number(&mut obj, "e")?).map_err(|_| ApiError::field("e", "invalid"))?;
    let devices = devices_of(&list(&mut obj, "devices", super::manage::DEVICES_MAX)?)?;
    let raw = raw_copies(list(&mut obj, "key_copies", super::manage::DEVICES_MAX)?)?;
    let dxgm = bytes(
        &mut obj,
        "dxgm",
        doxland_store::groups::MESSAGE_MIN,
        MESSAGE_MAX,
    )?;
    let c_f: [u8; 32] = array(&mut obj, "c_f")?;
    let photos = photos_of(list(&mut obj, "photos", PHOTOS_MAX)?)?;
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::DmSend).await?;
    ensure_not_banned(&st, &call.ctx).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    limit(
        &st,
        &call.ctx,
        Class::DmConversation,
        sender_subject(&st, group, me).await?,
    )
    .await?;
    let header = verify::message(&dxgm, &row, e, device)?;
    let state = verify::log_state(&st, &row, None).await?;
    let (_, people) = traced(&st).groups().facts(group).await?;
    let expected = verify::recipients(&st, &state, &people).await?;
    if !expected.members.contains(&me) {
        return Err(refusal_error(Refusal::RotationDue));
    }
    let copies = verify::copies(&st, group, me, device, raw).await?;
    let ids = st.store.keys().core_ids().await?;
    let k_frank = ids_subkey(&st, "frank", ids.version()).await?;
    let family = verify::wire_family(row.family);
    let tag = move |delivery: &GroupDelivery| -> [u8; 32] {
        report_tag(
            &k_frank,
            &c_f,
            &WireDelivery {
                sender_user: *delivery.sender_user.as_bytes(),
                sender_device: *delivery.sender_device.as_bytes(),
                group: *delivery.group.as_bytes(),
                family,
                epoch: delivery.e,
                seq: delivery.seq,
                minute: delivery.minute,
            },
        )
        .unwrap_or([0; 32])
    };
    let sent = traced(&st)
        .groups()
        .send(
            &GroupSend {
                group_id: group,
                sender: me,
                sender_device: device,
                client_id,
                e,
                devices,
                excluded: expected.excluded,
                copies,
                dxgm,
                c_f,
                session_id: header.session_id,
                index: header.index,
                photos,
            },
            &tag,
        )
        .await?;
    if !sent.replayed {
        crate::dm::live::wake(&sent.devices);
        let users: Vec<UserId> = people.iter().map(|m| m.user).collect();
        forget_unread(&users).await;
        metrics::counter!("doxland_core_group_messages_total", "family" => row.family.as_str())
            .increment(1);
    }
    Ok(json_response(
        if sent.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        &json!({"seq": sent.seq, "minute": sent.minute.unix_timestamp(), "notices": sent.notices}),
    ))
}

pub async fn messages(
    State(st): State<AppState>,
    Path((text, device)): Path<(String, String)>,
    mut call: Call,
) -> Result<Response, ApiError> {
    let limit = match call.query.take("limit") {
        None => MESSAGES_LIMIT_DEFAULT,
        Some(value) => value
            .parse::<i64>()
            .ok()
            .filter(|n| {
                (1..=doxland_store::groups::MESSAGES_PAGE_MAX).contains(n) && n.to_string() == value
            })
            .ok_or_else(ApiError::bad_request)?,
    };
    let after = match call.query.take("after") {
        None => None,
        Some(value) => Some(
            value
                .parse::<i64>()
                .ok()
                .filter(|seq| *seq >= 0 && seq.to_string() == value)
                .ok_or_else(ApiError::bad_request)?,
        ),
    };
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let device = crate::validate::lowercase_uuid(&device).ok_or_else(ApiError::not_found)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let page = traced(&st)
        .groups()
        .messages(me, device, group, after, limit)
        .await?;
    let mut items = Vec::with_capacity(page.items.len());
    for item in &page.items {
        let meta: HashMap<String, Value> =
            serde_json::from_slice(&item.meta).map_err(|_| ApiError::internal())?;
        let field = |name: &str| meta.get(name).cloned().unwrap_or(Value::Null);
        let mut photos = Vec::with_capacity(item.photos.len());
        for (att, variant) in &item.photos {
            let variant =
                doxland_media::Variant::from_db_code(*variant).ok_or_else(ApiError::internal)?;
            photos.push(json!({
                "att_id": hex::encode(att),
                "variant": variant.name(),
                "cap": group_capability(&st, group, *att, variant, GroupPhotoKind::Member).await?,
            }));
        }
        items.push(json!({
            "seq": item.seq,
            "minute": item.minute.unix_timestamp(),
            "dxgm": b64url(&item.envelope),
            "from_user": field("from_user"),
            "from_device": field("from_device"),
            "c_f": field("c_f"),
            "rt": field("rt"),
            "e": field("e"),
            "session_id": field("session_id"),
            "index": field("index"),
            "slots": item.slots,
            "photos": photos,
        }));
    }
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "cursor": page.cursor, "last_seq": page.last_seq, "more": page.more}),
    ))
}

pub async fn cursor(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let device = uuid_member(&mut obj, "device")?;
    let seq = number(&mut obj, "seq")?;
    done(&obj)?;
    if seq < 0 {
        return Err(ApiError::field("seq", "invalid"));
    }
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let at = traced(&st)
        .groups()
        .move_cursor(me, device, group, seq)
        .await?;
    forget_unread(&[me]).await;
    Ok(json_response(StatusCode::OK, &json!({"seq": at})))
}

pub async fn copies(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let page = traced(&st)
        .groups()
        .copies(me, device, doxland_store::groups::COPIES_PAGE_MAX)
        .await?;
    let items: Vec<Value> = page
        .items
        .iter()
        .map(|item| json!({"id": item.id, "e": item.e, "state": item.carries_state, "dxgk": b64url(&item.envelope)}))
        .collect();
    metrics::gauge!("doxland_core_group_copies_last")
        .set(f64::from(u32::try_from(items.len()).unwrap_or(u32::MAX)));
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "more": page.more}),
    ))
}

pub async fn ack(
    State(st): State<AppState>,
    UuidPath(device): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let mut obj = object(&call.body)?;
    let ids = devices_of(&list(&mut obj, "ids", doxland_store::groups::ACK_MAX)?)
        .map_err(|_| ApiError::field("ids", "invalid"))?;
    done(&obj)?;
    if ids.is_empty() {
        return Err(ApiError::field("ids", "invalid"));
    }
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let acked = traced(&st).groups().ack_copies(me, device, &ids).await?;
    Ok(json_response(StatusCode::OK, &json!({"acked": acked})))
}

pub async fn lacking(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    limit_actor(&st, &call.ctx, Class::GroupFetch).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    if row.family != Family::Group {
        return Ok(json_response(StatusCode::OK, &json!({"devices": []})));
    }
    let state = verify::log_state(&st, &row, None).await?;
    let (_, people) = traced(&st).groups().facts(group).await?;
    let expected = verify::recipients(&st, &state, &people).await?;
    let found = traced(&st)
        .groups()
        .lacking(me, group, &expected.excluded)
        .await?;
    let items: Vec<Value> = found
        .iter()
        .map(|(device, owner)| json!({"user": owner.0, "device": device}))
        .collect();
    Ok(json_response(StatusCode::OK, &json!({"devices": items})))
}
