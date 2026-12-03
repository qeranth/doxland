use doxland_store::social::{CommentView, ReactionState};
use doxland_store::{
    COMMENT_MAX_CHARS, CollectionId, CollectionStatus, Comment, CommentEnvelope, CommentStatus,
    NewComment, NewReport, Page, PasteId, PasteMeta, PasteStatus, REPORT_DETAILS_MAX_CHARS, Report,
    ReportReason, ReportTarget, Reporter, ReviewTokenInput, UserId, Visibility,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::crypto::b64url;
use crate::e2e::{self, E2eObject, ReviewTarget};
use crate::error::{ApiError, FieldErrors};
use crate::json::{Obj, Problems};
use crate::pow::Scope;
use crate::principal::{Ctx, Principal, Surface};
use crate::ratelimit::Class;
use crate::service::pastes::{readable, readable_cached};
use crate::service::pow::{self as pow_service, Solution};
use crate::service::{
    QueryParams, changed, ensure_not_banned, limit_actor, next_cursor, page_request, traced,
};
use crate::state::AppState;
use crate::validate;

pub const COMMENT_PAGE: u32 = 50;

fn comment_body(meta: &PasteMeta, raw: &str) -> Result<CommentBody, ApiError> {
    if e2e::comments_sealed(meta) {
        return sealed_comment(meta, raw);
    }
    e2e::check_comment(meta, raw).map_err(e2e::into_api)?;
    let text = validate::text(raw, 1, COMMENT_MAX_CHARS, true)
        .map_err(|code| ApiError::field("body", code))?;
    Ok(CommentBody {
        body: text,
        envelope: None,
    })
}

pub async fn comment_page(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    mut query: QueryParams,
) -> Result<(Page<CommentView>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    readable_cached(st, ctx, id).await?;
    let purpose = format!("comments:{id}");
    let page = page_request(st, &mut query, &purpose, COMMENT_PAGE)?;
    query.finish()?;
    let keys = match ctx.user_id() {
        Some(_) => Some(traced(st).social_keys().await?),
        None => None,
    };
    let result = traced(st)
        .comment_thread(keys.as_ref(), id, ctx.is_staff(), ctx.user_id(), &page)
        .await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

struct CommentBody {
    body: String,
    envelope: Option<CommentEnvelope>,
}

fn sealed_comment(meta: &PasteMeta, raw: &str) -> Result<CommentBody, ApiError> {
    e2e::check_comment(meta, raw).map_err(e2e::into_api)?;
    let revision_id = meta
        .revision_e2e
        .as_ref()
        .and_then(e2e::stored)
        .map(|stored| b64url(&stored.id))
        .ok_or_else(|| ApiError::field("body", e2e::INVALID_ENVELOPE))?;
    Ok(CommentBody {
        body: String::new(),
        envelope: Some(CommentEnvelope {
            armored: raw.to_owned(),
            revision_id,
        }),
    })
}

pub async fn post_comment(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    body: &[u8],
) -> Result<CommentView, ApiError> {
    let author = ctx.owner().ok_or_else(ApiError::forbidden)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::CommentCreate).await?;
    let mut obj = Obj::parse(body)?;
    let raw = obj.string("body");
    let parent = obj.nullable_string_member("parent_id", false);
    let mut problems = obj.finish();
    let parent = match parent {
        Some(Some(raw)) => {
            let parent = validate::lowercase_uuid(&raw);
            if parent.is_none() {
                problems.add("parent_id", "invalid");
            }
            parent
        }
        _ => None,
    };
    problems.check()?;
    let raw = raw.ok_or_else(|| ApiError::field("body", "required"))?;
    let meta = readable(st, ctx, id).await?;
    let comment = comment_body(&meta, &raw)?;
    let keys = traced(st).social_keys().await?;
    let posted = traced(st)
        .post_comment(
            &keys,
            &NewComment {
                paste_id: id.clone(),
                author: author.clone(),
                body: comment.body,
                ip_hash: ctx.ip,
                envelope: comment.envelope,
            },
            parent,
        )
        .await?;
    changed(st, id).await;
    Ok(CommentView {
        threaded: posted.threaded,
        mentions: posted.mentions,
        reactions: ReactionState::default(),
        blocked: false,
    })
}

pub async fn delete_own_comment(st: &AppState, ctx: &Ctx, id: Uuid) -> Result<(), ApiError> {
    let author = ctx.user_id().ok_or_else(ApiError::forbidden)?;
    let comment = traced(st).get_comment(id).await?;
    if comment.author_id != author {
        return Err(ApiError::forbidden());
    }
    traced(st).delete_own_comment(id, author).await?;
    changed(st, &comment.paste_id).await;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Paste(PasteId, Option<Uuid>),
    Photo(PasteId, [u8; 16]),
    Collection(CollectionId),
    User(UserId),
    Crew(Uuid),
}

struct ReportInput {
    target: Target,
    reason: ReportReason,
    details: String,
    pow: Option<Solution>,
    review_token: Option<String>,
}

struct Named {
    kind: Option<String>,
    paste: Option<String>,
    comment: Option<String>,
    collection: Option<String>,
    user: Option<String>,
    crew: Option<String>,
    att: Option<String>,
}

fn parse_target(named: Named, problems: &mut Problems) -> Option<Target> {
    let Named {
        kind,
        paste,
        comment,
        collection,
        user,
        crew,
        att,
    } = named;
    let paste = paste.map(|raw| PasteId::parse(&raw).ok());
    let comment = comment.map(|raw| validate::lowercase_uuid(&raw));
    let collection = collection.map(|raw| CollectionId::parse(&raw).ok());
    let user = user.map(|raw| validate::lowercase_uuid(&raw));
    let crew = crew.map(|raw| validate::lowercase_uuid(&raw));
    let att = att.map(|raw| doxland_store::media::parse_att_id(&raw));
    let target = match (kind.as_deref(), paste, comment, collection, user, crew, att) {
        (None | Some("paste"), Some(Some(paste)), None, None, None, None, None) => {
            Some(Target::Paste(paste, None))
        }
        (
            None | Some("comment"),
            Some(Some(paste)),
            Some(Some(comment)),
            None,
            None,
            None,
            None,
        ) => Some(Target::Paste(paste, Some(comment))),
        (None | Some("photo"), Some(Some(paste)), None, None, None, None, Some(Some(att))) => {
            Some(Target::Photo(paste, att))
        }
        (None | Some("collection"), None, None, Some(Some(collection)), None, None, None) => {
            Some(Target::Collection(collection))
        }
        (Some("user"), None, None, None, Some(Some(user)), None, None) => {
            Some(Target::User(UserId(user)))
        }
        (Some("crew"), None, None, None, None, Some(Some(crew)), None) => Some(Target::Crew(crew)),
        _ => None,
    };
    if target.is_none() {
        problems.add("target", "invalid");
    }
    target
}

fn parse_report(mut obj: Obj, surface: Surface) -> Result<ReportInput, ApiError> {
    let internal = surface == Surface::Internal;
    let internal_only = |obj: &mut Obj, key: &'static str| {
        if internal {
            obj.nullable_string_member(key, false)
        } else {
            Some(None)
        }
    };
    let kind = internal_only(&mut obj, "target");
    let paste_id = obj.nullable_string_member("paste_id", true);
    let comment_id = obj.nullable_string_member("comment_id", true);
    let collection_id = obj.nullable_string_member("collection_id", internal);
    let user_id = internal_only(&mut obj, "user_id");
    let crew_id = internal_only(&mut obj, "crew_id");
    let att_id = internal_only(&mut obj, "att_id");
    let reason = obj.string("reason");
    let details = obj.string("details");
    let pow = obj.nullable_object("pow");
    let review_token = obj.nullable_string_member("review_token", internal);
    let mut problems = obj.finish();
    let target = match (
        kind,
        paste_id,
        comment_id,
        collection_id,
        user_id,
        crew_id,
        att_id,
    ) {
        (
            Some(kind),
            Some(paste),
            Some(comment),
            Some(collection),
            Some(user),
            Some(crew),
            Some(att),
        ) => parse_target(
            Named {
                kind,
                paste,
                comment,
                collection,
                user,
                crew,
                att,
            },
            &mut problems,
        ),
        _ => None,
    };
    let reason = problems.parse(reason, "reason", "invalid", |s| ReportReason::parse(s).ok());
    let details = problems.clean(details, "details", |raw| {
        validate::text(raw, 0, REPORT_DETAILS_MAX_CHARS, true)
    });
    if let (Some(Some(_)), Some(Target::Collection(_) | Target::User(_) | Target::Crew(_))) =
        (&review_token, &target)
    {
        problems.add("review_token", e2e::INVALID);
    }
    let pow = pow_service::field(pow, &mut problems);
    problems.check()?;
    match (target, reason, details, pow, review_token) {
        (Some(target), Some(reason), Some(details), Some(pow), Some(review_token)) => {
            Ok(ReportInput {
                target,
                reason,
                details,
                pow,
                review_token,
            })
        }
        _ => Err(ApiError::validation(FieldErrors::new())),
    }
}

async fn paste_target(
    st: &AppState,
    ctx: &Ctx,
    paste_id: &PasteId,
    comment_id: Option<Uuid>,
) -> Result<(PasteMeta, ReportTarget, Option<Comment>), ApiError> {
    let meta = readable(st, ctx, paste_id).await?;
    if meta.status != PasteStatus::Active || ctx.is_owner(&meta) {
        return Err(ApiError::forbidden());
    }
    match comment_id {
        Some(comment_id) => {
            let comment = traced(st).get_comment(comment_id).await?;
            if comment.paste_id != *paste_id
                || (comment.status == CommentStatus::Hidden && !ctx.is_staff())
            {
                return Err(ApiError::not_found());
            }
            Ok((meta, ReportTarget::Comment(comment_id), Some(comment)))
        }
        None => Ok((meta, ReportTarget::Paste(paste_id.clone()), None)),
    }
}

async fn collection_target(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
) -> Result<ReportTarget, ApiError> {
    let collection = traced(st).get_collection(id).await?;
    let owner = ctx.user_id() == Some(collection.owner_id);
    let staff = ctx.is_staff();
    let hidden = collection.status == CollectionStatus::Hidden;
    if !owner && !staff && (collection.visibility == Visibility::Private || hidden) {
        return Err(ApiError::not_found());
    }
    if owner || (hidden && !staff) {
        return Err(ApiError::forbidden());
    }
    Ok(ReportTarget::Collection(id.clone()))
}

async fn crew_report(
    st: &AppState,
    ctx: &Ctx,
    crew: Uuid,
    reporter: Reporter,
    reason: ReportReason,
    details: &str,
) -> Result<Uuid, ApiError> {
    let found = traced(st)
        .crews()
        .by_id(crew)
        .await?
        .ok_or_else(ApiError::not_found)?;
    if found.state == doxland_store::crews::CrewState::Hidden && !ctx.is_staff() {
        return Err(ApiError::not_found());
    }
    let reason = doxland_store::crews::CrewReason::parse(reason.as_str())
        .map_err(|_| ApiError::field("reason", "invalid"))?;
    Ok(traced(st)
        .crews()
        .report(crew, reporter, reason, details)
        .await?)
}

async fn seal_photo_token(
    st: &AppState,
    raw: &str,
    meta: &PasteMeta,
    att: &[u8; 16],
) -> Result<ReviewTokenInput, ApiError> {
    let invalid = || ApiError::field("review_token", e2e::INVALID);
    if !meta.encrypted
        || raw.len() != doxland_e2e::armored_len(doxland_e2e::photo::REVIEW_PHOTO_LEN)
    {
        return Err(invalid());
    }
    let token = doxland_e2e::ReviewToken::parse(raw).map_err(|_| invalid())?;
    if token.kind() != doxland_e2e::photo::KIND_PHOTO_REVIEW {
        return Err(invalid());
    }
    let display = match traced(st)
        .media()
        .serve_protected(&meta.id, att, doxland_media::Variant::Display)
        .await
    {
        Ok(served) => served,
        Err(doxland_store::StoreError::NotFound) => return Err(invalid()),
        Err(error) => return Err(error.into()),
    };
    let stored = doxland_e2e::photo::photo_envelope_id(&display.bytes);
    if !bool::from(subtle::ConstantTimeEq::ct_eq(
        &stored[..],
        &token.target()[..],
    )) {
        return Err(invalid());
    }
    let bytes = crate::crypto::b64url_decode(&token.encode()).ok_or_else(ApiError::internal)?;
    Ok(ReviewTokenInput {
        report_id: Uuid::now_v7(),
        token: Zeroizing::new(bytes),
    })
}

async fn revision_objects(st: &AppState, meta: &PasteMeta) -> Result<Vec<E2eObject>, ApiError> {
    let mut objects: Vec<E2eObject> = meta.revision_e2e.iter().cloned().collect();
    if meta.revision > 1 {
        let (_, revisions) = traced(st).list_revisions(&meta.id).await?;
        objects.extend(
            revisions
                .into_iter()
                .filter(|revision| !revision.current && revision.removed.is_none())
                .filter_map(|revision| revision.e2e),
        );
    }
    Ok(objects)
}

async fn seal_token(
    st: &AppState,
    raw: &str,
    meta: &PasteMeta,
    comment: Option<&Comment>,
) -> Result<ReviewTokenInput, ApiError> {
    if !meta.encrypted {
        return Err(ApiError::field("review_token", e2e::INVALID));
    }
    let token = if let Some(comment) = comment {
        e2e::check_review_token(raw, ReviewTarget::Comment(comment.envelope.as_deref()))
    } else {
        let objects = revision_objects(st, meta).await?;
        let refs: Vec<&E2eObject> = objects.iter().collect();
        e2e::check_review_token(raw, ReviewTarget::Paste(&refs))
    }
    .map_err(e2e::into_api)?;
    let bytes = crate::crypto::b64url_decode(&token.encode()).ok_or_else(ApiError::internal)?;
    Ok(ReviewTokenInput {
        report_id: Uuid::now_v7(),
        token: Zeroizing::new(bytes),
    })
}

pub async fn create_report(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Report, ApiError> {
    let parsed = Obj::parse(body);
    let has_pow = parsed.as_ref().is_ok_and(|obj| obj.present("pow"));
    let class = if ctx.is_anonymous() && !has_pow {
        Class::ReportCreateNopow
    } else {
        Class::ReportCreate
    };
    limit_actor(st, ctx, class).await?;
    let input = parse_report(parsed?, ctx.surface)?;
    if ctx.is_anonymous()
        && let Some(solution) = &input.pow
    {
        pow_service::consume(st, ctx, Scope::Report, solution).await?;
    }
    let reporter = match (&ctx.principal, ctx.ip) {
        (Principal::User(user), _) => Reporter::User(user.id),
        (Principal::Key(key), _) => Reporter::User(key.owner.id),
        (Principal::Anon, Some(ip)) => Reporter::Anonymous(ip),
        _ => return Err(ApiError::forbidden()),
    };
    let (target, review_token) = match &input.target {
        Target::Paste(paste_id, comment_id) => {
            let (meta, target, comment) = paste_target(st, ctx, paste_id, *comment_id).await?;
            let sealed = match input.review_token.as_deref() {
                Some(raw) => Some(seal_token(st, raw, &meta, comment.as_ref()).await?),
                None => None,
            };
            (target, sealed)
        }
        Target::Photo(paste_id, att) => {
            let (meta, _, _) = paste_target(st, ctx, paste_id, None).await?;
            let sealed = match input.review_token.as_deref() {
                Some(raw) => Some(seal_photo_token(st, raw, &meta, att).await?),
                None => None,
            };
            (ReportTarget::Photo(paste_id.clone(), *att), sealed)
        }
        Target::Collection(id) => (collection_target(st, ctx, id).await?, None),
        Target::User(user) => {
            if ctx.user_id() == Some(*user) {
                return Err(ApiError::forbidden());
            }
            (ReportTarget::User(*user), None)
        }
        Target::Crew(crew) => {
            let id = crew_report(st, ctx, *crew, reporter, input.reason, &input.details).await?;
            return Ok(traced(st).get_report(id).await?);
        }
    };
    Ok(traced(st)
        .create_report(&NewReport {
            target,
            reason: input.reason,
            details: input.details,
            reporter,
            review_token,
        })
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(extra: &str) -> Result<ReportInput, ApiError> {
        let body =
            format!(r#"{{"reason":"spam","details":"","pow":null,"review_token":null{extra}}}"#);
        parse_report(Obj::parse(body.as_bytes()).unwrap(), Surface::Internal)
    }

    #[test]
    fn exactly_one_report_target_is_named() {
        let paste =
            report(r#","paste_id":"Ab3dE5gH9jK1","comment_id":null,"collection_id":null"#).unwrap();
        assert!(matches!(paste.target, Target::Paste(_, None)));
        let collection =
            report(r#","paste_id":null,"comment_id":null,"collection_id":"Zx8cV7bN6mQ2""#).unwrap();
        assert!(matches!(collection.target, Target::Collection(_)));
        for bad in [
            r#","paste_id":"Ab3dE5gH9jK1","comment_id":null,"collection_id":"Zx8cV7bN6mQ2""#,
            r#","paste_id":null,"comment_id":null,"collection_id":null"#,
            r#","paste_id":null,"comment_id":"0192f000-0000-7000-8000-000000000000","collection_id":"Zx8cV7bN6mQ2""#,
            r#","paste_id":"bad","comment_id":null,"collection_id":null"#,
        ] {
            let error = report(bad).err().unwrap();
            assert!(format!("{error:?}").contains("target"), "{bad}");
        }
        let missing = r#"{"reason":"spam","details":"","pow":null,"paste_id":"Ab3dE5gH9jK1","comment_id":null}"#;
        assert!(parse_report(Obj::parse(missing.as_bytes()).unwrap(), Surface::Internal).is_err());
    }

    #[test]
    fn collection_reports_cannot_attach_a_review_token() {
        let body = r#"{"reason":"spam","details":"","pow":null,"review_token":"x","paste_id":null,"comment_id":null,"collection_id":"Zx8cV7bN6mQ2"}"#;
        let error = parse_report(Obj::parse(body.as_bytes()).unwrap(), Surface::Internal)
            .err()
            .unwrap();
        assert!(format!("{error:?}").contains("review_token"));
    }
}
