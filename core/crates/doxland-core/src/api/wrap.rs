use std::convert::Infallible;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use doxland_store::Role;
use doxland_store::social::DirectoryState;
use http::{HeaderValue, StatusCode, header};
use http_body_util::{BodyExt, Limited};
use serde_json::{Map, Value};
use tower::ServiceExt;

use super::V1;
use super::layer::{ANSWER_MAX, OpRef, Params};
use super::op::{ANON, Answer, Op, Shape, Target};
use crate::error::{ApiError, FieldErrors, bodiless};
use crate::http::RequestId;
use crate::http::conditional::api_tag;
use crate::principal::{Ctx, Principal, Surface, UserPrincipal};
use crate::service::{Call, QueryParams, traced};
use crate::state::AppState;

pub fn tree(state: &AppState) -> Router {
    crate::http::internal::handlers(state).with_state(state.clone())
}

fn inner_ctx(op: &Op, mut ctx: Ctx) -> Ctx {
    ctx.surface = Surface::Internal;
    if let Principal::Key(key) = &ctx.principal {
        ctx.principal = if op.allows(ANON) {
            Principal::Anon
        } else {
            Principal::User(UserPrincipal {
                id: key.owner.id,
                name: key.owner.name.clone(),
                role: Role::User,
            })
        };
    }
    ctx
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Result<&'a str, ApiError> {
    params
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value.as_str())
        .ok_or_else(ApiError::internal)
}

async fn resolve(st: &AppState, name: &str, value: &str, ctx: &Ctx) -> Result<String, ApiError> {
    match name.split_once('@') {
        None => Ok(value.to_owned()),
        Some((_, "id")) => {
            let found = traced(st)
                .directory_by_name(value)
                .await?
                .ok_or_else(ApiError::not_found)?;
            if found.state != DirectoryState::Active && !ctx.is_staff() {
                return Err(ApiError::not_found());
            }
            Ok(found.user_id.0.hyphenated().to_string())
        }
        Some((_, "paste")) => {
            let id = crate::validate::lowercase_uuid(value).ok_or_else(ApiError::not_found)?;
            let comment = traced(st).get_comment(id).await?;
            Ok(comment.paste_id.as_str().to_owned())
        }
        Some(_) => Err(ApiError::internal()),
    }
}

async fn resolved(
    st: &AppState,
    template: &str,
    params: &[(String, String)],
    ctx: &Ctx,
) -> Result<Vec<(String, String)>, ApiError> {
    let mut out = params.to_vec();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|offset| offset + open) else {
            break;
        };
        let name = &rest[open + 1..close];
        let placeholder = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'@');
        if placeholder
            && let Some((base, _)) = name.split_once('@')
            && !base.is_empty()
            && !out.iter().any(|(known, _)| known == name)
        {
            let value = param(params, base)?;
            out.push((name.to_owned(), resolve(st, name, value, ctx).await?));
        }
        rest = &rest[open + 1..];
    }
    Ok(out)
}

pub async fn fill(
    st: &AppState,
    template: &str,
    params: &[(String, String)],
    ctx: &Ctx,
) -> Result<String, ApiError> {
    let mut out = String::with_capacity(template.len() + 48);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..].find('}').ok_or_else(ApiError::internal)? + open;
        let name = &rest[open + 1..close];
        if name == "@me" {
            let me = ctx.user_id().ok_or_else(ApiError::unauthorized)?;
            out.push_str(&me.0.hyphenated().to_string());
        } else {
            let base = name.split_once('@').map_or(name, |(base, _)| base);
            let value = param(params, base)?;
            out.push_str(&resolve(st, name, value, ctx).await?);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn render(template: &str, params: &[(String, String)]) -> Result<Value, ApiError> {
    let mut text = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}').map(|offset| offset + open);
        match close {
            Some(close)
                if rest[open + 1..close]
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'@')
                    && close > open + 1 =>
            {
                text.push_str(&rest[..open]);
                let value = param(params, &rest[open + 1..close])?;
                text.push_str(&serde_json::to_string(value).map_err(|_| ApiError::internal())?);
                rest = &rest[close + 1..];
            }
            _ => {
                text.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    text.push_str(rest);
    serde_json::from_str(&text).map_err(|_| ApiError::internal())
}

fn overlay(current: &Value, member: &str, fields: &[&str], body: &[u8]) -> Result<Bytes, ApiError> {
    let changes = if body.is_empty() {
        Map::new()
    } else {
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(map)) => map,
            Ok(_) => return Err(ApiError::validation(FieldErrors::new())),
            Err(_) => return Err(ApiError::invalid_json()),
        }
    };
    let mut problems = FieldErrors::new();
    for name in changes.keys() {
        if !fields.contains(&name.as_str()) {
            problems.insert(name.clone(), vec!["unknown"]);
        }
    }
    if !problems.is_empty() {
        return Err(ApiError::validation(problems));
    }
    let source = current.get(member).ok_or_else(ApiError::internal)?;
    let mut merged = Map::new();
    for field in fields {
        let value = changes
            .get(*field)
            .or_else(|| source.get(*field))
            .cloned()
            .ok_or_else(ApiError::internal)?;
        merged.insert((*field).to_owned(), value);
    }
    serde_json::to_vec(&Value::Object(merged))
        .map(Bytes::from)
        .map_err(|_| ApiError::internal())
}

pub fn shape(shape: Shape, params: &[(String, String)], body: Bytes) -> Result<Bytes, ApiError> {
    match shape {
        Shape::Overlay { .. } => Err(ApiError::internal()),
        Shape::Pass => Ok(body),
        Shape::Json(template) => {
            if !body.is_empty() {
                return Err(ApiError::bad_request());
            }
            let value = render(template, params)?;
            serde_json::to_vec(&value)
                .map(Bytes::from)
                .map_err(|_| ApiError::internal())
        }
        Shape::Merge { forced, defaults } => {
            let extra = render(forced, params)?;
            let mut base = if body.is_empty() {
                Map::new()
            } else {
                match serde_json::from_slice::<Value>(&body) {
                    Ok(Value::Object(map)) => map,
                    Ok(_) => return Err(ApiError::validation(FieldErrors::new())),
                    Err(_) => return Err(ApiError::invalid_json()),
                }
            };
            if let Value::Object(members) = extra {
                for (name, value) in members {
                    if base.contains_key(&name) {
                        return Err(ApiError::field(&name, "unknown"));
                    }
                    base.insert(name, value);
                }
            }
            for name in defaults {
                base.entry((*name).to_owned()).or_insert(Value::Null);
            }
            serde_json::to_vec(&Value::Object(base))
                .map(Bytes::from)
                .map_err(|_| ApiError::internal())
        }
    }
}

fn answer(kind: Answer, mut response: Response) -> Response {
    let status = response.status();
    match kind {
        Answer::Created if status == StatusCode::OK => {
            *response.status_mut() = StatusCode::CREATED;
            response
        }
        Answer::Empty if status.is_success() => {
            let mut empty = Response::new(bodiless());
            *empty.status_mut() = StatusCode::NO_CONTENT;
            for name in [
                header::CACHE_CONTROL,
                header::CONTENT_SECURITY_POLICY,
                header::X_CONTENT_TYPE_OPTIONS,
            ] {
                if let Some(value) = response.headers().get(&name) {
                    empty.headers_mut().insert(name, value.clone());
                }
            }
            empty
        }
        Answer::Pass | Answer::Created | Answer::Empty => response,
    }
}

async fn send(
    v1: &V1,
    op: &Op,
    call: Call,
    params: &[(String, String)],
    request_id: Option<RequestId>,
) -> Result<Response, ApiError> {
    let Target::Wrap(wrap) = op.target else {
        return Err(ApiError::internal());
    };
    let mut call = call;
    call.ctx = inner_ctx(op, call.ctx);
    let path = fill(&v1.app, wrap.path, params, &call.ctx).await?;
    if !v1.app.messages_on && crate::http::messages_route(&path) {
        metrics::counter!("doxland_core_messages_off_total").increment(1);
        return Err(ApiError::messages_off());
    }
    call.body = match wrap.body {
        Shape::Overlay {
            read,
            member,
            fields,
        } => {
            let read = super::layer::by_id(read).ok_or_else(ApiError::internal)?;
            let current = representation(v1, read, &call.ctx, params).await?;
            overlay(&current, member, fields, &call.body)?
        }
        Shape::Json(template)
        | Shape::Merge {
            forced: template, ..
        } if template.contains('@') => {
            let params = resolved(&v1.app, template, params, &call.ctx).await?;
            shape(wrap.body, &params, call.body)?
        }
        other => shape(other, params, call.body)?,
    };
    let mut inner = Request::new(Body::empty());
    *inner.method_mut() = wrap.verb.method();
    *inner.uri_mut() = path.parse().map_err(|_| ApiError::internal())?;
    if !call.body.is_empty() {
        inner.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
    }
    inner.extensions_mut().insert(call);
    if let Some(id) = request_id {
        inner.extensions_mut().insert(id);
    }
    let response = v1
        .tree
        .clone()
        .oneshot(inner)
        .await
        .unwrap_or_else(|never: Infallible| match never {});
    Ok(answer(wrap.answer, response))
}

pub async fn dispatch(v1: V1, mut request: Request) -> Response {
    let found = (
        request.extensions().get::<OpRef>().copied(),
        request.extensions().get::<Params>().cloned(),
        request.extensions_mut().remove::<Call>(),
    );
    let request_id = request.extensions().get::<RequestId>().cloned();
    let (Some(OpRef(op)), Some(Params(params)), Some(call)) = found else {
        return ApiError::internal().into_response();
    };
    send(&v1, op, call, &params, request_id)
        .await
        .unwrap_or_else(IntoResponse::into_response)
}

async fn read_bytes(
    v1: &V1,
    read: &Op,
    ctx: &Ctx,
    params: &[(String, String)],
) -> Result<Bytes, ApiError> {
    let call = Call {
        ctx: ctx.clone(),
        query: QueryParams::default(),
        body: Bytes::new(),
    };
    let response = match read.target {
        Target::Wrap(_) => Box::pin(send(v1, read, call, params, None)).await?,
        Target::Native => super::native::read(v1, read, call, params).await?,
    };
    if response.status() != StatusCode::OK {
        return Err(if response.status() == StatusCode::NOT_FOUND {
            ApiError::not_found()
        } else {
            ApiError::precondition_failed()
        });
    }
    Ok(Limited::new(response.into_body(), ANSWER_MAX)
        .collect()
        .await
        .map_err(|_| ApiError::internal())?
        .to_bytes())
}

async fn representation(
    v1: &V1,
    read: &Op,
    ctx: &Ctx,
    params: &[(String, String)],
) -> Result<Value, ApiError> {
    let bytes = read_bytes(v1, read, ctx, params).await?;
    serde_json::from_slice(&bytes).map_err(|_| ApiError::internal())
}

pub async fn current(
    v1: &V1,
    read: &Op,
    ctx: &Ctx,
    params: &[(String, String)],
) -> Result<String, ApiError> {
    Ok(api_tag(&read_bytes(v1, read, ctx, params).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn json_bodies_are_rendered_with_quoted_parameters() {
        let rendered = shape(
            Shape::Json(r#"{"reaction":{reaction},"on":true}"#),
            &params(&[("reaction", "heart")]),
            Bytes::new(),
        )
        .unwrap();
        assert_eq!(&rendered[..], br#"{"on":true,"reaction":"heart"}"#);
        assert!(shape(Shape::Json("{}"), &[], Bytes::from_static(b"{\"x\":1}")).is_err());
        let injected = shape(
            Shape::Json(r#"{"reaction":{reaction}}"#),
            &params(&[("reaction", "a\",\"on\":false,\"x\":\"")]),
            Bytes::new(),
        )
        .unwrap();
        let value: Value = serde_json::from_slice(&injected).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 1);
    }

    #[test]
    fn merged_bodies_refuse_members_the_path_supplies() {
        let merge = |forced| Shape::Merge {
            forced,
            defaults: &["pow"],
        };
        let merged = shape(
            merge(r#"{"paste_id":{id},"comment_id":null}"#),
            &params(&[("id", "Ab3dE5gH9jK1")]),
            Bytes::from_static(br#"{"reason":"spam"}"#),
        )
        .unwrap();
        let value: Value = serde_json::from_slice(&merged).unwrap();
        assert_eq!(value["paste_id"], "Ab3dE5gH9jK1");
        assert_eq!(value["reason"], "spam");
        assert_eq!(value["pow"], Value::Null);
        assert_eq!(value["comment_id"], Value::Null);
        let solved = shape(
            merge("{}"),
            &[],
            Bytes::from_static(br#"{"pow":{"challenge":"c"}}"#),
        )
        .unwrap();
        let value: Value = serde_json::from_slice(&solved).unwrap();
        assert_eq!(value["pow"]["challenge"], "c");
        for forced in [
            r#"{"paste_id":{id}}"#,
            r#"{"paste_id":{id},"comment_id":null}"#,
        ] {
            let refused = shape(
                merge(forced),
                &params(&[("id", "Ab3dE5gH9jK1")]),
                Bytes::from_static(br#"{"paste_id":"Zz3dE5gH9jK1","comment_id":"x"}"#),
            )
            .unwrap_err();
            assert_eq!(refused.code(), "validation_failed");
        }
        assert_eq!(
            shape(merge("{}"), &[], Bytes::from_static(b"[1]"))
                .unwrap_err()
                .code(),
            "validation_failed"
        );
        assert_eq!(
            shape(merge("{}"), &[], Bytes::from_static(b"{"))
                .unwrap_err()
                .code(),
            "invalid_json"
        );
    }

    #[test]
    fn overlays_change_only_the_named_fields() {
        let current = serde_json::json!({"collection": {"title": "a", "description": "b", "visibility": "public", "id": "x"}});
        let fields = ["title", "description", "visibility"];
        let merged = overlay(&current, "collection", &fields, br#"{"title":"c"}"#).unwrap();
        let value: Value = serde_json::from_slice(&merged).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"title": "c", "description": "b", "visibility": "public"})
        );
        let refused = overlay(&current, "collection", &fields, br#"{"id":"y"}"#).unwrap_err();
        assert_eq!(refused.code(), "validation_failed");
        assert!(overlay(&current, "collection", &fields, b"[]").is_err());
        let unchanged = overlay(&current, "collection", &fields, b"").unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&unchanged).unwrap()["title"],
            "a"
        );
    }

    #[test]
    fn empty_answers_drop_the_body() {
        let response =
            crate::error::json_response(StatusCode::OK, &serde_json::json!({"ok": true}));
        let empty = answer(Answer::Empty, response);
        assert_eq!(empty.status(), StatusCode::NO_CONTENT);
        assert!(empty.headers().get(header::CONTENT_TYPE).is_none());
        let response = crate::error::json_response(StatusCode::OK, &serde_json::json!({}));
        assert_eq!(
            answer(Answer::Created, response).status(),
            StatusCode::CREATED
        );
        let failed = crate::error::json_response(StatusCode::CONFLICT, &serde_json::json!({}));
        assert_eq!(answer(Answer::Empty, failed).status(), StatusCode::CONFLICT);
    }
}
