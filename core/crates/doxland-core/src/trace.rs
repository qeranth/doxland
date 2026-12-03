use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::config::OtlpEndpoint;
use crate::crypto::random_bytes;

pub const SERVICE_NAME: &str = "doxland-core";
pub const TRACEPARENT: &str = "traceparent";
pub const TRACESTATE: &str = "tracestate";
pub const TRACESTATE_MAX_BYTES: usize = 512;
pub const TRACESTATE_MAX_MEMBERS: usize = 32;
pub const QUEUE_CAPACITY: usize = 2048;
pub const BATCH_MAX: usize = 512;
pub const EXPORT_EVERY: Duration = Duration::from_secs(5);
pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(10);
const SAMPLED: u8 = 0x01;
const KIND_INTERNAL: u8 = 1;
const KIND_SERVER: u8 = 2;
const STATUS_ERROR: u8 = 2;
const RESPONSE_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TraceId(pub [u8; 16]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpanId(pub [u8; 8]);

impl TraceId {
    fn random() -> TraceId {
        loop {
            let bytes = random_bytes::<16>();
            if bytes != [0; 16] {
                return TraceId(bytes);
            }
        }
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

impl SpanId {
    fn random() -> SpanId {
        loop {
            let bytes = random_bytes::<8>();
            if bytes != [0; 8] {
                return SpanId(bytes);
            }
        }
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceParent {
    pub trace_id: TraceId,
    pub parent_id: SpanId,
    pub sampled: bool,
}

fn lower_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; N];
    hex::decode_to_slice(text, &mut out).ok()?;
    Some(out)
}

pub fn parse_traceparent(value: &str) -> Option<TraceParent> {
    if value.len() != 55 {
        return None;
    }
    let mut parts = value.split('-');
    let (Some("00"), Some(trace), Some(parent), Some(flags), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let trace_id = lower_hex::<16>(trace).filter(|id| *id != [0; 16])?;
    let parent_id = lower_hex::<8>(parent).filter(|id| *id != [0; 8])?;
    let [flags] = lower_hex::<1>(flags)?;
    Some(TraceParent {
        trace_id: TraceId(trace_id),
        parent_id: SpanId(parent_id),
        sampled: flags & SAMPLED == SAMPLED,
    })
}

fn tracestate_key(key: &str) -> bool {
    let simple = |text: &str, max: usize, first_digit: bool| {
        let mut bytes = text.bytes();
        let first_ok = bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || (first_digit && b.is_ascii_digit()));
        first_ok
            && text.len() <= max
            && bytes.all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'*' | b'/')
            })
    };
    match key.split_once('@') {
        None => simple(key, 256, false),
        Some((tenant, system)) => simple(tenant, 241, true) && simple(system, 14, false),
    }
}

fn tracestate_value(value: &str) -> bool {
    let chr = |b: u8| (0x20..=0x7e).contains(&b) && b != b',' && b != b'=';
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(chr)
        && value.bytes().last().is_some_and(|b| b != b' ')
}

pub fn valid_tracestate(value: &str) -> bool {
    if value.len() > TRACESTATE_MAX_BYTES || value.trim().is_empty() {
        return false;
    }
    let mut keys: Vec<&str> = Vec::new();
    for member in value.split(',') {
        let member = member.trim_matches([' ', '\t']);
        if member.is_empty() {
            continue;
        }
        let Some((key, val)) = member.split_once('=') else {
            return false;
        };
        if !tracestate_key(key) || !tracestate_value(val) || keys.contains(&key) {
            return false;
        }
        keys.push(key);
        if keys.len() > TRACESTATE_MAX_MEMBERS {
            return false;
        }
    }
    !keys.is_empty()
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanContext {
    pub trace_id: TraceId,
    pub span_id: SpanId,
    pub parent_id: Option<SpanId>,
    pub sampled: bool,
    pub tracestate: Option<String>,
}

impl SpanContext {
    pub fn root(sampled: bool) -> SpanContext {
        SpanContext {
            trace_id: TraceId::random(),
            span_id: SpanId::random(),
            parent_id: None,
            sampled,
            tracestate: None,
        }
    }

    pub fn child_of(parent: &TraceParent, tracestate: Option<String>) -> SpanContext {
        SpanContext {
            trace_id: parent.trace_id,
            span_id: SpanId::random(),
            parent_id: Some(parent.parent_id),
            sampled: parent.sampled,
            tracestate,
        }
    }

    pub fn from_headers(headers: &HeaderMap, trusted: bool, ratio: f64) -> SpanContext {
        let parent = trusted
            .then(|| single_header(headers, TRACEPARENT).and_then(parse_traceparent))
            .flatten();
        match parent {
            Some(parent) => {
                let state = single_header(headers, TRACESTATE)
                    .filter(|value| valid_tracestate(value))
                    .map(ToOwned::to_owned);
                SpanContext::child_of(&parent, state)
            }
            None => SpanContext::root(sample(ratio)),
        }
    }

    pub fn traceparent(&self) -> String {
        format!(
            "00-{}-{}-{:02x}",
            self.trace_id.to_hex(),
            self.span_id.to_hex(),
            if self.sampled { SAMPLED } else { 0 }
        )
    }
}

pub fn sample(ratio: f64) -> bool {
    if ratio <= 0.0 || !ratio.is_finite() {
        return false;
    }
    if ratio >= 1.0 {
        return true;
    }
    f64::from(u32::from_be_bytes(random_bytes::<4>())) < ratio * 4_294_967_296.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Server,
    Internal,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AttrValue {
    Str(&'static str),
    Text(String),
    Int(i64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FinishedSpan {
    pub context: SpanContext,
    pub name: String,
    pub kind: SpanKind,
    pub start_unix_nanos: u128,
    pub end_unix_nanos: u128,
    pub attributes: Vec<(&'static str, AttrValue)>,
    pub error: bool,
}

pub const ALLOWED_ATTRIBUTES: [&str; 7] = [
    "http.request.method",
    "http.route",
    "http.response.status_code",
    "doxland.listener",
    "doxland.actor",
    "doxland.job",
    "error.type",
];

pub fn unix_nanos(at: SystemTime) -> u128 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos())
}

fn attribute_json(key: &str, value: &AttrValue) -> Value {
    let value = match value {
        AttrValue::Str(text) => json!({"stringValue": text}),
        AttrValue::Text(text) => json!({"stringValue": text}),
        AttrValue::Int(number) => json!({"intValue": number.to_string()}),
    };
    json!({"key": key, "value": value})
}

fn span_json(span: &FinishedSpan) -> Value {
    let mut out = json!({
        "traceId": span.context.trace_id.to_hex(),
        "spanId": span.context.span_id.to_hex(),
        "name": span.name,
        "kind": match span.kind {
            SpanKind::Server => KIND_SERVER,
            SpanKind::Internal => KIND_INTERNAL,
        },
        "startTimeUnixNano": span.start_unix_nanos.to_string(),
        "endTimeUnixNano": span.end_unix_nanos.max(span.start_unix_nanos).to_string(),
        "attributes": span
            .attributes
            .iter()
            .filter(|(key, _)| ALLOWED_ATTRIBUTES.contains(key))
            .map(|(key, value)| attribute_json(key, value))
            .collect::<Vec<_>>(),
    });
    if let Some(map) = out.as_object_mut() {
        if let Some(parent) = span.context.parent_id {
            map.insert("parentSpanId".to_owned(), Value::String(parent.to_hex()));
        }
        if let Some(state) = &span.context.tracestate {
            map.insert("traceState".to_owned(), Value::String(state.clone()));
        }
        if span.error {
            map.insert("status".to_owned(), json!({"code": STATUS_ERROR}));
        }
    }
    out
}

pub fn export_body(spans: &[FinishedSpan]) -> Value {
    json!({
        "resourceSpans": [{
            "resource": {"attributes": [attribute_json("service.name", &AttrValue::Str(SERVICE_NAME))]},
            "scopeSpans": [{
                "scope": {"name": SERVICE_NAME},
                "spans": spans.iter().map(span_json).collect::<Vec<_>>(),
            }],
        }],
    })
}

#[derive(Debug)]
pub struct Tracer {
    ratio: f64,
    queue: Option<mpsc::Sender<FinishedSpan>>,
}

static TRACER: OnceLock<Tracer> = OnceLock::new();

pub fn install(ratio: f64, queue: Option<mpsc::Sender<FinishedSpan>>) -> bool {
    TRACER.set(Tracer { ratio, queue }).is_ok()
}

pub fn ratio() -> f64 {
    TRACER.get().map_or(0.0, |tracer| tracer.ratio)
}

pub fn record(span: FinishedSpan) {
    if !span.context.sampled {
        return;
    }
    let Some(queue) = TRACER.get().and_then(|tracer| tracer.queue.as_ref()) else {
        return;
    };
    if queue.try_send(span).is_err() {
        dropped(1);
    }
}

fn dropped(count: usize) {
    metrics::counter!("doxland_core_trace_spans_dropped_total")
        .increment(u64::try_from(count).unwrap_or(u64::MAX));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportError {
    Connect,
    Send,
    Status(u16),
    Timeout,
}

impl ExportError {
    pub fn code(self) -> &'static str {
        match self {
            ExportError::Connect => "connect",
            ExportError::Send => "send",
            ExportError::Status(_) => "status",
            ExportError::Timeout => "timeout",
        }
    }
}

pub async fn post_batch(
    endpoint: &OtlpEndpoint,
    spans: &[FinishedSpan],
) -> Result<(), ExportError> {
    let body = serde_json::to_vec(&export_body(spans)).map_err(|_| ExportError::Send)?;
    let exchange = async {
        let stream = TcpStream::connect(endpoint.addr)
            .await
            .map_err(|_| ExportError::Connect)?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| ExportError::Connect)?;
        let driver = tokio::spawn(async move {
            if connection.await.is_err() {
                tracing::debug!(kind = "otlp_connection", "trace export connection closed");
            }
        });
        let request = Request::builder()
            .method(Method::POST)
            .uri(endpoint.path.as_str())
            .header(header::HOST, endpoint.authority.as_str())
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )
            .header(header::CONTENT_LENGTH, body.len())
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| ExportError::Send)?;
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| ExportError::Send)?;
        let status = response.status();
        let drained = http_body_util::Limited::new(response.into_body(), RESPONSE_MAX_BYTES)
            .collect()
            .await
            .is_ok();
        driver.abort();
        if status.is_success() && drained {
            Ok(())
        } else if status == StatusCode::OK {
            Err(ExportError::Send)
        } else {
            Err(ExportError::Status(status.as_u16()))
        }
    };
    tokio::time::timeout(EXPORT_TIMEOUT, exchange)
        .await
        .map_err(|_| ExportError::Timeout)?
}

async fn flush(endpoint: &OtlpEndpoint, batch: &mut Vec<FinishedSpan>) {
    if batch.is_empty() {
        return;
    }
    match post_batch(endpoint, batch).await {
        Ok(()) => {
            metrics::counter!("doxland_core_trace_spans_exported_total")
                .increment(u64::try_from(batch.len()).unwrap_or(u64::MAX));
        }
        Err(error) => {
            tracing::warn!(
                kind = "trace_export",
                code = error.code(),
                spans = batch.len(),
                "trace batch not exported"
            );
            dropped(batch.len());
        }
    }
    batch.clear();
}

pub fn spawn_exporter(
    endpoint: OtlpEndpoint,
    mut spans: mpsc::Receiver<FinishedSpan>,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(EXPORT_EVERY);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut batch: Vec<FinishedSpan> = Vec::with_capacity(BATCH_MAX);
        loop {
            tokio::select! {
                received = spans.recv() => match received {
                    Some(span) => {
                        batch.push(span);
                        if batch.len() >= BATCH_MAX {
                            flush(&endpoint, &mut batch).await;
                        }
                    }
                    None => break,
                },
                _ = ticker.tick() => flush(&endpoint, &mut batch).await,
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
        while let Ok(span) = spans.try_recv() {
            batch.push(span);
            if batch.len() >= BATCH_MAX {
                flush(&endpoint, &mut batch).await;
            }
        }
        flush(&endpoint, &mut batch).await;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

    #[test]
    fn traceparent_follows_the_w3c_grammar() {
        let parsed = parse_traceparent(VALID).unwrap();
        assert!(parsed.sampled);
        assert_eq!(parsed.trace_id.to_hex(), "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(parsed.parent_id.to_hex(), "00f067aa0ba902b7");
        assert!(
            !parse_traceparent(&VALID.replace("-01", "-00"))
                .unwrap()
                .sampled
        );
        for bad in [
            "",
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-1",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-",
            "00-4bf92f3577b34da6a3ce929d0e0e473-600f067aa0ba902b7-01",
            "00_4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            " 00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-zz",
        ] {
            assert_eq!(parse_traceparent(bad), None, "{bad}");
        }
    }

    #[test]
    fn tracestate_is_bounded_and_well_formed() {
        assert!(valid_tracestate("rojo=00f067aa0ba902b7,congo=t61rcWkgMzE"));
        assert!(valid_tracestate("tenant1@vendor=abc, other=x"));
        assert!(valid_tracestate("a=b ,c=d"));
        for bad in [
            "",
            "   ",
            "Upper=1",
            "a=b,a=c",
            "a",
            "a=",
            "a=b=c",
            "a=b\u{7f}",
            "1abc=x",
            "a@=x",
            "a@b@c=x",
        ] {
            assert!(!valid_tracestate(bad), "{bad:?}");
        }
        let many = (0..33)
            .map(|i| format!("k{i}=v"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(!valid_tracestate(&many));
        let thirty_two = (0..32)
            .map(|i| format!("k{i}=v"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(valid_tracestate(&thirty_two));
        assert!(!valid_tracestate(&format!("a={}", "x".repeat(600))));
    }

    #[test]
    fn untrusted_or_invalid_parents_start_a_new_root() {
        let mut headers = HeaderMap::new();
        headers.insert(TRACEPARENT, HeaderValue::from_static(VALID));
        headers.insert(TRACESTATE, HeaderValue::from_static("rojo=1"));
        let child = SpanContext::from_headers(&headers, true, 0.0);
        assert_eq!(child.trace_id.to_hex(), "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(child.parent_id.unwrap().to_hex(), "00f067aa0ba902b7");
        assert!(child.sampled);
        assert_eq!(child.tracestate.as_deref(), Some("rojo=1"));
        assert_ne!(child.span_id.to_hex(), "00f067aa0ba902b7");
        let untrusted = SpanContext::from_headers(&headers, false, 0.0);
        assert_ne!(untrusted.trace_id, child.trace_id);
        assert_eq!(untrusted.parent_id, None);
        assert!(!untrusted.sampled);
        assert_eq!(untrusted.tracestate, None);
        headers.append(TRACEPARENT, HeaderValue::from_static(VALID));
        assert_eq!(
            SpanContext::from_headers(&headers, true, 0.0).parent_id,
            None
        );
        let mut headers = HeaderMap::new();
        headers.insert(TRACEPARENT, HeaderValue::from_static(VALID));
        headers.insert(TRACESTATE, HeaderValue::from_static("BAD=1"));
        assert_eq!(
            SpanContext::from_headers(&headers, true, 0.0).tracestate,
            None
        );
    }

    #[test]
    fn generated_ids_round_trip_through_traceparent() {
        for sampled in [true, false] {
            let root = SpanContext::root(sampled);
            let text = root.traceparent();
            let parsed = parse_traceparent(&text).unwrap();
            assert_eq!(parsed.trace_id, root.trace_id);
            assert_eq!(parsed.parent_id, root.span_id);
            assert_eq!(parsed.sampled, sampled);
        }
    }

    #[test]
    fn sampling_respects_the_ratio_bounds() {
        assert!(!(0..1000).any(|_| sample(0.0)));
        assert!((0..1000).all(|_| sample(1.0)));
        assert!(!sample(f64::NAN));
        let hits = (0..20_000).filter(|_| sample(0.5)).count();
        assert!((8_000..12_000).contains(&hits), "{hits}");
    }

    #[test]
    fn export_body_keeps_only_allowed_attributes() {
        let context = SpanContext::root(true);
        let span = FinishedSpan {
            context: context.clone(),
            name: "GET /raw/{id}".to_owned(),
            kind: SpanKind::Server,
            start_unix_nanos: 10,
            end_unix_nanos: 5,
            attributes: vec![
                ("http.request.method", AttrValue::Str("GET")),
                ("http.response.status_code", AttrValue::Int(503)),
                ("client.address", AttrValue::Text("203.0.113.7".to_owned())),
            ],
            error: true,
        };
        let body = export_body(&[span]);
        let text = body.to_string();
        assert!(!text.contains("203.0.113.7"));
        assert!(!text.contains("client.address"));
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(span["traceId"], context.trace_id.to_hex());
        assert_eq!(span["kind"], 2);
        assert_eq!(span["endTimeUnixNano"], "10");
        assert_eq!(span["status"]["code"], 2);
        assert_eq!(span["attributes"][1]["value"]["intValue"], "503");
        assert!(span.get("parentSpanId").is_none());
        assert_eq!(
            body["resourceSpans"][0]["resource"]["attributes"][0]["value"]["stringValue"],
            SERVICE_NAME
        );
    }
}
