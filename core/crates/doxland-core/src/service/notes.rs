use doxland_store::{
    CollectionId, ModNote, NOTE_BODY_MAX_CHARS, NoteTarget, Page, PasteId, StoreError, UserId,
};
use uuid::Uuid;

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::principal::Ctx;
use crate::service::moderation::{self, reason_body};
use crate::service::{QueryParams, next_cursor, page_request, traced};
use crate::state::AppState;
use crate::validate;

pub fn target(kind: &str, id: &str) -> Option<NoteTarget> {
    match kind {
        "paste" => PasteId::parse(id).ok().map(NoteTarget::Paste),
        "user" => validate::lowercase_uuid(id).map(|id| NoteTarget::User(UserId(id))),
        "collection" => CollectionId::parse(id).ok().map(NoteTarget::Collection),
        _ => None,
    }
}

pub async fn list(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<ModNote>, Option<String>), ApiError> {
    let kind = query
        .take("target_type")
        .ok_or_else(ApiError::bad_request)?;
    let id = query.take("target_id").ok_or_else(ApiError::bad_request)?;
    let note_target = target(&kind, &id).ok_or_else(ApiError::bad_request)?;
    let purpose = format!("notes:{kind}:{id}");
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).list_notes(&note_target, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

async fn target_exists(st: &AppState, note_target: &NoteTarget) -> Result<(), ApiError> {
    let found = match note_target {
        NoteTarget::Paste(id) => traced(st).get_paste(id).await.map(|_| ()),
        NoteTarget::Collection(id) => traced(st).get_collection(id).await.map(|_| ()),
        NoteTarget::User(_) => Ok(()),
    };
    match found {
        Ok(()) | Err(StoreError::Gone(_)) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub async fn add(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<ModNote, ApiError> {
    let actor = moderation::actor(ctx)?;
    let mut obj = Obj::parse(body)?;
    let kind = obj.string("target_type");
    let id = obj.string("target_id");
    let text = obj.string("body");
    let mut problems = obj.finish();
    let note_target = match (kind, id) {
        (Some(kind), Some(id)) => {
            let parsed = target(&kind, &id);
            if parsed.is_none() {
                problems.add("target", "invalid");
            }
            parsed
        }
        _ => None,
    };
    let text = problems.clean(text, "body", |raw| {
        validate::text(&raw.replace("\r\n", "\n"), 1, NOTE_BODY_MAX_CHARS, true)
    });
    problems.check()?;
    let (Some(note_target), Some(text)) = (note_target, text) else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    target_exists(st, &note_target).await?;
    Ok(traced(st).add_note(&note_target, &text, &actor).await?)
}

pub async fn delete(st: &AppState, ctx: &Ctx, id: Uuid, body: &[u8]) -> Result<(), ApiError> {
    let actor = moderation::actor(ctx)?;
    let reason = reason_body(body)?;
    traced(st).delete_note(id, &actor, &reason).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_targets_are_typed_and_strict() {
        assert!(matches!(
            target("paste", "Ab3dE5gH9jK1"),
            Some(NoteTarget::Paste(_))
        ));
        assert!(matches!(
            target("collection", "Ab3dE5gH9jK1"),
            Some(NoteTarget::Collection(_))
        ));
        assert!(matches!(
            target("user", "0192f000-0000-7000-8000-000000000000"),
            Some(NoteTarget::User(_))
        ));
        assert!(target("user", "0192F000-0000-7000-8000-000000000000").is_none());
        assert!(target("paste", "short").is_none());
        assert!(target("comment", "Ab3dE5gH9jK1").is_none());
    }
}
