use http::request::Parts;
use http::{HeaderMap, Method};

use crate::error::ApiError;
use crate::fallback::NonceOutcome;
use crate::ip;
use crate::principal::{CallerKind, Ctx, Origin, Principal, RateSlot, Surface};
use crate::service::now;
use crate::signature::{self, MAX_SKEW_SECS, NONCE_TTL_SECS, QueryError, Signed};
use crate::state::AppState;

use std::collections::BTreeMap;

fn reject(reason: &'static str) -> ApiError {
    metrics::counter!("doxland_core_hmac_failures_total", "reason" => reason).increment(1);
    tracing::warn!(reason, "api session request rejected");
    ApiError::unauthorized_signature()
}

fn single<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

struct Presented<'a> {
    key_id: &'a str,
    timestamp: &'a str,
    nonce: &'a str,
    actor: &'a str,
    actor_name: &'a str,
    client_ip: &'a str,
    signature: &'a str,
}

fn presented(headers: &HeaderMap) -> Option<Presented<'_>> {
    if headers.contains_key(crate::pages::HEADER) {
        return None;
    }
    let out = Presented {
        key_id: single(headers, "x-doxland-key-id")?,
        timestamp: single(headers, "x-doxland-timestamp")?,
        nonce: single(headers, "x-doxland-nonce")?,
        actor: single(headers, "x-doxland-actor")?,
        actor_name: single(headers, "x-doxland-actor-name")?,
        client_ip: single(headers, "x-doxland-client-ip")?,
        signature: single(headers, "x-doxland-signature")?,
    };
    let valid = signature::key_id_valid(out.key_id)
        && signature::timestamp_valid(out.timestamp).is_some()
        && signature::nonce_valid(out.nonce)
        && out.actor.len() <= 64
        && out.actor_name.len() <= 24
        && out.client_ip.len() <= 45
        && out.signature.len() == 64;
    valid.then_some(out)
}

async fn fresh_nonce(
    st: &AppState,
    key_id: &str,
    nonce: &str,
    read_only: bool,
) -> Result<(), ApiError> {
    let local_key = format!("{key_id}:{nonce}");
    if st.nonces.seen(&local_key) {
        return Err(reject("replay"));
    }
    let nonce_key = st.valkey.key(&format!("nonce:{key_id}:{nonce}"));
    match st
        .valkey
        .set_nx_ex("nonce", &nonce_key, NONCE_TTL_SECS)
        .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(reject("replay")),
        Err(_) if read_only => match st.nonces.insert(&local_key) {
            NonceOutcome::Fresh => {
                metrics::counter!("doxland_core_nonce_fallback_total").increment(1);
                Ok(())
            }
            NonceOutcome::Replay => Err(reject("replay")),
            NonceOutcome::Full => Err(ApiError::service_unavailable()),
        },
        Err(error) => Err(error.into()),
    }
}

#[derive(Debug)]
pub struct Verified {
    pub ctx: Ctx,
    pub query: BTreeMap<String, String>,
}

pub const SESSIONS_SERVICE: &str = "service:sessions";

fn signed<'a>(
    st: &AppState,
    parts: &'a Parts,
    body: &[u8],
) -> Result<(Presented<'a>, BTreeMap<String, String>), ApiError> {
    let headers = presented(&parts.headers).ok_or_else(|| reject("headers"))?;
    let path = parts.uri.path();
    if !signature::path_allowed(path) {
        return Err(reject("path"));
    }
    let raw_query = parts.uri.query();
    if raw_query.is_some_and(|q| q.len() > signature::MAX_QUERY_BYTES) {
        return Err(ApiError::bad_request());
    }
    let (canonical_query, query) = match signature::parse_query(raw_query) {
        Ok(parsed) => parsed,
        Err(QueryError::Duplicate) => return Err(ApiError::bad_request()),
        Err(QueryError::Invalid) => return Err(reject("query")),
    };
    let key = st
        .secrets
        .internal_key(headers.key_id)
        .filter(|key| key.caller == CallerKind::Web)
        .ok_or_else(|| reject("unknown_key"))?;
    let timestamp =
        signature::timestamp_valid(headers.timestamp).ok_or_else(|| reject("headers"))?;
    if (now().unix_timestamp() - timestamp).abs() > MAX_SKEW_SECS {
        return Err(reject("skew"));
    }
    let signed = Signed {
        method: parts.method.as_str(),
        path,
        canonical_query: &canonical_query,
        timestamp: headers.timestamp,
        nonce: headers.nonce,
        key_id: headers.key_id,
        actor: headers.actor,
        actor_name: headers.actor_name,
        client_ip: headers.client_ip,
        page: None,
    };
    if !signed.verify(&key.key, body, headers.signature) {
        return Err(reject("signature"));
    }
    Ok((headers, query))
}

pub async fn verify_service(
    st: &AppState,
    parts: &Parts,
    body: &[u8],
    service: &'static str,
) -> Result<BTreeMap<String, String>, ApiError> {
    let (headers, query) = signed(st, parts, body)?;
    if headers.actor != service || headers.actor_name != "-" || headers.client_ip != "-" {
        return Err(reject("actor"));
    }
    fresh_nonce(st, headers.key_id, headers.nonce, false).await?;
    Ok(query)
}

pub async fn verify(st: &AppState, parts: &Parts, body: &[u8]) -> Result<Verified, ApiError> {
    let (headers, query) = signed(st, parts, body)?;
    let (principal, client_ip) = signature::parse_actor(
        headers.actor,
        headers.actor_name,
        headers.client_ip,
        CallerKind::Web,
    )
    .ok_or_else(|| reject("actor"))?;
    if !matches!(principal, Principal::Anon | Principal::User(_)) {
        return Err(reject("actor"));
    }
    let read_only = matches!(parts.method, Method::GET | Method::HEAD);
    fresh_nonce(st, headers.key_id, headers.nonce, read_only).await?;
    let (ip, origin): (Option<doxland_store::IpHash>, Option<Origin>) = match client_ip {
        None => (None, None),
        Some(address) => match ip::identify(st.store.keys(), address).await {
            Ok((tag, origin)) => (Some(tag), Some(origin)),
            Err(_) if !st.store.keys().serving() && principal != Principal::Anon => (None, None),
            Err(_) => return Err(ApiError::sealed()),
        },
    };
    Ok(Verified {
        ctx: Ctx {
            principal,
            ip,
            origin,
            onion: client_ip.is_some_and(ip::is_circuit),
            surface: Surface::Public,
            rate: RateSlot::default(),
            page: None,
        },
        query,
    })
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    const FULL: [(&str, &str); 7] = [
        ("x-doxland-key-id", "web-1"),
        ("x-doxland-timestamp", "1793426600"),
        ("x-doxland-nonce", "EBESExQVFhcYGRobHB0eHw"),
        ("x-doxland-actor", "anon"),
        ("x-doxland-actor-name", "-"),
        ("x-doxland-client-ip", "203.0.113.7"),
        (
            "x-doxland-signature",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
    ];

    #[test]
    fn every_signature_header_is_required_once_and_page_ids_are_refused() {
        assert!(presented(&headers(&FULL)).is_some());
        for skip in 0..FULL.len() {
            let partial: Vec<(&str, &str)> = FULL
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != skip)
                .map(|(_, pair)| *pair)
                .collect();
            assert!(presented(&headers(&partial)).is_none(), "{skip}");
        }
        let mut twice = headers(&FULL);
        twice.append(
            "x-doxland-nonce",
            HeaderValue::from_static("EBESExQVFhcYGRobHB0eHw"),
        );
        assert!(presented(&twice).is_none());
        let mut paged = headers(&FULL);
        paged.insert(
            crate::pages::HEADER,
            HeaderValue::from_static("AAECAwQFBgcICQoLDA0ODw"),
        );
        assert!(presented(&paged).is_none());
        let mut short = headers(&FULL);
        short.insert("x-doxland-signature", HeaderValue::from_static("00"));
        assert!(presented(&short).is_none());
    }
}
