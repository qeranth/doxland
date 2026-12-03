use axum::extract::{Path, State};
use axum::response::Response;
use doxland_store::UserId;
use doxland_store::crews::{
    CrewModAction, CrewRole, Member, STAFF_PAGE_MAX, StaffCrew, StaffFilter, valid_prefix,
};
use http::StatusCode;
use serde_json::{Value, json};

use super::{CrewOut, crew_by_tag};
use crate::dm::wire::{done, object};
use crate::error::{ApiError, json_response};
use crate::http::UuidPath;
use crate::service::{Call, next_cursor, page_request, traced};
use crate::state::AppState;
use crate::styles::{CrewOut as RefCrew, UserRefOut, refs};

const CURSOR: &str = "mod-crews";
pub const FINDINGS_MAX: usize = 20;

fn staff_out(item: &StaffCrew) -> Result<Value, ApiError> {
    let mut out =
        serde_json::to_value(CrewOut::new(&item.crew, true)).map_err(|_| ApiError::internal())?;
    let Value::Object(fields) = &mut out else {
        return Err(ApiError::internal());
    };
    fields.insert("reports_open".to_owned(), json!(item.reports_open));
    Ok(out)
}

pub async fn list(State(st): State<AppState>, mut call: Call) -> Result<Response, ApiError> {
    let filter = match call.query.take("status") {
        None => StaffFilter::All,
        Some(text) => StaffFilter::parse(&text).map_err(|_| ApiError::bad_request())?,
    };
    let purpose = format!("{CURSOR}:{}", filter.as_str());
    let page = page_request(&st, &mut call.query, &purpose, STAFF_PAGE_MAX)?;
    call.query.finish()?;
    if page.limit > STAFF_PAGE_MAX {
        return Err(ApiError::bad_request());
    }
    let found = traced(&st).crews().staff_list(filter, &page).await?;
    let items = found
        .items
        .iter()
        .map(staff_out)
        .collect::<Result<Vec<Value>, ApiError>>()?;
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "items": items,
            "next": next_cursor(&st, &purpose, found.next.as_ref())?,
        }),
    ))
}

pub async fn search(
    State(st): State<AppState>,
    Path(prefix): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    if !valid_prefix(&prefix) {
        return Err(ApiError::not_found());
    }
    let found = traced(&st).crews().staff_search(&prefix).await?;
    let items = found
        .iter()
        .map(staff_out)
        .collect::<Result<Vec<Value>, ApiError>>()?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"items": items, "next": Value::Null}),
    ))
}

pub async fn show(
    State(st): State<AppState>,
    Path(tag): Path<String>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let page = traced(&st)
        .crews()
        .members(crew.crew_id, None, doxland_store::crews::PAGE_MAX)
        .await?;
    let managers: Vec<&Member> = page
        .items
        .iter()
        .filter(|member| member.role.manages())
        .collect();
    let people: Vec<UserId> = managers.iter().map(|member| member.user_id).collect();
    let named = refs(&st, &people).await;
    let shown = |member: &Member| {
        named
            .get(member.user_id)
            .cloned()
            .unwrap_or_else(|| UserRefOut {
                username: member.username.as_str().to_owned(),
                rank: None,
                role: "user",
                style: None,
                crew: Some(RefCrew {
                    tag: crew.tag.as_str().to_owned(),
                }),
            })
    };
    let owner = managers
        .iter()
        .find(|member| member.role == CrewRole::Owner)
        .map(|member| shown(member))
        .ok_or_else(ApiError::internal)?;
    let admins: Vec<UserRefOut> = managers
        .iter()
        .filter(|member| member.role == CrewRole::Admin)
        .map(|member| shown(member))
        .collect();
    let reports = traced(&st).crews().open_reports(crew.crew_id).await?;
    Ok(json_response(
        StatusCode::OK,
        &json!({
            "crew": CrewOut::new(&crew, true),
            "owner": owner,
            "admins": admins,
            "reports": reports,
        }),
    ))
}

pub async fn act(
    State(st): State<AppState>,
    Path((tag, action)): Path<(String, String)>,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let actor = call.ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let action = CrewModAction::parse(&action).map_err(|_| ApiError::not_found())?;
    if action.admin_only() && !call.ctx.is_admin() {
        return Err(ApiError::forbidden());
    }
    let reason = crate::service::moderation::reason_body(&call.body)?;
    let (crew, _) = crew_by_tag(&st, &call.ctx, &tag).await?;
    let members = traced(&st).crews().member_ids(crew.crew_id).await?;
    let after = traced(&st)
        .crews()
        .moderate(crew.crew_id, action, &actor, &reason)
        .await?;
    st.ranks.forget_refs(&members).await;
    Ok(json_response(
        StatusCode::OK,
        &json!({"crew": after.as_ref().map(|found| CrewOut::new(found, true))}),
    ))
}

pub async fn scan_target(
    State(st): State<AppState>,
    UuidPath(crew): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.finish()?;
    let target = traced(&st)
        .crews()
        .scan_target(crew)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(json_response(
        StatusCode::OK,
        &json!({"crew_id": target.crew_id, "version": target.version, "name": target.name, "description": target.description}),
    ))
}

pub async fn scan_verdict(
    State(st): State<AppState>,
    UuidPath(crew): UuidPath,
    call: Call,
) -> Result<Response, ApiError> {
    call.query.clone().finish()?;
    let mut obj = object(&call.body)?;
    let version = match obj.remove("version") {
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .filter(|v| *v >= 1),
        _ => None,
    }
    .ok_or_else(|| ApiError::field("version", "invalid"))?;
    let clean = match obj.remove("outcome") {
        Some(Value::String(text)) => match text.as_str() {
            "clean" => true,
            "flagged" | "incomplete" => false,
            _ => return Err(ApiError::field("outcome", "invalid")),
        },
        _ => return Err(ApiError::field("outcome", "invalid")),
    };
    match obj.remove("ruleset") {
        Some(Value::String(text)) if (1..=64).contains(&text.len()) => {}
        _ => return Err(ApiError::field("ruleset", "invalid")),
    }
    match obj.remove("findings") {
        Some(Value::Array(items))
            if items.len() <= FINDINGS_MAX && (clean == items.is_empty() || !clean) => {}
        _ => return Err(ApiError::field("findings", "invalid")),
    }
    done(&obj)?;
    if !traced(&st)
        .crews()
        .scan_verdict(crew, version, clean)
        .await?
    {
        return Err(ApiError::conflict("version_conflict"));
    }
    Ok(json_response(StatusCode::OK, &json!({"stored": true})))
}
