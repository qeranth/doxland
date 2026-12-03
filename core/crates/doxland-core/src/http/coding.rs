use axum::body::{Body, HttpBody};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, StatusCode, header};
use http_body_util::BodyExt;

use crate::error::ApiError;
use crate::http::conditional::{self, GZIP_MIN_BYTES};

pub const JSON_VARY: &str = "accept-encoding, authorization, cookie";
const GZIP_BODY_MAX: u64 = 16 * 1024 * 1024;

fn is_json(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes() == b"application/json")
}

fn compressible(response: &Response) -> bool {
    response.body().size_hint().exact().is_some_and(|size| {
        response.status() != StatusCode::NOT_MODIFIED
            && response.status() != StatusCode::PARTIAL_CONTENT
            && !response.headers().contains_key(header::CONTENT_ENCODING)
            && !response.headers().contains_key(header::CONTENT_RANGE)
            && (u64::try_from(GZIP_MIN_BYTES).unwrap_or(u64::MAX)..=GZIP_BODY_MAX).contains(&size)
    })
}

pub async fn json(request: Request, next: Next) -> Response {
    let accepted = conditional::accepted(request.headers());
    let mut response = next.run(request).await;
    if !is_json(&response) {
        return response;
    }
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static(JSON_VARY));
    if !accepted.gzip || !compressible(&response) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(collected) = body.collect().await else {
        tracing::warn!(
            kind = "json_body",
            "response body failed before compression"
        );
        return ApiError::internal().into_response();
    };
    let identity = collected.to_bytes();
    let Some(packed) = conditional::gzip_bounded(identity.clone()).await else {
        return Response::from_parts(parts, Body::from(identity));
    };
    parts
        .headers
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    parts
        .headers
        .insert(header::CONTENT_LENGTH, HeaderValue::from(packed.len()));
    weaken_etag(&mut parts.headers);
    Response::from_parts(parts, Body::from(packed))
}

fn weaken_etag(headers: &mut http::HeaderMap) {
    let Some(strong) = headers
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.starts_with('"'))
    else {
        return;
    };
    match HeaderValue::from_str(&format!("W/{strong}")) {
        Ok(weak) => {
            headers.insert(header::ETAG, weak);
        }
        Err(_) => {
            headers.remove(header::ETAG);
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;
    use crate::error::json_response;

    fn app() -> Router {
        Router::new()
            .route(
                "/big",
                get(|| async {
                    json_response(StatusCode::OK, &serde_json::json!({"x": "y".repeat(4000)}))
                }),
            )
            .route(
                "/small",
                get(|| async { json_response(StatusCode::OK, &serde_json::json!({"x": 1})) }),
            )
            .route("/text", get(|| async { "z".repeat(5000) }))
            .route(
                "/tagged",
                get(|| async {
                    let mut response =
                        json_response(StatusCode::OK, &serde_json::json!({"x": "t".repeat(4000)}));
                    response
                        .headers_mut()
                        .insert(header::ETAG, HeaderValue::from_static("\"abc\""));
                    response
                }),
            )
            .layer(axum::middleware::from_fn(json))
    }

    async fn send(path: &str, accept: Option<&str>) -> Response {
        let mut builder = Request::builder().uri(path);
        if let Some(accept) = accept {
            builder = builder.header(header::ACCEPT_ENCODING, accept);
        }
        app()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn large_json_is_gzipped_when_accepted() {
        let response = send("/big", Some("gzip")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(response.headers()[header::VARY], JSON_VARY);
        let length: usize = response.headers()[header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes.len(), length);
        let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut decoder, &mut text).unwrap();
        assert!(text.starts_with("{\"x\":\"yyy"));
    }

    #[tokio::test]
    async fn refused_codings_never_turn_into_errors() {
        for accept in [
            None,
            Some("identity;q=0, *;q=0"),
            Some("br"),
            Some("gzip;q=0"),
        ] {
            let response = send("/big", accept).await;
            assert_eq!(response.status(), StatusCode::OK, "{accept:?}");
            assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
            assert_eq!(response.headers()[header::VARY], JSON_VARY);
        }
    }

    #[tokio::test]
    async fn gzipped_json_never_reuses_the_identity_strong_tag() {
        let packed = send("/tagged", Some("gzip")).await;
        assert_eq!(packed.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(packed.headers()[header::ETAG], "W/\"abc\"");
        let identity = send("/tagged", None).await;
        assert!(identity.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(identity.headers()[header::ETAG], "\"abc\"");
        let mut headers = http::HeaderMap::new();
        headers.insert(header::ETAG, HeaderValue::from_static("W/\"weak\""));
        weaken_etag(&mut headers);
        assert_eq!(headers[header::ETAG], "W/\"weak\"");
    }

    #[tokio::test]
    async fn small_json_and_other_types_stay_identity() {
        let response = send("/small", Some("gzip")).await;
        assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(response.headers()[header::VARY], JSON_VARY);
        let response = send("/text", Some("gzip")).await;
        assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(response.headers().get(header::VARY).is_none());
    }
}
