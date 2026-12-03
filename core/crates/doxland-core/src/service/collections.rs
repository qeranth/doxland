use doxland_store::{
    COLLECTION_DESCRIPTION_MAX_CHARS, COLLECTION_NOTE_MAX_CHARS, COLLECTION_PAGES_MAX, Collection,
    CollectionEntry, CollectionId, CollectionModAction, CollectionPage, CollectionStatus,
    CollectionUpdate, ItemView, ModNote, NewCollection, NoteTarget, Page, PageRequest, PasteId,
    PasteMeta, PasteStatus, Report, StoreError, TITLE_MAX_CHARS, UserId, Visibility,
};

use crate::error::{ApiError, FieldErrors};
use crate::json::Obj;
use crate::principal::{Ctx, Principal};
use crate::ratelimit::Class;
use crate::service::{
    QueryParams, ensure_not_banned, is_expired, limit_actor, member_access, next_cursor, now,
    page_request, read_access, traced,
};
use crate::state::AppState;
use crate::validate;

const CREATE_ATTEMPTS: usize = 4;

#[derive(Debug)]
pub struct Shown {
    pub page: CollectionPage,
    pub owner: bool,
    pub staff: bool,
}

#[derive(Debug)]
pub struct StaffDetail {
    pub page: CollectionPage,
    pub reports: Vec<Report>,
    pub notes: Vec<ModNote>,
}

fn op(name: &'static str) {
    metrics::counter!("doxland_core_collections_total", "op" => name).increment(1);
}

fn writer(ctx: &Ctx) -> Result<(UserId, doxland_store::Username), ApiError> {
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

fn parse_fields(body: &[u8]) -> Result<CollectionUpdate, ApiError> {
    let mut obj = Obj::parse(body)?;
    let title = obj.string("title");
    let description = obj.string("description");
    let visibility = obj.string("visibility");
    let mut problems = obj.finish();
    let title = problems.clean(title, "title", |raw| {
        let cleaned = validate::title(raw)?;
        if cleaned.is_empty() {
            Err("required")
        } else if cleaned.chars().count() > TITLE_MAX_CHARS {
            Err("too_long")
        } else {
            Ok(cleaned)
        }
    });
    let description = problems.clean(description, "description", |raw| {
        validate::text(
            &raw.replace("\r\n", "\n"),
            0,
            COLLECTION_DESCRIPTION_MAX_CHARS,
            true,
        )
    });
    let visibility = problems.parse(visibility, "visibility", "unknown_visibility", |s| {
        Visibility::parse(s).ok()
    });
    problems.check()?;
    match (title, description, visibility) {
        (Some(title), Some(description), Some(visibility)) => Ok(CollectionUpdate {
            title,
            description,
            visibility,
        }),
        _ => Err(ApiError::validation(FieldErrors::new())),
    }
}

pub async fn create(st: &AppState, ctx: &Ctx, body: &[u8]) -> Result<Collection, ApiError> {
    let (owner_id, owner_name) = writer(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let fields = parse_fields(body)?;
    let store = traced(st);
    for _ in 0..CREATE_ATTEMPTS {
        let new = NewCollection {
            id: CollectionId::generate(),
            owner_id,
            owner_name: owner_name.clone(),
            title: fields.title.clone(),
            description: fields.description.clone(),
            visibility: fields.visibility,
        };
        match store.create_collection(&new).await {
            Err(StoreError::Conflict("id")) => {}
            other => {
                let created = other?;
                op("create");
                return Ok(created);
            }
        }
    }
    tracing::error!(
        kind = "id_exhausted",
        "collection id collisions exhausted the retries"
    );
    Err(ApiError::internal())
}

fn visible(collection: &Collection, ctx: &Ctx) -> bool {
    let owner = ctx.user_id() == Some(collection.owner_id);
    let staff = ctx.is_staff();
    owner
        || staff
        || (collection.visibility != Visibility::Private
            && collection.status == CollectionStatus::Active)
}

pub fn page_number(query: &mut QueryParams) -> Result<u32, ApiError> {
    match query.take("page") {
        None => Ok(1),
        Some(value) => {
            let canonical = !value.is_empty()
                && value.len() <= 2
                && value.bytes().all(|b| b.is_ascii_digit())
                && !value.starts_with('0');
            canonical
                .then(|| value.parse::<u32>().ok())
                .flatten()
                .filter(|n| (1..=COLLECTION_PAGES_MAX).contains(n))
                .ok_or_else(ApiError::bad_request)
        }
    }
}

pub async fn show(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    mut query: QueryParams,
) -> Result<Shown, ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let number = page_number(&mut query)?;
    query.finish()?;
    let collection = traced(st).get_collection(id).await?;
    if !visible(&collection, ctx) {
        return Err(ApiError::not_found());
    }
    let owner = ctx.user_id() == Some(collection.owner_id);
    let staff = ctx.is_staff();
    let view = if owner || staff {
        ItemView::Manage
    } else {
        ItemView::Public
    };
    let mut page = traced(st).collection_page(id, view, number).await?;
    if view == ItemView::Public {
        let shown = page.collection.clone();
        page.entries
            .retain(|entry| shown_publicly(&shown, &entry.paste));
    }
    Ok(Shown { page, owner, staff })
}

pub fn shown_publicly(collection: &Collection, paste: &PasteMeta) -> bool {
    let at = now();
    let live = paste.status == PasteStatus::Active
        && !is_expired(paste, at)
        && paste.consumed_at.is_none()
        && !paste.ephemeral();
    let own_unlisted = collection.visibility == Visibility::Unlisted
        && paste.visibility == Visibility::Unlisted
        && paste.owner_id == Some(collection.owner_id);
    live && (paste.listable() || own_unlisted)
}

pub fn available(entry: &CollectionEntry, ctx: &Ctx, managed: bool) -> bool {
    if !managed {
        return true;
    }
    let paste = &entry.paste;
    if paste.status == PasteStatus::Deleted {
        return false;
    }
    if ctx.is_staff() {
        return true;
    }
    if ctx.is_owner(paste) {
        return read_access(paste, ctx, now()).is_ok();
    }
    paste.listable() && !is_expired(paste, now())
}

async fn owned(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
) -> Result<(Collection, UserId), ApiError> {
    let (user, _) = writer(ctx)?;
    let collection = traced(st).get_collection(id).await?;
    if collection.owner_id == user {
        return Ok((collection, user));
    }
    if visible(&collection, ctx) {
        Err(ApiError::forbidden())
    } else {
        Err(ApiError::not_found())
    }
}

pub async fn update(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    body: &[u8],
) -> Result<Collection, ApiError> {
    writer(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let fields = parse_fields(body)?;
    let (_, owner) = owned(st, ctx, id).await?;
    let updated = traced(st).update_collection(id, owner, &fields).await?;
    op("update");
    Ok(updated)
}

pub async fn delete(st: &AppState, ctx: &Ctx, id: &CollectionId) -> Result<(), ApiError> {
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let (_, owner) = owned(st, ctx, id).await?;
    traced(st).delete_collection(id, owner).await?;
    op("delete");
    Ok(())
}

fn collectable(paste: &PasteMeta, ctx: &Ctx) -> bool {
    let live = paste.status == PasteStatus::Active && !is_expired(paste, now());
    live && !paste.ephemeral() && (ctx.is_owner(paste) || paste.listable())
}

pub async fn add_item(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    body: &[u8],
) -> Result<CollectionEntry, ApiError> {
    writer(ctx)?;
    ensure_not_banned(st, ctx).await?;
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let mut obj = Obj::parse(body)?;
    let paste_id = obj.string("paste_id");
    let note = obj.string("note");
    let mut problems = obj.finish();
    let paste_id = problems.parse(paste_id, "paste_id", "invalid", |s| PasteId::parse(s).ok());
    let note = problems.clean(note, "note", |raw| {
        validate::text(raw, 0, COLLECTION_NOTE_MAX_CHARS, false)
    });
    problems.check()?;
    let (Some(paste_id), Some(note)) = (paste_id, note) else {
        return Err(ApiError::validation(FieldErrors::new()));
    };
    let (_, owner) = owned(st, ctx, id).await?;
    let paste = traced(st).get_paste(&paste_id).await?;
    member_access(st, ctx, &paste).await?;
    if ctx.is_staff() && !ctx.is_owner(&paste) && !paste.listable() {
        return Err(ApiError::not_found());
    }
    if !collectable(&paste, ctx) {
        return Err(ApiError::conflict("not_collectable"));
    }
    let entry = traced(st)
        .add_collection_item(id, owner, &paste_id, &note)
        .await?;
    op("add_item");
    Ok(entry)
}

pub async fn move_item(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    paste_id: &PasteId,
    body: &[u8],
) -> Result<(), ApiError> {
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let mut obj = Obj::parse(body)?;
    let position = obj.integer("position");
    let mut problems = obj.finish();
    let position = position.and_then(|value| {
        let parsed = i32::try_from(value).ok().filter(|n| *n >= 1);
        if parsed.is_none() {
            problems.add("position", "invalid");
        }
        parsed
    });
    problems.check()?;
    let position = position.ok_or_else(|| ApiError::field("position", "required"))?;
    let (collection, owner) = owned(st, ctx, id).await?;
    if position > collection.items {
        return Err(ApiError::field("position", "invalid"));
    }
    traced(st)
        .move_collection_item(id, owner, paste_id, position)
        .await
        .map_err(|error| match error {
            StoreError::Invalid(_) => ApiError::field("position", "invalid"),
            other => other.into(),
        })?;
    op("move_item");
    Ok(())
}

pub async fn remove_item(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    paste_id: &PasteId,
) -> Result<(), ApiError> {
    limit_actor(st, ctx, Class::CollectionWrite).await?;
    let (_, owner) = owned(st, ctx, id).await?;
    traced(st)
        .remove_collection_item(id, owner, paste_id)
        .await?;
    op("remove_item");
    Ok(())
}

pub async fn mine(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<(Collection, Option<bool>)>, Option<String>), ApiError> {
    let (user, _) = writer(ctx)?;
    limit_actor(st, ctx, Class::List).await?;
    let containing = match query.take("paste_id") {
        None => None,
        Some(raw) => Some(PasteId::parse(&raw).map_err(|_| ApiError::bad_request())?),
    };
    let purpose = format!("collections:user:{}:all", user.0);
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st)
        .user_collections(user, true, containing.as_ref(), &page)
        .await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn of_user(
    st: &AppState,
    ctx: &Ctx,
    owner: UserId,
    mut query: QueryParams,
) -> Result<(Page<(Collection, Option<bool>)>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let all = ctx.user_id() == Some(owner) || ctx.is_staff();
    let purpose = format!(
        "collections:user:{}:{}",
        owner.0,
        if all { "all" } else { "public" }
    );
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).user_collections(owner, all, None, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub fn status_param(query: &mut QueryParams) -> Result<Option<CollectionStatus>, ApiError> {
    query
        .take("status")
        .map(|raw| CollectionStatus::parse(&raw).map_err(|_| ApiError::bad_request()))
        .transpose()
}

pub async fn staff_list(
    st: &AppState,
    mut query: QueryParams,
) -> Result<(Page<Collection>, Option<String>), ApiError> {
    let status = status_param(&mut query)?;
    let purpose = format!(
        "mod_collections:{}",
        status.map_or("any", CollectionStatus::as_str)
    );
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).mod_collections(status, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub async fn staff_detail(
    st: &AppState,
    id: &CollectionId,
    mut query: QueryParams,
) -> Result<StaffDetail, ApiError> {
    let number = page_number(&mut query)?;
    query.finish()?;
    let store = traced(st);
    let page = store.collection_page(id, ItemView::Manage, number).await?;
    let notes_page = PageRequest {
        after: None,
        limit: 50,
    };
    let target = NoteTarget::Collection(id.clone());
    let (reports, notes) = tokio::join!(
        store.reports_for_collection(id),
        store.list_notes(&target, &notes_page)
    );
    Ok(StaffDetail {
        page,
        reports: reports?,
        notes: notes?.items,
    })
}

pub async fn moderate(
    st: &AppState,
    ctx: &Ctx,
    id: &CollectionId,
    action: CollectionModAction,
    body: &[u8],
) -> Result<Option<Collection>, ApiError> {
    let actor = ctx.mod_actor().ok_or_else(ApiError::forbidden)?;
    let reason = crate::service::moderation::reason_body(body)?;
    let result = traced(st)
        .moderate_collection(id, action, &actor, &reason)
        .await?;
    op(match action {
        CollectionModAction::Hide => "hide",
        CollectionModAction::Restore => "restore",
        CollectionModAction::Remove => "remove",
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_fields_are_validated() {
        let ok = parse_fields(
            br#"{"title":" notes ","description":"line one\r\nline two","visibility":"unlisted"}"#,
        )
        .unwrap();
        assert_eq!(ok.title, "notes");
        assert_eq!(ok.description, "line one\nline two");
        assert_eq!(ok.visibility, Visibility::Unlisted);
        for bad in [
            br#"{"title":"","description":"","visibility":"public"}"#.as_slice(),
            br#"{"title":"x","description":"","visibility":"secret"}"#,
            br#"{"title":"x","description":"a\u0000b","visibility":"public"}"#,
            br#"{"title":"x","visibility":"public"}"#,
            br#"{"title":"x","description":"","visibility":"public","extra":1}"#,
        ] {
            assert!(
                parse_fields(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let long = format!(
            r#"{{"title":"x","description":"{}","visibility":"public"}}"#,
            "d".repeat(1001)
        );
        assert!(parse_fields(long.as_bytes()).is_err());
    }

    #[test]
    fn page_numbers_run_from_one_to_ten() {
        assert_eq!(page_number(&mut QueryParams::default()).unwrap(), 1);
        for (value, ok) in [
            ("1", true),
            ("10", true),
            ("11", false),
            ("0", false),
            ("01", false),
            ("x", false),
        ] {
            let mut query = QueryParams::new([("page".to_owned(), value.to_owned())].into());
            assert_eq!(page_number(&mut query).is_ok(), ok, "{value}");
        }
    }
}
