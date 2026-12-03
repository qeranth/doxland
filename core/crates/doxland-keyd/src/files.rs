use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use doxland_seal::keyring::{BODY_MAX, KeyringFile};

pub const KEYRING_NAME: &str = "keyring.dxk";
const FILE_MAX: u64 = (BODY_MAX as u64) + 16_384;

pub fn keyring_path(dir: &Path) -> PathBuf {
    dir.join(KEYRING_NAME)
}

pub fn read_keyring(path: &Path) -> io::Result<KeyringFile> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if meta.len() > FILE_MAX || !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if meta.permissions().mode() & 0o077 != 0 || meta.uid() != rustix::process::getuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the keyring file must belong to keyd and not be readable by group or others",
        ));
    }
    let mut bytes = Vec::new();
    file.take(FILE_MAX).read_to_end(&mut bytes)?;
    KeyringFile::parse(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}

pub const KEYRING_MODE: u32 = 0o600;
pub const TEXTFILE_MODE: u32 = 0o644;

pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32, create_only: bool) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    if create_only && path.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let suffix: [u8; 8] = doxland_seal::random_array().map_err(|_| io::ErrorKind::Other)?;
    let temp = dir.join(format!(".{name}.{}.tmp", crate::log::hex(&suffix)));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temp)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if create_only {
            fs::hard_link(&temp, path)?;
            fs::remove_file(&temp)?;
        } else {
            fs::rename(&temp, path)?;
        }
        File::open(dir)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_writes_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = keyring_path(dir.path());
        write_atomic(&path, b"one", KEYRING_MODE, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            write_atomic(&path, b"two", KEYRING_MODE, true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        write_atomic(&path, b"three", KEYRING_MODE, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"three");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(read_keyring(&path).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(
            read_keyring(&path).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn textfiles_are_replaced_whole_with_their_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doxland_keyd.prom");
        write_atomic(&path, b"first 1\n", TEXTFILE_MODE, false).unwrap();
        write_atomic(&path, b"second 2\n", TEXTFILE_MODE, false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second 2\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            TEXTFILE_MODE
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        let missing = dir.path().join("absent").join("doxland_keyd.prom");
        assert_eq!(
            write_atomic(&missing, b"x", TEXTFILE_MODE, false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            write_atomic(Path::new("/"), b"x", TEXTFILE_MODE, false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
