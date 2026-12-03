use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use doxland_keyd::server::{self, Auth, Listener, Role};
use doxland_keyd::sys::Arena;
use doxland_keyd::{cli, ctl, files};
use doxland_seal::Principal;
use doxland_seal::client::{Keyd, KeydConfig};
use doxland_seal::proto::{Op, RekeyMethods};
use doxland_seal::{Domain, PurposeKeyId};
use doxland_store::{
    IpHash, Keys, NewIdempotency, NewReport, PasteMeta, ReportReason, ReportTarget, Reporter,
    ReviewTokenInput, SearchPageRequest, Store, Visibility,
};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::common::{elite, env, moderator, owned, paste, protect};

const SCOPE: &str = "ip:00112233445566778899aabbccddeeff";

struct Rotating {
    socket: PathBuf,
    admin: PathBuf,
    _dir: tempfile::TempDir,
    _wake: OwnedFd,
}

static ROTATING: OnceLock<Rotating> = OnceLock::new();

fn start() -> Rotating {
    let dir = tempfile::tempdir().unwrap();
    let mut printed = Vec::new();
    cli::create(
        dir.path(),
        RekeyMethods {
            passphrase: false,
            shares: Some((1, 1)),
        },
        (65_536, 2),
        &mut printed,
    )
    .unwrap();
    let share = String::from_utf8(printed).unwrap().trim().to_owned();
    let socket = dir.path().join("core.sock");
    let admin = dir.path().join("admin.sock");
    let listeners = vec![
        Listener {
            fd: OwnedFd::from(UnixListener::bind(&socket).unwrap()),
            role: Role::Service(Some(Principal::Core)),
        },
        Listener {
            fd: OwnedFd::from(UnixListener::bind(&admin).unwrap()),
            role: Role::Admin,
        },
    ];
    let (keep, wake) = server::wake_pair().unwrap();
    let path = files::keyring_path(dir.path());
    let uid = rustix::process::getuid().as_raw();
    std::thread::spawn(move || {
        let arena = Arena::new(2 * server::CONNECTIONS_MAX, false).unwrap();
        let file = files::read_keyring(&path).unwrap();
        cli::run(arena, path, file, listeners, Auth::Qa { uid }, &wake, false)
    });
    let mut payload = vec![u8::try_from(share.len()).unwrap()];
    payload.extend_from_slice(share.as_bytes());
    ctl::call(&admin, Op::UnsealShare, &payload).unwrap();
    Rotating {
        socket,
        admin,
        _dir: dir,
        _wake: keep,
    }
}

fn rotating() -> &'static Rotating {
    ROTATING.get_or_init(start)
}

async fn isolated_store(pool: &PgPool, dir: &Path) -> Store {
    let keyd = Keyd::new(KeydConfig::new(rotating().socket.clone(), Principal::Core));
    assert!(keyd.hello().await.unwrap().unsealed);
    let store = Store::from_pool(pool.clone(), dir, Keys::new(keyd));
    store.migrate().await.unwrap();
    store
}

#[sqlx::test(migrations = false)]
async fn gaps_review_tokens_are_dxs1_records_under_the_report_key(pool: PgPool) {
    let env = env(pool).await;
    let alice = elite("alice_gaps", &env.store).await;
    let mut new = owned(protect(paste("CIPHERTEXTENVELOPE")), &alice);
    new.visibility = Visibility::Unlisted;
    new.e2e = Some(
        json!({"v": 2, "id": "A".repeat(43), "mode": "key"})
            .as_object()
            .cloned()
            .unwrap(),
    );
    let meta = env.store.create_paste(&new).await.unwrap();
    let token: Vec<u8> = (0..133u8).collect();
    let report_id = Uuid::now_v7();
    let created = env
        .store
        .create_report(&NewReport {
            target: ReportTarget::Paste(meta.id.clone()),
            reason: ReportReason::PersonalData,
            details: String::new(),
            reporter: Reporter::Anonymous(IpHash([4u8; 16])),
            review_token: Some(ReviewTokenInput {
                report_id,
                token: Zeroizing::new(token.clone()),
            }),
        })
        .await
        .unwrap();
    assert_eq!(created.id, report_id);
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT review_token_sealed FROM reports WHERE id = $1")
            .bind(report_id)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!((&stored[..4], stored.len()), (&b"DXS1"[..], 184));
    assert!(
        !stored
            .windows(16)
            .any(|w| token.windows(16).any(|t| t == w))
    );
    let revealed = env
        .store
        .reveal_review_token(report_id, &moderator())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revealed.as_slice(), token.as_slice());
    sqlx::query("DELETE FROM object_keys WHERE domain = $1 AND ref = $2")
        .bind(i16::from(Domain::REPORT.id()))
        .bind(report_id.hyphenated().to_string())
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(
        env.store
            .reveal_review_token(report_id, &moderator())
            .await
            .is_err()
    );
    for len in [68, 97, 134, 161] {
        let refused = env
            .store
            .create_report(&NewReport {
                target: ReportTarget::Paste(meta.id.clone()),
                reason: ReportReason::Spam,
                details: String::new(),
                reporter: Reporter::Anonymous(IpHash([u8::try_from(len).unwrap(); 16])),
                review_token: Some(ReviewTokenInput {
                    report_id: Uuid::now_v7(),
                    token: Zeroizing::new(vec![1; len]),
                }),
            })
            .await;
        assert!(refused.is_err(), "{len}");
    }
}

#[sqlx::test(migrations = false)]
async fn gaps_token_boxes_are_sealed_under_the_paste_key(pool: PgPool) {
    let env = env(pool).await;
    let mut tx = env.store.begin_idempotent(SCOPE, &[9; 32]).await.unwrap();
    let meta: PasteMeta = tx.create_paste(&paste("boxed token body")).await.unwrap();
    tx.commit(&NewIdempotency {
        fingerprint: [1; 32],
        paste_id: meta.id.clone(),
        response: json!({"paste": {"id": meta.id.as_str()}}),
        token_box: Some([0xA5; 32]),
    })
    .await
    .unwrap();
    let sealed: Vec<u8> =
        sqlx::query_scalar("SELECT token_box_sealed FROM idempotency_keys WHERE scope = $1")
            .bind(SCOPE)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!((&sealed[..4], sealed.len()), (&b"DXS1"[..], 111));
    assert!(!sealed.windows(8).any(|w| w == [0xA5; 8]));
    let mut again = env.store.begin_idempotent(SCOPE, &[9; 32]).await.unwrap();
    assert_eq!(
        again.existing().await.unwrap().unwrap().token_box,
        Some([0xA5; 32])
    );
    drop(again);
    sqlx::query("DELETE FROM object_keys WHERE domain = $1 AND ref = $2")
        .bind(i16::from(Domain::PASTE.id()))
        .bind(meta.id.as_str())
        .execute(&env.pool)
        .await
        .unwrap();
    let mut gone = env.store.begin_idempotent(SCOPE, &[9; 32]).await.unwrap();
    assert!(gone.existing().await.unwrap().is_none());
}

#[sqlx::test(migrations = false)]
async fn gaps_rewrap_moves_every_key_to_the_current_generation(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = isolated_store(&pool, dir.path()).await;
    let mut ids = Vec::new();
    for n in 0..5 {
        ids.push(
            store
                .create_paste(&paste(&format!("rewrap body {n}")))
                .await
                .unwrap()
                .id,
        );
    }
    let before = store.keys().keyd().hello().await.unwrap().current_gen;
    ctl::call(&rotating().admin, Op::KekRotate, &[]).unwrap();
    let current = store.keys().keyd().hello().await.unwrap().current_gen;
    assert_eq!(current, before + 1);
    let held = store.held_keys(current).await.unwrap();
    assert!(
        held.iter()
            .any(|row| row.generation == before && row.rows >= 5)
    );
    let mut moved = 0;
    let mut after = None;
    loop {
        let done = store.rewrap_keys(current, after.as_ref(), 2).await.unwrap();
        assert!(!done.busy);
        assert_eq!(done.failed, 0);
        moved += done.moved;
        match done.last {
            Some(last) => after = Some(last),
            None => break,
        }
    }
    assert!(moved >= 5);
    assert!(store.held_keys(current).await.unwrap().is_empty());
    let gens: Vec<i32> = sqlx::query_scalar("SELECT DISTINCT gen FROM object_keys")
        .fetch_all(&pool)
        .await
        .unwrap();
    let current_gen = i32::try_from(current).unwrap();
    assert!(!gens.is_empty() && gens.iter().all(|generation| *generation >= current_gen));
    let fresh = isolated_store(&pool, dir.path()).await;
    for id in &ids {
        let read = fresh.read_paste_content(id).await.unwrap();
        assert!(read.content.starts_with("rewrap body"));
    }
    store
        .keys()
        .keyd()
        .gen_usage(before, Domain::PASTE, 0)
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn gaps_rewrap_moves_past_keys_the_key_service_cannot_open(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = isolated_store(&pool, dir.path()).await;
    let mut ids = Vec::new();
    for n in 0..4 {
        ids.push(
            store
                .create_paste(&paste(&format!("past unopenable {n}")))
                .await
                .unwrap()
                .id,
        );
    }
    let before = store.keys().keyd().hello().await.unwrap().current_gen;
    let generation = i32::try_from(before).unwrap();
    for name in ["-unopenable-a", "-unopenable-b", "-unopenable-c"] {
        let mut wrapped = b"DXW1\x01".to_vec();
        wrapped.extend_from_slice(&generation.to_be_bytes());
        wrapped.resize(81, 0x5A);
        sqlx::query("INSERT INTO object_keys (domain, ref, gen, wrapped) VALUES ($1, $2, $3, $4)")
            .bind(i16::from(Domain::PASTE.id()))
            .bind(name)
            .bind(generation)
            .bind(wrapped)
            .execute(&pool)
            .await
            .unwrap();
    }
    ctl::call(&rotating().admin, Op::KekRotate, &[]).unwrap();
    let current = store.keys().keyd().hello().await.unwrap().current_gen;
    let (mut moved, mut failed, mut after) = (0, 0, None);
    loop {
        let done = store.rewrap_keys(current, after.as_ref(), 2).await.unwrap();
        assert!(!done.busy);
        moved += done.moved;
        failed += done.failed;
        match done.last {
            Some(last) => after = Some(last),
            None => break,
        }
    }
    assert!(moved >= 4);
    assert_eq!(failed, 3);
    let held: Vec<String> =
        sqlx::query_scalar("SELECT ref FROM object_keys WHERE gen < $1 ORDER BY ref")
            .bind(i32::try_from(current).unwrap())
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(held, ["-unopenable-a", "-unopenable-b", "-unopenable-c"]);
    let fresh = isolated_store(&pool, dir.path()).await;
    for id in &ids {
        let read = fresh.read_paste_content(id).await.unwrap();
        assert!(read.content.starts_with("past unopenable"));
    }
}

#[sqlx::test(migrations = false)]
async fn gaps_search_reindex_keeps_every_match_through_a_rotation(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let store = isolated_store(&pool, dir.path()).await;
    for (title, body) in [
        ("rust kernel guide", "rust kernel modules and drivers"),
        ("garden notes", "tomatoes need sun and water"),
        ("kernel panic", "a rust driver crashed the kernel"),
    ] {
        let mut new = paste(body);
        new.title = title.to_owned();
        store.create_paste(&new).await.unwrap();
    }
    let request = SearchPageRequest {
        after: None,
        limit: 10,
        as_of: OffsetDateTime::now_utc(),
    };
    let ids = |page: &doxland_store::SearchPage| {
        let mut out: Vec<String> = page
            .items
            .iter()
            .map(|hit| hit.meta.id.as_str().to_owned())
            .collect();
        out.sort();
        out
    };
    let before = ids(&store.search_v2("kernel", &request, None).await.unwrap());
    assert_eq!(before.len(), 2);
    ctl::call(
        &rotating().admin,
        Op::PurposeRotate,
        &[PurposeKeyId::CoreSearch.id()],
    )
    .unwrap();
    let rotated = isolated_store(&pool, dir.path()).await;
    let during = ids(&rotated.search_v2("kernel", &request, None).await.unwrap());
    assert_eq!(during, before);
    let versions = rotated.search_versions().await.unwrap();
    assert_eq!(versions.len(), 1);
    let old = versions[0].0;
    let mut rewritten = 0;
    loop {
        let done = rotated
            .reindex_search(2, Instant::now() + Duration::from_secs(8))
            .await
            .unwrap();
        assert_eq!(done.version, old + 1);
        rewritten += done.rewritten;
        if done.selected == 0 {
            break;
        }
    }
    assert_eq!(rewritten, 3);
    assert_eq!(rotated.search_versions().await.unwrap(), vec![(old + 1, 3)]);
    let after = ids(&rotated.search_v2("kernel", &request, None).await.unwrap());
    assert_eq!(after, before);
    let fuzzy = rotated.search_v2("kernl", &request, None).await.unwrap();
    assert!(!fuzzy.items.is_empty());
}
