use zeroize::Zeroizing;

use crate::error::Error;
use crate::kdf::MasterKey;
use crate::limits::{KEY_LEN, NONCE_LEN, NONCE_PREFIX_LEN, SALT_LEN};
use crate::paste::EnvelopeRandom;
use crate::photo::{ATT_ID_LEN, ManifestRandom, PhotoRandom, PhotoRoot};

pub(crate) fn fill(bytes: &mut [u8]) -> Result<(), Error> {
    getrandom::fill(bytes).map_err(|_| Error::Entropy)?;
    if bytes.iter().all(|b| *b == 0) {
        return Err(Error::Entropy);
    }
    Ok(())
}

pub fn random_master_key() -> Result<MasterKey, Error> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    fill(key.as_mut_slice())?;
    Ok(MasterKey::new(key))
}

pub fn random_paste_salt() -> Result<[u8; SALT_LEN], Error> {
    let mut salt = [0u8; SALT_LEN];
    fill(&mut salt)?;
    Ok(salt)
}

pub fn random_comment_nonce() -> Result<[u8; NONCE_LEN], Error> {
    let mut nonce = [0u8; NONCE_LEN];
    fill(&mut nonce)?;
    Ok(nonce)
}

pub(crate) fn random_array<const N: usize>() -> Result<[u8; N], Error> {
    let mut out = [0u8; N];
    fill(&mut out)?;
    Ok(out)
}

pub fn random_photo_root() -> Result<PhotoRoot, Error> {
    let mut root = Zeroizing::new([0u8; 32]);
    fill(root.as_mut_slice())?;
    PhotoRoot::from_secret(root)
}

pub fn random_att_id() -> Result<[u8; ATT_ID_LEN], Error> {
    random_array()
}

impl PhotoRandom {
    pub fn generate() -> Result<Self, Error> {
        Ok(Self {
            att_salt: random_array()?,
            nonce_prefix: random_array()?,
        })
    }
}

impl ManifestRandom {
    pub fn generate() -> Result<Self, Error> {
        Ok(Self {
            manifest_salt: random_array()?,
            nonce: random_array()?,
        })
    }
}

impl EnvelopeRandom {
    pub fn generate() -> Result<Self, Error> {
        let mut envelope_salt = [0u8; SALT_LEN];
        let mut nonce_prefix = [0u8; NONCE_PREFIX_LEN];
        fill(&mut envelope_salt)?;
        fill(&mut nonce_prefix)?;
        Ok(Self {
            envelope_salt,
            nonce_prefix,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_values_differ() {
        let a = random_paste_salt().unwrap();
        let b = random_paste_salt().unwrap();
        assert_ne!(a, b);
        let x = EnvelopeRandom::generate().unwrap();
        let y = EnvelopeRandom::generate().unwrap();
        assert_ne!(x, y);
        assert_ne!(
            random_comment_nonce().unwrap(),
            random_comment_nonce().unwrap()
        );
        assert_ne!(
            random_master_key().unwrap().encode(),
            random_master_key().unwrap().encode()
        );
        assert_ne!(
            PhotoRandom::generate().unwrap(),
            PhotoRandom::generate().unwrap()
        );
        assert_ne!(
            ManifestRandom::generate().unwrap(),
            ManifestRandom::generate().unwrap()
        );
        assert_ne!(random_att_id().unwrap(), random_att_id().unwrap());
        assert_ne!(
            random_photo_root().unwrap().bytes(),
            random_photo_root().unwrap().bytes()
        );
    }
}
