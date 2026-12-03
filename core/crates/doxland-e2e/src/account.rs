use core::fmt;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

use crate::encoding::{decode_array, encode, encode_secret, is_zero};
use crate::error::{Error, InputError};
use crate::kdf::{ACCOUNT_ARGON, Mode, argon2id};
use crate::limits::{ANCHOR_LEN, ID_LEN, KEY_LEN, NONCE_LEN, TAG_LEN, TITLE_RECORD_LEN};
use crate::records::parse_title_record;

pub const LABEL_PREFIX: &[u8] = b"doxland-account-v1 ";
pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 24;
pub const PASSWORD_RAW_MAX: usize = 4096;
pub const PASSWORD_MAX_BYTES: usize = 1024;
pub const ACCOUNT_ARGON_M_KIB: u32 = 65_536;
pub const ACCOUNT_ARGON_T: u32 = 3;
pub const PROOF_CHARS: usize = 43;
pub const USER_LEN: usize = 16;
pub const VAULT_MAGIC: [u8; 4] = *b"AKV1";
pub const ENTRY_MAGIC: [u8; 4] = *b"AKE1";
pub const FORMAT_VERSION: u8 = 0x01;
pub const VAULT_WRAP_LEN: usize = 4 + 1 + NONCE_LEN + KEY_LEN + TAG_LEN;
pub const ENTRY_RECORD_LEN: usize = 1 + 1 + KEY_LEN + KEY_LEN + ANCHOR_LEN + 4 + TITLE_RECORD_LEN;
pub const ENTRY_LEN: usize = 4 + 1 + NONCE_LEN + ENTRY_RECORD_LEN + TAG_LEN;
pub const ENTRY_ARMOR_CHARS: usize = 842;
pub const VERIFIER_INFO: &[u8] = b"doxland-web.login-v1 verifier\0";

pub fn label(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(LABEL_PREFIX.len() + name.len() + 1);
    out.extend_from_slice(LABEL_PREFIX);
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out
}

pub fn fold_username(raw: &str) -> Result<String, Error> {
    let valid = (USERNAME_MIN..=USERNAME_MAX).contains(&raw.len())
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid {
        Ok(raw.to_ascii_lowercase())
    } else {
        Err(InputError::Username.into())
    }
}

pub fn username_salt(username: &str) -> Result<[u8; 32], Error> {
    let folded = fold_username(username)?;
    let mut hasher = Sha256::new();
    hasher.update(label("salt"));
    hasher.update(folded.as_bytes());
    Ok(hasher.finalize().into())
}

pub fn normalize_password(raw: &str) -> Result<Zeroizing<Vec<u8>>, Error> {
    if raw.len() > PASSWORD_RAW_MAX {
        return Err(InputError::Password.into());
    }
    let normalized: Zeroizing<String> = Zeroizing::new(raw.nfc().collect());
    let bytes = Zeroizing::new(normalized.as_bytes().to_vec());
    if bytes.is_empty() || bytes.len() > PASSWORD_MAX_BYTES {
        return Err(InputError::Password.into());
    }
    Ok(bytes)
}

fn hkdf_32(ikm: &[u8], salt: &[u8], info: &[&[u8]]) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand_multi_info(info, out.as_mut_slice())
        .map_err(|_| Error::Decrypt)?;
    Ok(out)
}

pub struct AccountKeys {
    salt: [u8; 32],
    master: Zeroizing<[u8; KEY_LEN]>,
    auth_key: Zeroizing<[u8; KEY_LEN]>,
    vault_kek: Zeroizing<[u8; KEY_LEN]>,
}

impl fmt::Debug for AccountKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountKeys(..)")
    }
}

impl AccountKeys {
    pub fn derive(username: &str, password: &str) -> Result<AccountKeys, Error> {
        let salt = username_salt(username)?;
        let password = normalize_password(password)?;
        let master = argon2id(&password, &salt, ACCOUNT_ARGON)?;
        AccountKeys::from_master(salt, master)
    }

    pub fn from_master(
        salt: [u8; 32],
        master: Zeroizing<[u8; KEY_LEN]>,
    ) -> Result<AccountKeys, Error> {
        let auth_key = hkdf_32(master.as_slice(), &salt, &[&label("auth")])?;
        let vault_kek = hkdf_32(master.as_slice(), &salt, &[&label("vault")])?;
        Ok(AccountKeys {
            salt,
            master,
            auth_key,
            vault_kek,
        })
    }

    pub fn salt(&self) -> &[u8; 32] {
        &self.salt
    }

    pub fn master(&self) -> &[u8; KEY_LEN] {
        &self.master
    }

    pub fn auth_key(&self) -> &[u8; KEY_LEN] {
        &self.auth_key
    }

    pub fn vault_kek(&self) -> &[u8; KEY_LEN] {
        &self.vault_kek
    }

    pub fn proof(&self) -> Zeroizing<String> {
        encode_secret(self.auth_key.as_slice())
    }
}

pub fn master_key(username: &str, password: &str) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    let salt = username_salt(username)?;
    let password = normalize_password(password)?;
    argon2id(&password, &salt, ACCOUNT_ARGON)
}

pub fn parse_proof(text: &str) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    if text.len() != PROOF_CHARS {
        return None;
    }
    decode_array::<KEY_LEN>(text)
}

pub fn verifier(
    web_login: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    auth_key: &[u8; KEY_LEN],
) -> Result<[u8; 32], Error> {
    let key = hkdf_32(web_login, &[], &[VERIFIER_INFO])?;
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key.as_slice())
        .map_err(|_| Error::Decrypt)?;
    mac.update(&label("verifier"));
    mac.update(user);
    mac.update(auth_key);
    Ok(mac.finalize().into_bytes().into())
}

pub fn verify_proof(
    web_login: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    proof: &str,
    stored: &[u8; 32],
) -> bool {
    let dummy = Zeroizing::new([0u8; KEY_LEN]);
    let (auth_key, user, well_formed) = match parse_proof(proof) {
        Some(key) => (key, *user, true),
        None => (dummy, [0u8; USER_LEN], false),
    };
    let Ok(computed) = verifier(web_login, &user, &auth_key) else {
        return false;
    };
    let equal: bool = computed.ct_eq(stored).into();
    equal && well_formed
}

pub fn parse_user(text: &str) -> Result<[u8; USER_LEN], Error> {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return Err(InputError::Username.into());
    }
    let mut out = [0u8; USER_LEN];
    let mut nibbles = bytes
        .iter()
        .enumerate()
        .filter(|(index, _)| !matches!(index, 8 | 13 | 18 | 23));
    for slot in &mut out {
        let mut value = 0u8;
        for _ in 0..2 {
            let (_, c) = nibbles.next().ok_or(InputError::Username)?;
            let digit = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => return Err(InputError::Username.into()),
            };
            value = (value << 4) | digit;
        }
        *slot = value;
    }
    let dashes = [8, 13, 18, 23].iter().all(|i| bytes[*i] == b'-');
    if !dashes || out == [0u8; USER_LEN] {
        return Err(InputError::Username.into());
    }
    Ok(out)
}

fn cipher(key: &[u8; KEY_LEN]) -> Aes256Gcm {
    Aes256Gcm::new(key.into())
}

pub fn vault_wrap_aad(user: &[u8; USER_LEN]) -> [u8; 21] {
    let mut out = [0u8; 21];
    out[..4].copy_from_slice(&VAULT_MAGIC);
    out[4] = FORMAT_VERSION;
    out[5..].copy_from_slice(user);
    out
}

pub fn wrap_vault(
    vault_kek: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    vk: &[u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; VAULT_WRAP_LEN], Error> {
    if is_zero(vk) || is_zero(&nonce) {
        return Err(crate::error::Invalid::Random.into());
    }
    let mut out = [0u8; VAULT_WRAP_LEN];
    out[..4].copy_from_slice(&VAULT_MAGIC);
    out[4] = FORMAT_VERSION;
    out[5..5 + NONCE_LEN].copy_from_slice(&nonce);
    let body = &mut out[5 + NONCE_LEN..5 + NONCE_LEN + KEY_LEN];
    body.copy_from_slice(vk);
    let tag = cipher(vault_kek)
        .encrypt_inout_detached((&nonce).into(), &vault_wrap_aad(user), body.into())
        .map_err(|_| Error::Decrypt)?;
    out[5 + NONCE_LEN + KEY_LEN..].copy_from_slice(&tag);
    Ok(out)
}

pub fn unwrap_vault(
    vault_kek: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    wrap: &[u8],
) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    if wrap.len() != VAULT_WRAP_LEN || wrap[..4] != VAULT_MAGIC || wrap[4] != FORMAT_VERSION {
        return Err(Error::Decrypt);
    }
    let nonce: [u8; NONCE_LEN] = wrap[5..5 + NONCE_LEN]
        .try_into()
        .map_err(|_| Error::Decrypt)?;
    let tag: [u8; TAG_LEN] = wrap[5 + NONCE_LEN + KEY_LEN..]
        .try_into()
        .map_err(|_| Error::Decrypt)?;
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    out.copy_from_slice(&wrap[5 + NONCE_LEN..5 + NONCE_LEN + KEY_LEN]);
    let opened = cipher(vault_kek).decrypt_inout_detached(
        (&nonce).into(),
        &vault_wrap_aad(user),
        out.as_mut_slice().into(),
        (&tag).into(),
    );
    if opened.is_err() || is_zero(out.as_slice()) {
        out.zeroize();
        return Err(Error::Decrypt);
    }
    Ok(out)
}

pub fn entry_info(root: &[u8; ID_LEN]) -> Vec<u8> {
    let mut out = label("entry");
    out.extend_from_slice(root);
    out
}

pub fn entry_key(
    vault_key: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    root: &[u8; ID_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, Error> {
    hkdf_32(vault_key, user, &[&entry_info(root)])
}

pub fn entry_aad(user: &[u8; USER_LEN], root: &[u8; ID_LEN]) -> [u8; 53] {
    let mut out = [0u8; 53];
    out[..4].copy_from_slice(&ENTRY_MAGIC);
    out[4] = FORMAT_VERSION;
    out[5..21].copy_from_slice(user);
    out[21..].copy_from_slice(root);
    out
}

pub struct EntryRecord {
    mode: Mode,
    key: Zeroizing<[u8; KEY_LEN]>,
    argon: Zeroizing<[u8; KEY_LEN]>,
    anchor: [u8; ANCHOR_LEN],
    revision: u32,
    title_record: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for EntryRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryRecord")
            .field("mode", &self.mode)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl EntryRecord {
    pub fn new(
        mode: Mode,
        key: Option<&[u8; KEY_LEN]>,
        argon: Option<&[u8; KEY_LEN]>,
        anchor: Option<&[u8; ANCHOR_LEN]>,
        revision: u32,
        title_record: &[u8],
    ) -> Result<EntryRecord, Error> {
        let invalid = || Error::from(crate::error::Invalid::Field);
        let shape_ok = match mode {
            Mode::Key => key.is_some() && argon.is_none() && anchor.is_none(),
            Mode::KeyPassphrase => key.is_some() && argon.is_some() && anchor.is_none(),
            Mode::Passphrase => key.is_none() && argon.is_some() && anchor.is_some(),
        };
        let nonzero = key.is_none_or(|k| !is_zero(k))
            && argon.is_none_or(|a| !is_zero(a))
            && anchor.is_none_or(|a| !is_zero(a));
        if !shape_ok || !nonzero || parse_title_record(title_record).is_none() {
            return Err(invalid());
        }
        Ok(EntryRecord {
            mode,
            key: Zeroizing::new(key.copied().unwrap_or([0; KEY_LEN])),
            argon: Zeroizing::new(argon.copied().unwrap_or([0; KEY_LEN])),
            anchor: anchor.copied().unwrap_or([0; ANCHOR_LEN]),
            revision,
            title_record: Zeroizing::new(title_record.to_vec()),
        })
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(ENTRY_RECORD_LEN));
        out.push(FORMAT_VERSION);
        out.push(self.mode.byte());
        out.extend_from_slice(self.key.as_slice());
        out.extend_from_slice(self.argon.as_slice());
        out.extend_from_slice(&self.anchor);
        out.extend_from_slice(&self.revision.to_be_bytes());
        out.extend_from_slice(&self.title_record);
        out
    }

    pub fn parse(bytes: &[u8]) -> Result<EntryRecord, Error> {
        if bytes.len() != ENTRY_RECORD_LEN || bytes[0] != FORMAT_VERSION {
            return Err(Error::Decrypt);
        }
        let mode = Mode::from_byte(bytes[1]).ok_or(Error::Decrypt)?;
        let key: [u8; KEY_LEN] = bytes[2..34].try_into().map_err(|_| Error::Decrypt)?;
        let argon: [u8; KEY_LEN] = bytes[34..66].try_into().map_err(|_| Error::Decrypt)?;
        let anchor: [u8; ANCHOR_LEN] = bytes[66..82].try_into().map_err(|_| Error::Decrypt)?;
        let revision = u32::from_be_bytes(bytes[82..86].try_into().map_err(|_| Error::Decrypt)?);
        let present = |value: &[u8], wanted: bool| is_zero(value) != wanted;
        let fields_ok = match mode {
            Mode::Key => present(&key, true) && present(&argon, false) && present(&anchor, false),
            Mode::KeyPassphrase => {
                present(&key, true) && present(&argon, true) && present(&anchor, false)
            }
            Mode::Passphrase => {
                present(&key, false) && present(&argon, true) && present(&anchor, true)
            }
        };
        let title = &bytes[86..];
        let record = EntryRecord {
            mode,
            key: Zeroizing::new(key),
            argon: Zeroizing::new(argon),
            anchor,
            revision,
            title_record: Zeroizing::new(title.to_vec()),
        };
        if !fields_ok || parse_title_record(title).is_none() {
            return Err(Error::Decrypt);
        }
        Ok(record)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn key(&self) -> Option<&[u8; KEY_LEN]> {
        self.mode.uses_key().then_some(&*self.key)
    }

    pub fn argon(&self) -> Option<&[u8; KEY_LEN]> {
        self.mode.uses_passphrase().then_some(&*self.argon)
    }

    pub fn anchor(&self) -> Option<&[u8; ANCHOR_LEN]> {
        (self.mode == Mode::Passphrase).then_some(&self.anchor)
    }

    pub fn title_record(&self) -> &[u8] {
        &self.title_record
    }

    pub fn title(&self) -> Option<Zeroizing<String>> {
        parse_title_record(&self.title_record)
    }

    pub fn ikm(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(2 * KEY_LEN));
        if self.mode.uses_key() {
            out.extend_from_slice(self.key.as_slice());
        }
        if self.mode.uses_passphrase() {
            out.extend_from_slice(self.argon.as_slice());
        }
        out
    }
}

pub fn seal_entry(
    vault_key: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    root: &[u8; ID_LEN],
    record: &EntryRecord,
    nonce: [u8; NONCE_LEN],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    if is_zero(&nonce) || is_zero(root) {
        return Err(crate::error::Invalid::Random.into());
    }
    let key = entry_key(vault_key, user, root)?;
    let mut out = Zeroizing::new(Vec::with_capacity(ENTRY_LEN));
    out.extend_from_slice(&ENTRY_MAGIC);
    out.push(FORMAT_VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&record.to_bytes());
    let tag = cipher(&key)
        .encrypt_inout_detached(
            (&nonce).into(),
            &entry_aad(user, root),
            (&mut out[5 + NONCE_LEN..]).into(),
        )
        .map_err(|_| Error::Decrypt)?;
    out.extend_from_slice(&tag);
    Ok(out)
}

pub fn open_entry(
    vault_key: &[u8; KEY_LEN],
    user: &[u8; USER_LEN],
    root: &[u8; ID_LEN],
    entry: &[u8],
) -> Result<EntryRecord, Error> {
    if entry.len() != ENTRY_LEN || entry[..4] != ENTRY_MAGIC || entry[4] != FORMAT_VERSION {
        return Err(Error::Decrypt);
    }
    let key = entry_key(vault_key, user, root)?;
    let nonce: [u8; NONCE_LEN] = entry[5..5 + NONCE_LEN]
        .try_into()
        .map_err(|_| Error::Decrypt)?;
    let tag: [u8; TAG_LEN] = entry[ENTRY_LEN - TAG_LEN..]
        .try_into()
        .map_err(|_| Error::Decrypt)?;
    let mut record = Zeroizing::new(entry[5 + NONCE_LEN..ENTRY_LEN - TAG_LEN].to_vec());
    cipher(&key)
        .decrypt_inout_detached(
            (&nonce).into(),
            &entry_aad(user, root),
            record.as_mut_slice().into(),
            (&tag).into(),
        )
        .map_err(|_| Error::Decrypt)?;
    EntryRecord::parse(&record)
}

pub fn armor_entry(entry: &[u8]) -> Result<String, Error> {
    if entry.len() != ENTRY_LEN {
        return Err(crate::error::Invalid::Size.into());
    }
    Ok(encode(entry))
}

pub fn dearmor_entry(text: &str) -> Result<Zeroizing<[u8; ENTRY_LEN]>, Error> {
    if text.len() != ENTRY_ARMOR_CHARS {
        return Err(crate::error::Invalid::Size.into());
    }
    decode_array::<ENTRY_LEN>(text).ok_or_else(|| crate::error::Invalid::Encoding.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::title_record;

    fn user() -> [u8; USER_LEN] {
        parse_user("0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b").unwrap()
    }

    #[test]
    fn sizes_match_the_contract() {
        assert_eq!(VAULT_WRAP_LEN, 65);
        assert_eq!(ENTRY_RECORD_LEN, 598);
        assert_eq!(ENTRY_LEN, 631);
        assert_eq!(crate::limits::armored_len(ENTRY_LEN), ENTRY_ARMOR_CHARS);
    }

    #[test]
    fn usernames_and_passwords() {
        assert_eq!(fold_username("Ayla_Dev").unwrap(), "ayla_dev");
        assert!(fold_username("ab").is_err());
        assert_eq!(
            fold_username(&"A".repeat(USERNAME_MAX)).unwrap(),
            "a".repeat(USERNAME_MAX)
        );
        assert!(fold_username(&"a".repeat(25)).is_err());
        assert!(fold_username(&"a".repeat(1 << 20)).is_err());
        assert!(fold_username("ayla-dev").is_err());
        assert!(fold_username("aylaı").is_err());
        let nfc = normalize_password("caf\u{e9}").unwrap();
        let nfd = normalize_password("cafe\u{301}").unwrap();
        assert_eq!(*nfc, *nfd);
        assert!(normalize_password("").is_err());
        assert!(normalize_password(&"a".repeat(1025)).is_err());
        assert!(normalize_password(&"a".repeat(4097)).is_err());
        assert!(normalize_password(&"a".repeat(1024)).is_ok());
    }

    #[test]
    fn uuids_parse_strictly() {
        assert_eq!(user()[0], 0x01);
        for bad in [
            "0192F3C4-5D6E-7F80-9A1B-2C3D4E5F6A7B",
            "0192f3c45d6e7f809a1b2c3d4e5f6a7b",
            "0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7",
            "00000000-0000-0000-0000-000000000000",
            "0192f3c4_5d6e-7f80-9a1b-2c3d4e5f6a7b",
        ] {
            assert!(parse_user(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn vault_wrap_round_trip_and_binding() {
        let kek = [3u8; 32];
        let vk = [4u8; 32];
        let wrap = wrap_vault(&kek, &user(), &vk, [5; 12]).unwrap();
        assert_eq!(*unwrap_vault(&kek, &user(), &wrap).unwrap(), vk);
        assert_eq!(
            unwrap_vault(&[9; 32], &user(), &wrap).map(|_| ()),
            Err(Error::Decrypt)
        );
        let other = parse_user("0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c").unwrap();
        assert_eq!(
            unwrap_vault(&kek, &other, &wrap).map(|_| ()),
            Err(Error::Decrypt)
        );
        for index in 0..VAULT_WRAP_LEN {
            let mut flipped = wrap;
            flipped[index] ^= 1;
            assert!(unwrap_vault(&kek, &user(), &flipped).is_err(), "{index}");
        }
        assert!(wrap_vault(&kek, &user(), &[0; 32], [5; 12]).is_err());
        assert!(wrap_vault(&kek, &user(), &vk, [0; 12]).is_err());
    }

    #[test]
    fn entries_bind_user_and_root() {
        let title = title_record("grocery list").unwrap();
        let record = EntryRecord::new(Mode::Key, Some(&[7; 32]), None, None, 0, &title).unwrap();
        let vk = [8u8; 32];
        let root = [9u8; 32];
        let sealed = seal_entry(&vk, &user(), &root, &record, [1; 12]).unwrap();
        assert_eq!(sealed.len(), ENTRY_LEN);
        let armored = armor_entry(&sealed).unwrap();
        assert_eq!(armored.len(), ENTRY_ARMOR_CHARS);
        let back = dearmor_entry(&armored).unwrap();
        let opened = open_entry(&vk, &user(), &root, back.as_slice()).unwrap();
        assert_eq!(opened.title().unwrap().as_str(), "grocery list");
        assert_eq!(opened.key(), Some(&[7; 32]));
        assert_eq!(opened.argon(), None);
        assert_eq!(&*opened.ikm(), &[7u8; 32]);
        assert!(open_entry(&vk, &user(), &[10; 32], &sealed).is_err());
        let other = parse_user("0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c").unwrap();
        assert!(open_entry(&vk, &other, &root, &sealed).is_err());
        assert!(open_entry(&[1; 32], &user(), &root, &sealed).is_err());
        assert!(open_entry(&vk, &user(), &root, &sealed[..ENTRY_LEN - 1]).is_err());
    }

    #[test]
    fn record_field_rules() {
        let title = title_record("t").unwrap();
        assert!(EntryRecord::new(Mode::Key, None, None, None, 0, &title).is_err());
        assert!(
            EntryRecord::new(Mode::Key, Some(&[1; 32]), Some(&[2; 32]), None, 0, &title).is_err()
        );
        assert!(EntryRecord::new(Mode::Passphrase, None, Some(&[2; 32]), None, 0, &title).is_err());
        assert!(
            EntryRecord::new(
                Mode::KeyPassphrase,
                Some(&[0; 32]),
                Some(&[2; 32]),
                None,
                0,
                &title
            )
            .is_err()
        );
        assert!(EntryRecord::new(Mode::Key, Some(&[1; 32]), None, None, 0, &[0; 10]).is_err());
        let mode3 = EntryRecord::new(
            Mode::Passphrase,
            None,
            Some(&[2; 32]),
            Some(&[3; 16]),
            4,
            &title,
        )
        .unwrap();
        let bytes = mode3.to_bytes();
        let parsed = EntryRecord::parse(&bytes).unwrap();
        assert_eq!((parsed.mode(), parsed.revision()), (Mode::Passphrase, 4));
        assert_eq!(parsed.anchor(), Some(&[3; 16]));
        assert_eq!(&*parsed.ikm(), &[2u8; 32]);
        let mut broken = bytes.clone();
        broken[2] = 1;
        assert!(EntryRecord::parse(&broken).is_err());
        let mut version = bytes.clone();
        version[0] = 2;
        assert!(EntryRecord::parse(&version).is_err());
        let mut mode = bytes.clone();
        mode[1] = 4;
        assert!(EntryRecord::parse(&mode).is_err());
        assert!(format!("{parsed:?}").contains("EntryRecord"));
    }

    #[test]
    fn proofs_and_verifier() {
        let master = Zeroizing::new([6u8; 32]);
        let keys = AccountKeys::from_master(username_salt("ayla_dev").unwrap(), master).unwrap();
        let proof = keys.proof();
        assert_eq!(proof.len(), PROOF_CHARS);
        assert_eq!(*parse_proof(&proof).unwrap(), *keys.auth_key());
        assert_ne!(keys.auth_key(), keys.vault_kek());
        let login = [1u8; 32];
        let stored = verifier(&login, &user(), keys.auth_key()).unwrap();
        assert!(verify_proof(&login, &user(), &proof, &stored));
        let other = parse_user("0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c").unwrap();
        assert!(!verify_proof(&login, &other, &proof, &stored));
        assert!(!verify_proof(&login, &user(), "short", &stored));
        let mut tampered = proof.to_string();
        tampered.replace_range(0..1, if tampered.starts_with('A') { "B" } else { "A" });
        assert!(!verify_proof(&login, &user(), &tampered, &stored));
        assert!(parse_proof(&format!("{}=", &proof[..42])).is_none());
        assert_eq!(format!("{keys:?}"), "AccountKeys(..)");
    }
}
