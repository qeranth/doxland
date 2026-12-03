use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rand::RngExt;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::Store;
use crate::blob::{blocking, blocking_store};
use crate::db;
use crate::error::{StoreError, StoreResult};

const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
const TMP_SUFFIX: &str = ".tmp";
const RETRY_AFTER: time::Duration = time::Duration::minutes(10);
pub(crate) const INTENT_GRACE: time::Duration = time::Duration::hours(1);
const FILE_MAX: usize = 16_777_216;
pub(super) const SWEEP: &str = "DELETE FROM media_sweep WHERE file_tag = ANY(ARRAY(SELECT file_tag FROM media_sweep \
     WHERE due_at <= $1 ORDER BY due_at LIMIT $2 FOR UPDATE SKIP LOCKED)) RETURNING file_tag, kind";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Media,
    Chunk,
}

impl Kind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Kind::Media => "media",
            Kind::Chunk => "chunk",
        }
    }

    const fn suffix(self) -> &'static str {
        match self {
            Kind::Media => ".dxm",
            Kind::Chunk => ".dxu",
        }
    }

    fn parse(value: &str) -> StoreResult<Kind> {
        match value {
            "media" => Ok(Kind::Media),
            "chunk" => Ok(Kind::Chunk),
            _ => Err(db::corrupt_row("media file kind")),
        }
    }
}

fn root(dir: &Path) -> PathBuf {
    dir.join("media")
}

fn shard(dir: &Path, hex: &str) -> PathBuf {
    root(dir).join(&hex[..2])
}

pub(crate) fn path(dir: &Path, tag: &[u8; 32], kind: Kind) -> PathBuf {
    let hex = hex::encode(tag);
    shard(dir, &hex).join(format!("{hex}{}", kind.suffix()))
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn private_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => return Ok(()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "media path is not a directory",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(path)?;
    if !fs::symlink_metadata(path)?.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "media path is not a directory",
        ));
    }
    if let Some(parent) = path.parent() {
        sync_dir(parent)?;
    }
    Ok(())
}

fn write_now(dir: &Path, tag: &[u8; 32], kind: Kind, bytes: &[u8]) -> io::Result<()> {
    let hex = hex::encode(tag);
    let folder = shard(dir, &hex);
    private_dir(&root(dir))?;
    private_dir(&folder)?;
    let nonce: u64 = rand::rng().random();
    let tmp = folder.join(format!(".{hex}.{nonce:016x}{TMP_SUFFIX}"));
    let target = folder.join(format!("{hex}{}", kind.suffix()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, &target));
    if let Err(error) = written {
        if let Err(cleanup) = fs::remove_file(&tmp)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            metrics::counter!("doxland_core_media_file_errors_total", "op" => "cleanup")
                .increment(1);
            tracing::warn!(
                code = "media_tmp_left",
                "a temporary media file could not be removed"
            );
        }
        return Err(error);
    }
    sync_dir(&folder)
}

fn read_now(dir: &Path, tag: &[u8; 32], kind: Kind, expected: usize) -> StoreResult<Vec<u8>> {
    if expected == 0 || expected > FILE_MAX {
        return Err(missing());
    }
    let path = path(dir, tag, kind);
    let linked = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(missing()),
        Err(error) => return Err(StoreError::Blob(error)),
    };
    if !linked.file_type().is_file() {
        return Err(missing());
    }
    let file = File::open(&path).map_err(StoreError::Blob)?;
    let meta = file.metadata().map_err(StoreError::Blob)?;
    let want = u64::try_from(expected).map_err(|_| missing())?;
    if meta.dev() != linked.dev() || meta.ino() != linked.ino() || meta.len() != want {
        return Err(missing());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(expected)
        .map_err(|_| StoreError::Blob(io::Error::other("media read buffer")))?;
    file.take(want + 1)
        .read_to_end(&mut bytes)
        .map_err(StoreError::Blob)?;
    if bytes.len() != expected {
        return Err(missing());
    }
    Ok(bytes)
}

fn missing() -> StoreError {
    metrics::counter!("doxland_core_media_file_errors_total", "op" => "read").increment(1);
    tracing::error!(
        code = "media_file_invalid",
        "a media file is missing or has the wrong size"
    );
    StoreError::CorruptBlob
}

fn remove_now(dir: &Path, tag: &[u8; 32], kind: Kind) -> io::Result<bool> {
    match fs::remove_file(path(dir, tag, kind)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) async fn write(
    store: &Store,
    tag: [u8; 32],
    kind: Kind,
    bytes: Vec<u8>,
) -> StoreResult<()> {
    let dir = store.blob_dir.as_ref().clone();
    let result = blocking(move || write_now(&dir, &tag, kind, &bytes)).await;
    if result.is_err() {
        metrics::counter!("doxland_core_media_file_errors_total", "op" => "write").increment(1);
    }
    result
}

pub(crate) async fn read(
    store: &Store,
    tag: [u8; 32],
    kind: Kind,
    expected: usize,
) -> StoreResult<Vec<u8>> {
    let dir = store.blob_dir.as_ref().clone();
    blocking_store(move || read_now(&dir, &tag, kind, expected)).await
}

pub(crate) async fn intend(store: &Store, tags: &[[u8; 32]], kind: Kind) -> StoreResult<()> {
    if tags.is_empty() {
        return Ok(());
    }
    let due = OffsetDateTime::now_utc() + INTENT_GRACE;
    let mut conn = store.acquire().await?;
    sqlx::query(
        "INSERT INTO media_sweep (file_tag, kind, due_at) SELECT t, $2, $3 FROM unnest($1::bytea[]) AS t \
         ON CONFLICT (file_tag) DO UPDATE SET due_at = GREATEST(media_sweep.due_at, EXCLUDED.due_at)",
    )
    .bind(tags.iter().map(|tag| tag.to_vec()).collect::<Vec<_>>())
    .bind(kind.as_str())
    .bind(due)
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn keep(conn: &mut PgConnection, tags: &[[u8; 32]]) -> StoreResult<()> {
    if tags.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM media_sweep WHERE file_tag = ANY($1)")
        .bind(tags.iter().map(|tag| tag.to_vec()).collect::<Vec<_>>())
        .execute(&mut *conn)
        .await
        .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn trash(
    conn: &mut PgConnection,
    tags: &[[u8; 32]],
    kind: Kind,
) -> StoreResult<()> {
    if tags.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO media_sweep (file_tag, kind, due_at) SELECT t, $2, now() FROM unnest($1::bytea[]) AS t \
         ON CONFLICT (file_tag) DO UPDATE SET due_at = LEAST(media_sweep.due_at, EXCLUDED.due_at), kind = EXCLUDED.kind",
    )
    .bind(tags.iter().map(|tag| tag.to_vec()).collect::<Vec<_>>())
    .bind(kind.as_str())
    .execute(&mut *conn)
    .await
    .map_err(db::db)?;
    Ok(())
}

pub(crate) async fn sweep(store: &Store, now: OffsetDateTime, batch: u32) -> StoreResult<u64> {
    let mut conn = store.acquire().await?;
    let due: Vec<(Vec<u8>, String)> = sqlx::query_as(SWEEP)
        .bind(now)
        .bind(i64::from(batch.clamp(1, 10_000)))
        .fetch_all(&mut *conn)
        .await
        .map_err(db::db)?;
    drop(conn);
    let mut removed = 0u64;
    let mut failed: Vec<([u8; 32], Kind)> = Vec::new();
    for (tag, kind) in due {
        let tag: [u8; 32] = tag
            .try_into()
            .map_err(|_| db::corrupt_row("media file tag"))?;
        let kind = Kind::parse(&kind)?;
        let dir = store.blob_dir.as_ref().clone();
        match blocking(move || remove_now(&dir, &tag, kind)).await {
            Ok(true) => removed += 1,
            Ok(false) => {}
            Err(_) => failed.push((tag, kind)),
        }
    }
    if !failed.is_empty() {
        metrics::counter!("doxland_core_media_file_errors_total", "op" => "remove")
            .increment(u64::try_from(failed.len()).unwrap_or(u64::MAX));
        tracing::warn!(
            code = "media_sweep_retry",
            files = failed.len(),
            "media files could not be removed and are retried later"
        );
        let mut conn = store.acquire().await?;
        for (tag, kind) in failed {
            sqlx::query(
                "INSERT INTO media_sweep (file_tag, kind, due_at) VALUES ($1, $2, $3) ON CONFLICT (file_tag) DO NOTHING",
            )
            .bind(tag.to_vec())
            .bind(kind.as_str())
            .bind(now + RETRY_AFTER)
            .execute(&mut *conn)
            .await
            .map_err(db::db)?;
        }
    }
    metrics::counter!("doxland_core_media_files_removed_total").increment(removed);
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_written_privately_read_exactly_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let tag = [0xAB; 32];
        write_now(dir.path(), &tag, Kind::Media, b"sealed bytes").unwrap();
        let file = path(dir.path(), &tag, Kind::Media);
        assert!(file.to_string_lossy().ends_with(".dxm"));
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, FILE_MODE);
        assert_eq!(
            fs::metadata(file.parent().unwrap()).unwrap().mode() & 0o777,
            DIR_MODE
        );
        assert_eq!(
            read_now(dir.path(), &tag, Kind::Media, 12).unwrap(),
            b"sealed bytes"
        );
        assert!(read_now(dir.path(), &tag, Kind::Media, 11).is_err());
        assert!(read_now(dir.path(), &tag, Kind::Chunk, 12).is_err());
        assert!(remove_now(dir.path(), &tag, Kind::Media).unwrap());
        assert!(!remove_now(dir.path(), &tag, Kind::Media).unwrap());
        assert!(read_now(dir.path(), &tag, Kind::Media, 12).is_err());
    }

    #[test]
    fn a_symlinked_file_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let tag = [0xCD; 32];
        write_now(dir.path(), &tag, Kind::Chunk, b"x").unwrap();
        let other = dir.path().join("outside");
        fs::write(&other, b"y").unwrap();
        let file = path(dir.path(), &tag, Kind::Chunk);
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(read_now(dir.path(), &tag, Kind::Chunk, 1).is_err());
    }
}
