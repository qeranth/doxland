use doxland_store::{Bookmark, Page, PasteId, UserId};

use crate::error::ApiError;
use crate::principal::{Ctx, Principal};
use crate::ratelimit::Class;
use crate::service::{
    QueryParams, limit_actor, member_access, next_cursor, now, page_request, read_access, traced,
};
use crate::state::AppState;

fn holder(ctx: &Ctx) -> Result<UserId, ApiError> {
    match &ctx.principal {
        Principal::User(user) => Ok(user.id),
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

fn op(name: &'static str) {
    metrics::counter!("doxland_core_bookmarks_total", "op" => name).increment(1);
}

pub async fn add(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<(), ApiError> {
    let user = holder(ctx)?;
    limit_actor(st, ctx, Class::Bookmark).await?;
    let meta = traced(st).get_paste(id).await?;
    member_access(st, ctx, &meta).await?;
    let added = traced(st).add_bookmark(user, id).await?;
    op(if added { "add" } else { "noop" });
    Ok(())
}

pub async fn remove(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<(), ApiError> {
    let user = holder(ctx)?;
    limit_actor(st, ctx, Class::Bookmark).await?;
    let removed = traced(st).remove_bookmark(user, id).await?;
    op(if removed { "remove" } else { "noop" });
    Ok(())
}

pub async fn list(
    st: &AppState,
    ctx: &Ctx,
    mut query: QueryParams,
) -> Result<(Page<Bookmark>, Option<String>), ApiError> {
    let user = holder(ctx)?;
    limit_actor(st, ctx, Class::List).await?;
    let purpose = format!("bookmarks:{}", user.0);
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st).bookmarks(user, &page).await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}

pub fn still_readable(bookmark: &Bookmark, ctx: &Ctx) -> bool {
    read_access(&bookmark.paste, ctx, now()).is_ok()
}
