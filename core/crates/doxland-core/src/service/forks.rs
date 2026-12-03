use doxland_store::{Page, PasteId, PasteMeta};

use crate::error::ApiError;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::service::{QueryParams, limit_actor, member_access, next_cursor, page_request, traced};
use crate::state::AppState;

pub fn audience(ctx: &Ctx) -> &'static str {
    if ctx.is_staff() {
        "staff"
    } else if ctx.user_id().is_some() {
        "self"
    } else {
        "public"
    }
}

pub async fn list(
    st: &AppState,
    ctx: &Ctx,
    id: &PasteId,
    mut query: QueryParams,
) -> Result<(Page<PasteMeta>, Option<String>), ApiError> {
    limit_actor(st, ctx, Class::List).await?;
    let source = traced(st).get_paste(id).await?;
    member_access(st, ctx, &source).await?;
    let purpose = format!("forks:{id}:{}", audience(ctx));
    let page = page_request(st, &mut query, &purpose, 50)?;
    query.finish()?;
    let result = traced(st)
        .list_forks(id, ctx.user_id(), ctx.is_staff(), &page)
        .await?;
    let next = next_cursor(st, &purpose, result.next.as_ref())?;
    Ok((result, next))
}
