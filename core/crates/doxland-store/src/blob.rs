use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rand::RngExt;

use crate::error::{StoreError, StoreResult};
use crate::types::{BlobHash, CONTENT_MAX_BYTES, INLINE_BLOB_MAX, InvalidValue};

pub(crate) const ZSTD_LEVEL: i32 = 3;
pub(crate) const FRAME_WINDOW_MAX: u64 = 8 * 1024 * 1024;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
const FILE_SUFFIX: &str = ".zst";
const SEALED_SUFFIX: &str = ".dxs";
const SEALED_MAGIC: &[u8; 4] = b"DXS1";
const TMP_SUFFIX: &str = ".tmp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Storage {
    Inline,
    File,
}

impl Storage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Storage::Inline => "inline",
            Storage::File => "file",
        }
    }

    pub(crate) fn parse(value: &str) -> StoreResult<Storage> {
        match value {
            "inline" => Ok(Storage::Inline),
            "file" => Ok(Storage::File),
            _ => Err(crate::db::corrupt_row("blob storage")),
        }
    }
}

pub(crate) struct Encoded {
    pub(crate) hash: BlobHash,
    pub(crate) content: BlobHash,
    pub(crate) block_tag: Option<[u8; 32]>,
    pub(crate) size: i32,
    pub(crate) bytes: Vec<u8>,
    pub(crate) storage: Storage,
    pub(crate) sealed: bool,
}

pub(crate) struct Frame {
    pub(crate) size: i32,
    pub(crate) bytes: Vec<u8>,
}

pub(crate) fn max_stored_bytes() -> usize {
    zstd::compress_bound(CONTENT_MAX_BYTES) + 64
}

pub(crate) fn storage_for(len: usize) -> Storage {
    if len < INLINE_BLOB_MAX {
        Storage::Inline
    } else {
        Storage::File
    }
}

pub(crate) fn compress(content: &[u8]) -> StoreResult<Frame> {
    if content.is_empty() || content.len() > CONTENT_MAX_BYTES {
        return Err(StoreError::Invalid(InvalidValue("content")));
    }
    let size = i32::try_from(content.len()).map_err(|_| InvalidValue("content"))?;
    let bytes = zstd::bulk::compress(content, ZSTD_LEVEL).map_err(StoreError::Blob)?;
    Ok(Frame { size, bytes })
}

pub(crate) fn is_sealed_record(bytes: &[u8]) -> bool {
    bytes.starts_with(SEALED_MAGIC)
}

pub(crate) fn corrupt(_: &BlobHash) -> StoreError {
    tracing::error!(code = "corrupt_blob", "a blob failed verification");
    StoreError::CorruptBlob
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameHeader {
    pub(crate) window: u64,
    pub(crate) content_size: Option<u64>,
    pub(crate) dictionary: bool,
}

pub(crate) fn frame_header(stored: &[u8]) -> Option<FrameHeader> {
    let rest = stored.strip_prefix(&ZSTD_MAGIC)?;
    let (&descriptor, mut rest) = rest.split_first()?;
    if descriptor & 0b0000_1000 != 0 {
        return None;
    }
    let single_segment = descriptor & 0b0010_0000 != 0;
    let mut window = None;
    if !single_segment {
        let (&byte, tail) = rest.split_first()?;
        let base = 1u64 << (10 + u32::from(byte >> 3));
        window = Some(base + (base / 8) * u64::from(byte & 0b111));
        rest = tail;
    }
    let dictionary_len = [0usize, 1, 2, 4][usize::from(descriptor & 0b11)];
    rest = rest.get(dictionary_len..)?;
    let size_len = match descriptor >> 6 {
        0 if single_segment => 1,
        0 => 0,
        1 => 2,
        2 => 4,
        _ => 8,
    };
    let field = rest.get(..size_len)?;
    let mut raw = [0u8; 8];
    raw[..size_len].copy_from_slice(field);
    let mut content_size = (size_len > 0).then(|| u64::from_le_bytes(raw));
    if size_len == 2 {
        content_size = content_size.map(|size| size + 256);
    }
    Some(FrameHeader {
        window: window.or(content_size)?,
        content_size,
        dictionary: dictionary_len > 0,
    })
}

pub(crate) fn decode(stored: &[u8], size: usize, hash: &BlobHash) -> StoreResult<String> {
    let content = decode_frame(stored, size, hash)?;
    if BlobHash::of(content.as_bytes()) != *hash {
        return Err(corrupt(hash));
    }
    Ok(content)
}

pub(crate) fn decode_frame(stored: &[u8], size: usize, hash: &BlobHash) -> StoreResult<String> {
    if size == 0
        || size > CONTENT_MAX_BYTES
        || stored.is_empty()
        || stored.len() > max_stored_bytes()
    {
        return Err(corrupt(hash));
    }
    let header = frame_header(stored).ok_or_else(|| corrupt(hash))?;
    if header.dictionary
        || header.window > FRAME_WINDOW_MAX
        || header.content_size != u64::try_from(size).ok()
    {
        return Err(corrupt(hash));
    }
    let mut decompressor = zstd::bulk::Decompressor::new().map_err(StoreError::Blob)?;
    let content = decompressor
        .decompress(stored, size)
        .map_err(|_| corrupt(hash))?;
    if content.len() != size {
        return Err(corrupt(hash));
    }
    String::from_utf8(content).map_err(|_| corrupt(hash))
}

fn shard(dir: &Path, hex: &str) -> PathBuf {
    dir.join(&hex[0..2]).join(&hex[2..4])
}

fn suffix(sealed: bool) -> &'static str {
    if sealed { SEALED_SUFFIX } else { FILE_SUFFIX }
}

pub(crate) fn path_for(dir: &Path, hash: &BlobHash, sealed: bool) -> PathBuf {
    let hex = hash.to_hex();
    shard(dir, &hex).join(format!("{hex}{}", suffix(sealed)))
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn real_dir(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "blob shard path is not a directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn create_private_dirs(dir: &Path, shard_dir: &Path) -> io::Result<()> {
    if let Some(parent) = shard_dir.parent()
        && real_dir(parent)?
        && real_dir(shard_dir)?
    {
        return Ok(());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(shard_dir)?;
    if let Some(parent) = shard_dir.parent() {
        if !real_dir(parent)? || !real_dir(shard_dir)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "blob shard path is not a directory",
            ));
        }
        sync_dir(parent)?;
    }
    sync_dir(dir)
}

pub(crate) fn write_file(
    dir: &Path,
    hash: &BlobHash,
    sealed: bool,
    bytes: &[u8],
) -> io::Result<()> {
    let hex = hash.to_hex();
    let shard_dir = shard(dir, &hex);
    create_private_dirs(dir, &shard_dir)?;
    let nonce: u64 = rand::rng().random();
    let tmp = shard_dir.join(format!(".{hex}.{nonce:016x}{TMP_SUFFIX}"));
    let target = shard_dir.join(format!("{hex}{}", suffix(sealed)));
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
            tracing::warn!(
                code = "blob_tmp_left",
                "a temporary blob file could not be removed"
            );
        }
        return Err(error);
    }
    sync_dir(&shard_dir)
}

pub(crate) fn read_file(
    dir: &Path,
    hash: &BlobHash,
    sealed: bool,
    expected_len: usize,
) -> StoreResult<Vec<u8>> {
    if expected_len == 0 || expected_len > max_stored_bytes() {
        return Err(corrupt(hash));
    }
    let path = path_for(dir, hash, sealed);
    let linked = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(corrupt(hash)),
        Err(error) => return Err(StoreError::Blob(error)),
    };
    if !linked.file_type().is_file() {
        return Err(corrupt(hash));
    }
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(corrupt(hash)),
        Err(error) => return Err(StoreError::Blob(error)),
    };
    let metadata = file.metadata().map_err(StoreError::Blob)?;
    let expected = u64::try_from(expected_len).map_err(|_| corrupt(hash))?;
    if !metadata.is_file()
        || metadata.dev() != linked.dev()
        || metadata.ino() != linked.ino()
        || metadata.len() != expected
    {
        return Err(corrupt(hash));
    }
    let mut bytes = Vec::with_capacity(expected_len);
    file.take(expected + 1)
        .read_to_end(&mut bytes)
        .map_err(StoreError::Blob)?;
    if bytes.len() != expected_len {
        return Err(corrupt(hash));
    }
    Ok(bytes)
}

pub(crate) fn file_is_valid(
    dir: &Path,
    hash: &BlobHash,
    sealed: bool,
    size: usize,
    stored_len: usize,
) -> StoreResult<bool> {
    match read_file(dir, hash, sealed, stored_len) {
        Ok(bytes) if sealed => Ok(is_sealed_record(&bytes)),
        Ok(bytes) => Ok(decode(&bytes, size, hash).is_ok()),
        Err(StoreError::CorruptBlob) => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn remove_file(dir: &Path, hash: &BlobHash, sealed: bool) -> io::Result<()> {
    match fs::remove_file(path_for(dir, hash, sealed)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub(crate) fn remove_if_older(path: &Path, cutoff: SystemTime) -> io::Result<Option<u64>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.file_type().is_file() || metadata.modified()? > cutoff {
        return Ok(None);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(Some(metadata.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_hex_name(name: &str, len: usize) -> bool {
    name.len() == len && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_tmp_name(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|rest| rest.strip_suffix(TMP_SUFFIX))
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(hex, suffix)| is_hex_name(hex, 64) && is_hex_name(suffix, 16))
}

pub(crate) struct SweepScan {
    pub(crate) old_files: Vec<(BlobHash, bool)>,
    pub(crate) stale_tmp_removed: u64,
    pub(crate) stale_tmp_bytes: u64,
}

pub(crate) fn shard_dirs(path: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let Some(name) = entry.file_name().to_str()
            && is_hex_name(name, 2)
        {
            out.push((name.to_owned(), entry.path()));
        }
    }
    Ok(out)
}

pub(crate) fn scan_shard(
    first: &str,
    first_path: &Path,
    file_cutoff: SystemTime,
    tmp_cutoff: SystemTime,
) -> io::Result<SweepScan> {
    let mut scan = SweepScan {
        old_files: Vec::new(),
        stale_tmp_removed: 0,
        stale_tmp_bytes: 0,
    };
    for (second, second_path) in shard_dirs(first_path)? {
        for entry in fs::read_dir(&second_path)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if is_tmp_name(&name) {
                if let Some(bytes) = remove_if_older(&entry.path(), tmp_cutoff)? {
                    scan.stale_tmp_removed += 1;
                    scan.stale_tmp_bytes += bytes;
                }
                continue;
            }
            let (hex, sealed) = match (
                name.strip_suffix(FILE_SUFFIX),
                name.strip_suffix(SEALED_SUFFIX),
            ) {
                (Some(hex), _) => (hex, false),
                (_, Some(hex)) => (hex, true),
                _ => continue,
            };
            if !is_hex_name(hex, 64) || &hex[0..2] != first || hex[2..4] != second {
                continue;
            }
            let modified = match entry.metadata().and_then(|metadata| metadata.modified()) {
                Ok(modified) => modified,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if modified <= file_cutoff
                && let Ok(hash) = BlobHash::from_hex(hex)
            {
                scan.old_files.push((hash, sealed));
            }
        }
    }
    Ok(scan)
}

pub(crate) fn system_time(at: time::OffsetDateTime, minus: Duration) -> SystemTime {
    let at = SystemTime::from(at);
    at.checked_sub(minus).unwrap_or(SystemTime::UNIX_EPOCH)
}

pub(crate) async fn prepare_dir(dir: PathBuf) -> StoreResult<()> {
    blocking(move || {
        DirBuilder::new()
            .recursive(true)
            .mode(DIR_MODE)
            .create(&dir)?;
        let metadata = fs::symlink_metadata(&dir)?;
        if !metadata.file_type().is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "blob directory must be a directory private to its owner",
            ));
        }
        let suffix: u64 = rand::rng().random();
        let probe = dir.join(format!(".probe.{suffix:016x}{TMP_SUFFIX}"));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(&probe)?;
        fs::remove_file(&probe)
    })
    .await
}

pub(crate) async fn blocking<T, F>(work: F) -> StoreResult<T>
where
    F: FnOnce() -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(StoreError::Blob),
        Err(_) => Err(StoreError::Blob(io::Error::other("blob task failed"))),
    }
}

pub(crate) async fn blocking_store<T, F>(work: F) -> StoreResult<T>
where
    F: FnOnce() -> StoreResult<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(_) => Err(StoreError::Blob(io::Error::other("blob task failed"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn encode(content: &[u8]) -> StoreResult<Encoded> {
        let frame = compress(content)?;
        Ok(Encoded {
            hash: BlobHash::of(content),
            content: BlobHash::of(content),
            block_tag: None,
            size: frame.size,
            storage: storage_for(frame.bytes.len()),
            bytes: frame.bytes,
            sealed: false,
        })
    }

    fn roundtrip(content: &[u8]) -> Vec<u8> {
        let encoded = encode(content).unwrap();
        assert_eq!(encoded.hash, BlobHash::of(content));
        decode(&encoded.bytes, content.len(), &encoded.hash)
            .unwrap()
            .into_bytes()
    }

    #[test]
    fn rejects_empty_and_oversized_content() {
        assert!(matches!(encode(b""), Err(StoreError::Invalid(_))));
        let big = vec![b'a'; CONTENT_MAX_BYTES + 1];
        assert!(matches!(encode(&big), Err(StoreError::Invalid(_))));
        let max = vec![b'a'; CONTENT_MAX_BYTES];
        assert_eq!(roundtrip(&max), max);
    }

    #[test]
    fn storage_threshold() {
        assert_eq!(encode(b"hello").unwrap().storage, Storage::Inline);
        let mut noise = vec![0u8; 200_000];
        rand::rng().fill(&mut noise[..]);
        let text: Vec<u8> = noise.iter().map(|b| b'a' + (b % 26)).collect();
        assert_eq!(encode(&text).unwrap().storage, Storage::File);
    }

    #[test]
    fn decompression_is_capped_at_declared_size() {
        let content = vec![b'x'; 1_000_000];
        let encoded = encode(&content).unwrap();
        assert!(matches!(
            decode(&encoded.bytes, 999_999, &encoded.hash),
            Err(StoreError::CorruptBlob)
        ));
        assert!(matches!(
            decode(&encoded.bytes, 1_000_001, &encoded.hash),
            Err(StoreError::CorruptBlob)
        ));
        assert!(matches!(
            decode(&encoded.bytes, CONTENT_MAX_BYTES + 1, &encoded.hash),
            Err(StoreError::CorruptBlob)
        ));
    }

    #[test]
    fn decompression_bomb_is_refused() {
        let bomb = zstd::bulk::compress(&vec![0u8; 64 * 1024 * 1024], 3).unwrap();
        let hash = BlobHash([0u8; 32]);
        assert!(matches!(
            decode(&bomb, CONTENT_MAX_BYTES, &hash),
            Err(StoreError::CorruptBlob)
        ));
    }

    #[test]
    fn invalid_utf8_is_corrupt() {
        let content = [0xffu8, 0xfe, 0xfd];
        let bytes = zstd::bulk::compress(&content, 3).unwrap();
        assert!(matches!(
            decode(&bytes, 3, &BlobHash::of(&content)),
            Err(StoreError::CorruptBlob)
        ));
    }

    #[test]
    fn files_are_private_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let content = b"file content".to_vec();
        let encoded = encode(&content).unwrap();
        write_file(dir.path(), &encoded.hash, false, &encoded.bytes).unwrap();
        let path = path_for(dir.path(), &encoded.hash, false);
        let hex = encoded.hash.to_hex();
        assert!(path.ends_with(format!("{}/{}/{hex}.zst", &hex[0..2], &hex[2..4])));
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
        let bytes = read_file(dir.path(), &encoded.hash, false, encoded.bytes.len()).unwrap();
        assert_eq!(
            decode(&bytes, content.len(), &encoded.hash)
                .unwrap()
                .as_bytes(),
            content
        );
        write_file(dir.path(), &encoded.hash, false, &encoded.bytes).unwrap();
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1);
        assert!(
            file_is_valid(
                dir.path(),
                &encoded.hash,
                false,
                content.len(),
                encoded.bytes.len()
            )
            .unwrap()
        );
    }

    #[test]
    fn missing_or_wrong_length_files_are_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let encoded = encode(b"abc").unwrap();
        assert!(matches!(
            read_file(dir.path(), &encoded.hash, false, encoded.bytes.len()),
            Err(StoreError::CorruptBlob)
        ));
        write_file(dir.path(), &encoded.hash, false, &encoded.bytes).unwrap();
        assert!(matches!(
            read_file(dir.path(), &encoded.hash, false, encoded.bytes.len() + 1),
            Err(StoreError::CorruptBlob)
        ));
        assert!(!file_is_valid(dir.path(), &encoded.hash, false, 4, encoded.bytes.len()).unwrap());
        remove_file(dir.path(), &encoded.hash, false).unwrap();
        remove_file(dir.path(), &encoded.hash, false).unwrap();
    }

    #[test]
    fn scan_finds_old_files_and_removes_stale_temporaries() {
        let dir = tempfile::tempdir().unwrap();
        let encoded = encode(b"scan me").unwrap();
        write_file(dir.path(), &encoded.hash, false, &encoded.bytes).unwrap();
        let hex = encoded.hash.to_hex();
        let shard_dir = shard(dir.path(), &hex);
        let tmp = shard_dir.join(format!(".{hex}.{:016x}.tmp", 42u64));
        fs::write(&tmp, b"partial").unwrap();
        fs::write(shard_dir.join("unrelated.txt"), b"keep").unwrap();
        let now = SystemTime::now();
        let early = now - Duration::from_hours(1);
        let roots = shard_dirs(dir.path()).unwrap();
        assert_eq!(roots.len(), 1);
        let (first, first_path) = &roots[0];
        let none = scan_shard(first, first_path, early, early).unwrap();
        assert!(none.old_files.is_empty());
        assert_eq!(none.stale_tmp_removed, 0);
        let later = now + Duration::from_hours(1);
        let found = scan_shard(first, first_path, later, later).unwrap();
        assert_eq!(found.old_files, vec![(encoded.hash, false)]);
        assert_eq!(found.stale_tmp_removed, 1);
        assert!(!tmp.exists());
        assert!(shard_dir.join("unrelated.txt").exists());
    }

    #[test]
    fn temporary_names_are_strict() {
        let hex = "ab".repeat(32);
        assert!(is_tmp_name(&format!(".{hex}.0123456789abcdef.tmp")));
        assert!(!is_tmp_name(&format!(".{hex}.tmp")));
        assert!(!is_tmp_name(&format!("{hex}.0123456789abcdef.tmp")));
        assert!(!is_tmp_name(".probe.0123456789abcdef.tmp"));
    }

    #[test]
    fn frames_declare_their_size_and_a_small_window() {
        for len in [1usize, 255, 256, 300, 65_535, 70_000, CONTENT_MAX_BYTES] {
            let content = vec![b'q'; len];
            let encoded = encode(&content).unwrap();
            let header = frame_header(&encoded.bytes).unwrap();
            assert_eq!(
                header.content_size,
                Some(u64::try_from(len).unwrap()),
                "{len}"
            );
            assert!(!header.dictionary);
            assert!(header.window <= 2 * 1024 * 1024, "{len}: {}", header.window);
        }
    }

    #[test]
    fn frame_headers_are_parsed_strictly() {
        assert_eq!(frame_header(b""), None);
        assert_eq!(frame_header(b"\x28\xb5\x2f"), None);
        assert_eq!(frame_header(b"\x28\xb5\x2f\xfd"), None);
        assert_eq!(frame_header(b"\x28\xb5\x2f\xfd\x08\x00"), None);
        let windowed = frame_header(b"\x28\xb5\x2f\xfd\x00\x58").unwrap();
        assert_eq!(windowed.window, 1 << 21);
        assert_eq!(windowed.content_size, None);
        let mantissa = frame_header(b"\x28\xb5\x2f\xfd\x00\x5c").unwrap();
        assert_eq!(mantissa.window, (1 << 21) + (1 << 18) * 4);
        let single = frame_header(b"\x28\xb5\x2f\xfd\x20\x07").unwrap();
        assert_eq!((single.window, single.content_size), (7, Some(7)));
        let two = frame_header(b"\x28\xb5\x2f\xfd\x60\x01\x00").unwrap();
        assert_eq!(two.content_size, Some(257));
        let dictionary = frame_header(b"\x28\xb5\x2f\xfd\x21\x09\x07").unwrap();
        assert!(dictionary.dictionary);
        assert_eq!(frame_header(b"\x28\xb5\x2f\xfd\xe0\x01\x02"), None);
    }

    #[test]
    fn frames_with_a_dictionary_a_huge_window_or_another_size_are_corrupt() {
        let content = b"hello frame".to_vec();
        let hash = BlobHash::of(&content);
        let good = zstd::bulk::compress(&content, 3).unwrap();
        assert!(decode(&good, content.len(), &hash).is_ok());
        let mut no_size = Vec::new();
        {
            let mut encoder = zstd::stream::write::Encoder::new(&mut no_size, 3).unwrap();
            encoder.include_contentsize(false).unwrap();
            encoder.write_all(&content).unwrap();
            encoder.finish().unwrap();
        }
        assert_eq!(frame_header(&no_size).unwrap().content_size, None);
        assert!(matches!(
            decode(&no_size, content.len(), &hash),
            Err(StoreError::CorruptBlob)
        ));
        let mut big_window = Vec::new();
        {
            let mut encoder = zstd::stream::write::Encoder::new(&mut big_window, 3).unwrap();
            encoder.include_contentsize(false).unwrap();
            encoder.window_log(24).unwrap();
            encoder.write_all(&content).unwrap();
            encoder.finish().unwrap();
        }
        assert!(frame_header(&big_window).unwrap().window > FRAME_WINDOW_MAX);
        assert!(matches!(
            decode(&big_window, content.len(), &hash),
            Err(StoreError::CorruptBlob)
        ));
    }

    #[test]
    fn symlinked_blob_files_are_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let encoded = encode(b"linked content").unwrap();
        let outside = elsewhere.path().join("payload.zst");
        fs::write(&outside, &encoded.bytes).unwrap();
        let path = path_for(dir.path(), &encoded.hash, false);
        DirBuilder::new()
            .recursive(true)
            .mode(DIR_MODE)
            .create(path.parent().unwrap())
            .unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(matches!(
            read_file(dir.path(), &encoded.hash, false, encoded.bytes.len()),
            Err(StoreError::CorruptBlob)
        ));
        let fresh = tempfile::tempdir().unwrap();
        let other = encode(b"shard link").unwrap();
        let hex = other.hash.to_hex();
        let first = fresh.path().join(&hex[0..2]);
        fs::create_dir(&first).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), first.join(&hex[2..4])).unwrap();
        assert!(write_file(fresh.path(), &other.hash, false, &other.bytes).is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 1);
        let top = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), top.path().join(&hex[0..2])).unwrap();
        assert!(write_file(top.path(), &other.hash, false, &other.bytes).is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 1);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn encode_decode_round_trip(content in proptest::collection::vec(any::<u8>(), 1..200_000)) {
            let text = String::from_utf8_lossy(&content).into_owned();
            let encoded = encode(text.as_bytes()).unwrap();
            prop_assert_eq!(encoded.storage == Storage::Inline, encoded.bytes.len() < INLINE_BLOB_MAX);
            let decoded = decode(&encoded.bytes, text.len(), &encoded.hash).unwrap();
            prop_assert_eq!(decoded, text);
        }

        #[test]
        fn identical_content_has_identical_key(text in "\\PC{1,4000}") {
            let a = encode(text.as_bytes()).unwrap();
            let b = encode(text.as_bytes()).unwrap();
            prop_assert_eq!(a.hash, b.hash);
            prop_assert_eq!(a.bytes, b.bytes);
        }

        #[test]
        fn corruption_never_yields_other_content(
            text in "\\PC{1,4000}",
            index in any::<prop::sample::Index>(),
            flip in 1u8..=255,
        ) {
            let encoded = encode(text.as_bytes()).unwrap();
            let mut tampered = encoded.bytes.clone();
            let at = index.index(tampered.len());
            tampered[at] ^= flip;
            match decode(&tampered, text.len(), &encoded.hash) {
                Ok(decoded) => prop_assert_eq!(decoded, text),
                Err(error) => prop_assert!(matches!(error, StoreError::CorruptBlob)),
            }
        }

        #[test]
        fn content_with_another_hash_is_rejected(a in "\\PC{1,2000}", b in "\\PC{1,2000}") {
            prop_assume!(a != b);
            let encoded = encode(a.as_bytes()).unwrap();
            let other = BlobHash::of(b.as_bytes());
            prop_assert!(matches!(decode(&encoded.bytes, a.len(), &other), Err(StoreError::CorruptBlob)));
        }

        #[test]
        fn truncation_is_detected(text in "\\PC{2,4000}", cut in any::<prop::sample::Index>()) {
            let encoded = encode(text.as_bytes()).unwrap();
            let keep = cut.index(encoded.bytes.len());
            let result = decode(&encoded.bytes[..keep], text.len(), &encoded.hash);
            prop_assert!(matches!(result, Err(StoreError::CorruptBlob)));
        }
    }
}
