pub mod catalogue;
pub mod cursor;
pub mod events;
pub mod idem;
pub mod layer;
pub mod native;
pub mod op;
pub mod session;
pub mod wrap;

use std::collections::BTreeMap;

use axum::Router;
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRef, Request};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, MethodRouter, any, on};
use http::Uri;
use tower::ServiceExt;
use tower_http::catch_panic::CatchPanicLayer;

use crate::error::ApiError;
use crate::http::budget::budget;
use crate::http::{
    Listener, RequestId, database_gate, method_not_allowed, not_found, observe, panic_response,
};
use crate::state::AppState;
use catalogue::OPS;
use op::{PREFIX, SESSION_PREFIX, Target, Verb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    Public,
    Session,
}

#[derive(Clone)]
pub struct V1 {
    pub app: AppState,
    pub mount: Mount,
    pub tree: Router,
}

impl std::fmt::Debug for V1 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("V1")
            .field("mount", &self.mount)
            .finish_non_exhaustive()
    }
}

impl FromRef<V1> for AppState {
    fn from_ref(v1: &V1) -> AppState {
        v1.app.clone()
    }
}

#[derive(Debug, Clone)]
pub struct SignedPath(pub Uri);

fn filter(verb: Verb) -> MethodFilter {
    match verb {
        Verb::Get => MethodFilter::GET,
        Verb::Head => MethodFilter::HEAD,
        Verb::Post => MethodFilter::POST,
        Verb::Put => MethodFilter::PUT,
        Verb::Patch => MethodFilter::PATCH,
        Verb::Delete => MethodFilter::DELETE,
    }
}

pub fn missing_natives() -> Vec<&'static str> {
    OPS.iter()
        .filter(|op| op.target == Target::Native && native::route(op.id).is_none())
        .map(|op| op.id)
        .collect()
}

pub fn routes(state: &AppState, mount: Mount) -> Router<AppState> {
    let v1 = V1 {
        app: state.clone(),
        mount,
        tree: wrap::tree(state),
    };
    let mut methods: BTreeMap<&'static str, MethodRouter<AppState>> = BTreeMap::new();
    for op in OPS {
        if mount == Mount::Session && !op.path.starts_with(PREFIX) {
            continue;
        }
        let method = match op.target {
            Target::Wrap(_) => {
                let bound = v1.clone();
                on(filter(op.verb), move |request: Request| {
                    wrap::dispatch(bound.clone(), request)
                })
            }
            Target::Native => match native::route(op.id) {
                Some(native::Native::Route(method)) => *method,
                Some(native::Native::Covered) => continue,
                None => {
                    tracing::error!(operation = op.id, "a native operation has no handler");
                    continue;
                }
            },
        };
        let merged = match methods.remove(op.path) {
            Some(existing) => existing.merge(method),
            None => method,
        };
        methods.insert(op.path, merged);
    }
    let mut router = Router::new();
    for (path, method) in methods {
        router = router.route(path, method);
    }
    router
        .merge(crate::e2e::public_routes(state))
        .layer(from_fn_with_state(v1, layer::serve))
}

async fn into_session(inner: Router, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Some(rest) = parts.uri.path().strip_prefix(SESSION_PREFIX) else {
        return ApiError::not_found().into_response();
    };
    let target = match parts.uri.query() {
        Some(query) => format!("{PREFIX}{rest}?{query}"),
        None => format!("{PREFIX}{rest}"),
    };
    let Ok(uri) = target.parse::<Uri>() else {
        return ApiError::not_found().into_response();
    };
    let mut fresh = Request::new(body);
    *fresh.method_mut() = parts.method;
    *fresh.uri_mut() = uri;
    *fresh.version_mut() = parts.version;
    *fresh.headers_mut() = parts.headers;
    let extensions = fresh.extensions_mut();
    extensions.insert(SignedPath(parts.uri));
    if let Some(peer) = parts.extensions.get::<ConnectInfo<SocketAddr>>() {
        extensions.insert(*peer);
    }
    if let Some(id) = parts.extensions.get::<RequestId>() {
        extensions.insert(id.clone());
    }
    match inner.oneshot(fresh).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

pub fn session(state: &AppState, listener: Listener) -> Router {
    let inner = Router::new()
        .merge(routes(state, Mount::Session))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .with_state(state.clone());
    Router::new()
        .route(
            &format!("{SESSION_PREFIX}/{{*rest}}"),
            any(move |request: Request| into_session(inner.clone(), request)),
        )
        .layer(from_fn_with_state(state.clone(), budget))
        .layer(from_fn_with_state(state.clone(), database_gate))
        .layer(from_fn_with_state(listener.clone(), observe))
        .merge(events::internal_routes(state, listener))
        .layer(CatchPanicLayer::custom(panic_response))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::api::catalogue::param_kind;

    #[test]
    fn every_native_operation_has_a_handler() {
        assert!(missing_natives().is_empty(), "{:?}", missing_natives());
    }

    #[test]
    fn operations_are_unique_and_well_named() {
        let mut ids = BTreeSet::new();
        let mut routes = BTreeSet::new();
        for op in OPS {
            assert!(ids.insert(op.id), "{}", op.id);
            assert!(routes.insert((op.verb, op.path)), "{}", op.id);
            assert!(
                op.id.bytes().next().unwrap().is_ascii_lowercase(),
                "{}",
                op.id
            );
            assert!(
                op.id.bytes().all(|b| b.is_ascii_alphanumeric()),
                "{}",
                op.id
            );
            assert!(
                op.path.starts_with("/api/v1/") || op.path.starts_with("/raw/"),
                "{}",
                op.id
            );
            assert!(op.auth != 0, "{}", op.id);
            assert!(
                !op.verb.bodiless() || op.body == op::Body::None,
                "{}",
                op.id
            );
        }
    }

    #[test]
    fn every_path_parameter_has_a_validator() {
        for op in OPS {
            for segment in op.path.split('/') {
                if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                    assert!(param_kind(name).is_some(), "{} {name}", op.id);
                }
            }
            if let Target::Wrap(wrap) = op.target {
                for segment in wrap.path.split('/') {
                    if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
                    {
                        let base = name.split_once('@').map_or(name, |(base, _)| base);
                        assert!(
                            base.is_empty() || op.path.contains(&format!("{{{base}}}")),
                            "{} {name}",
                            op.id
                        );
                    }
                }
                assert!(wrap.path.starts_with("/internal/v1/"), "{}", op.id);
            }
        }
    }

    #[test]
    fn session_paths_mirror_public_paths() {
        let op = layer::by_id("listComments").unwrap();
        assert_eq!(
            op.session_path().unwrap(),
            "/internal/v1/api/pastes/{id}/comments"
        );
        assert!(layer::by_id("rawPaste").unwrap().session_path().is_none());
    }
}
