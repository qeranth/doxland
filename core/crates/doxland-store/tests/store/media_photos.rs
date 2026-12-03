use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use doxland_media::{ContentType, Encoded, Transcoded, Variant};
use doxland_store::media::{
    self, Attachment, BlockSource, HoldReason, NewUpload, PhotoInput, PhotoLimits, PhotoState,
    PhotoView, Processed, Refusal, UploadMode, UploadPurpose, World,
};
use doxland_store::{Owner, PasteId, PasteMeta, Store, StoreError, Tier, Visibility};
use serde_json::Value;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::common::{admin, env, moderator, owned, owner, paste};

const VECTORS: &str = include_str!("../../../../../docs/vectors/e2e-v2.json");
const DISTANCE: u32 = 10;

fn image(content_type: ContentType, len: usize, seed: u8) -> Vec<u8> {
    let mut out = match content_type {
        ContentType::Jpeg => vec![0xFF, 0xD8, 0xFF, 0xE0],
        ContentType::Webp => b"RIFF\0\0\0\0WEBPVP8L".to_vec(),
    };
    let mut state = u32::from(seed).wrapping_mul(2_654_435_761) | 1;
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        out.push(state.to_le_bytes()[0]);
    }
    out
}

fn transcoded(digest: u8, phash: u64, doc_score: u16) -> Transcoded {
    let variant = |variant: Variant, width: u32, height: u32, len: usize| Encoded {
        variant,
        width,
        height,
        bytes: image(
            ContentType::Jpeg,
            len,
            digest.wrapping_add(u8::try_from(variant.db_code()).unwrap()),
        ),
    };
    Transcoded {
        content_type: ContentType::Jpeg,
        width: 3_000,
        height: 2_000,
        pixel_digest: [digest; 32],
        phash,
        doc_score,
        variants: vec![
            variant(Variant::Thumb, 320, 213, 9_000),
            variant(Variant::Medium, 800, 533, 30_000),
            variant(Variant::Display, 1_600, 1_067, 70_001),
            variant(Variant::Full, 3_000, 2_000, 140_000),
        ],
    }
}

async fn processed_upload(
    store: &Store,
    user: &Owner,
    limits: &PhotoLimits,
    done: Transcoded,
) -> (Uuid, Transcoded) {
    let media = store.media();
    let input = image(ContentType::Jpeg, 2_048, 1);
    let new = NewUpload {
        user: user.id,
        purpose: UploadPurpose::PastePhoto,
        mode: UploadMode::Public,
        declared_bytes: u64::try_from(input.len()).unwrap(),
        att_id: None,
        variant: None,
        orientation: Some(1),
    };
    let staged = media.start_upload(&new, limits).await.unwrap();
    let view = media
        .append_chunk(staged.id, &staged.token, 0, new.declared_bytes, &input)
        .await
        .unwrap();
    assert_eq!(view.state, "processing");
    let claimed = media.claim_processing(4).await.unwrap();
    let mine = claimed.iter().find(|item| item.id == staged.id).unwrap();
    let copy = Transcoded {
        variants: done.variants.clone(),
        ..done
    };
    media
        .processed(
            mine,
            Ok(Processed {
                transcoded: copy,
                phash_distance: DISTANCE,
                doc_threshold: 700,
            }),
        )
        .await
        .unwrap();
    (staged.id, done)
}

async fn bind(
    store: &Store,
    pool: &PgPool,
    paste: &PasteId,
    user: &Owner,
    revision: i32,
    input: &PhotoInput,
) -> Result<media::BindReport, StoreError> {
    let mut tx = pool.begin().await.unwrap();
    let report = media::bind_paste(store, &mut tx, paste, user.id, revision, input).await;
    if report.is_ok() {
        tx.commit().await.unwrap();
    }
    report
}

fn public_input(limits: PhotoLimits, items: Vec<Attachment>) -> PhotoInput {
    PhotoInput {
        world: World::Public,
        items,
        manifest: None,
        limits,
        phash_distance: DISTANCE,
    }
}

async fn public_paste(store: &Store, user: &Owner) -> PasteMeta {
    store
        .create_paste(&owned(paste("photos from the trip"), user))
        .await
        .unwrap()
}

fn items(view: Option<PhotoView>) -> Vec<media::PublicItem> {
    match view {
        Some(PhotoView::Public(items)) => items,
        other => panic!("{other:?}"),
    }
}

fn files_holding(dir: &std::path::Path, needle: &[u8]) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut found = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found += files_holding(&path, needle);
        } else if std::fs::read(&path)
            .unwrap()
            .windows(needle.len())
            .any(|window| window == needle)
        {
            found += 1;
        }
    }
    found
}

fn count_files(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() { count_files(&path) } else { 1 }
        })
        .sum()
}

#[sqlx::test(migrations = false)]
async fn media_public_photo_is_held_scanned_published_and_served(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let alice = owner("alice_photos");
    let limits = media.limits(alice.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &alice).await;
    let (upload, done) = processed_upload(
        store,
        &alice,
        &limits,
        transcoded(3, 0x0123_4567_89AB_CDEF, 10),
    )
    .await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload,
            alt: "  a red bike by the door ".to_owned(),
        }],
    );
    let report = bind(store, &env.pool, &meta.id, &alice, 1, &input)
        .await
        .unwrap();
    assert_eq!(
        (report.photo_count, report.added, report.removed),
        (0, 1, 0)
    );
    let outbox: Vec<String> =
        sqlx::query_scalar("SELECT event_type FROM outbox WHERE paste_id = $1 ORDER BY id")
            .bind(meta.id.as_str())
            .fetch_all(&env.pool)
            .await
            .unwrap();
    assert_eq!(outbox.last().map(String::as_str), Some("photo.created"));
    assert!(items(media.view(&meta.id, None, false).await.unwrap()).is_empty());
    let held = items(media.view(&meta.id, Some(alice.id), false).await.unwrap());
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].state, PhotoState::Pending);
    assert_eq!(held[0].alt, "a red bike by the door");
    assert_eq!(held[0].serve, None);
    assert_eq!(
        held[0].variants,
        [
            Variant::Thumb,
            Variant::Medium,
            Variant::Display,
            Variant::Full
        ]
    );
    assert_eq!((held[0].width, held[0].height), (3_000, 2_000));
    let display = &done.variants[2].bytes;
    assert_eq!(
        files_holding(&env.dir.path().join("media"), &display[..64]),
        0
    );
    let scanned = media.scanner_display(&meta.id, 0).await.unwrap();
    assert_eq!(scanned.bytes.as_slice(), display.as_slice());
    assert_eq!(scanned.content_type, Some(ContentType::Jpeg));
    let own = media
        .held(&meta.id, 0, Variant::Thumb, alice.id, false)
        .await
        .unwrap();
    assert_eq!(own.bytes.as_slice(), done.variants[0].bytes.as_slice());
    assert!(matches!(
        media
            .held(&meta.id, 0, Variant::Thumb, owner("eve_photos").id, false)
            .await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(
        media.verdict(&meta.id, 0, None, 0).await.unwrap().state,
        PhotoState::Pending
    );
    assert_eq!(
        media
            .reemit(OffsetDateTime::now_utc() + Duration::minutes(11), 50)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        media
            .reemit(OffsetDateTime::now_utc() + Duration::minutes(11), 50)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        media
            .verdict(&meta.id, 0, Some(true), 0)
            .await
            .unwrap()
            .state,
        PhotoState::Public
    );
    assert!(matches!(
        media.verdict(&meta.id, 0, Some(true), 0).await,
        Err(StoreError::Media(media::Error::Refused(Refusal::Stale)))
    ));
    assert_eq!(media.photo_count(&meta.id).await.unwrap(), 1);
    let shown = items(media.view(&meta.id, None, false).await.unwrap());
    let serve = shown[0].serve.unwrap();
    for (variant, expected) in [
        (Variant::Thumb, 0),
        (Variant::Medium, 1),
        (Variant::Display, 2),
        (Variant::Full, 3),
    ] {
        let (answered, served) = media.serve_public(&serve, variant).await.unwrap();
        assert_eq!(answered, variant);
        assert_eq!(
            served.bytes.as_slice(),
            done.variants[expected].bytes.as_slice()
        );
    }
    assert_eq!(
        shown[0]
            .sizes
            .iter()
            .map(|size| (size.variant, size.width, size.height))
            .collect::<Vec<_>>(),
        [
            (Variant::Thumb, 320, 213),
            (Variant::Medium, 800, 533),
            (Variant::Display, 1_600, 1_067),
            (Variant::Full, 3_000, 2_000)
        ]
    );
    assert!(matches!(
        media.serve_public(&[0u8; 16], Variant::Display).await,
        Err(StoreError::NotFound)
    ));
    let phash: Option<i64> = sqlx::query_scalar("SELECT phash FROM photos WHERE paste_id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(phash, Some(0x0123_4567_89AB_CDEF));
    let page = media.review_queue(None, 10).await.unwrap();
    assert!(page.items.is_empty());
}

#[sqlx::test(migrations = false)]
async fn media_photos_published_at_once_are_all_counted(pool: PgPool) {
    const PHASHES: [u64; 6] = [
        0x0000_0000_FFFF_FFFF,
        0xFFFF_FFFF_0000_0000,
        0x0F0F_0F0F_0F0F_0F0F,
        0xF0F0_F0F0_F0F0_F0F0,
        0x3333_3333_3333_3333,
        0xCCCC_CCCC_CCCC_CCCC,
    ];
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    for round in 0..3u8 {
        let alice = owner(&format!("alice_counts_{round}"));
        let limits = media.limits(alice.id, Tier::User).await.unwrap();
        let meta = public_paste(store, &alice).await;
        let mut items = Vec::new();
        for (position, phash) in PHASHES.iter().enumerate() {
            let digest = 40 + round * 10 + u8::try_from(position).unwrap();
            let (upload, _) =
                processed_upload(store, &alice, &limits, transcoded(digest, *phash, 10)).await;
            items.push(Attachment::NewPublic {
                position: u8::try_from(position).unwrap(),
                upload,
                alt: String::new(),
            });
        }
        let input = public_input(limits, items);
        bind(store, &env.pool, &meta.id, &alice, 1, &input)
            .await
            .unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        for position in 0..PHASHES.len() {
            let store = store.clone();
            let paste = meta.id.clone();
            tasks.spawn(async move {
                store
                    .media()
                    .verdict(&paste, i16::try_from(position).unwrap(), Some(true), 0)
                    .await
                    .unwrap()
                    .state
            });
        }
        while let Some(state) = tasks.join_next().await {
            assert_eq!(state.unwrap(), PhotoState::Public);
        }
        assert_eq!(
            media.photo_count(&meta.id).await.unwrap(),
            i16::try_from(PHASHES.len()).unwrap()
        );
    }
}

#[sqlx::test(migrations = false)]
async fn media_documents_wait_for_review_and_staff_decide(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let bob = owner("bob_photos");
    let limits = media.limits(bob.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &bob).await;
    let (first, _) = processed_upload(store, &bob, &limits, transcoded(4, 77, 900)).await;
    let (second, _) = processed_upload(store, &bob, &limits, transcoded(5, 78, 0)).await;
    let input = public_input(
        limits,
        vec![
            Attachment::NewPublic {
                position: 0,
                upload: first,
                alt: String::new(),
            },
            Attachment::NewPublic {
                position: 1,
                upload: second,
                alt: "receipt".to_owned(),
            },
        ],
    );
    bind(store, &env.pool, &meta.id, &bob, 1, &input)
        .await
        .unwrap();
    let held = items(media.view(&meta.id, Some(bob.id), false).await.unwrap());
    assert_eq!(held[0].hold_reason, Some(HoldReason::Document));
    assert_eq!(held[1].hold_reason, None);
    assert_eq!(
        media
            .verdict(&meta.id, 0, Some(true), 0)
            .await
            .unwrap()
            .state,
        PhotoState::Review
    );
    assert_eq!(
        media
            .verdict(&meta.id, 1, Some(true), 0)
            .await
            .unwrap()
            .state,
        PhotoState::Public
    );
    let page = media.review_queue(None, 10).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].position, 0);
    assert_eq!(page.items[0].variants.len(), 4);
    let staff = moderator();
    let state = media
        .decide(&meta.id, 0, true, "a travel photo, no document", &staff)
        .await
        .unwrap();
    assert_eq!(state, PhotoState::Public);
    assert_eq!(media.photo_count(&meta.id).await.unwrap(), 2);
    let mut tx = env.pool.begin().await.unwrap();
    assert_eq!(
        media::hold_personal_data(store, &mut tx, meta.id.as_str())
            .await
            .unwrap(),
        2
    );
    tx.commit().await.unwrap();
    assert_eq!(media.photo_count(&meta.id).await.unwrap(), 0);
    assert!(items(media.view(&meta.id, None, false).await.unwrap()).is_empty());
    let removed = media
        .decide(&meta.id, 1, false, "shows a home address", &staff)
        .await
        .unwrap();
    assert_eq!(removed, PhotoState::Removed);
    assert!(matches!(
        media.decide(&meta.id, 1, true, "again", &staff).await,
        Err(StoreError::Media(media::Error::Refused(Refusal::Stale)))
    ));
    let gone = items(media.view(&meta.id, Some(bob.id), false).await.unwrap());
    assert_eq!(gone[1].state, PhotoState::Removed);
    assert!(gone[1].variants.is_empty());
    assert!(gone[1].alt.is_empty());
    let audit: Vec<String> = sqlx::query_scalar("SELECT action FROM mod_audit ORDER BY seq")
        .fetch_all(&env.pool)
        .await
        .unwrap();
    assert_eq!(audit, ["photo.approve", "photo.remove"]);
    let user = owner("plain_user");
    let not_staff = doxland_store::ModActor {
        id: user.id,
        name: user.name,
        role: doxland_store::Role::User,
        bulk_id: None,
    };
    assert!(
        media
            .decide(&meta.id, 0, true, "x", &not_staff)
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn media_blocklist_closes_matches_and_refuses_lookalikes(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let carol = owner("carol_photos");
    let limits = media.limits(carol.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &carol).await;
    let (upload, _) = processed_upload(
        store,
        &carol,
        &limits,
        transcoded(6, 0xF0F0_F0F0_0F0F_0F0F, 0),
    )
    .await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload,
            alt: String::new(),
        }],
    );
    bind(store, &env.pool, &meta.id, &carol, 1, &input)
        .await
        .unwrap();
    media.verdict(&meta.id, 0, Some(true), 0).await.unwrap();
    assert_eq!(
        media
            .sweep_files(OffsetDateTime::now_utc(), 100)
            .await
            .unwrap(),
        5
    );
    let files_before = count_files(&env.dir.path().join("media"));
    assert_eq!(files_before, 4);
    let entry = media
        .block(
            &BlockSource::Photo {
                paste: meta.id.clone(),
                position: 0,
            },
            DISTANCE,
            "matches a reported image",
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(entry.blocked_photos, 1);
    let again = media
        .block(
            &BlockSource::Digest {
                pixel_digest: [6; 32],
                phash: 0xF0F0_F0F0_0F0F_0F0F,
            },
            DISTANCE,
            "same image",
            &admin(),
        )
        .await
        .unwrap();
    assert_eq!(
        (again.exact, again.perceptual, again.blocked_photos),
        (entry.exact, entry.perceptual, 0)
    );
    let closed = items(media.view(&meta.id, Some(carol.id), false).await.unwrap());
    assert_eq!(closed[0].state, PhotoState::Blocked);
    assert_eq!(media.photo_count(&meta.id).await.unwrap(), 0);
    assert_eq!(
        media
            .sweep_files(OffsetDateTime::now_utc(), 100)
            .await
            .unwrap(),
        4
    );
    assert_eq!(count_files(&env.dir.path().join("media")), 0);
    let keys: i64 = sqlx::query_scalar("SELECT count(*) FROM object_keys WHERE domain = 15")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(keys, 0);
    let (exact, _) = processed_upload(store, &carol, &limits, transcoded(6, 1, 0)).await;
    let (near, _) = processed_upload(
        store,
        &carol,
        &limits,
        transcoded(7, 0xF0F0_F0F0_0F0F_0F0E, 0),
    )
    .await;
    for id in [exact, near] {
        let failure: Option<String> =
            sqlx::query_scalar("SELECT failure FROM staged_uploads WHERE id = $1")
                .bind(id)
                .fetch_one(&env.pool)
                .await
                .unwrap();
        assert_eq!(failure.as_deref(), Some("blocked"));
    }
    let (fresh, _) = processed_upload(
        store,
        &carol,
        &limits,
        transcoded(8, 0x0F0F_0F0F_F0F0_F0F0, 0),
    )
    .await;
    let second = public_paste(store, &carol).await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload: fresh,
            alt: String::new(),
        }],
    );
    bind(store, &env.pool, &second.id, &carol, 1, &input)
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn media_child_safety_match_keeps_evidence_hides_and_suspends(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let dave = owner("dave_photos");
    let limits = media.limits(dave.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &dave).await;
    let (upload, _) = processed_upload(store, &dave, &limits, transcoded(9, 99, 0)).await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload,
            alt: String::new(),
        }],
    );
    bind(store, &env.pool, &meta.id, &dave, 1, &input)
        .await
        .unwrap();
    let outcome = media.verdict(&meta.id, 0, Some(false), 90).await.unwrap();
    assert_eq!(outcome.state, PhotoState::Blocked);
    let status: String = sqlx::query_scalar("SELECT status FROM pastes WHERE id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(status, "hidden");
    assert!(media.suspended(dave.id).await.unwrap());
    let refused = processed_upload_start(store, &dave, &limits)
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        StoreError::Media(media::Error::Refused(Refusal::Suspended))
    ));
    media
        .sweep_files(OffsetDateTime::now_utc(), 100)
        .await
        .unwrap();
    assert_eq!(count_files(&env.dir.path().join("media")), 4);
    let queue = media.review_queue(None, 10).await.unwrap();
    assert_eq!(queue.items.len(), 1);
    assert_eq!(queue.items[0].block_reason.as_deref(), Some("child_safety"));
    let early = media
        .expire(OffsetDateTime::now_utc() + Duration::days(89), 100)
        .await
        .unwrap();
    assert_eq!(early.holds, 0);
    let ended = media
        .expire(OffsetDateTime::now_utc() + Duration::days(91), 100)
        .await
        .unwrap();
    assert_eq!(ended.holds, 1);
    media
        .sweep_files(OffsetDateTime::now_utc(), 100)
        .await
        .unwrap();
    assert_eq!(count_files(&env.dir.path().join("media")), 0);
    assert!(
        !media
            .lift_suspension(dave.id, &moderator())
            .await
            .is_ok_and(|lifted| lifted)
    );
    assert!(media.lift_suspension(dave.id, &admin()).await.unwrap());
    assert!(!media.suspended(dave.id).await.unwrap());
}

async fn processed_upload_start(
    store: &Store,
    user: &Owner,
    limits: &PhotoLimits,
) -> Result<Uuid, StoreError> {
    let new = NewUpload {
        user: user.id,
        purpose: UploadPurpose::PastePhoto,
        mode: UploadMode::Public,
        declared_bytes: 1_000,
        att_id: None,
        variant: None,
        orientation: Some(1),
    };
    store
        .media()
        .start_upload(&new, limits)
        .await
        .map(|staged| staged.id)
}

#[sqlx::test(migrations = false)]
async fn media_edits_keep_reorder_and_drop_public_photos(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let erin = owner("erin_photos");
    let limits = media.limits(erin.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &erin).await;
    let (first, _) = processed_upload(store, &erin, &limits, transcoded(10, 1_000, 0)).await;
    let (second, second_done) =
        processed_upload(store, &erin, &limits, transcoded(11, 2_000, 0)).await;
    let input = public_input(
        limits,
        vec![
            Attachment::NewPublic {
                position: 0,
                upload: first,
                alt: "one".to_owned(),
            },
            Attachment::NewPublic {
                position: 1,
                upload: second,
                alt: "two".to_owned(),
            },
        ],
    );
    bind(store, &env.pool, &meta.id, &erin, 1, &input)
        .await
        .unwrap();
    assert!(
        bind(store, &env.pool, &meta.id, &erin, 2, &input)
            .await
            .is_err()
    );
    let before = items(media.view(&meta.id, Some(erin.id), false).await.unwrap());
    let usage = media.usage(erin.id, &limits).await.unwrap();
    assert_eq!(usage.bytes_total, 2 * (9_000 + 30_000 + 70_001 + 140_000));
    let keep = public_input(
        limits,
        vec![Attachment::Kept {
            att_id: before[1].att_id,
            position: 0,
            alt: Some("second, now first".to_owned()),
        }],
    );
    let report = bind(store, &env.pool, &meta.id, &erin, 2, &keep)
        .await
        .unwrap();
    assert_eq!((report.added, report.removed), (0, 1));
    let after = items(media.view(&meta.id, Some(erin.id), false).await.unwrap());
    assert_eq!(after.len(), 1);
    assert_eq!((after[0].att_id, after[0].position), (before[1].att_id, 0));
    assert_eq!(after[0].alt, "second, now first");
    assert_eq!(
        media
            .verdict(&meta.id, 0, Some(true), 0)
            .await
            .unwrap()
            .state,
        PhotoState::Public
    );
    let serve = items(media.view(&meta.id, None, false).await.unwrap())[0]
        .serve
        .unwrap();
    let (_, served) = media.serve_public(&serve, Variant::Display).await.unwrap();
    assert_eq!(
        served.bytes.as_slice(),
        second_done.variants[2].bytes.as_slice()
    );
    let usage = media.usage(erin.id, &limits).await.unwrap();
    assert_eq!(usage.bytes_total, 9_000 + 30_000 + 70_001 + 140_000);
    let stranger = owner("frank_photos");
    assert!(matches!(
        bind(
            store,
            &env.pool,
            &meta.id,
            &stranger,
            3,
            &public_input(limits, Vec::new())
        )
        .await,
        Err(StoreError::Field { .. })
    ));
    let bad_positions = public_input(
        limits,
        vec![Attachment::Kept {
            att_id: before[1].att_id,
            position: 1,
            alt: None,
        }],
    );
    assert!(
        bind(store, &env.pool, &meta.id, &erin, 3, &bad_positions)
            .await
            .is_err()
    );
    let cleared = bind(
        store,
        &env.pool,
        &meta.id,
        &erin,
        3,
        &public_input(limits, Vec::new()),
    )
    .await
    .unwrap();
    assert_eq!((cleared.photo_count, cleared.removed), (0, 1));
    assert_eq!(media.usage(erin.id, &limits).await.unwrap().bytes_total, 0);
}

struct VectorPhoto {
    att_id: [u8; 16],
    envelopes: Vec<(Variant, Vec<u8>)>,
}

fn vector_set() -> (Vec<VectorPhoto>, Vec<u8>) {
    let all: Value = serde_json::from_str(VECTORS).unwrap();
    let positive = &all["photos"]["positive"][0];
    let armored: Vec<Vec<u8>> = positive["envelopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            URL_SAFE_NO_PAD
                .decode(item["armored"].as_str().unwrap())
                .unwrap()
        })
        .collect();
    let mut photos = Vec::new();
    for photo in positive["photos"].as_array().unwrap() {
        let att_id: [u8; 16] = hex::decode(photo["att_id_hex"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let mut envelopes = Vec::new();
        for variant in photo["variants"].as_array().unwrap() {
            let wire = u8::try_from(variant["variant"].as_u64().unwrap()).unwrap();
            let header = hex::decode(variant["header_hex"].as_str().unwrap()).unwrap();
            let bytes = armored
                .iter()
                .find(|bytes| bytes.starts_with(&header))
                .unwrap()
                .clone();
            envelopes.push((Variant::from_wire_code(wire).unwrap(), bytes));
        }
        photos.push(VectorPhoto { att_id, envelopes });
    }
    let manifest = URL_SAFE_NO_PAD
        .decode(positive["manifest"]["armored"].as_str().unwrap())
        .unwrap();
    (photos, manifest)
}

async fn upload_envelope(
    store: &Store,
    user: &Owner,
    limits: &PhotoLimits,
    purpose: UploadPurpose,
    att_id: [u8; 16],
    variant: Variant,
    bytes: &[u8],
) -> Uuid {
    let media = store.media();
    let total = u64::try_from(bytes.len()).unwrap();
    let staged = media
        .start_upload(
            &NewUpload {
                user: user.id,
                purpose,
                mode: UploadMode::E2e,
                declared_bytes: total,
                att_id: Some(att_id),
                variant: Some(variant),
                orientation: None,
            },
            limits,
        )
        .await
        .unwrap();
    let view = media
        .append_chunk(staged.id, &staged.token, 0, total, bytes)
        .await
        .unwrap();
    assert_eq!((view.state, view.failure), ("complete", None));
    staged.id
}

#[sqlx::test(migrations = false)]
async fn media_protected_photos_bind_from_vectors_and_shred_with_the_paste(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let gina = owner("gina_photos");
    let limits = media.limits(gina.id, Tier::User).await.unwrap();
    let mut new = owned(paste("CIPHERTEXTENVELOPE"), &gina);
    new.title = String::new();
    new.encrypted = true;
    new.searchable = false;
    new.visibility = Visibility::Unlisted;
    let mut e2e = serde_json::Map::new();
    e2e.insert("v".to_owned(), Value::from(2));
    e2e.insert("id".to_owned(), Value::String("A".repeat(43)));
    e2e.insert("mode".to_owned(), Value::String("key".to_owned()));
    new.e2e = Some(e2e);
    let meta = store.create_paste(&new).await.unwrap();
    let (photos, manifest) = vector_set();
    let mut attachments = Vec::new();
    for (position, photo) in photos.iter().enumerate() {
        let mut uploads = Vec::new();
        for (variant, bytes) in &photo.envelopes {
            uploads.push(
                upload_envelope(
                    store,
                    &gina,
                    &limits,
                    UploadPurpose::PastePhoto,
                    photo.att_id,
                    *variant,
                    bytes,
                )
                .await,
            );
        }
        attachments.push(Attachment::NewProtected {
            att_id: photo.att_id,
            position: u8::try_from(position).unwrap(),
            uploads,
        });
    }
    let missing_manifest = PhotoInput {
        world: World::E2e,
        items: attachments.clone(),
        manifest: None,
        limits,
        phash_distance: DISTANCE,
    };
    assert!(
        bind(store, &env.pool, &meta.id, &gina, 1, &missing_manifest)
            .await
            .is_err()
    );
    let input = PhotoInput {
        manifest: Some(manifest.clone()),
        ..missing_manifest
    };
    let report = bind(store, &env.pool, &meta.id, &gina, 1, &input)
        .await
        .unwrap();
    assert_eq!((report.photo_count, report.added), (2, 2));
    let Some(PhotoView::Protected {
        manifest: stored,
        slots,
    }) = media.view(&meta.id, None, false).await.unwrap()
    else {
        panic!("protected view expected");
    };
    assert_eq!(stored.as_deref(), Some(manifest.as_slice()));
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[1].variants.len(), photos[1].envelopes.len());
    for photo in &photos {
        for (variant, bytes) in &photo.envelopes {
            let served = media
                .serve_protected(&meta.id, &photo.att_id, *variant)
                .await
                .unwrap();
            assert_eq!(served.bytes.as_slice(), bytes.as_slice());
            assert_eq!(served.content_type, None);
        }
    }
    assert_eq!(
        files_holding(
            &env.dir.path().join("media"),
            &photos[0].envelopes[1].1[..65]
        ),
        0
    );
    let replay = upload_envelope(
        store,
        &gina,
        &limits,
        UploadPurpose::PastePhoto,
        photos[0].att_id,
        Variant::Display,
        &photos[0].envelopes[1].1,
    )
    .await;
    let duplicate = PhotoInput {
        items: vec![
            Attachment::Kept {
                att_id: photos[0].att_id,
                position: 0,
                alt: None,
            },
            Attachment::NewProtected {
                att_id: photos[0].att_id,
                position: 1,
                uploads: vec![replay],
            },
        ],
        ..input.clone()
    };
    assert!(
        bind(store, &env.pool, &meta.id, &gina, 2, &duplicate)
            .await
            .is_err()
    );
    media.discard_upload(replay, gina.id).await.unwrap();
    media
        .sweep_files(OffsetDateTime::now_utc(), 100)
        .await
        .unwrap();
    let files = count_files(&env.dir.path().join("media"));
    assert_eq!(files, 6);
    let mut tx = env.pool.begin().await.unwrap();
    assert_eq!(
        media::shred_pastes(&mut tx, &[meta.id.as_str()])
            .await
            .unwrap(),
        2
    );
    tx.commit().await.unwrap();
    assert!(matches!(
        media
            .serve_protected(&meta.id, &photos[0].att_id, Variant::Display)
            .await,
        Err(StoreError::NotFound)
    ));
    media
        .sweep_files(OffsetDateTime::now_utc() + Duration::hours(2), 100)
        .await
        .unwrap();
    assert_eq!(count_files(&env.dir.path().join("media")), 0);
    let count: i16 = sqlx::query_scalar("SELECT photo_count FROM pastes WHERE id = $1")
        .bind(meta.id.as_str())
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = false)]
async fn media_owner_shred_removes_photos_and_open_uploads(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let hana = owner("hana_photos");
    let limits = media.limits(hana.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &hana).await;
    let (upload, _) = processed_upload(store, &hana, &limits, transcoded(12, 5, 0)).await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload,
            alt: String::new(),
        }],
    );
    bind(store, &env.pool, &meta.id, &hana, 1, &input)
        .await
        .unwrap();
    let open = processed_upload_start(store, &hana, &limits).await.unwrap();
    let mut tx = env.pool.begin().await.unwrap();
    assert_eq!(
        media::shred_owner(store, &mut tx, hana.id).await.unwrap(),
        1
    );
    tx.commit().await.unwrap();
    let state: String = sqlx::query_scalar("SELECT state FROM staged_uploads WHERE id = $1")
        .bind(open)
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(state, "discarded");
    let photos: i64 = sqlx::query_scalar("SELECT count(*) FROM photos")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(photos, 0);
    media
        .sweep_files(OffsetDateTime::now_utc() + Duration::hours(2), 100)
        .await
        .unwrap();
    assert_eq!(count_files(&env.dir.path().join("media")), 0);
}

#[sqlx::test(migrations = false)]
async fn media_small_public_photos_answer_their_thumb_with_the_display(pool: PgPool) {
    let env = env(pool).await;
    let store = &env.store;
    let media = store.media();
    let ada = owner("ada_small");
    let limits = media.limits(ada.id, Tier::User).await.unwrap();
    let meta = public_paste(store, &ada).await;
    let display = Encoded {
        variant: Variant::Display,
        width: 300,
        height: 200,
        bytes: image(ContentType::Jpeg, 6_000, 77),
    };
    let small = Transcoded {
        content_type: ContentType::Jpeg,
        width: 300,
        height: 200,
        pixel_digest: [7; 32],
        phash: 0x7777_0000_1111_2222,
        doc_score: 10,
        variants: vec![display.clone()],
    };
    let (upload, _) = processed_upload(store, &ada, &limits, small).await;
    let input = public_input(
        limits,
        vec![Attachment::NewPublic {
            position: 0,
            upload,
            alt: String::new(),
        }],
    );
    bind(store, &env.pool, &meta.id, &ada, 1, &input)
        .await
        .unwrap();
    media.verdict(&meta.id, 0, Some(true), 0).await.unwrap();
    let shown = items(media.view(&meta.id, None, false).await.unwrap());
    assert_eq!(shown[0].variants, [Variant::Display]);
    assert_eq!(
        shown[0]
            .sizes
            .iter()
            .map(|size| (size.variant, size.width, size.height))
            .collect::<Vec<_>>(),
        [(Variant::Display, 300, 200)]
    );
    let serve = shown[0].serve.unwrap();
    for asked in [Variant::Thumb, Variant::Display] {
        let (answered, served) = media.serve_public(&serve, asked).await.unwrap();
        assert_eq!(answered, Variant::Display);
        assert_eq!(served.bytes.as_slice(), display.bytes.as_slice());
    }
    for missing in [Variant::Medium, Variant::Full] {
        assert!(matches!(
            media.serve_public(&serve, missing).await,
            Err(StoreError::NotFound)
        ));
    }
}
