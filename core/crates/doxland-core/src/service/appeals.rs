use doxland_store::{
    APPEAL_REASON_MAX_CHARS, APPEAL_REASON_MIN_CHARS, Appeal, AppealDecision, AppealStatus,
    DECISION_NOTE_MAX_CHARS, Page, PasteId, PasteMeta, PasteStatus, Report, ScanFlag, StoreError,
    UserId,
};
use uuid::Uuid;

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::principal::{Ctx, Principal};
use crate::ratelimit::Class;
use crate::service::moderation::{self, FlagWithRevisions, StaffPaste};
use crate::service::{
    QueryParams, changed, ensure_not_banned, limit_actor, next_cursor, page_request, traced,
};
use crate::state::AppState;
use crate::validate;

#[derive(Debug)]
pub struct PasteAppeal {
    pub appeal: Option<Appeal>,
    pub appealable: bool,
    pub against: Option<PasteStatus>,
}

#[derive(Debug)]
pub struct StaffAppeal {
    pub appeal: Appeal,
    pub paste: Option<StaffPaste>,
    pub reports: Vec<Report>,
    pub flags: Vec<FlagWithRevisions>,
}

fn result(name: &'static str) {
    metrics::counter!("doxland_core_appeals_total", "result" => name).increment(1);
}

fn appellant(ctx: &Ctx) -> Result<(UserId, doxland_store::Username), ApiError> {
    match &ctx.principal {
        Principal::User(user) => Ok((user.id, user.name.clone())),
        Principal::Key(_)
        | Principal::Anon
        | Principal::Scanner
        | Principal::Pay
        | Principal::Announcer
        | Principal::Directory
        | Principal::Notifier
        | Principal::Cards => Err(ApiError::forbidden()),
    }
}

async fn owned_paste(st: &AppState, user: UserId, id: &PasteId) -> Result<PasteMeta, ApiError> {
    let meta = match traced(st).get_paste(id).await {
        Ok(meta) => meta,
        Err(StoreError::Gone(_)) => return Err(ApiError::not_found()),
        Err(error) => return Err(error.into()),
    };
    if meta.status == PasteStatus::Deleted || meta.owner_id != Some(user) {
        return Err(ApiError::not_found());
    }
    Ok(meta)
}

pub async fn create(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
) -> Result<Appeal, ApiError> {
    let (user, name) = appellant(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::AppealCreate).await?;
    let mut obj = Obj::parse(body)?;
    let reason = obj.string("reason");
    let mut problems = obj.finish();
    let reason = problems.clean(reason, "reason", |raw| {
        validate::text(
            &raw.replace("\r\n", "\n"),
            APPEAL_REASON_MIN_CHARS,
            APPEAL_REASON_MAX_CHARS,
            true,
        )
    });
    problems.check()?;
    let reason = reason.ok_or_else(|| ApiError::field("reason", "required"))?;
    let meta = owned_paste(st, user, id).await?;
    if !matches!(meta.status, PasteStatus::Hidden | PasteStatus::Removed) {
        result("not_appealable");
        return Err(ApiError::conflict("not_appealable"));
    }
    let created = traced(st).create_appeal(id, user, &name, &reason).await;
    match &created {
        Ok(_) => result("created"),
        Err(StoreError::Conflict(code)) => result(code),
        Err(_) => {}
    }
    Ok(created?)
}

pub async fn of_paste(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<PasteAppeal, ApiError> {
    let meta = if ctx.is_staff() {
        traced(st).get_paste(id).await?
    } else {
        let (user, _) = appellant(ctx)?;
        owned_paste(st, user, id).await?
    };
    let appeal = traced(st).paste_appeal(id).await?;
    let against =
        matches!(meta.status, PasteStatus::Hidden | PasteStatus::Removed).then_some(meta.status);
    let decided_already = appeal
        .as_ref()
        .is_some_and(|appeal| Some(appeal.against_changed_at) == meta.status_changed_at);
    Ok(PasteAppeal {
        appealable: against.is_some() && !decided_already && ctx.is_owner(&meta) && ctx.is_user(),
        appeal,
        against,
    })
}

pub async fn mine(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<(Appeal, Option<PasteMeta>)>, Option<String>), ApiError> {
    let (user, _) = appellant(ctx)?;
    limit_actor(st, ctx, Class::List).await?;
    let purpose = format!("appeals:{}", user.0);
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).user_appeals(user, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn staff_list(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<Appeal>, Option<String>), ApiError> {
    let status = query
        .take("status")
        .map(|raw| AppealStatus::parse(&raw).map_err(|_| ApiError::bad_request()))
        .transpose()?;
    let purpose = format!("mod_appeals:{}", status.map_or("any", AppealStatus::as_str));
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).list_appeals(status, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn staff_detail(st: &AppState, id: Uuid) -> Result<StaffAppeal, ApiError> {
    let store = traced(st);
    let appeal = store.get_appeal(id).await?;
    let paste = match store.get_paste(&appeal.paste_id).await {
        Ok(meta) => {
            let secrets = store.get_paste_secrets(&meta.id).await?;
            Some(StaffPaste {
                meta,
                has_creator_ip: secrets.creator_ip_hash.is_some(),
            })
        }
        Err(StoreError::NotFound) => None,
        Err(error) => return Err(error.into()),
    };
    let (reports, flags) = tokio::join!(
        store.reports_for_paste(&appeal.paste_id),
        store.flags_for_paste(&appeal.paste_id)
    );
    let flags: Vec<ScanFlag> = flags?;
    Ok(StaffAppeal {
        appeal,
        paste,
        reports: reports?,
        flags: moderation::flag_revisions(st, flags).await?,
    })
}

pub async fn decide(
    st: &AppState,
    ctx: &Ctx,
    id: Uuid,
    body: &[u8],
) -> Result<(Appeal, PasteMeta), ApiError> {
    let actor = moderation::actor(ctx)?;
    let mut obj = Obj::parse(body)?;
    let decision = obj.string("decision");
    let note = obj.string("note");
    let mut problems = obj.finish();
    let decision = problems.parse(decision, "decision", "invalid", |s| {
        AppealDecision::parse(s).ok()
    });
    let note = problems.clean(note, "note", |raw| {
        validate::text(&raw.replace("\r\n", "\n"), 0, DECISION_NOTE_MAX_CHARS, true)
    });
    if decision == Some(AppealDecision::Deny) && note.as_deref().is_some_and(str::is_empty) {
        problems.add("note", "required");
    }
    problems.check()?;
    let (Some(decision), Some(note)) = (decision, note) else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    let decided = traced(st)
        .decide_appeal(id, decision, &note, &actor)
        .await?;
    changed(st, &decided.1.id).await;
    result(decision.as_str());
    Ok(decided)
}
