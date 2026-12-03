use std::sync::Arc;
use std::time::Duration;

use doxland_store::snippet::{self, Segment};
use doxland_store::{
    Kind, SEARCH_LIMIT_MAX, SearchKeyset, SearchPage, SearchPageRequest, decode_search_cursor,
    encode_search_cursor,
};

use crate::error::ApiError;
use crate::principal::Ctx;
use crate::ratelimit::Class;
use crate::scope;
use crate::service::pastes::{cached_content, kind_param};
use crate::service::{QueryParams, limit_actor, now, traced};
use crate::state::AppState;
use crate::validate;

pub const DEFAULT_LIMIT: u32 = 20;
const SNIPPET_RESERVE: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub struct Results {
    pub query: String,
    pub page: SearchPage,
    pub snippets: Vec<Option<Vec<Segment>>>,
    pub next: Option<String>,
}

pub fn purpose(normalised: &str, kind: Option<Kind>) -> String {
    match kind {
        None => format!("search2:{normalised}"),
        Some(kind) => format!("search2:kind:{kind}\u{1f}{normalised}"),
    }
}

fn search_limit(query: &mut QueryParams) -> Result<u32, ApiError> {
    match query.take("limit") {
        None => Ok(DEFAULT_LIMIT),
        Some(value) => {
            let canonical = !value.is_empty()
                && value.len() <= 2
                && value.bytes().all(|b| b.is_ascii_digit())
                && !value.starts_with('0');
            canonical
                .then(|| value.parse::<u32>().ok())
                .flatten()
                .filter(|limit| (1..=SEARCH_LIMIT_MAX).contains(limit))
                .ok_or_else(ApiError::bad_request)
        }
    }
}

fn cursor(
    st: &AppState,
    purpose: &str,
    value: Option<String>,
) -> Result<Option<SearchKeyset>, ApiError> {
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) => decode_search_cursor(&st.cursor_key, purpose, &value)
            .map(Some)
            .map_err(|_| ApiError::invalid_cursor()),
    }
}

pub fn snippet_source(content: &Arc<str>) -> Arc<str> {
    if content.len() <= snippet::SOURCE_MAX_BYTES {
        return Arc::clone(content);
    }
    let mut end = snippet::SOURCE_MAX_BYTES + 1;
    while !content.is_char_boundary(end) {
        end += 1;
    }
    Arc::from(&content[..end])
}

async fn snippets(st: &AppState, page: &SearchPage) -> Vec<Option<Vec<Segment>>> {
    let mut contents: Vec<Option<Arc<str>>> = Vec::with_capacity(page.items.len());
    for hit in &page.items {
        let enough_time = scope::remaining().is_none_or(|left| left > SNIPPET_RESERVE);
        let loaded = match hit
            .meta
            .blob_hash
            .filter(|_| enough_time && !hit.meta.encrypted)
        {
            Some(hash) => match cached_content(st, &hit.meta.id, &hash).await {
                Ok(entry) => Some(snippet_source(&entry.content)),
                Err(error) => {
                    tracing::debug!(
                        kind = "snippet_content",
                        code = error.code(),
                        "snippet skipped"
                    );
                    None
                }
            },
            None => None,
        };
        if loaded.is_none() {
            metrics::counter!("doxland_core_search_snippets_skipped_total").increment(1);
        }
        contents.push(loaded);
    }
    let terms = page.terms.clone();
    let mode = page.mode;
    tokio::task::spawn_blocking(move || {
        contents
            .iter()
            .map(|content| {
                content
                    .as_deref()
                    .and_then(|text| snippet::build(text, &terms, mode))
            })
            .collect()
    })
    .await
    .unwrap_or_else(|_| vec![None; page.items.len()])
}

pub async fn search(st: &AppState, ctx: &Ctx, mut query: QueryParams) -> Result<Results, ApiError> {
    limit_actor(st, ctx, Class::Search).await?;
    let raw = query
        .take("q")
        .ok_or_else(|| ApiError::field("q", "required"))?;
    let normalised = validate::search_query(&raw).map_err(|code| ApiError::field("q", code))?;
    let kind = kind_param(query.take("kind").as_deref())?;
    let purpose = purpose(&normalised, kind);
    let limit = search_limit(&mut query)?;
    let after = cursor(st, &purpose, query.take("after"))?;
    query.finish()?;
    let as_of = now()
        .replace_nanosecond(0)
        .map_err(|_| ApiError::internal())?;
    let page = traced(st)
        .search_v2(
            &normalised,
            &SearchPageRequest {
                after,
                limit,
                as_of,
            },
            kind,
        )
        .await?;
    let next = page
        .next
        .as_ref()
        .map(|keyset| {
            encode_search_cursor(&st.cursor_key, &purpose, keyset).map_err(|_| ApiError::internal())
        })
        .transpose()?;
    metrics::counter!("doxland_core_search_total", "mode" => page.mode.as_str()).increment(1);
    let snippets = snippets(st, &page).await;
    Ok(Results {
        query: normalised,
        page,
        snippets,
        next,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn params(pairs: &[(&str, &str)]) -> QueryParams {
        QueryParams::new(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        )
    }

    #[test]
    fn limits_are_canonical_and_capped_at_fifty() {
        assert_eq!(search_limit(&mut params(&[])).unwrap(), DEFAULT_LIMIT);
        assert_eq!(search_limit(&mut params(&[("limit", "1")])).unwrap(), 1);
        assert_eq!(search_limit(&mut params(&[("limit", "50")])).unwrap(), 50);
        for bad in ["0", "51", "100", "05", "", "x", "-1"] {
            assert!(
                search_limit(&mut params(&[("limit", bad)])).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn snippet_sources_keep_only_what_a_snippet_can_use() {
        use doxland_store::SearchMode;
        let small: Arc<str> = Arc::from("short paste with a needle");
        assert!(Arc::ptr_eq(&snippet_source(&small), &small));
        let terms = vec!["needle".to_owned()];
        for filler in ["a", "é", "中", "😀"] {
            let mut text = filler.repeat(snippet::SOURCE_MAX_BYTES / filler.len() - 40);
            text.push_str(" the needle sits here ");
            text.push_str(&filler.repeat(400_000));
            let content: Arc<str> = Arc::from(text);
            let source = snippet_source(&content);
            assert!(source.len() > snippet::SOURCE_MAX_BYTES);
            assert!(source.len() <= snippet::SOURCE_MAX_BYTES + 4);
            assert!(content.starts_with(&*source));
            for mode in [SearchMode::Fts, SearchMode::Fuzzy] {
                assert_eq!(
                    snippet::build(&source, &terms, mode),
                    snippet::build(&content, &terms, mode),
                    "{filler} {mode:?}"
                );
            }
        }
    }

    #[test]
    fn cursors_are_bound_to_the_normalised_query() {
        assert_eq!(purpose("hello world", None), "search2:hello world");
        assert_ne!(purpose("a", None), purpose("b", None));
        assert_eq!(
            purpose("hello world", Some(Kind::Log)),
            "search2:kind:log\u{1f}hello world"
        );
        assert!(
            !validate::search_query("kind:log\u{1f}x")
                .unwrap()
                .contains('\u{1f}')
        );
        assert_ne!(purpose("kind:log:x", None), purpose("x", Some(Kind::Log)));
        assert_ne!(
            purpose("a", Some(Kind::Text)),
            purpose("a", Some(Kind::Code))
        );
        assert_ne!(purpose("a", Some(Kind::Text)), purpose("a", None));
    }
}
