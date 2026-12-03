use std::fs;
use std::os::unix::fs::PermissionsExt;

use doxland_store::{BlobHash, NewPaste, PasteEdit, PasteId, StoreError, TombstoneReason, UserId};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};

use crate::common::{elite, env, noise, owned, paste, refcount, sealed_blob_file};

async fn storage_of(pool: &PgPool, hash: Option<BlobHash>) -> (String, bool, i32, bool) {
    sqlx::query_as(
        "SELECT storage, data IS NOT NULL, stored_bytes, sealed FROM blobs WHERE hash = $1",
    )
    .bind(hash.unwrap().0)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn stored_bytes(env: &crate::common::Env, hash: Option<BlobHash>) -> Vec<u8> {
    let (storage, _, _, _) = storage_of(&env.pool, hash).await;
    if storage == "inline" {
        sqlx::query_scalar("SELECT data FROM blobs WHERE hash = $1")
            .bind(hash.unwrap().0)
            .fetch_one(&env.pool)
            .await
            .unwrap()
    } else {
        fs::read(sealed_blob_file(env.dir.path(), hash.unwrap())).unwrap()
    }
}

async fn has_key(pool: &PgPool, id: &PasteId) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM object_keys WHERE domain = 1 AND ref = $1)")
        .bind(id.as_str())
        .fetch_one(pool)
        .await
        .unwrap()
}

fn content_edit(id: &PasteId, owner: UserId, base: i32, content: &str) -> PasteEdit {
    PasteEdit {
        paste_id: id.clone(),
        owner,
        base_revision: base,
        title: None,
        content: Some(content.to_owned()),
        syntax: None,
        display: None,
        intel: doxland_store::IntelChange::Keep,
        search_config: doxland_store::SearchConfig::Simple,
        visibility: None,
        expires_at: None,
        message: String::new(),
        e2e: None,
        photos: None,
        crew_entry: None,
    }
}

#[sqlx::test(migrations = false)]
async fn equal_content_in_two_pastes_gets_two_sealed_blobs(pool: PgPool) {
    let env = env(pool).await;
    let a = env.store.create_paste(&paste("same bytes")).await.unwrap();
    let b = env.store.create_paste(&paste("same bytes")).await.unwrap();
    assert_ne!(a.blob_hash, b.blob_hash);
    assert_ne!(a.blob_hash, Some(BlobHash::of(b"same bytes")));
    assert_eq!(refcount(&env.pool, a.blob_hash).await, Some(1));
    assert_eq!(refcount(&env.pool, b.blob_hash).await, Some(1));
    for meta in [&a, &b] {
        let (storage, has_data, _, sealed) = storage_of(&env.pool, meta.blob_hash).await;
        assert_eq!((storage.as_str(), has_data, sealed), ("inline", true, true));
        let bytes = stored_bytes(&env, meta.blob_hash).await;
        assert!(bytes.starts_with(b"DXS1"));
        assert!(!bytes.windows(10).any(|w| w == b"same bytes"));
        assert!(has_key(&env.pool, &meta.id).await);
    }
    env.store
        .delete_paste(&a.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert!(!has_key(&env.pool, &a.id).await);
    assert_eq!(refcount(&env.pool, a.blob_hash).await, Some(0));
    assert_eq!(
        env.store.read_paste_content(&b.id).await.unwrap().content,
        "same bytes"
    );
    let now = OffsetDateTime::now_utc();
    assert_eq!(env.store.gc_blobs(now).await.unwrap().blobs_deleted, 0);
    let report = env.store.gc_blobs(now + Duration::hours(2)).await.unwrap();
    assert_eq!(report.blobs_deleted, 1);
    assert!(report.bytes_freed > 0);
    assert_eq!(refcount(&env.pool, a.blob_hash).await, None);
    assert_eq!(refcount(&env.pool, b.blob_hash).await, Some(1));
}

#[sqlx::test(migrations = false)]
async fn a_new_reference_rescues_a_blob_in_its_grace_period(pool: PgPool) {
    let env = env(pool).await;
    let author = elite("rescuer_1", &env.store).await;
    let first = noise(250_000);
    let meta = env
        .store
        .create_paste(&NewPaste {
            expires_at: None,
            ..owned(paste(&first), &author)
        })
        .await
        .unwrap();
    let original = meta.blob_hash;
    let second = env
        .store
        .edit_paste(&content_edit(&meta.id, author.id, 1, "middle"))
        .await
        .unwrap();
    env.store
        .remove_revision(
            &meta.id,
            1,
            doxland_store::RevisionRemover::Owner(author.id),
            None,
            "",
        )
        .await
        .unwrap();
    assert_eq!(refcount(&env.pool, original).await, Some(0));
    let third = env
        .store
        .edit_paste(&content_edit(&meta.id, author.id, second.revision, &first))
        .await
        .unwrap();
    assert_eq!(third.blob_hash, original);
    assert_eq!(refcount(&env.pool, original).await, Some(1));
    let zero_since: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT zero_since FROM blobs WHERE hash = $1")
            .bind(original.unwrap().0)
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert!(zero_since.is_none());
    let report = env
        .store
        .gc_blobs(OffsetDateTime::now_utc() + Duration::days(2))
        .await
        .unwrap();
    assert_eq!(report.orphan_files_deleted, 0);
    assert_eq!(
        env.store
            .read_paste_content(&meta.id)
            .await
            .unwrap()
            .content,
        first
    );
}

#[sqlx::test(migrations = false)]
async fn large_content_is_a_private_sealed_file_verified_on_read(pool: PgPool) {
    let env = env(pool).await;
    let content = noise(400_000);
    let meta = env.store.create_paste(&paste(&content)).await.unwrap();
    let (storage, has_data, stored, sealed) = storage_of(&env.pool, meta.blob_hash).await;
    assert_eq!((storage.as_str(), has_data, sealed), ("file", false, true));
    let path = sealed_blob_file(env.dir.path(), meta.blob_hash.unwrap());
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"DXS1"));
    assert_eq!(bytes.len(), usize::try_from(stored).unwrap());
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        env.store
            .read_paste_content(&meta.id)
            .await
            .unwrap()
            .content,
        content
    );
    let mut tampered = bytes.clone();
    let middle = tampered.len() / 2;
    tampered[middle] ^= 0x55;
    let mut longer = bytes.clone();
    longer.push(0);
    for broken in [tampered, longer] {
        fs::write(&path, &broken).unwrap();
        assert!(matches!(
            env.store.read_paste_content(&meta.id).await,
            Err(StoreError::CorruptBlob)
        ));
    }
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::CorruptBlob)
    ));
}

#[sqlx::test(migrations = false)]
async fn a_broken_record_is_rewritten_by_the_next_reference(pool: PgPool) {
    let env = env(pool).await;
    let author = elite("repairer_1", &env.store).await;
    let content = noise(300_000);
    let meta = env
        .store
        .create_paste(&NewPaste {
            expires_at: None,
            ..owned(paste(&content), &author)
        })
        .await
        .unwrap();
    let (_, _, stored, _) = storage_of(&env.pool, meta.blob_hash).await;
    sqlx::query("UPDATE blobs SET stored_bytes = stored_bytes + 7 WHERE hash = $1")
        .bind(meta.blob_hash.unwrap().0)
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::CorruptBlob)
    ));
    let middle = env
        .store
        .edit_paste(&content_edit(&meta.id, author.id, 1, "middle"))
        .await
        .unwrap();
    let back = env
        .store
        .edit_paste(&content_edit(
            &meta.id,
            author.id,
            middle.revision,
            &content,
        ))
        .await
        .unwrap();
    assert_eq!(back.blob_hash, meta.blob_hash);
    assert_eq!(storage_of(&env.pool, meta.blob_hash).await.2, stored);
    assert_eq!(
        env.store
            .read_paste_content(&meta.id)
            .await
            .unwrap()
            .content,
        content
    );
}

#[sqlx::test(migrations = false)]
async fn tampered_inline_data_is_detected(pool: PgPool) {
    let env = env(pool).await;
    let meta = env
        .store
        .create_paste(&paste("inline original"))
        .await
        .unwrap();
    let other = env
        .store
        .create_paste(&paste("inline replaced"))
        .await
        .unwrap();
    let foreign = stored_bytes(&env, other.blob_hash).await;
    let plain = zstd::bulk::compress(b"inline replaced", 3).unwrap();
    for data in [foreign, plain] {
        sqlx::query("UPDATE blobs SET data = $2, stored_bytes = $3 WHERE hash = $1")
            .bind(meta.blob_hash.unwrap().0)
            .bind(&data)
            .bind(i32::try_from(data.len()).unwrap())
            .execute(&env.pool)
            .await
            .unwrap();
        assert!(matches!(
            env.store.read_paste_content(&meta.id).await,
            Err(StoreError::CorruptBlob)
        ));
    }
    sqlx::query("UPDATE blobs SET size_bytes = 2097152 WHERE hash = $1")
        .bind(meta.blob_hash.unwrap().0)
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(matches!(
        env.store.read_paste_content(&meta.id).await,
        Err(StoreError::CorruptBlob)
    ));
}

#[sqlx::test(migrations = false)]
async fn gc_removes_files_and_the_sweep_removes_orphans(pool: PgPool) {
    let env = env(pool).await;
    let kept = env
        .store
        .create_paste(&paste(&noise(300_000)))
        .await
        .unwrap();
    let doomed = env
        .store
        .create_paste(&paste(&noise(300_000)))
        .await
        .unwrap();
    let kept_path = sealed_blob_file(env.dir.path(), kept.blob_hash.unwrap());
    let doomed_path = sealed_blob_file(env.dir.path(), doomed.blob_hash.unwrap());
    env.store
        .delete_paste(&doomed.id, TombstoneReason::Token)
        .await
        .unwrap();
    let orphan = BlobHash([0x5a; 32]);
    let orphan_path = sealed_blob_file(env.dir.path(), orphan);
    fs::create_dir_all(orphan_path.parent().unwrap()).unwrap();
    fs::write(&orphan_path, b"orphan").unwrap();
    let legacy_path = orphan_path.with_extension("zst");
    fs::write(&legacy_path, b"legacy orphan").unwrap();
    let stale_tmp =
        orphan_path
            .parent()
            .unwrap()
            .join(format!(".{}.{:016x}.tmp", orphan.to_hex(), 5u64));
    fs::write(&stale_tmp, b"partial").unwrap();
    let foreign = orphan_path.parent().unwrap().join("keep.txt");
    fs::write(&foreign, b"not ours").unwrap();
    let now = OffsetDateTime::now_utc();
    let early = env
        .store
        .gc_blobs(now + Duration::minutes(30))
        .await
        .unwrap();
    assert_eq!((early.blobs_deleted, early.orphan_files_deleted), (0, 0));
    assert!(doomed_path.exists());
    let later = env.store.gc_blobs(now + Duration::hours(2)).await.unwrap();
    assert_eq!(later.blobs_deleted, 1);
    assert_eq!(later.orphan_files_deleted, 1);
    assert!(!doomed_path.exists());
    assert!(!stale_tmp.exists());
    assert!(orphan_path.exists());
    let day_later = env.store.gc_blobs(now + Duration::hours(25)).await.unwrap();
    assert_eq!(day_later.orphan_files_deleted, 2);
    assert!(!orphan_path.exists());
    assert!(!legacy_path.exists());
    assert!(foreign.exists());
    assert!(kept_path.exists());
}

#[sqlx::test(migrations = false)]
async fn concurrent_creates_and_deletes_keep_exact_counts(pool: PgPool) {
    let env = env(pool).await;
    for content in ["shared small".to_owned(), noise(200_000)] {
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let store = env.store.clone();
            let new = paste(&content);
            tasks.push(tokio::spawn(async move { store.create_paste(&new).await }));
        }
        let mut metas = Vec::new();
        for task in tasks {
            metas.push(task.await.unwrap().unwrap());
        }
        let mut hashes: Vec<_> = metas.iter().map(|meta| meta.blob_hash.unwrap().0).collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), 12);
        let mut deletes = Vec::new();
        for meta in metas[..7].iter().chain(&metas[..7]) {
            let store = env.store.clone();
            let id = meta.id.clone();
            deletes.push(tokio::spawn(async move {
                store.delete_paste(&id, TombstoneReason::Token).await
            }));
        }
        let mut deleted = 0;
        for task in deletes {
            match task.await.unwrap() {
                Ok(()) => deleted += 1,
                Err(StoreError::Gone(TombstoneReason::Token)) => {}
                Err(other) => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(deleted, 7);
        for meta in &metas[..7] {
            assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(0));
        }
        for meta in &metas[7..] {
            assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(1));
            assert_eq!(
                env.store
                    .read_paste_content(&meta.id)
                    .await
                    .unwrap()
                    .content,
                content
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn generated_contents_round_trip_sealed(pool: PgPool) {
    use proptest::prelude::*;
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;

    let env = env(pool).await;
    let strategy = prop_oneof![
        "\\PC{1,3000}",
        proptest::collection::vec(any::<u8>(), 1..300_000)
            .prop_map(|bytes| String::from_utf8_lossy(&bytes).replace('\0', " ")),
        (1usize..120_000).prop_map(|n| "abc\n".repeat(n)),
    ];
    let mut runner = TestRunner::deterministic();
    for _ in 0..24 {
        let content = strategy.new_tree(&mut runner).unwrap().current();
        let meta = env.store.create_paste(&paste(&content)).await.unwrap();
        assert_eq!(meta.size_bytes, i32::try_from(content.len()).unwrap());
        assert_eq!(refcount(&env.pool, meta.blob_hash).await, Some(1));
        assert_eq!(
            env.store
                .read_paste_content(&meta.id)
                .await
                .unwrap()
                .content,
            content
        );
        let (storage, has_data, stored, sealed) = storage_of(&env.pool, meta.blob_hash).await;
        assert!(sealed);
        assert_eq!(storage == "inline", has_data);
        assert_eq!(storage == "inline", stored < 65_536);
    }
}

#[sqlx::test(migrations = false)]
async fn the_sweep_never_removes_a_file_while_a_writer_holds_its_lock(pool: PgPool) {
    let env = env(pool).await;
    let hash = BlobHash([0x6b; 32]);
    let path = sealed_blob_file(env.dir.path(), hash);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"in flight").unwrap();
    let key = i32::from_be_bytes([hash.0[0], hash.0[1], hash.0[2], hash.0[3]]);
    let mut writer = env.pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock_shared(7104, $1)")
        .bind(key)
        .execute(&mut *writer)
        .await
        .unwrap();
    let later = OffsetDateTime::now_utc() + Duration::hours(25);
    assert_eq!(
        env.store
            .gc_blobs(later)
            .await
            .unwrap()
            .orphan_files_deleted,
        0
    );
    assert!(path.exists());
    writer.rollback().await.unwrap();
    assert_eq!(
        env.store
            .gc_blobs(later)
            .await
            .unwrap()
            .orphan_files_deleted,
        1
    );
    assert!(!path.exists());
}

#[sqlx::test(migrations = false)]
async fn raw_reads_return_the_verified_zstd_frame(pool: PgPool) {
    let env = env(pool).await;
    let small = env.store.create_paste(&paste("frame me")).await.unwrap();
    let large_text = noise(300_000);
    let large = env.store.create_paste(&paste(&large_text)).await.unwrap();
    for (meta, text) in [(&small, "frame me"), (&large, large_text.as_str())] {
        let blob = env.store.read_paste_blob(&meta.id).await.unwrap();
        assert_eq!(blob.content, text);
        assert_eq!(blob.meta, env.store.get_paste(&meta.id).await.unwrap());
        assert_eq!(
            zstd::bulk::decompress(&blob.frame, text.len()).unwrap(),
            text.as_bytes()
        );
        let by_hash = env
            .store
            .read_blob(&meta.id, &meta.blob_hash.unwrap())
            .await
            .unwrap();
        assert_eq!(by_hash.content, text);
        assert_eq!(by_hash.frame, blob.frame);
        assert!(!format!("{blob:?}").contains(text));
        assert!(!format!("{by_hash:?}").contains(text));
    }
    assert!(matches!(
        env.store
            .read_blob(&large.id, &small.blob_hash.unwrap())
            .await,
        Err(StoreError::CorruptBlob)
    ));
    assert!(matches!(
        env.store.read_blob(&small.id, &BlobHash([3u8; 32])).await,
        Err(StoreError::NotFound)
    ));
    env.store
        .delete_paste(&small.id, TombstoneReason::Token)
        .await
        .unwrap();
    assert!(matches!(
        env.store.read_paste_blob(&small.id).await,
        Err(StoreError::Gone(TombstoneReason::Token))
    ));
    assert!(matches!(
        env.store
            .read_blob(&small.id, &small.blob_hash.unwrap())
            .await,
        Err(StoreError::NotFound)
    ));
    let file = sealed_blob_file(env.dir.path(), large.blob_hash.unwrap());
    let mut bytes = fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&file, bytes).unwrap();
    assert!(matches!(
        env.store
            .read_blob(&large.id, &large.blob_hash.unwrap())
            .await,
        Err(StoreError::CorruptBlob)
    ));
}

#[sqlx::test(migrations = false)]
async fn titles_and_bodies_are_sealed_and_bound_to_their_paste(pool: PgPool) {
    let env = env(pool).await;
    let canary = "kH3pQ9sLw2Xv7Rt5Mn8Bc4Zd";
    let mut new = paste(&format!("start {canary} end"));
    new.title = format!("title {canary}");
    let meta = env.store.create_paste(&new).await.unwrap();
    assert_eq!(meta.title, new.title);
    let (title, sealed_title): (String, Option<Vec<u8>>) =
        sqlx::query_as("SELECT title, title_sealed FROM pastes WHERE id = $1")
            .bind(meta.id.as_str())
            .fetch_one(&env.pool)
            .await
            .unwrap();
    assert_eq!(title, "");
    let sealed_title = sealed_title.unwrap();
    assert!(sealed_title.starts_with(b"DXS1"));
    assert!(
        !sealed_title
            .windows(canary.len())
            .any(|w| w == canary.as_bytes())
    );
    let blob = stored_bytes(&env, meta.blob_hash).await;
    assert!(!blob.windows(canary.len()).any(|w| w == canary.as_bytes()));
    let other = env.store.create_paste(&paste("another")).await.unwrap();
    sqlx::query("UPDATE pastes SET title_sealed = $2 WHERE id = $1")
        .bind(other.id.as_str())
        .bind(&sealed_title)
        .execute(&env.pool)
        .await
        .unwrap();
    assert!(env.store.get_paste(&other.id).await.is_err());
    assert_eq!(
        env.store.get_paste(&meta.id).await.unwrap().title,
        new.title
    );
}
