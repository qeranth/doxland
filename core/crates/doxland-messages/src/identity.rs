use core::fmt;
use core::fmt::Write as _;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha512};
use x25519_dalek::{PublicKey as XPublic, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::bytes::{
    ID_LEN, Id, KEY_LEN, NONCE_LEN, Reader, SIGNATURE_LEN, TAG_LEN, hkdf, is_zero, t_a, t_d,
};
use crate::error::{Error, Result};

pub const AKI1_MAGIC: [u8; 4] = *b"AKI1";
pub const DXID_MAGIC: [u8; 4] = *b"DXID";
pub const FORMAT_VERSION: u8 = 0x01;
pub const AKI1_LEN: usize = 4 + 1 + 4 + NONCE_LEN + 2 * KEY_LEN + TAG_LEN;
pub const DXID_SIGNED_LEN: usize = 4 + 1 + ID_LEN + 4 + 2 * KEY_LEN;
pub const DXID_LEN: usize = DXID_SIGNED_LEN + SIGNATURE_LEN;
pub const FINGERPRINT_DIGITS: usize = 30;
pub const SAFETY_NUMBER_DIGITS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdentityKeys {
    pub user: Id,
    pub aik_version: u32,
    pub aik: [u8; KEY_LEN],
    pub aek: [u8; KEY_LEN],
}

pub(crate) fn verifying_key(key: &[u8; KEY_LEN], error: Error) -> Result<VerifyingKey> {
    if is_zero(key) {
        return Err(error);
    }
    VerifyingKey::from_bytes(key).map_err(|_| error)
}

pub(crate) fn verify(
    key: &[u8; KEY_LEN],
    label: &[u8],
    message: &[u8],
    signature: &[u8; SIGNATURE_LEN],
    error: Error,
) -> Result<()> {
    let key = verifying_key(key, error)?;
    let mut signed = Vec::with_capacity(label.len() + message.len());
    signed.extend_from_slice(label);
    signed.extend_from_slice(message);
    key.verify_strict(&signed, &Signature::from_bytes(signature))
        .map_err(|_| error)
}

fn identity_body(keys: &IdentityKeys) -> [u8; DXID_SIGNED_LEN] {
    let mut out = [0u8; DXID_SIGNED_LEN];
    out[..4].copy_from_slice(&DXID_MAGIC);
    out[4] = FORMAT_VERSION;
    out[5..21].copy_from_slice(&keys.user);
    out[21..25].copy_from_slice(&keys.aik_version.to_be_bytes());
    out[25..57].copy_from_slice(&keys.aik);
    out[57..89].copy_from_slice(&keys.aek);
    out
}

fn check_keys(keys: &IdentityKeys) -> Result<()> {
    if is_zero(&keys.user) || keys.aik_version == 0 || is_zero(&keys.aek) {
        return Err(Error::Identity);
    }
    verifying_key(&keys.aik, Error::Identity).map(|_| ())
}

pub fn parse_identity(bytes: &[u8]) -> Result<IdentityKeys> {
    if bytes.len() != DXID_LEN {
        return Err(Error::Identity);
    }
    let mut reader = Reader::new(bytes, Error::Identity);
    reader.magic(DXID_MAGIC, FORMAT_VERSION)?;
    let keys = IdentityKeys {
        user: reader.array()?,
        aik_version: reader.u32()?,
        aik: reader.array()?,
        aek: reader.array()?,
    };
    let signature: [u8; SIGNATURE_LEN] = reader.array()?;
    reader.finish()?;
    check_keys(&keys)?;
    verify(
        &keys.aik,
        &t_d("identity"),
        &bytes[..DXID_SIGNED_LEN],
        &signature,
        Error::Identity,
    )?;
    Ok(keys)
}

pub fn verify_identity(bytes: &[u8], user: &Id, aik_version: u32) -> Result<IdentityKeys> {
    let keys = parse_identity(bytes)?;
    if keys.user == *user && keys.aik_version == aik_version {
        Ok(keys)
    } else {
        Err(Error::Identity)
    }
}

pub struct IdentitySecrets {
    seed: Zeroizing<[u8; KEY_LEN]>,
    aek_secret: Zeroizing<[u8; KEY_LEN]>,
}

impl fmt::Debug for IdentitySecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentitySecrets(..)")
    }
}

impl IdentitySecrets {
    pub fn new(seed: [u8; KEY_LEN], aek_secret: [u8; KEY_LEN]) -> Result<IdentitySecrets> {
        let secrets = IdentitySecrets {
            seed: Zeroizing::new(seed),
            aek_secret: Zeroizing::new(aek_secret),
        };
        if is_zero(secrets.seed.as_slice()) || is_zero(secrets.aek_secret.as_slice()) {
            return Err(Error::Random);
        }
        Ok(secrets)
    }

    #[cfg(feature = "client")]
    pub fn generate() -> Result<IdentitySecrets> {
        IdentitySecrets::new(crate::random::bytes()?, crate::random::bytes()?)
    }

    fn signing_key(&self) -> SigningKey {
        SigningKey::from_bytes(&self.seed)
    }

    pub fn aik(&self) -> [u8; KEY_LEN] {
        self.signing_key().verifying_key().to_bytes()
    }

    pub fn aek(&self) -> [u8; KEY_LEN] {
        XPublic::from(&StaticSecret::from(*self.aek_secret)).to_bytes()
    }

    pub fn keys(&self, user: Id, aik_version: u32) -> IdentityKeys {
        IdentityKeys {
            user,
            aik_version,
            aik: self.aik(),
            aek: self.aek(),
        }
    }

    pub fn sign(&self, label: &[u8], message: &[u8]) -> [u8; SIGNATURE_LEN] {
        let mut signed = Zeroizing::new(Vec::with_capacity(label.len() + message.len()));
        signed.extend_from_slice(label);
        signed.extend_from_slice(message);
        self.signing_key().sign(&signed).to_bytes()
    }

    pub(crate) fn aek_secret(&self) -> &[u8; KEY_LEN] {
        &self.aek_secret
    }

    pub fn plaintext(&self) -> Zeroizing<[u8; 2 * KEY_LEN]> {
        let mut out = Zeroizing::new([0u8; 2 * KEY_LEN]);
        out[..KEY_LEN].copy_from_slice(self.seed.as_slice());
        out[KEY_LEN..].copy_from_slice(self.aek_secret.as_slice());
        out
    }

    pub fn from_plaintext(plaintext: &[u8]) -> Result<IdentitySecrets> {
        if plaintext.len() != 2 * KEY_LEN {
            return Err(Error::Identity);
        }
        let mut seed = [0u8; KEY_LEN];
        let mut aek_secret = [0u8; KEY_LEN];
        seed.copy_from_slice(&plaintext[..KEY_LEN]);
        aek_secret.copy_from_slice(&plaintext[KEY_LEN..]);
        let secrets = IdentitySecrets::new(seed, aek_secret).map_err(|_| Error::Identity);
        seed.zeroize();
        aek_secret.zeroize();
        secrets
    }

    pub fn identity(&self, user: Id, aik_version: u32) -> Result<[u8; DXID_LEN]> {
        let keys = self.keys(user, aik_version);
        check_keys(&keys)?;
        let body = identity_body(&keys);
        let mut out = [0u8; DXID_LEN];
        out[..DXID_SIGNED_LEN].copy_from_slice(&body);
        out[DXID_SIGNED_LEN..].copy_from_slice(&self.sign(&t_d("identity"), &body));
        Ok(out)
    }
}

pub fn identity_info(aik_version: u32) -> Vec<u8> {
    let mut out = t_a("dm-identity");
    out.extend_from_slice(&aik_version.to_be_bytes());
    out
}

pub fn identity_key(
    vk: &[u8; KEY_LEN],
    user: &Id,
    aik_version: u32,
) -> Result<Zeroizing<[u8; 32]>> {
    hkdf::<32>(vk, user, &[&identity_info(aik_version)])
}

pub const AKI1_SEALED_LEN: usize = 2 * KEY_LEN + TAG_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealedIdentity {
    pub aik_version: u32,
    pub nonce: [u8; NONCE_LEN],
    pub sealed: [u8; AKI1_SEALED_LEN],
}

pub fn assemble_identity_secrets(
    aik_version: u32,
    nonce: &[u8; NONCE_LEN],
    sealed: &[u8],
) -> Result<[u8; AKI1_LEN]> {
    if aik_version == 0 || is_zero(nonce) || sealed.len() != AKI1_SEALED_LEN {
        return Err(Error::Identity);
    }
    let mut out = [0u8; AKI1_LEN];
    out[..4].copy_from_slice(&AKI1_MAGIC);
    out[4] = FORMAT_VERSION;
    out[5..9].copy_from_slice(&aik_version.to_be_bytes());
    out[9..21].copy_from_slice(nonce);
    out[21..].copy_from_slice(sealed);
    Ok(out)
}

pub fn parse_identity_secrets(bytes: &[u8]) -> Result<SealedIdentity> {
    if bytes.len() != AKI1_LEN {
        return Err(Error::Identity);
    }
    let mut reader = Reader::new(bytes, Error::Identity);
    reader.magic(AKI1_MAGIC, FORMAT_VERSION)?;
    let parsed = SealedIdentity {
        aik_version: reader.u32()?,
        nonce: reader.array()?,
        sealed: reader.array()?,
    };
    reader.finish()?;
    if parsed.aik_version == 0 || is_zero(&parsed.nonce) {
        return Err(Error::Identity);
    }
    Ok(parsed)
}

pub fn identity_aad(keys: &IdentityKeys) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 1 + ID_LEN + 4 + 2 * KEY_LEN);
    out.extend_from_slice(&AKI1_MAGIC);
    out.push(FORMAT_VERSION);
    out.extend_from_slice(&keys.user);
    out.extend_from_slice(&keys.aik_version.to_be_bytes());
    out.extend_from_slice(&keys.aik);
    out.extend_from_slice(&keys.aek);
    out
}

pub fn seal_identity_secrets(
    vk: &[u8; KEY_LEN],
    user: Id,
    aik_version: u32,
    secrets: &IdentitySecrets,
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; AKI1_LEN]> {
    if is_zero(&nonce) || aik_version == 0 {
        return Err(Error::Random);
    }
    let keys = secrets.keys(user, aik_version);
    let key = identity_key(vk, &user, aik_version)?;
    let mut sealed = Zeroizing::new([0u8; AKI1_SEALED_LEN]);
    sealed[..2 * KEY_LEN].copy_from_slice(secrets.plaintext().as_slice());
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached(
            (&nonce).into(),
            &identity_aad(&keys),
            (&mut sealed[..2 * KEY_LEN]).into(),
        )
        .map_err(|_| Error::Identity)?;
    sealed[2 * KEY_LEN..].copy_from_slice(&tag);
    assemble_identity_secrets(aik_version, &nonce, sealed.as_slice())
}

pub fn open_identity_secrets(
    vk: &[u8; KEY_LEN],
    keys: &IdentityKeys,
    sealed: &[u8],
) -> Result<IdentitySecrets> {
    let parts = parse_identity_secrets(sealed)?;
    if parts.aik_version != keys.aik_version {
        return Err(Error::Identity);
    }
    let mut body = Zeroizing::new([0u8; 2 * KEY_LEN]);
    body.copy_from_slice(&parts.sealed[..2 * KEY_LEN]);
    let tag: [u8; TAG_LEN] = parts.sealed[2 * KEY_LEN..]
        .try_into()
        .map_err(|_| Error::Identity)?;
    let key = identity_key(vk, &keys.user, keys.aik_version)?;
    Aes256Gcm::new((&*key).into())
        .decrypt_inout_detached(
            (&parts.nonce).into(),
            &identity_aad(keys),
            body.as_mut_slice().into(),
            (&tag).into(),
        )
        .map_err(|_| Error::Identity)?;
    let secrets = IdentitySecrets::from_plaintext(body.as_slice())?;
    if secrets.aik() == keys.aik && secrets.aek() == keys.aek {
        Ok(secrets)
    } else {
        Err(Error::Identity)
    }
}

pub fn fingerprint(user: &Id, aik: &[u8; KEY_LEN]) -> String {
    let digest = Sha512::new()
        .chain_update(t_d("fingerprint"))
        .chain_update(user)
        .chain_update(aik)
        .finalize();
    let mut out = String::with_capacity(FINGERPRINT_DIGITS);
    for chunk in digest.chunks_exact(5).take(6) {
        let value = chunk
            .iter()
            .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte));
        let _ = write!(out, "{:05}", value % 100_000);
    }
    out
}

pub fn safety_number(a: (&Id, &[u8; KEY_LEN]), b: (&Id, &[u8; KEY_LEN])) -> String {
    let (first, second) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let mut out = fingerprint(first.0, first.1);
    out.push_str(&fingerprint(second.0, second.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(seed: u8) -> IdentitySecrets {
        IdentitySecrets::new([seed; 32], [seed ^ 0x55; 32]).unwrap_or_else(|_| unreachable!())
    }

    const USER: Id = [7; 16];

    #[test]
    fn identity_statements_verify_and_bind_their_fields() {
        let secrets = secrets(1);
        let dxid = secrets.identity(USER, 3).unwrap_or_else(|_| unreachable!());
        let keys = verify_identity(&dxid, &USER, 3).unwrap_or_else(|_| unreachable!());
        assert_eq!(keys.aik, secrets.aik());
        assert_eq!(keys.aek, secrets.aek());
        assert_eq!(verify_identity(&dxid, &[8; 16], 3), Err(Error::Identity));
        assert_eq!(verify_identity(&dxid, &USER, 4), Err(Error::Identity));
        for index in [0, 4, 5, 21, 24, 25, 57, 89, DXID_LEN - 1] {
            let mut bad = dxid;
            bad[index] ^= 1;
            assert_eq!(parse_identity(&bad), Err(Error::Identity), "{index}");
        }
        assert_eq!(parse_identity(&dxid[..DXID_LEN - 1]), Err(Error::Identity));
        let mut longer = dxid.to_vec();
        longer.push(0);
        assert_eq!(parse_identity(&longer), Err(Error::Identity));
        assert_eq!(secrets.identity([0; 16], 1), Err(Error::Identity));
        assert_eq!(secrets.identity(USER, 0), Err(Error::Identity));
    }

    #[test]
    fn sealed_secrets_open_only_under_their_keys() {
        let secrets = secrets(2);
        let vk = [9u8; 32];
        let sealed = seal_identity_secrets(&vk, USER, 1, &secrets, [4; 12])
            .unwrap_or_else(|_| unreachable!());
        let keys = secrets.keys(USER, 1);
        let opened = open_identity_secrets(&vk, &keys, &sealed).unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.aik(), keys.aik);
        assert_eq!(
            open_identity_secrets(&[8; 32], &keys, &sealed).err(),
            Some(Error::Identity)
        );
        let other_user = IdentityKeys {
            user: [1; 16],
            ..keys
        };
        assert!(open_identity_secrets(&vk, &other_user, &sealed).is_err());
        let other_aek = IdentityKeys {
            aek: [3; 32],
            ..keys
        };
        assert!(open_identity_secrets(&vk, &other_aek, &sealed).is_err());
        for index in 0..AKI1_LEN {
            let mut bad = sealed;
            bad[index] ^= 0x80;
            assert!(open_identity_secrets(&vk, &keys, &bad).is_err(), "{index}");
        }
        assert_eq!(
            seal_identity_secrets(&vk, USER, 1, &secrets, [0; 12]).err(),
            Some(Error::Random)
        );
        assert!(IdentitySecrets::new([0; 32], [1; 32]).is_err());
    }

    #[test]
    fn safety_numbers_are_symmetric_sixty_digits() {
        let a = secrets(1).aik();
        let b = secrets(2).aik();
        let left = safety_number((&[1; 16], &a), (&[2; 16], &b));
        let right = safety_number((&[2; 16], &b), (&[1; 16], &a));
        assert_eq!(left, right);
        assert_eq!(left.len(), SAFETY_NUMBER_DIGITS);
        assert!(left.bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(&left[..30], fingerprint(&[1; 16], &a));
        assert_ne!(fingerprint(&[1; 16], &a), fingerprint(&[1; 16], &b));
    }
}
