use doxland_media::Variant;
use doxland_store::media::{self, NewUpload, Refusal, UploadMode, UploadPurpose};
use doxland_store::{StoreError, Tier};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{env, owner};

const CHUNK: u64 = 1_048_576;

fn protected(user: doxland_store::UserId, declared: u64, att: u8, variant: Variant) -> NewUpload {
    NewUpload {
        user,
        purpose: UploadPurpose::PastePhoto,
        mode: UploadMode::E2e,
        declared_bytes: declared,
        att_id: Some([att; 16]),
        variant: Some(variant),
        orientation: None,
    }
}

fn public(user: doxland_store::UserId, declared: u64) -> NewUpload {
    NewUpload {
        user,
        purpose: UploadPurpose::PastePhoto,
        mode: UploadMode::Public,
        declared_bytes: declared,
        att_id: None,
        variant: None,
        orientation: Some(6),
    }
}

fn refusal(error: &StoreError) -> Option<Refusal> {
    match error {
        StoreError::Media(media::Error::Refused(refusal)) => Some(*refusal),
        _ => None,
    }
}

#[sqlx::test(migrations = false)]
async fn media_upload_ranges_tokens_and_resends_are_checked(pool: PgPool) {
    let env = env(pool).await;
    let media = env.store.media();
    let alice = owner("alice_uploads");
    let limits = media.limits(alice.id, Tier::User).await.unwrap();
    let total = CHUNK + 4_000;
    let staged = media
        .start_upload(&public(alice.id, total), &limits)
        .await
        .unwrap();
    assert_eq!(staged.chunk, usize::try_from(CHUNK).unwrap());
    assert!(staged.expires_at > OffsetDateTime::now_utc() + Duration::hours(23));
    let first: Vec<u8> = (0..CHUNK).map(|n| u8::try_from(n % 251).unwrap()).collect();
    let second = vec![0x5Au8; 4_000];
    let tail = media
        .append_chunk(staged.id, &staged.token, CHUNK, total, &second)
        .await
        .unwrap();
    assert_eq!(tail.state, "receiving");
    assert_eq!(tail.received, [(CHUNK, total)]);
    let again = media
        .append_chunk(staged.id, &staged.token, CHUNK, total, &second)
        .await
        .unwrap();
    assert_eq!(again, tail);
    let changed = media
        .append_chunk(staged.id, &staged.token, CHUNK, total, &vec![0x5Bu8; 4_000])
        .await
        .unwrap_err();
    assert_eq!(refusal(&changed), Some(Refusal::UploadRange));
    let off_grid = media
        .append_chunk(staged.id, &staged.token, 10, total, &first)
        .await
        .unwrap_err();
    assert_eq!(refusal(&off_grid), Some(Refusal::UploadRange));
    let wrong_total = media
        .append_chunk(staged.id, &staged.token, 0, total + 1, &first)
        .await
        .unwrap_err();
    assert_eq!(refusal(&wrong_total), Some(Refusal::UploadRange));
    let short = media
        .append_chunk(staged.id, &staged.token, 0, total, &first[1..])
        .await
        .unwrap_err();
    assert_eq!(refusal(&short), Some(Refusal::UploadRange));
    let stranger = [7u8; 32];
    assert!(matches!(
        media
            .append_chunk(staged.id, &stranger, 0, total, &first)
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        media.upload_status(staged.id, &stranger).await,
        Err(StoreError::NotFound)
    ));
    let done = media
        .append_chunk(staged.id, &staged.token, 0, total, &first)
        .await
        .unwrap();
    assert_eq!(done.state, "processing");
    assert_eq!(done.received, [(0, total)]);
    let late = media
        .append_chunk(staged.id, &staged.token, 0, total, &first)
        .await
        .unwrap();
    assert_eq!(late.state, "processing");
    let claimed = media.claim_processing(4).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].orientation, 6);
    assert_eq!(claimed[0].input.len(), usize::try_from(total).unwrap());
    assert_eq!(&claimed[0].input[..first.len()], first.as_slice());
    assert_eq!(&claimed[0].input[first.len()..], second.as_slice());
    assert!(media.claim_processing(4).await.unwrap().is_empty());
    media.processed(&claimed[0], Err("decode")).await.unwrap();
    let failed = media.upload_status(staged.id, &staged.token).await.unwrap();
    assert_eq!(
        (failed.state, failed.failure.as_deref()),
        ("failed", Some("decode"))
    );
    let chunk_files: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_sweep WHERE kind = 'chunk' AND due_at <= now()",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!(chunk_files, 2);
    assert_eq!(
        media
            .sweep_files(OffsetDateTime::now_utc(), 100)
            .await
            .unwrap(),
        2
    );
    let left: Vec<std::path::PathBuf> = walk(&env.dir.path().join("media"));
    assert!(
        left.iter()
            .all(|path| path.extension().is_none_or(|ext| ext != "dxu")),
        "{left:?}"
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[sqlx::test(migrations = false)]
async fn media_protected_uploads_must_carry_a_valid_envelope(pool: PgPool) {
    let env = env(pool).await;
    let media = env.store.media();
    let bob = owner("bob_uploads");
    let limits = media.limits(bob.id, Tier::User).await.unwrap();
    let staged = media
        .start_upload(&protected(bob.id, 5_000, 9, Variant::Display), &limits)
        .await
        .unwrap();
    let noise = vec![0x44u8; 5_000];
    let refused = media
        .append_chunk(staged.id, &staged.token, 0, 5_000, &noise)
        .await
        .unwrap();
    assert_eq!(
        (refused.state, refused.failure.as_deref()),
        ("failed", Some("format"))
    );
    let invalid = [
        protected(bob.id, 5_000, 0, Variant::Display),
        protected(bob.id, 13_000_000, 9, Variant::Full),
        protected(bob.id, 0, 9, Variant::Thumb),
        NewUpload {
            orientation: Some(1),
            ..protected(bob.id, 5_000, 9, Variant::Thumb)
        },
        NewUpload {
            purpose: UploadPurpose::MessagePhoto,
            ..public(bob.id, 5_000)
        },
        NewUpload {
            orientation: Some(9),
            ..public(bob.id, 5_000)
        },
        public(bob.id, 21 * CHUNK),
    ];
    for case in &invalid {
        assert!(
            matches!(
                media.start_upload(case, &limits).await,
                Err(StoreError::Field { .. })
            ),
            "{case:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn media_daily_limits_and_discards_follow_the_quota(pool: PgPool) {
    let env = env(pool).await;
    let media = env.store.media();
    let carol = owner("carol_uploads");
    let limits = media.limits(carol.id, Tier::User).await.unwrap();
    assert!(limits.new_account);
    assert_eq!(limits.photos_day, 10);
    let mut started = Vec::new();
    for _ in 0..10 {
        started.push(
            media
                .start_upload(&public(carol.id, 1_000), &limits)
                .await
                .unwrap(),
        );
    }
    let over = media
        .start_upload(&public(carol.id, 1_000), &limits)
        .await
        .unwrap_err();
    let StoreError::Media(media::Error::Limit { resets }) = over else {
        panic!("{over:?}");
    };
    assert!(resets > OffsetDateTime::now_utc());
    let usage = media.usage(carol.id, &limits).await.unwrap();
    assert_eq!(
        (usage.photos_today, usage.photos_left, usage.bytes_today),
        (10, 0, 10_000)
    );
    media.discard_upload(started[0].id, carol.id).await.unwrap();
    assert!(matches!(
        media.discard_upload(started[0].id, carol.id).await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        media
            .discard_upload(started[1].id, owner("dave_uploads").id)
            .await,
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        media.upload_status(started[0].id, &started[0].token).await,
        Err(StoreError::NotFound)
    ));
    let guest = doxland_store::media::PhotoLimits::for_tier(Tier::Guest, false);
    assert!(
        media
            .start_upload(&public(carol.id, 1_000), &guest)
            .await
            .is_err()
    );
    let report = media
        .expire(OffsetDateTime::now_utc() + Duration::hours(25), 100)
        .await
        .unwrap();
    assert_eq!(report.uploads, 9);
    let expired = media
        .upload_status(started[1].id, &started[1].token)
        .await
        .unwrap();
    assert_eq!(expired.state, "expired");
    let late = media
        .append_chunk(started[1].id, &started[1].token, 0, 1_000, &[1u8; 1_000])
        .await
        .unwrap_err();
    assert_eq!(refusal(&late), Some(Refusal::UploadExpired));
    let pruned = media
        .expire(OffsetDateTime::now_utc() + Duration::hours(50), 100)
        .await
        .unwrap();
    assert_eq!(pruned.pruned, 10);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM staged_uploads")
        .fetch_one(&env.pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}
