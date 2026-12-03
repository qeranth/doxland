use doxland_store::{PasteId, PasteMeta};

use crate::error::ApiError;
use crate::intel::{self, Source};
use crate::model::ViewContent;
use crate::principal::{Ctx, embeddable};
use crate::ratelimit::Class;
use crate::service::pastes::{self, Rendering, Showing};
use crate::service::{limit_actor, now};
use crate::state::AppState;

#[derive(Debug)]
pub struct Embedded {
    pub meta: PasteMeta,
    pub content: ViewContent,
    pub truncated: bool,
}

pub async fn embed(st: &AppState, ctx: &Ctx, id: &PasteId) -> Result<Embedded, ApiError> {
    limit_actor(st, ctx, Class::PasteRead).await?;
    let meta = pastes::readable_cached(st, ctx, id).await?;
    if meta.purpose.is_some() {
        return Err(ApiError::not_found());
    }
    if !embeddable(&meta, now()) {
        return Err(ApiError::conflict("not_embeddable"));
    }
    let raw = pastes::fetch_content(st, ctx, id).await?;
    if !embeddable(&raw.meta, now()) {
        return Err(ApiError::conflict("not_embeddable"));
    }
    let (content, truncated) = pastes::render_parts(
        st,
        &Showing::of(&raw.meta),
        raw.content,
        Rendering {
            source: Source::Embed,
            view: None,
            bounds: intel::EMBED,
        },
    )
    .await;
    Ok(Embedded {
        meta: raw.meta,
        content,
        truncated,
    })
}
