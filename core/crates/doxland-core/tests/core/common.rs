use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use doxland_core::config::{InternalKey, Secrets};
use doxland_core::crypto::{b64url, random_bytes, sha256};
use doxland_core::http::{Listener, Trust, internal, public};
use doxland_core::intel::Slots;
use doxland_core::principal::CallerKind;
use doxland_core::secret::{Secret32, SecretString};
use doxland_core::signature::{Signed, parse_query};
use doxland_core::state::{AppState, Settings};
use doxland_core::valkey::Valkey;
use doxland_store::{Rank, RankPush, Store, UserId};
use http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

use crate::proxy::{Proxy, target_of};

pub const WEB_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub const SCANNER_KEY: &str = "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f";
pub const PAY_KEY: &str = "c0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf";
pub const TGBOT_KEY: &str = "e0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
pub const CARDS_KEY: &str = "4041424344454647484940414243444546474849404142434445464748494041";

static RANK_VERSIONS: AtomicI64 = AtomicI64::new(1);
pub const POW_SECRET: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf";
pub const BASE_URL: &str = "http://doxland.test";
pub const ONION_BASE_URL: &str =
    "http://qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion";

fn secret(hex: &str) -> Secret32 {
    Secret32::from_hex(hex).unwrap()
}

pub fn secrets() -> Secrets {
    Secrets {
        internal_keys: vec![
            InternalKey {
                id: "web-1".to_owned(),
                caller: CallerKind::Web,
                key: secret(WEB_KEY),
            },
            InternalKey {
                id: "scanner-1".to_owned(),
                caller: CallerKind::Scanner,
                key: secret(SCANNER_KEY),
            },
            InternalKey {
                id: "pay-1".to_owned(),
                caller: CallerKind::Pay,
                key: secret(PAY_KEY),
            },
            InternalKey {
                id: "tgbot-1".to_owned(),
                caller: CallerKind::Tgbot,
                key: secret(TGBOT_KEY),
            },
            InternalKey {
                id: "cards-1".to_owned(),
                caller: CallerKind::Cards,
                key: secret(CARDS_KEY),
            },
        ],
        pow: secret(POW_SECRET),
        delete_token_pepper: secret(&"d1".repeat(32)),
        api_key_pepper: secret(&"d2".repeat(32)),
        cursor_key: secret(&"d3".repeat(32)),
        access_token_key: secret(&"d4".repeat(32)),
    }
}

pub fn random_ip() -> String {
    let [a, b, c] = random_bytes::<3>();
    format!("10.{a}.{b}.{}", c.max(1))
}

#[derive(Debug, Clone)]
pub struct Actor {
    pub key_id: &'static str,
    pub claim: String,
    pub name: String,
    pub ip: String,
    pub rank: Option<Rank>,
}

impl Actor {
    pub fn anon() -> Actor {
        Actor::anon_at(&random_ip())
    }

    pub fn anon_at(ip: &str) -> Actor {
        Actor {
            key_id: "web-1",
            claim: "anon".to_owned(),
            name: "-".to_owned(),
            ip: ip.to_owned(),
            rank: None,
        }
    }

    pub fn user(name: &str, role: &str) -> Actor {
        Actor::user_with(Uuid::now_v7(), name, role)
    }

    pub fn user_with(id: Uuid, name: &str, role: &str) -> Actor {
        Actor::ranked_with(id, name, role, Rank::Elite)
    }

    pub fn plain(name: &str) -> Actor {
        Actor::ranked_with(Uuid::now_v7(), name, "user", Rank::None)
    }

    pub fn ranked(name: &str, rank: Rank) -> Actor {
        Actor::ranked_with(Uuid::now_v7(), name, "user", rank)
    }

    pub fn ranked_with(id: Uuid, name: &str, role: &str, rank: Rank) -> Actor {
        Actor {
            key_id: "web-1",
            claim: format!("user:{id}:{role}"),
            name: name.to_owned(),
            ip: random_ip(),
            rank: Some(rank),
        }
    }

    pub fn scanner() -> Actor {
        Actor::service("scanner-1", "service:scanner")
    }

    pub fn pay() -> Actor {
        Actor::service("pay-1", "service:pay")
    }

    pub fn announcer() -> Actor {
        Actor::service("tgbot-1", "service:announcer")
    }

    pub fn service(key_id: &'static str, claim: &str) -> Actor {
        Actor {
            key_id,
            claim: claim.to_owned(),
            name: "-".to_owned(),
            ip: "-".to_owned(),
            rank: None,
        }
    }

    pub fn id(&self) -> String {
        self.claim.split(':').nth(1).unwrap_or_default().to_owned()
    }
}

#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }

    pub fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    pub fn text(&self) -> String {
        String::from_utf8(self.bytes.clone()).unwrap()
    }
}

pub struct Signing<'a> {
    pub method: Method,
    pub target: &'a str,
    pub actor: &'a Actor,
    pub body: Vec<u8>,
    pub timestamp: i64,
    pub nonce: String,
    pub traceparent: Option<String>,
    pub deadline: Option<String>,
    pub page: Option<String>,
    pub headers: Vec<(&'static str, String)>,
}

impl<'a> Signing<'a> {
    pub fn new(method: Method, target: &'a str, actor: &'a Actor, body: Vec<u8>) -> Signing<'a> {
        Signing {
            method,
            target,
            actor,
            body,
            timestamp: time::OffsetDateTime::now_utc().unix_timestamp(),
            nonce: b64url(&random_bytes::<16>()),
            traceparent: None,
            deadline: None,
            page: None,
            headers: Vec::new(),
        }
    }

    pub fn request(&self) -> Request<Body> {
        let (path, query) = self
            .target
            .split_once('?')
            .map_or((self.target, None), |(p, q)| (p, Some(q)));
        let canonical_query = parse_query(query)
            .map(|(canonical, _)| canonical)
            .unwrap_or_default();
        let timestamp = self.timestamp.to_string();
        let signed = Signed {
            method: self.method.as_str(),
            path,
            canonical_query: &canonical_query,
            timestamp: &timestamp,
            nonce: &self.nonce,
            key_id: self.actor.key_id,
            actor: &self.actor.claim,
            actor_name: &self.actor.name,
            client_ip: &self.actor.ip,
            page: self.page.as_deref(),
        };
        let key = match self.actor.key_id {
            "web-1" => WEB_KEY,
            "pay-1" => PAY_KEY,
            "tgbot-1" => TGBOT_KEY,
            "cards-1" => CARDS_KEY,
            _ => SCANNER_KEY,
        };
        let signature = signed.sign(&secret(key), &self.body);
        let mut builder = Request::builder()
            .method(self.method.clone())
            .uri(self.target)
            .header("x-doxland-key-id", self.actor.key_id)
            .header("x-doxland-timestamp", &timestamp)
            .header("x-doxland-nonce", &self.nonce)
            .header("x-doxland-actor", &self.actor.claim)
            .header("x-doxland-actor-name", &self.actor.name)
            .header("x-doxland-client-ip", &self.actor.ip)
            .header("x-doxland-signature", signature);
        if !self.body.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        if let Some(traceparent) = &self.traceparent {
            builder = builder.header("traceparent", traceparent);
        }
        if let Some(deadline) = &self.deadline {
            builder = builder.header("x-doxland-deadline", deadline);
        }
        if let Some(page) = &self.page {
            builder = builder.header("x-doxland-page", page);
        }
        for (name, value) in &self.headers {
            builder = builder.header(*name, value);
        }
        let mut request = builder.body(Body::from(self.body.clone())).unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
            "127.0.0.1:40001".parse().unwrap(),
        ));
        request
    }
}

pub fn internal_listener() -> Listener {
    Listener::new("internal", internal::CONCURRENCY, Trust::Loopback)
}

pub fn public_listener() -> Listener {
    Listener::new(
        "public",
        public::CONCURRENCY,
        Trust::proxies(&["127.0.0.1/32".parse().unwrap()]),
    )
}

pub struct Harness {
    pub state: AppState,
    pub internal: Router,
    pub public: Router,
    pub pool: PgPool,
    ranked: Mutex<HashSet<String>>,
    setup: Store,
    _blobs: TempDir,
}

pub struct Faults {
    pub valkey: Proxy,
    pub database: Proxy,
}

static VALKEY_CONNECTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

fn valkey_url() -> String {
    std::env::var("DOXLAND_CORE_TEST_VALKEY_URL").expect("DOXLAND_CORE_TEST_VALKEY_URL")
}

pub async fn keys() -> doxland_store::Keys {
    doxland_store::Keys::new(crate::testkeyd::keyd().await)
}

impl Harness {
    async fn build(store: Store, pool: PgPool, url: String, blobs: TempDir) -> Harness {
        Harness::build_with(store, pool, url, blobs, Slots::default(), true).await
    }

    async fn build_with(
        store: Store,
        pool: PgPool,
        url: String,
        blobs: TempDir,
        slots: Slots,
        messages_on: bool,
    ) -> Harness {
        let setup = Store::from_pool(pool.clone(), blobs.path(), keys().await);
        let prefix = format!("doxland:core:test:{}:", Uuid::now_v7().simple());
        let valkey = {
            let _permit = VALKEY_CONNECTS.acquire().await.unwrap();
            let valkey = Valkey::connect(&SecretString::new(url), &prefix)
                .await
                .unwrap();
            valkey.ping().await.unwrap();
            valkey
        };
        let settings = Settings {
            secrets: secrets(),
            public_base_url: BASE_URL.to_owned(),
            onion_base_url: Some(ONION_BASE_URL.to_owned()),
            trusted_proxies: vec!["127.0.0.1/32".parse().unwrap()],
            blob_dir: blobs.path().to_path_buf(),
            cache_mb: 16,
            page_free_calls: doxland_core::pages::FREE_CALLS_DEFAULT,
            media: doxland_core::media::MediaConfig::default(),
            crew_reserved: std::sync::Arc::from(Vec::<String>::new()),
            messages_on,
        };
        let state = AppState::new(store, valkey, settings, slots);
        Harness {
            internal: internal::router(&state, internal_listener()),
            public: public::router(&state, public_listener()),
            state,
            pool,
            ranked: Mutex::new(HashSet::new()),
            setup,
            _blobs: blobs,
        }
    }

    pub async fn new(pool: PgPool) -> Harness {
        let blobs = tempfile::tempdir().unwrap();
        let store = Store::from_pool(pool.clone(), blobs.path(), keys().await);
        store.migrate().await.unwrap();
        Harness::build(store, pool, valkey_url(), blobs).await
    }

    pub async fn with_keys(pool: PgPool, keys: doxland_store::Keys) -> Harness {
        let blobs = tempfile::tempdir().unwrap();
        let store = Store::from_pool(pool.clone(), blobs.path(), keys);
        store.migrate().await.unwrap();
        Harness::build(store, pool, valkey_url(), blobs).await
    }

    pub async fn with_slots(pool: PgPool, slots: Slots) -> Harness {
        let blobs = tempfile::tempdir().unwrap();
        let store = Store::from_pool(pool.clone(), blobs.path(), keys().await);
        store.migrate().await.unwrap();
        Harness::build_with(store, pool, valkey_url(), blobs, slots, true).await
    }

    pub async fn messages_off(pool: PgPool) -> Harness {
        let blobs = tempfile::tempdir().unwrap();
        let store = Store::from_pool(pool.clone(), blobs.path(), keys().await);
        store.migrate().await.unwrap();
        Harness::build_with(store, pool, valkey_url(), blobs, Slots::default(), false).await
    }

    pub async fn with_connections(pool: PgPool, max: u32) -> Harness {
        let blobs = tempfile::tempdir().unwrap();
        Store::from_pool(pool.clone(), blobs.path(), keys().await)
            .migrate()
            .await
            .unwrap();
        let small = sqlx::postgres::PgPoolOptions::new()
            .max_connections(max)
            .acquire_timeout(std::time::Duration::from_secs(2))
            .connect_lazy_with((*pool.connect_options()).clone());
        Harness::build(
            Store::from_pool(small, blobs.path(), keys().await),
            pool,
            valkey_url(),
            blobs,
        )
        .await
    }

    pub async fn with_faults(pool: PgPool) -> (Harness, Faults) {
        let blobs = tempfile::tempdir().unwrap();
        Store::from_pool(pool.clone(), blobs.path(), keys().await)
            .migrate()
            .await
            .unwrap();
        let options = (*pool.connect_options()).clone();
        let database = Proxy::start(
            format!("{}:{}", options.get_host(), options.get_port())
                .parse()
                .unwrap(),
        )
        .await;
        let proxied = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(std::time::Duration::from_secs(1))
            .connect_lazy_with(options.host("127.0.0.1").port(database.addr.port()));
        let (target, head, tail) = target_of(&valkey_url());
        let valkey = Proxy::start(target).await;
        let url = format!("{head}{}{tail}", valkey.addr);
        let harness = Harness::build(
            Store::from_pool(proxied, blobs.path(), keys().await),
            pool,
            url,
            blobs,
        )
        .await;
        (harness, Faults { valkey, database })
    }

    pub async fn behind_gate(pool: PgPool) -> (Harness, crate::proxy::Gate) {
        let blobs = tempfile::tempdir().unwrap();
        Store::from_pool(pool.clone(), blobs.path(), keys().await)
            .migrate()
            .await
            .unwrap();
        let options = (*pool.connect_options()).clone();
        let gate = crate::proxy::Gate::start(
            format!("{}:{}", options.get_host(), options.get_port())
                .parse()
                .unwrap(),
        )
        .await;
        let gated = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(std::time::Duration::from_secs(2))
            .connect_lazy_with(options.host("127.0.0.1").port(gate.addr.port()));
        let harness = Harness::build(
            Store::from_pool(gated, blobs.path(), keys().await),
            pool,
            valkey_url(),
            blobs,
        )
        .await;
        (harness, gate)
    }

    pub async fn send(router: &Router, request: Request<Body>) -> Reply {
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec();
        Reply {
            status,
            headers,
            bytes,
        }
    }

    pub async fn signed(&self, signing: &Signing<'_>) -> Reply {
        self.settle(signing.actor).await;
        Harness::send(&self.internal, signing.request()).await
    }

    async fn settle(&self, actor: &Actor) {
        let Some(rank) = actor.rank.filter(|rank| *rank != Rank::None) else {
            return;
        };
        let id = actor.id();
        if !self.ranked.lock().unwrap().insert(id.clone()) {
            return;
        }
        self.set_rank(UserId(Uuid::parse_str(&id).unwrap()), rank)
            .await;
    }

    pub async fn set_rank(&self, user: UserId, rank: Rank) {
        let applied = self
            .setup
            .apply_rank_push(&RankPush {
                user,
                rank,
                version: RANK_VERSIONS.fetch_add(1, Ordering::Relaxed),
                changed_at: time::OffsetDateTime::now_utc(),
            })
            .await
            .unwrap();
        assert!(applied.applied);
        self.state.ranks.invalidate(user).await;
    }

    pub async fn get(&self, target: &str, actor: &Actor) -> Reply {
        self.signed(&Signing::new(Method::GET, target, actor, Vec::new()))
            .await
    }

    pub async fn put(&self, target: &str, actor: &Actor, body: &Value) -> Reply {
        self.signed(&Signing::new(
            Method::PUT,
            target,
            actor,
            serde_json::to_vec(body).unwrap(),
        ))
        .await
    }

    pub async fn post(&self, target: &str, actor: &Actor, body: &Value) -> Reply {
        self.signed(&Signing::new(
            Method::POST,
            target,
            actor,
            serde_json::to_vec(body).unwrap(),
        ))
        .await
    }

    pub async fn public(
        &self,
        method: Method,
        target: &str,
        client_ip: &str,
        key: Option<&str>,
        body: Option<&Value>,
    ) -> Reply {
        let mut builder = Request::builder()
            .method(method)
            .uri(target)
            .header("x-forwarded-for", client_ip);
        if let Some(key) = key {
            builder = builder.header("authorization", format!("Bearer {key}"));
        }
        let payload = match body {
            Some(value) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(value).unwrap()
            }
            None => Vec::new(),
        };
        let mut request = builder.body(Body::from(payload)).unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
            "127.0.0.1:40000".parse().unwrap(),
        ));
        Harness::send(&self.public, request).await
    }

    pub async fn public_with(&self, method: Method, target: &str, extra: &[(&str, &str)]) -> Reply {
        let mut builder = Request::builder()
            .method(method)
            .uri(target)
            .header("x-forwarded-for", random_ip());
        for (name, value) in extra {
            builder = builder.header(*name, *value);
        }
        let mut request = builder.body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
            "127.0.0.1:40000".parse().unwrap(),
        ));
        Harness::send(&self.public, request).await
    }

    pub async fn create(&self, actor: &Actor, overrides: &Value) -> Reply {
        self.post("/internal/v1/pastes", actor, &internal_body(overrides))
            .await
    }

    pub async fn create_ok(&self, actor: &Actor, overrides: &Value) -> Value {
        let reply = self.create(actor, overrides).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
        reply.json()
    }
}

pub fn paste_body(overrides: &Value) -> Value {
    let mut body = json!({
        "title": "hello world",
        "content": "print(1)\n",
        "syntax": "python",
        "expiry": "1w",
        "visibility": "public",
        "burn_after_read": false,
        "password": null,
        "encrypted": false,
        "comments_enabled": true,
        "pow": null
    });
    if let (Some(target), Some(source)) = (body.as_object_mut(), overrides.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    protected(&mut body);
    body
}

pub fn implied_display(body: &Value) -> &'static str {
    match (body["encrypted"].as_bool(), body["syntax"].as_str()) {
        (Some(true), _) => "auto",
        (_, Some("text")) => "text",
        _ => "code",
    }
}

pub fn protected(body: &mut Value) {
    let public = body["visibility"] == "public";
    let ephemeral = body["burn_after_read"] == true || !body["max_views"].is_null();
    let Some(target) = body.as_object_mut() else {
        return;
    };
    if target
        .get("password")
        .is_some_and(|password| !password.is_null())
    {
        return;
    }
    if target.get("encrypted") == Some(&Value::Bool(false)) && (!public || ephemeral) {
        let content = target["content"].as_str().unwrap_or_default().to_owned();
        let seed = content
            .bytes()
            .fold(7u8, |acc, b| acc.wrapping_mul(31).wrapping_add(b));
        let (_, envelope) = sealed_envelope(seed, &content, None);
        target.insert("content".to_owned(), Value::from(envelope));
        target.insert("encrypted".to_owned(), Value::Bool(true));
        target.insert("title".to_owned(), Value::from(""));
        target.insert("syntax".to_owned(), Value::from("text"));
        target.remove("display");
    }
    if target.get("encrypted") == Some(&Value::Bool(true)) && public {
        target.insert("visibility".to_owned(), Value::from("unlisted"));
    }
}

pub fn internal_body(overrides: &Value) -> Value {
    let mut body = paste_body(&json!({
        "idempotency_key": null,
        "max_views": null,
        "fork_of": null,
        "e2e": null
    }));
    if let (Some(target), Some(source)) = (body.as_object_mut(), overrides.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    protected(&mut body);
    if body.get("display").is_none() {
        let display = implied_display(&body);
        if let Some(target) = body.as_object_mut() {
            target.insert("display".to_owned(), Value::from(display));
        }
    }
    body
}

pub fn solve(challenge: &str, bits: u8) -> String {
    (0..u64::MAX)
        .map(|n| n.to_string())
        .find(|nonce| {
            let digest = sha256(format!("{challenge}:{nonce}").as_bytes());
            doxland_core::pow::leading_zero_bits(&digest) >= u32::from(bits)
        })
        .unwrap()
}

pub fn sealed_envelope(seed: u8, content: &str, previous: Option<&[u8]>) -> (Vec<u8>, String) {
    let master = doxland_e2e::MasterKey::new(zeroize::Zeroizing::new([seed; 32]));
    let key =
        doxland_e2e::PasteKey::create(&doxland_e2e::Protection::Key(&master), [seed ^ 0x55; 32])
            .unwrap();
    let mut envelope_salt = [seed; 32];
    envelope_salt[0] = previous.map_or(0xa0, |bytes| bytes[0] ^ 0x5a);
    let bytes = key
        .seal(
            &doxland_e2e::PasteInput {
                content,
                title: "sealed",
                syntax: "text",
                expires_at: 0,
                burn_after_read: false,
            },
            previous,
            &doxland_e2e::EnvelopeRandom {
                envelope_salt,
                nonce_prefix: [seed; 7],
            },
        )
        .unwrap();
    let armored = doxland_e2e::armor(&bytes);
    (bytes, armored)
}

pub fn header(reply: &Reply, name: &str) -> String {
    reply
        .headers
        .get(name)
        .map(|value: &HeaderValue| value.to_str().unwrap().to_owned())
        .unwrap_or_default()
}

fn span_text(span: &Value) -> String {
    let parts = span.as_array().unwrap();
    match parts[0].as_str().unwrap() {
        "x" => char::from_u32(u32::from_str_radix(parts[1].as_str().unwrap(), 16).unwrap())
            .unwrap()
            .to_string(),
        _ => parts[1].as_str().unwrap().to_owned(),
    }
}

fn line_text(line: &Value) -> String {
    line.as_array().unwrap().iter().map(span_text).collect()
}

pub fn document_of(content: &Value) -> &Value {
    assert_eq!(content["mode"], "document", "{content}");
    assert_eq!(content["view"], content["document"]["view"]);
    &content["document"]
}

pub fn shown_lines(content: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for block in document_of(content)["blocks"].as_array().unwrap() {
        if let Some(lines) = block["lines"].as_array() {
            out.extend(lines.iter().map(line_text));
        } else if let Some(items) = block["items"].as_array() {
            for item in items {
                out.extend(item["lines"].as_array().unwrap().iter().map(line_text));
            }
        } else if let Some(spans) = block.get("spans") {
            out.push(line_text(spans));
        }
    }
    out
}
