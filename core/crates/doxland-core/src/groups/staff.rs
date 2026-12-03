use axum::extract::{Path, State};
use axum::response::Response;
use doxland_messages::crew::Role as LogRole;
use doxland_messages::group::report::{
    GroupDelivery as WireDelivery, GroupReportItem, verify_report_item,
};
use doxland_messages::group::state::verify_state_content;
use doxland_store::groups::{Family, GroupReport, ModGroup, NewGroupReport, SuspensionAction};
use doxland_store::{ReportReason, UserId};
use http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::verify;
use super::{gid_text, path_gid, user};
use crate::crypto::b64url;
use crate::dm::wire::{array, bytes, done, frank_keys, id_bytes, object, uuid_member};
use crate::error::{ApiError, json_response};
use crate::http::UuidPath;
use crate::ratelimit::Class;
use crate::service::{Call, limit_actor, next_cursor, page_request, traced};
use crate::state::AppState;
use crate::styles::{UserRefOut, refs};

pub const NOTE_MAX_CHARS: usize = 500;
pub const RECORD_MAX: usize = 21_504;
pub const CONTENT_MAX: usize = 1_982;
const CURSOR: &str = "mod-groups";

fn reason_of(text: &str) -> Result<ReportReason, ApiError> {
    Ok(match text {
        "harassment" => ReportReason::Harassment,
        "spam" => ReportReason::Spam,
        "illegal" => ReportReason::Illegal,
        "targeting" => ReportReason::Targeting,
        "other" => ReportReason::Other,
        _ => return Err(ApiError::field("reason", "invalid")),
    })
}

fn positive(map: &mut serde_json::Map<String, Value>, key: &'static str) -> Result<u64, ApiError> {
    match map.remove(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .filter(|v| *v >= 1)
            .ok_or_else(|| ApiError::field(key, "invalid")),
        _ => Err(ApiError::field(key, "invalid")),
    }
}

async fn epoch_members(
    st: &crate::state::AppState,
    group: Uuid,
    e: u32,
) -> Result<Vec<UserId>, ApiError> {
    let after =
        i32::try_from(e.saturating_sub(1)).map_err(|_| ApiError::field("items", "invalid"))?;
    let found = traced(st).groups().epochs(group, Some(after), 1).await?;
    match found.first() {
        Some(stored) if i64::from(stored.e) == i64::from(e) => {
            verify::split_epoch(&stored.record).map(|(_, members)| members)
        }
        _ => Ok(Vec::new()),
    }
}

async fn message_items(
    st: &AppState,
    group: Uuid,
    family: Family,
    reporter: UserId,
    values: Vec<Value>,
) -> Result<Vec<Value>, ApiError> {
    let keys = frank_keys(st).await?;
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let Value::Object(mut map) = value else {
            return Err(ApiError::field("items", "invalid"));
        };
        let seq = positive(&mut map, "seq")?;
        let minute = positive(&mut map, "minute")?;
        let e =
            u32::try_from(positive(&mut map, "e")?).map_err(|_| ApiError::field("e", "invalid"))?;
        let from_user = uuid_member(&mut map, "from_user")?;
        let from_device = uuid_member(&mut map, "from_device")?;
        let record = bytes(&mut map, "record", 1, RECORD_MAX)?;
        let fk: [u8; 32] = array(&mut map, "fk")?;
        let c_f: [u8; 32] = array(&mut map, "c_f")?;
        let rt: [u8; 32] = array(&mut map, "rt")?;
        done(&map)?;
        let delivery = WireDelivery {
            sender_user: *from_user.as_bytes(),
            sender_device: *from_device.as_bytes(),
            group: *group.as_bytes(),
            family: verify::wire_family(family),
            epoch: e,
            seq,
            minute,
        };
        let franked = keys.iter().any(|key| {
            verify_report_item(
                key,
                &GroupReportItem {
                    record: &record,
                    fk: &fk,
                    c_f: &c_f,
                    tag: &rt,
                    delivery,
                },
            )
            .is_ok()
        });
        let member = epoch_members(st, group, e).await?.contains(&reporter);
        let verified = franked && member;
        out.push(json!({
            "kind": "message",
            "seq": seq,
            "minute": minute,
            "e": e,
            "from_user": from_user,
            "from_device": from_device,
            "record": b64url(&record),
            "fk": b64url(&fk),
            "c_f": b64url(&c_f),
            "rt": b64url(&rt),
            "verified": verified,
            "failure": if verified { Value::Null } else if franked { json!("group_member") } else { json!("group_frank") },
        }));
    }
    Ok(out)
}

async fn state_items(
    st: &AppState,
    row: &doxland_store::groups::GroupRow,
    values: Vec<Value>,
) -> Result<Vec<Value>, ApiError> {
    if values.len() != 1 || row.family != Family::Group {
        return Err(ApiError::field("items", "invalid"));
    }
    let mut out = Vec::with_capacity(1);
    let log = verify::log_state(st, row, None).await?;
    for value in values {
        let Value::Object(mut map) = value else {
            return Err(ApiError::field("items", "invalid"));
        };
        let editor = uuid_member(&mut map, "editor")?;
        let content = bytes(&mut map, "content", 1, CONTENT_MAX)?;
        let signature: [u8; 64] = array(&mut map, "sig")?;
        done(&map)?;
        let pinned = log
            .members
            .get(&id_bytes(UserId(editor)))
            .filter(|member| matches!(member.role, LogRole::Owner | LogRole::Admin));
        let verified = pinned
            .and_then(|member| verify_state_content(&content, &signature, &member.keys.aik).ok());
        let verified = verified.filter(|found| {
            found.group == *row.group_id.as_bytes()
                && i64::from(found.state_version) <= i64::from(row.state_version)
                && found.editor == *editor.as_bytes()
        });
        out.push(json!({
            "kind": "state",
            "editor": editor,
            "content": b64url(&content),
            "sig": b64url(&signature),
            "state_version": verified.as_ref().map(|found| found.state_version),
            "verified": verified.is_some(),
            "failure": if verified.is_some() { Value::Null } else { json!("group_state") },
        }));
    }
    Ok(out)
}

pub async fn report(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let me = user(&call)?;
    let group = path_gid(&text)?;
    let mut obj = object(&call.body)?;
    let reason = match obj.remove("reason") {
        Some(Value::String(text)) => reason_of(&text)?,
        _ => return Err(ApiError::field("reason", "invalid")),
    };
    let note = match obj.remove("note") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) if text.chars().count() <= NOTE_MAX_CHARS => {
            text.trim().to_owned()
        }
        _ => return Err(ApiError::field("note", "invalid")),
    };
    let kind = match obj.remove("kind") {
        Some(Value::String(text)) if text == "messages" || text == "state" => text,
        _ => return Err(ApiError::field("kind", "invalid")),
    };
    let values = match obj.remove("items") {
        Some(Value::Array(items))
            if (1..=doxland_store::groups::REPORT_ITEMS_MAX).contains(&items.len()) =>
        {
            items
        }
        _ => return Err(ApiError::field("items", "invalid")),
    };
    done(&obj)?;
    limit_actor(&st, &call.ctx, Class::ReportCreate).await?;
    let (row, _) = super::access(&st, group, me, false).await?;
    let items = if kind == "messages" {
        message_items(&st, group, row.family, me, values).await?
    } else {
        state_items(&st, &row, values).await?
    };
    let verified = items
        .iter()
        .all(|item| item["verified"] == Value::Bool(true));
    let report = traced(&st)
        .groups()
        .report(&NewGroupReport {
            reporter: me,
            group_id: group,
            reason,
            note,
            items,
            verified,
        })
        .await?;
    metrics::counter!("doxland_core_group_reports_total", "verified" => if verified { "yes" } else { "no" })
        .increment(1);
    Ok(json_response(
        StatusCode::CREATED,
        &json!({"report": report, "verified": verified}),
    ))
}

fn mod_out(item: &ModGroup) -> Value {
    json!({
        "gid": gid_text(item.group_id),
        "family": item.family.as_str(),
        "crew_tag": item.crew_tag,
        "state": item.state.as_str(),
        "members": item.members,
        "created_day": crate::timefmt::day(item.created_day),
        "reports_open": item.reports_open,
        "messages_per_day": item.messages_per_day,
    })
}

pub async fn list(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let page = page_request(&st, &mut call.query, CURSOR, 50)?;
    call.query.clone().finish()?;
    if page.limit > 50 {
        return Err(ApiError::bad_request());
    }
    let found = traced(&st).groups().moderation(&page).await?;
    let items: Vec<Value> = found.items.iter().map(mod_out).collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "next": next_cursor(&st, CURSOR, found.next.as_ref())?}),
    ))
}

fn item_summary(item: &Value, from: Option<&UserRefOut>) -> Value {
    let kind = item["kind"].as_str().unwrap_or("message");
    let minute = item["minute"]
        .as_i64()
        .and_then(|at| time::OffsetDateTime::from_unix_timestamp(at).ok())
        .map(crate::timefmt::seconds);
    json!({
        "kind": if kind == "state" { "state" } else { "message" },
        "verified": item["verified"].as_bool().unwrap_or(false),
        "from": from,
        "minute": minute,
    })
}

fn report_out(gid: &str, report: &GroupReport, items: &[Value]) -> Value {
    json!({
        "report": {
            "id": report.id,
            "paste_id": Value::Null,
            "comment_id": Value::Null,
            "reason": report.reason.as_str(),
            "details": report.details,
            "reporter_id": report.reporter.map(|user| user.0),
            "anonymous": false,
            "status": report.status.as_str(),
            "created_at": crate::timefmt::seconds(report.created_at),
            "resolved_at": report.resolved_at.map(crate::timefmt::seconds),
            "resolved_by": report.resolved_by.map(|user| user.0),
            "resolution_note": report.resolution_note,
            "group_id": gid,
        },
        "items": items,
    })
}

pub async fn show(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let group = path_gid(&text)?;
    let (found, reports) = traced(&st)
        .groups()
        .moderated(group, &actor)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let senders: Vec<UserId> = reports
        .iter()
        .flat_map(|report| report.evidence.items.iter())
        .filter_map(|item| {
            item["from_user"]
                .as_str()
                .or_else(|| item["editor"].as_str())
                .and_then(crate::validate::lowercase_uuid)
                .map(UserId)
        })
        .collect();
    let named = refs(&st, &senders).await;
    let gid = gid_text(group);
    let out: Vec<Value> = reports
        .iter()
        .map(|report| {
            let items: Vec<Value> = report
                .evidence
                .items
                .iter()
                .map(|item| {
                    let from = item["from_user"]
                        .as_str()
                        .or_else(|| item["editor"].as_str())
                        .and_then(crate::validate::lowercase_uuid)
                        .and_then(|id| named.get(UserId(id)));
                    item_summary(item, from)
                })
                .collect();
            report_out(&gid, report, &items)
        })
        .collect();
    Ok(json_response(
        StatusCode::OK,
        &json!({"group": mod_out(&found), "reports": out}),
    ))
}

pub async fn close(
    State(st): State<AppState>,
    Path(text): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let group = path_gid(&text)?;
    let reason = crate::service::moderation::reason_body(&call.body)?;
    let (_, people) = traced(&st).groups().facts(group).await?;
    traced(&st).groups().close(group, &actor, &reason).await?;
    let users: Vec<UserId> = people.iter().map(|m| m.user).collect();
    super::forget_unread(&users).await;
    Ok(json_response(StatusCode::OK, &json!({"closed": true})))
}

pub async fn suspend(
    State(st): State<AppState>,
    Path((target, action)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let action = SuspensionAction::parse(&action).map_err(|_| ApiError::not_found())?;
    let user = crate::validate::lowercase_uuid(&target)
        .filter(|id| !id.is_nil())
        .ok_or_else(ApiError::not_found)?;
    let reason = crate::service::moderation::reason_body(&call.body)?;
    let changed = traced(&st)
        .groups()
        .suspend(UserId(user), action, &actor, &reason)
        .await?;
    Ok(json_response(StatusCode::OK, &json!({"changed": changed})))
}

pub async fn evidence(
    State(st): State<AppState>,
    UuidPath(report): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let found = traced(&st)
        .groups()
        .evidence(report, &actor)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"gid": gid_text(found.group_id), "verified": found.verified, "items": found.items}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_group_reasons_parse() {
        assert_eq!(reason_of("targeting").ok(), Some(ReportReason::Targeting));
        assert!(reason_of("copyright").is_err());
        assert!(reason_of("Spam").is_err());
        assert_eq!(doxland_messages::group::epoch::EPOCH_LEN, 166);
    }
}
