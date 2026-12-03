use std::sync::atomic::{AtomicI64, Ordering};

use doxland_store::{
    Dir, Display, IntelObservations, IntelRow, IntelStats, IpHash, Kind, Lang, LineEndings,
    ModActor, NewPaste, Owner, PageRequest, PasteId, Rank, RankPush, Role, Script, SearchConfig,
    Store, TokenHash, UserId, Username, Visibility,
};
use rand::RngExt;
use sqlx::PgPool;
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

pub struct Env {
    pub store: Store,
    pub pool: PgPool,
    pub dir: TempDir,
}

pub async fn env(pool: PgPool) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::from_pool(pool.clone(), dir.path(), crate::keyd::store_keys().await);
    store.migrate().await.unwrap();
    Env { store, pool, dir }
}

static RANK_VERSIONS: AtomicI64 = AtomicI64::new(1);

pub fn week() -> OffsetDateTime {
    OffsetDateTime::now_utc() + Duration::days(7)
}

pub async fn grant(store: &Store, user: UserId, rank: Rank) {
    let applied = store
        .apply_rank_push(&RankPush {
            user,
            rank,
            version: RANK_VERSIONS.fetch_add(1, Ordering::Relaxed),
            changed_at: OffsetDateTime::now_utc(),
        })
        .await
        .unwrap();
    assert!(applied.applied);
}

pub async fn elite(name: &str, store: &Store) -> Owner {
    let found = owner(name);
    grant(store, found.id, Rank::Elite).await;
    found
}

pub async fn lasting(store: &Store, new: NewPaste) -> NewPaste {
    let keeper = elite("keeper_01", store).await;
    let mut kept = owned(new, &keeper);
    kept.expires_at = None;
    kept
}

pub fn paste(content: &str) -> NewPaste {
    NewPaste {
        id: PasteId::generate(),
        owner: None,
        title: "hello world".to_owned(),
        syntax: "text".to_owned(),
        display: Display::Auto,
        intel: None,
        search_config: SearchConfig::Simple,
        visibility: Visibility::Public,
        expires_at: Some(week()),
        burn_after_read: false,
        encrypted: false,
        comments_enabled: true,
        content: content.to_owned(),
        delete_token_hash: Some(TokenHash([7u8; 32])),
        creator_ip_hash: Some(IpHash([9u8; 16])),
        creator_ip: None,
        creator_api_key: None,
        searchable: true,
        syntax_detected: false,
        forked_from: None,
        max_views: None,
        e2e: None,
        photos: None,
        crew: None,
    }
}

pub fn intel(kind: Kind, lang: Lang, engine: u16) -> IntelRow {
    IntelRow {
        engine,
        kind,
        confidence: 90,
        lang,
        lang_confidence: if lang == Lang::Und { 0 } else { 95 },
        script: Script::Latn,
        dir: Dir::Ltr,
        code_lang: if kind == Kind::Code { "python" } else { "text" }.to_owned(),
        stats: IntelStats {
            bytes: 12,
            chars: 12,
            words: 2,
            lines: 1,
            cjk_chars: 0,
            reading_seconds: 1,
        },
        observations: IntelObservations {
            bom: false,
            line_endings: LineEndings::None,
            final_newline: false,
            tabs: 0,
            trailing_spaces: 0,
            invisible: 0,
            invisible_line: None,
            bidi: 0,
            bidi_line: None,
            controls: 0,
            controls_line: None,
        },
        degraded: None,
    }
}

pub fn analysed(mut paste: NewPaste, row: IntelRow, search_config: SearchConfig) -> NewPaste {
    if row.kind == Kind::Code {
        paste.syntax.clone_from(&row.code_lang);
        paste.syntax_detected = true;
    }
    paste.intel = Some(row);
    paste.search_config = search_config;
    paste
}

pub fn owner(name: &str) -> Owner {
    Owner {
        id: UserId(Uuid::now_v7()),
        name: Username::parse(name).unwrap(),
    }
}

pub fn owned(mut paste: NewPaste, owner: &Owner) -> NewPaste {
    paste.owner = Some(owner.clone());
    paste.delete_token_hash = None;
    paste
}

pub fn actor(name: &str, role: Role) -> ModActor {
    ModActor {
        id: UserId(Uuid::now_v7()),
        name: Username::parse(name).unwrap(),
        role,
        bulk_id: None,
    }
}

pub fn admin() -> ModActor {
    actor("root_admin", Role::Admin)
}

pub fn moderator() -> ModActor {
    actor("mod_one", Role::Moderator)
}

pub fn first_page(limit: u32) -> PageRequest {
    PageRequest { after: None, limit }
}

pub fn noise(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| char::from(b'a' + rng.random_range(0..26u8)))
        .collect()
}

pub async fn refcount(pool: &PgPool, hash: Option<doxland_store::BlobHash>) -> Option<i32> {
    sqlx::query_scalar("SELECT refcount FROM blobs WHERE hash = $1")
        .bind(hash.unwrap().0)
        .fetch_optional(pool)
        .await
        .unwrap()
}

pub fn protect(mut new: NewPaste) -> NewPaste {
    new.encrypted = true;
    new.title = String::new();
    new.syntax = "text".to_owned();
    new.display = Display::Auto;
    new.intel = None;
    new.search_config = SearchConfig::Simple;
    new.searchable = false;
    new.syntax_detected = false;
    new
}

pub fn unlisted(new: NewPaste) -> NewPaste {
    protect(NewPaste {
        visibility: Visibility::Unlisted,
        ..new
    })
}

pub fn sealed_blob_file(
    dir: &std::path::Path,
    hash: doxland_store::BlobHash,
) -> std::path::PathBuf {
    let hex = hash.to_hex();
    dir.join(&hex[0..2])
        .join(&hex[2..4])
        .join(format!("{hex}.dxs"))
}

pub async fn audit_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM mod_audit")
        .fetch_one(pool)
        .await
        .unwrap()
}

pub async fn outbox_types(pool: &PgPool, paste_id: &PasteId) -> Vec<String> {
    sqlx::query_scalar("SELECT event_type FROM outbox WHERE paste_id = $1 ORDER BY id")
        .bind(paste_id.as_str())
        .fetch_all(pool)
        .await
        .unwrap()
}
