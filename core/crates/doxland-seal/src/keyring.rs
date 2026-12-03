use argon2::{Algorithm, Argon2, Block, Params, Version};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::aead::{NONCE_LEN, TAG_LEN, is_zero, open_in_place, random_array, seal_in_place};
use crate::base32;
use crate::error::SealError;
use crate::keys::{KEY_LEN, hkdf32};
use crate::registry::{Principal, PurposeKeyId};

pub const MAGIC: &[u8; 4] = b"DXKR";
pub const VERSION: u8 = 0x02;
pub const VERSION_1: u8 = 0x01;
pub const WRAP_VERSION: u8 = 0x01;
pub const ZERO_RUN: u8 = 3;
pub const ID_LEN: usize = 16;
pub const SALT_LEN: usize = 32;
pub const WRAPPED_ROOT_LEN: usize = KEY_LEN + TAG_LEN;
pub const ENTRY_LEN: usize = 1 + 4 + 1 + 8 + KEY_LEN;
pub const ENTRIES_MAX: usize = 4_096;
pub const BODY_MAX: usize = ENTRIES_MAX * ENTRY_LEN;
pub const ARGON_M_MIN: u32 = 65_536;
pub const ARGON_M_MAX: u32 = 1_048_576;
pub const ARGON_M_DEFAULT: u32 = 262_144;
pub const ARGON_T_MIN: u8 = 2;
pub const ARGON_T_MAX: u8 = 10;
pub const ARGON_T_DEFAULT: u8 = 3;
pub const SHARES_MAX: u8 = 7;
pub const PASSPHRASE_LEN: usize = 25;
pub const SHARE_CHECK_LEN: usize = 4;
pub const METHOD_PASSPHRASE: u8 = 1;
pub const METHOD_SHARE: u8 = 2;
pub const RING_INFO: &[u8] = b"doxland-keyd-v1 keyring\0";
pub const PASSPHRASE_INFO: &[u8] = b"doxland-keyd-v1 passphrase\0";
pub const SHARE_INFO: &[u8] = b"doxland-keyd-v1 share\0";
pub const SHARE_CHECK_INFO: &[u8] = b"doxland-keyd-v1 share-check\0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassBlock {
    pub salt: [u8; SALT_LEN],
    pub m_kib: u32,
    pub t: u8,
    pub nonce: [u8; NONCE_LEN],
    pub wrapped: [u8; WRAPPED_ROOT_LEN],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareWrap {
    pub mask: u8,
    pub nonce: [u8; NONCE_LEN],
    pub wrapped: [u8; WRAPPED_ROOT_LEN],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharesBlock {
    pub k: u8,
    pub n: u8,
    pub wraps: Vec<ShareWrap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyringFile {
    pub version: u8,
    pub id: [u8; ID_LEN],
    pub revision: u64,
    pub passphrase: Option<PassBlock>,
    pub shares: Option<SharesBlock>,
    pub body_nonce: [u8; NONCE_LEN],
    pub body: Vec<u8>,
}

pub fn binomial(n: u8, k: u8) -> usize {
    if k > n || n > SHARES_MAX {
        return 0;
    }
    let mut out = 1usize;
    for i in 0..usize::from(k) {
        out = out * (usize::from(n) - i) / (i + 1);
    }
    out
}

pub fn subsets(n: u8, k: u8) -> Vec<u8> {
    if k > n || n > SHARES_MAX {
        return Vec::new();
    }
    (0u16..(1u16 << n))
        .filter_map(|mask| u8::try_from(mask).ok())
        .filter(|mask| mask.count_ones() == u32::from(k))
        .collect()
}

fn share_shape(k: u8, n: u8, index: u8) -> bool {
    (1..=n).contains(&k) && n <= SHARES_MAX && (1..=n).contains(&index)
}

fn argon_ok(m_kib: u32, t: u8) -> bool {
    (ARGON_M_MIN..=ARGON_M_MAX).contains(&m_kib) && (ARGON_T_MIN..=ARGON_T_MAX).contains(&t)
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], SealError> {
        let end = self.pos.checked_add(len).ok_or(SealError::Format)?;
        let out = self.data.get(self.pos..end).ok_or(SealError::Format)?;
        self.pos = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], SealError> {
        self.take(N)?.try_into().map_err(|_| SealError::Format)
    }

    fn u8(&mut self) -> Result<u8, SealError> {
        Ok(self.array::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32, SealError> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, SealError> {
        Ok(u64::from_be_bytes(self.array()?))
    }
}

impl KeyringFile {
    pub fn methods(&self) -> u8 {
        u8::from(self.passphrase.is_some()) | (u8::from(self.shares.is_some()) << 1)
    }

    pub fn header_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        out.extend_from_slice(MAGIC);
        out.push(self.version);
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.revision.to_be_bytes());
        out.push(self.methods());
        if let Some(block) = &self.passphrase {
            out.extend_from_slice(&block.salt);
            out.extend_from_slice(&block.m_kib.to_be_bytes());
            out.push(block.t);
            out.push(1);
            out.extend_from_slice(&block.nonce);
            out.extend_from_slice(&block.wrapped);
        }
        if let Some(block) = &self.shares {
            out.push(block.k);
            out.push(block.n);
            out.push(u8::try_from(block.wraps.len()).unwrap_or(u8::MAX));
            for wrap in &block.wraps {
                out.push(wrap.mask);
                out.extend_from_slice(&wrap.nonce);
                out.extend_from_slice(&wrap.wrapped);
            }
        }
        out
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, SealError> {
        let mut out = self.header_bytes();
        out.extend_from_slice(&self.body_nonce);
        out.extend_from_slice(
            &u32::try_from(self.body.len())
                .map_err(|_| SealError::TooLong)?
                .to_be_bytes(),
        );
        out.extend_from_slice(&self.body);
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<KeyringFile, SealError> {
        let mut reader = Reader {
            data: bytes,
            pos: 0,
        };
        if &reader.array::<4>()? != MAGIC {
            return Err(SealError::Format);
        }
        let version = reader.u8()?;
        if version != VERSION && version != VERSION_1 {
            return Err(SealError::Format);
        }
        let id: [u8; ID_LEN] = reader.array()?;
        let revision = reader.u64()?;
        let methods = reader.u8()?;
        if methods == 0 || methods & !0b11 != 0 || is_zero(&id) {
            return Err(SealError::Format);
        }
        let passphrase = if methods & 1 != 0 {
            let salt: [u8; SALT_LEN] = reader.array()?;
            let m_kib = reader.u32()?;
            let t = reader.u8()?;
            let p = reader.u8()?;
            let nonce: [u8; NONCE_LEN] = reader.array()?;
            let wrapped = reader.array()?;
            if p != 1 || !argon_ok(m_kib, t) || is_zero(&salt) || is_zero(&nonce) {
                return Err(SealError::Format);
            }
            Some(PassBlock {
                salt,
                m_kib,
                t,
                nonce,
                wrapped,
            })
        } else {
            None
        };
        let shares = if methods & 2 != 0 {
            let k = reader.u8()?;
            let n = reader.u8()?;
            let count = reader.u8()?;
            if k == 0 || k > n || n > SHARES_MAX || usize::from(count) != binomial(n, k) {
                return Err(SealError::Format);
            }
            let expected = subsets(n, k);
            let mut wraps = Vec::with_capacity(usize::from(count));
            for mask in expected {
                let got = reader.u8()?;
                let nonce: [u8; NONCE_LEN] = reader.array()?;
                let wrapped = reader.array()?;
                if got != mask || is_zero(&nonce) {
                    return Err(SealError::Format);
                }
                wraps.push(ShareWrap {
                    mask,
                    nonce,
                    wrapped,
                });
            }
            Some(SharesBlock { k, n, wraps })
        } else {
            None
        };
        let body_nonce: [u8; NONCE_LEN] = reader.array()?;
        let len = usize::try_from(reader.u32()?).map_err(|_| SealError::Format)?;
        if is_zero(&body_nonce)
            || !(TAG_LEN..=BODY_MAX + TAG_LEN).contains(&len)
            || !(len - TAG_LEN).is_multiple_of(ENTRY_LEN)
        {
            return Err(SealError::Format);
        }
        let body = reader.take(len)?.to_vec();
        if reader.pos != bytes.len() {
            return Err(SealError::Format);
        }
        Ok(KeyringFile {
            version,
            id,
            revision,
            passphrase,
            shares,
            body_nonce,
            body,
        })
    }
}

fn pass_aad(id: &[u8; ID_LEN], block: &PassBlock) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(MAGIC);
    out.push(WRAP_VERSION);
    out.extend_from_slice(id);
    out.push(METHOD_PASSPHRASE);
    out.extend_from_slice(&block.salt);
    out.extend_from_slice(&block.m_kib.to_be_bytes());
    out.push(block.t);
    out.push(1);
    out
}

fn share_aad(id: &[u8; ID_LEN], k: u8, n: u8, mask: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    out.extend_from_slice(MAGIC);
    out.push(WRAP_VERSION);
    out.extend_from_slice(id);
    out.push(METHOD_SHARE);
    out.extend_from_slice(&[k, n, mask]);
    out
}

pub fn normalise_passphrase(input: &[u8]) -> Result<Zeroizing<Vec<u8>>, SealError> {
    let mut out = Zeroizing::new(Vec::with_capacity(PASSPHRASE_LEN));
    for byte in input {
        match byte {
            b'-' | b' ' => {}
            other => {
                let upper = other.to_ascii_uppercase();
                if base32::symbol(upper).is_none() || out.len() == PASSPHRASE_LEN {
                    return Err(SealError::AuthFailed);
                }
                out.push(upper);
            }
        }
    }
    if out.len() == PASSPHRASE_LEN {
        Ok(out)
    } else {
        Err(SealError::AuthFailed)
    }
}

pub fn generate_passphrase() -> Result<Zeroizing<Vec<u8>>, SealError> {
    let mut random: Zeroizing<[u8; PASSPHRASE_LEN]> = Zeroizing::new(random_array()?);
    let out = Zeroizing::new(
        random
            .iter()
            .map(|byte| base32::symbol_byte(u32::from(*byte)))
            .collect(),
    );
    random.zeroize();
    Ok(out)
}

pub fn format_passphrase(normalised: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(PASSPHRASE_LEN + 4));
    for (index, chunk) in normalised.chunks(5).enumerate() {
        if index > 0 {
            out.push('-');
        }
        out.extend(chunk.iter().map(|byte| char::from(*byte)));
    }
    out
}

pub fn argon2id(
    passphrase: &[u8],
    salt: &[u8; SALT_LEN],
    m_kib: u32,
    t: u8,
) -> Result<Zeroizing<[u8; KEY_LEN]>, SealError> {
    if !argon_ok(m_kib, t) || passphrase.is_empty() {
        return Err(SealError::Format);
    }
    let params =
        Params::new(m_kib, u32::from(t), 1, Some(KEY_LEN)).map_err(|_| SealError::Format)?;
    let blocks = params.block_count();
    let context = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut memory: Vec<Block> = Vec::new();
    memory
        .try_reserve_exact(blocks)
        .map_err(|_| SealError::TooLong)?;
    memory.resize(blocks, Block::new());
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    let result =
        context.hash_password_into_with_memory(passphrase, salt, out.as_mut_slice(), &mut memory);
    memory.zeroize();
    result.map_err(|_| SealError::Format)?;
    Ok(out)
}

pub fn passphrase_key(
    id: &[u8; ID_LEN],
    argon_output: &[u8; KEY_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, SealError> {
    Ok(Zeroizing::new(hkdf32(
        argon_output,
        id,
        &[PASSPHRASE_INFO],
    )?))
}

pub fn share_key(
    id: &[u8; ID_LEN],
    k: u8,
    n: u8,
    shares: &[(u8, [u8; KEY_LEN])],
) -> Result<(u8, Zeroizing<[u8; KEY_LEN]>), SealError> {
    if shares.len() != usize::from(k) || k == 0 || k > n || n > SHARES_MAX {
        return Err(SealError::Format);
    }
    let mut mask = 0u8;
    let mut last = 0u8;
    let mut ikm = Zeroizing::new(Vec::with_capacity(shares.len() * KEY_LEN));
    for (index, secret) in shares {
        if *index == 0 || *index > n || *index <= last {
            return Err(SealError::Format);
        }
        last = *index;
        mask |= 1 << (index - 1);
        ikm.extend_from_slice(secret);
    }
    let key = hkdf32(&ikm, id, &[SHARE_INFO, &[k, n, mask]])?;
    Ok((mask, Zeroizing::new(key)))
}

pub fn share_check(id: &[u8; ID_LEN], index: u8, secret: &[u8; KEY_LEN]) -> [u8; SHARE_CHECK_LEN] {
    let mut hasher = Sha256::new();
    hasher.update(SHARE_CHECK_INFO);
    hasher.update(id);
    hasher.update([index]);
    hasher.update(secret);
    let digest = hasher.finalize();
    [digest[0], digest[1], digest[2], digest[3]]
}

pub fn format_share(
    id: &[u8; ID_LEN],
    k: u8,
    n: u8,
    index: u8,
    secret: &[u8; KEY_LEN],
) -> Result<Zeroizing<String>, SealError> {
    if !share_shape(k, n, index) || is_zero(secret) {
        return Err(SealError::Format);
    }
    let mut raw = Zeroizing::new([0u8; KEY_LEN + SHARE_CHECK_LEN]);
    raw[..KEY_LEN].copy_from_slice(secret);
    raw[KEY_LEN..].copy_from_slice(&share_check(id, index, secret));
    let encoded = base32::encode(&*raw);
    let mut out = Zeroizing::new(format!("dxs1-{k}of{n}-{index}-"));
    out.push_str(&encoded);
    Ok(out)
}

#[derive(Clone, PartialEq, Eq)]
pub struct ParsedShare {
    pub k: u8,
    pub n: u8,
    pub index: u8,
    pub secret: Zeroizing<[u8; KEY_LEN]>,
    pub check: [u8; SHARE_CHECK_LEN],
}

impl core::fmt::Debug for ParsedShare {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "ParsedShare({}of{}-{}, redacted)",
            self.k, self.n, self.index
        )
    }
}

fn digit(byte: u8) -> Result<u8, SealError> {
    if byte.is_ascii_digit() {
        Ok(byte - b'0')
    } else {
        Err(SealError::Format)
    }
}

pub fn parse_share(text: &[u8]) -> Result<ParsedShare, SealError> {
    let trimmed: Zeroizing<Vec<u8>> = Zeroizing::new(
        text.iter()
            .copied()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect(),
    );
    let rest = trimmed
        .strip_prefix(b"dxs1-".as_slice())
        .ok_or(SealError::Format)?;
    if rest.len() < 7 || rest[1] != b'o' || rest[2] != b'f' || rest[4] != b'-' || rest[6] != b'-' {
        return Err(SealError::Format);
    }
    let k = digit(rest[0])?;
    let n = digit(rest[3])?;
    let index = digit(rest[5])?;
    if !share_shape(k, n, index) {
        return Err(SealError::Format);
    }
    let upper: Zeroizing<Vec<u8>> =
        Zeroizing::new(rest[7..].iter().map(u8::to_ascii_uppercase).collect());
    let raw = base32::decode(&upper).ok_or(SealError::Format)?;
    if raw.len() != KEY_LEN + SHARE_CHECK_LEN {
        return Err(SealError::Format);
    }
    let mut secret = Zeroizing::new([0u8; KEY_LEN]);
    secret.copy_from_slice(&raw[..KEY_LEN]);
    if is_zero(&*secret) {
        return Err(SealError::Format);
    }
    let check = [
        raw[KEY_LEN],
        raw[KEY_LEN + 1],
        raw[KEY_LEN + 2],
        raw[KEY_LEN + 3],
    ];
    Ok(ParsedShare {
        k,
        n,
        index,
        secret,
        check,
    })
}

impl ParsedShare {
    pub fn verify(&self, id: &[u8; ID_LEN]) -> bool {
        use subtle::ConstantTimeEq;
        share_check(id, self.index, &self.secret)
            .ct_eq(&self.check)
            .into()
    }
}

fn wrap_root(
    key: &[u8; KEY_LEN],
    aad: &[u8],
    root: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
) -> Result<[u8; WRAPPED_ROOT_LEN], SealError> {
    let mut out = [0u8; WRAPPED_ROOT_LEN];
    out[..KEY_LEN].copy_from_slice(root);
    let tag = seal_in_place(key, nonce, aad, &mut out[..KEY_LEN])?;
    out[KEY_LEN..].copy_from_slice(&tag);
    Ok(out)
}

fn unwrap_root(
    key: &[u8; KEY_LEN],
    aad: &[u8],
    nonce: &[u8; NONCE_LEN],
    wrapped: &[u8; WRAPPED_ROOT_LEN],
    out: &mut [u8; KEY_LEN],
) -> Result<(), SealError> {
    out.copy_from_slice(&wrapped[..KEY_LEN]);
    let tag: &[u8; TAG_LEN] = wrapped[KEY_LEN..]
        .try_into()
        .map_err(|_| SealError::Format)?;
    if open_in_place(key, nonce, aad, out, tag).is_err() || is_zero(out) {
        out.zeroize();
        return Err(SealError::AuthFailed);
    }
    Ok(())
}

pub fn pass_block(
    id: &[u8; ID_LEN],
    argon_output: &[u8; KEY_LEN],
    salt: [u8; SALT_LEN],
    m_kib: u32,
    t: u8,
    root: &[u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
) -> Result<PassBlock, SealError> {
    let mut block = PassBlock {
        salt,
        m_kib,
        t,
        nonce,
        wrapped: [0; WRAPPED_ROOT_LEN],
    };
    let key = passphrase_key(id, argon_output)?;
    block.wrapped = wrap_root(&key, &pass_aad(id, &block), root, &nonce)?;
    Ok(block)
}

pub fn shares_block(
    id: &[u8; ID_LEN],
    k: u8,
    n: u8,
    secrets: &[[u8; KEY_LEN]],
    root: &[u8; KEY_LEN],
    mut nonce: impl FnMut() -> Result<[u8; NONCE_LEN], SealError>,
) -> Result<SharesBlock, SealError> {
    if secrets.len() != usize::from(n) || k == 0 || k > n || n > SHARES_MAX {
        return Err(SealError::Format);
    }
    let mut wraps = Vec::new();
    for mask in subsets(n, k) {
        let chosen: Vec<(u8, [u8; KEY_LEN])> = (1..=n)
            .filter(|index| mask & (1 << (index - 1)) != 0)
            .map(|index| (index, secrets[usize::from(index - 1)]))
            .collect();
        let (got, key) = share_key(id, k, n, &chosen)?;
        if got != mask {
            return Err(SealError::Format);
        }
        let nonce = nonce()?;
        wraps.push(ShareWrap {
            mask,
            nonce,
            wrapped: wrap_root(&key, &share_aad(id, k, n, mask), root, &nonce)?,
        });
    }
    Ok(SharesBlock { k, n, wraps })
}

pub fn open_with_passphrase_key(
    file: &KeyringFile,
    argon_output: &[u8; KEY_LEN],
    root_out: &mut [u8; KEY_LEN],
) -> Result<(), SealError> {
    let block = file.passphrase.as_ref().ok_or(SealError::AuthFailed)?;
    let key = passphrase_key(&file.id, argon_output)?;
    unwrap_root(
        &key,
        &pass_aad(&file.id, block),
        &block.nonce,
        &block.wrapped,
        root_out,
    )
}

pub fn open_with_shares(
    file: &KeyringFile,
    shares: &[(u8, [u8; KEY_LEN])],
    root_out: &mut [u8; KEY_LEN],
) -> Result<(), SealError> {
    let block = file.shares.as_ref().ok_or(SealError::AuthFailed)?;
    let (mask, key) = share_key(&file.id, block.k, block.n, shares)?;
    let wrap = block
        .wraps
        .iter()
        .find(|wrap| wrap.mask == mask)
        .ok_or(SealError::AuthFailed)?;
    unwrap_root(
        &key,
        &share_aad(&file.id, block.k, block.n, mask),
        &wrap.nonce,
        &wrap.wrapped,
        root_out,
    )
}

pub fn ring_key(
    root: &[u8; KEY_LEN],
    id: &[u8; ID_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, SealError> {
    Ok(Zeroizing::new(hkdf32(root, id, &[RING_INFO])?))
}

pub fn seal_body(
    file: &mut KeyringFile,
    ring: &[u8; KEY_LEN],
    plain: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<(), SealError> {
    validate_body(plain)?;
    file.body_nonce = nonce;
    let mut body = plain.to_vec();
    let aad = file.header_bytes();
    let tag = match seal_in_place(ring, &nonce, &aad, &mut body) {
        Ok(tag) => tag,
        Err(error) => {
            body.zeroize();
            return Err(error);
        }
    };
    body.extend_from_slice(&tag);
    file.body = body;
    Ok(())
}

pub fn open_body(
    file: &KeyringFile,
    ring: &[u8; KEY_LEN],
    out: &mut [u8],
) -> Result<usize, SealError> {
    let len = file.body.len() - TAG_LEN;
    if out.len() < len {
        return Err(SealError::TooLong);
    }
    let (cipher, tag) = file.body.split_at(len);
    let tag: &[u8; TAG_LEN] = tag.try_into().map_err(|_| SealError::Format)?;
    out[..len].copy_from_slice(cipher);
    if open_in_place(
        ring,
        &file.body_nonce,
        &file.header_bytes(),
        &mut out[..len],
        tag,
    )
    .is_err()
    {
        out[..len].zeroize();
        return Err(SealError::AuthFailed);
    }
    let checked = validate_body(&out[..len]).and_then(|_| {
        if file.version == VERSION_1 && zero_runs(&out[..len]).next().is_some() {
            Err(SealError::Format)
        } else {
            Ok(len)
        }
    });
    if checked.is_err() {
        out[..len].zeroize();
    }
    checked
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryKind {
    Kek,
    Purpose,
}

impl EntryKind {
    pub const fn byte(self) -> u8 {
        match self {
            EntryKind::Kek => 1,
            EntryKind::Purpose => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryState {
    Active,
    Retiring,
    Retired,
}

impl EntryState {
    pub const fn byte(self) -> u8 {
        match self {
            EntryState::Active => 1,
            EntryState::Retiring => 2,
            EntryState::Retired => 3,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<EntryState> {
        match byte {
            1 => Some(EntryState::Active),
            2 => Some(EntryState::Retiring),
            3 => Some(EntryState::Retired),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EntryView<'a> {
    pub kind: EntryKind,
    pub id: u32,
    pub state: EntryState,
    pub since: u64,
    pub key: &'a [u8; KEY_LEN],
}

impl core::fmt::Debug for EntryView<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EntryView")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .field("state", &self.state)
            .field("since", &self.since)
            .finish_non_exhaustive()
    }
}

impl EntryView<'_> {
    pub fn purpose(&self) -> Option<(PurposeKeyId, u32)> {
        match self.kind {
            EntryKind::Purpose => PurposeKeyId::from_id(u8::try_from(self.id >> 24).ok()?)
                .map(|key| (key, self.id & 0x00FF_FFFF)),
            EntryKind::Kek => None,
        }
    }
}

pub fn purpose_entry_id(key: PurposeKeyId, version: u32) -> Option<u32> {
    if version == 0 || version > 0x00FF_FFFF || key.epoch().is_some() {
        return None;
    }
    Some((u32::from(key.id()) << 24) | version)
}

fn entry(chunk: &[u8]) -> Result<EntryView<'_>, SealError> {
    let kind = match chunk[0] {
        1 => EntryKind::Kek,
        2 => EntryKind::Purpose,
        _ => return Err(SealError::Format),
    };
    let id = u32::from_be_bytes([chunk[1], chunk[2], chunk[3], chunk[4]]);
    let state = EntryState::from_byte(chunk[5]).ok_or(SealError::Format)?;
    let since = u64::from_be_bytes(chunk[6..14].try_into().map_err(|_| SealError::Format)?);
    let key: &[u8; KEY_LEN] = chunk[14..].try_into().map_err(|_| SealError::Format)?;
    let view = EntryView {
        kind,
        id,
        state,
        since,
        key,
    };
    let valid_id = match kind {
        EntryKind::Kek => id >= 1,
        EntryKind::Purpose => view
            .purpose()
            .is_some_and(|(purpose, version)| purpose_entry_id(purpose, version) == Some(id)),
    };
    if !valid_id || is_zero(key) {
        return Err(SealError::Format);
    }
    Ok(view)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZeroRun {
    pub generation: u32,
    pub principal: Principal,
    pub minute: u64,
}

fn zero_run(chunk: &[u8]) -> Result<Option<ZeroRun>, SealError> {
    let Some((&ZERO_RUN, rest)) = chunk.split_first() else {
        return Ok(None);
    };
    if rest.len() != ENTRY_LEN - 1 {
        return Err(SealError::Format);
    }
    let generation = u32::from_be_bytes(rest[..4].try_into().map_err(|_| SealError::Format)?);
    let principal = Principal::from_id(rest[4]).ok_or(SealError::Format)?;
    let minute = u64::from_be_bytes(rest[5..13].try_into().map_err(|_| SealError::Format)?);
    if generation == 0 || minute == 0 || !is_zero(&rest[13..]) {
        return Err(SealError::Format);
    }
    Ok(Some(ZeroRun {
        generation,
        principal,
        minute,
    }))
}

pub fn zero_runs(plain: &[u8]) -> impl Iterator<Item = ZeroRun> + '_ {
    plain
        .chunks_exact(ENTRY_LEN)
        .filter_map(|chunk| zero_run(chunk).ok().flatten())
}

pub fn write_zero_run(out: &mut [u8], run: &ZeroRun) -> Result<(), SealError> {
    if out.len() != ENTRY_LEN || run.generation == 0 || run.minute == 0 {
        return Err(SealError::Format);
    }
    out[0] = ZERO_RUN;
    out[1..5].copy_from_slice(&run.generation.to_be_bytes());
    out[5] = run.principal.id();
    out[6..14].copy_from_slice(&run.minute.to_be_bytes());
    out[14..].fill(0);
    Ok(())
}

pub fn validate_body(plain: &[u8]) -> Result<usize, SealError> {
    if !plain.len().is_multiple_of(ENTRY_LEN) || plain.len() > BODY_MAX {
        return Err(SealError::Format);
    }
    let mut previous: Option<(u8, u32, u8)> = None;
    let mut active_keks = 0usize;
    for chunk in plain.chunks_exact(ENTRY_LEN) {
        let order = if let Some(run) = zero_run(chunk)? {
            (ZERO_RUN, run.generation, run.principal.id())
        } else {
            let view = entry(chunk)?;
            if view.kind == EntryKind::Kek && view.state == EntryState::Active {
                active_keks += 1;
            }
            (view.kind.byte(), view.id, 0)
        };
        if previous.is_some_and(|before| before >= order) {
            return Err(SealError::Format);
        }
        previous = Some(order);
    }
    if active_keks > 1 {
        return Err(SealError::Format);
    }
    Ok(plain.len() / ENTRY_LEN)
}

pub fn entries(plain: &[u8]) -> impl Iterator<Item = EntryView<'_>> {
    plain
        .chunks_exact(ENTRY_LEN)
        .filter_map(|chunk| entry(chunk).ok())
}

pub fn write_entry(
    out: &mut [u8],
    kind: EntryKind,
    id: u32,
    state: EntryState,
    since: u64,
    key: &[u8; KEY_LEN],
) -> Result<(), SealError> {
    if out.len() != ENTRY_LEN {
        return Err(SealError::Format);
    }
    out[0] = kind.byte();
    out[1..5].copy_from_slice(&id.to_be_bytes());
    out[5] = state.byte();
    out[6..14].copy_from_slice(&since.to_be_bytes());
    out[14..].copy_from_slice(key);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; ID_LEN] = [7; ID_LEN];

    fn body() -> Vec<u8> {
        let mut out = vec![0u8; ENTRY_LEN * 3];
        write_entry(
            &mut out[..ENTRY_LEN],
            EntryKind::Kek,
            1,
            EntryState::Active,
            10,
            &[1; 32],
        )
        .unwrap();
        write_entry(
            &mut out[ENTRY_LEN..ENTRY_LEN * 2],
            EntryKind::Purpose,
            purpose_entry_id(PurposeKeyId::CoreIds, 1).unwrap(),
            EntryState::Active,
            10,
            &[2; 32],
        )
        .unwrap();
        write_entry(
            &mut out[ENTRY_LEN * 2..],
            EntryKind::Purpose,
            purpose_entry_id(PurposeKeyId::WebLogin, 1).unwrap(),
            EntryState::Active,
            10,
            &[3; 32],
        )
        .unwrap();
        out
    }

    fn shares_only(k: u8, n: u8) -> (KeyringFile, Vec<[u8; 32]>, [u8; 32]) {
        let root = [9u8; 32];
        let secrets: Vec<[u8; 32]> = (1..=n).map(|i| [i + 100; 32]).collect();
        let mut counter = 0u8;
        let shares = shares_block(&ID, k, n, &secrets, &root, || {
            counter += 1;
            Ok([counter; 24])
        })
        .unwrap();
        let mut file = KeyringFile {
            version: VERSION,
            id: ID,
            revision: 1,
            passphrase: None,
            shares: Some(shares),
            body_nonce: [1; 24],
            body: Vec::new(),
        };
        let ring = ring_key(&root, &ID).unwrap();
        seal_body(&mut file, &ring, &body(), [5; 24]).unwrap();
        (file, secrets, root)
    }

    #[test]
    fn share_shapes_are_checked_before_formatting_and_counting() {
        let secret = [0x42u8; 32];
        assert!(format_share(&ID, 7, 7, 7, &secret).is_ok());
        for (k, n, index) in [
            (0, 3, 1),
            (4, 3, 1),
            (2, 8, 1),
            (2, 3, 0),
            (2, 3, 4),
            (1, 10, 10),
        ] {
            assert_eq!(
                format_share(&ID, k, n, index, &secret),
                Err(SealError::Format),
                "{k} {n} {index}"
            );
        }
        assert_eq!(format_share(&ID, 2, 3, 1, &[0; 32]), Err(SealError::Format));
        for (k, n, index) in [(1u8, 1u8, 1u8), (2, 3, 3), (7, 7, 7), (1, 7, 7)] {
            let text = format_share(&ID, k, n, index, &secret).unwrap();
            let parsed = parse_share(text.as_bytes()).unwrap();
            assert_eq!((parsed.k, parsed.n, parsed.index), (k, n, index));
            assert!(parsed.verify(&ID));
        }
        assert_eq!(binomial(8, 1), 0);
        assert_eq!(binomial(u8::MAX, 127), 0);
        assert!(subsets(8, 1).is_empty());
        assert!(subsets(16, 1).is_empty());
        assert!(subsets(u8::MAX, u8::MAX).is_empty());
        assert!(subsets(3, 4).is_empty());
        assert_eq!(subsets(7, 1).len(), 7);
    }

    #[test]
    fn binomials_and_subsets() {
        assert_eq!(binomial(7, 3), 35);
        assert_eq!(binomial(7, 4), 35);
        assert_eq!(binomial(3, 2), 3);
        assert_eq!(subsets(3, 2), vec![0b011, 0b101, 0b110]);
        assert_eq!(subsets(7, 7), vec![0b111_1111]);
    }

    #[test]
    fn shares_unseal_with_any_threshold_set() {
        let (file, secrets, root) = shares_only(2, 3);
        let bytes = file.to_bytes().unwrap();
        let parsed = KeyringFile::parse(&bytes).unwrap();
        assert_eq!(parsed, file);
        for pair in [(1u8, 2u8), (1, 3), (2, 3)] {
            let mut out = [0u8; 32];
            open_with_shares(
                &parsed,
                &[
                    (pair.0, secrets[usize::from(pair.0 - 1)]),
                    (pair.1, secrets[usize::from(pair.1 - 1)]),
                ],
                &mut out,
            )
            .unwrap();
            assert_eq!(out, root);
        }
        let mut out = [0u8; 32];
        assert_eq!(
            open_with_shares(&parsed, &[(1, secrets[0]), (2, [1; 32])], &mut out),
            Err(SealError::AuthFailed)
        );
        assert_eq!(out, [0; 32]);
        assert_eq!(
            open_with_shares(&parsed, &[(1, secrets[0])], &mut out),
            Err(SealError::Format)
        );
        assert_eq!(
            open_with_shares(&parsed, &[(2, secrets[1]), (1, secrets[0])], &mut out),
            Err(SealError::Format)
        );
        let ring = ring_key(&root, &ID).unwrap();
        let mut plain = vec![0u8; BODY_MAX];
        let len = open_body(&parsed, &ring, &mut plain).unwrap();
        assert_eq!(&plain[..len], body().as_slice());
        assert_eq!(entries(&plain[..len]).count(), 3);
    }

    #[test]
    fn header_tampering_breaks_the_body() {
        let (file, _, root) = shares_only(1, 1);
        let ring = ring_key(&root, &ID).unwrap();
        let mut rolled = file.clone();
        rolled.revision = 0;
        let mut plain = vec![0u8; BODY_MAX];
        assert_eq!(
            open_body(&rolled, &ring, &mut plain),
            Err(SealError::AuthFailed)
        );
        let mut bytes = file.to_bytes().unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let tampered = KeyringFile::parse(&bytes).unwrap();
        assert_eq!(
            open_body(&tampered, &ring, &mut plain),
            Err(SealError::AuthFailed)
        );
    }

    #[test]
    fn strict_parsing() {
        let (file, _, _) = shares_only(2, 3);
        let bytes = file.to_bytes().unwrap();
        assert!(KeyringFile::parse(&bytes[..bytes.len() - 1]).is_err());
        let mut extended = bytes.clone();
        extended.push(0);
        assert!(KeyringFile::parse(&extended).is_err());
        let mut bad_magic = bytes.clone();
        bad_magic[0] = b'X';
        assert!(KeyringFile::parse(&bad_magic).is_err());
        let mut no_methods = bytes.clone();
        no_methods[29] = 0;
        assert!(KeyringFile::parse(&no_methods).is_err());
        let mut bad_order = bytes.clone();
        bad_order[33] = 0b110;
        assert!(KeyringFile::parse(&bad_order).is_err());
        let mut bad_count = bytes;
        bad_count[32] = 2;
        assert!(KeyringFile::parse(&bad_count).is_err());
    }

    #[test]
    fn body_rules() {
        let good = body();
        assert_eq!(validate_body(&good), Ok(3));
        let mut swapped = good.clone();
        swapped[..ENTRY_LEN].copy_from_slice(&good[ENTRY_LEN..ENTRY_LEN * 2]);
        swapped[ENTRY_LEN..ENTRY_LEN * 2].copy_from_slice(&good[..ENTRY_LEN]);
        assert!(validate_body(&swapped).is_err());
        let mut duplicate = good.clone();
        duplicate[ENTRY_LEN * 2..].copy_from_slice(&good[ENTRY_LEN..ENTRY_LEN * 2]);
        assert!(validate_body(&duplicate).is_err());
        let mut zero_key = good.clone();
        zero_key[14..ENTRY_LEN].copy_from_slice(&[0; 32]);
        assert!(validate_body(&zero_key).is_err());
        let mut bad_kind = good.clone();
        bad_kind[0] = 4;
        assert!(validate_body(&bad_kind).is_err());
        let mut keyed_zero_run = good.clone();
        keyed_zero_run[0] = ZERO_RUN;
        assert!(validate_body(&keyed_zero_run).is_err());
        let mut epoch_purpose = good.clone();
        epoch_purpose[ENTRY_LEN + 1] = PurposeKeyId::Ip.id();
        assert!(validate_body(&epoch_purpose).is_err());
        assert!(validate_body(&good[..=ENTRY_LEN]).is_err());
        let mut two_active = vec![0u8; ENTRY_LEN * 2];
        write_entry(
            &mut two_active[..ENTRY_LEN],
            EntryKind::Kek,
            1,
            EntryState::Active,
            1,
            &[1; 32],
        )
        .unwrap();
        write_entry(
            &mut two_active[ENTRY_LEN..],
            EntryKind::Kek,
            2,
            EntryState::Active,
            1,
            &[1; 32],
        )
        .unwrap();
        assert!(validate_body(&two_active).is_err());
    }

    fn run(generation: u32, principal: Principal, minute: u64) -> ZeroRun {
        ZeroRun {
            generation,
            principal,
            minute,
        }
    }

    fn with_runs(runs: &[ZeroRun]) -> Vec<u8> {
        let mut out = body();
        for zero in runs {
            let mut chunk = [0u8; ENTRY_LEN];
            write_zero_run(&mut chunk, zero).unwrap();
            out.extend_from_slice(&chunk);
        }
        out
    }

    #[test]
    fn zero_runs_are_ordered_entries_with_a_zero_key_field() {
        let runs = [
            run(1, Principal::Core, 29_895_840),
            run(1, Principal::Web, 29_895_841),
            run(2, Principal::Core, 29_895_900),
        ];
        let plain = with_runs(&runs);
        assert_eq!(validate_body(&plain), Ok(6));
        assert_eq!(zero_runs(&plain).collect::<Vec<_>>(), runs);
        assert_eq!(entries(&plain).count(), 3);
        let first = 3 * ENTRY_LEN;
        assert_eq!(plain[first], ZERO_RUN);
        assert_eq!(&plain[first + 1..first + 5], &1u32.to_be_bytes());
        assert_eq!(plain[first + 5], Principal::Core.id());
        assert_eq!(&plain[first + 6..first + 14], &29_895_840u64.to_be_bytes());
        assert!(plain[first + 14..first + ENTRY_LEN].iter().all(|b| *b == 0));
        let mut keyed = plain.clone();
        keyed[first + ENTRY_LEN - 1] = 1;
        assert_eq!(validate_body(&keyed), Err(SealError::Format));
        let mut unknown_principal = plain.clone();
        unknown_principal[first + 5] = 9;
        assert_eq!(validate_body(&unknown_principal), Err(SealError::Format));
        let mut zero_generation = plain.clone();
        zero_generation[first + 1..first + 5].fill(0);
        assert_eq!(validate_body(&zero_generation), Err(SealError::Format));
        let mut zero_minute = plain.clone();
        zero_minute[first + 6..first + 14].fill(0);
        assert_eq!(validate_body(&zero_minute), Err(SealError::Format));
        let duplicate = with_runs(&[runs[0], runs[0]]);
        assert_eq!(validate_body(&duplicate), Err(SealError::Format));
        let disordered = with_runs(&[runs[1], runs[0]]);
        assert_eq!(validate_body(&disordered), Err(SealError::Format));
        let mut before_keys = with_runs(&[runs[0]]);
        let tail = before_keys.split_off(3 * ENTRY_LEN);
        before_keys.splice(0..0, tail);
        assert_eq!(validate_body(&before_keys), Err(SealError::Format));
        let mut key_entry_with_zero_key = body();
        key_entry_with_zero_key[14..ENTRY_LEN].fill(0);
        assert_eq!(
            validate_body(&key_entry_with_zero_key),
            Err(SealError::Format)
        );
        assert!(write_zero_run(&mut [0u8; ENTRY_LEN], &run(0, Principal::Core, 1)).is_err());
        assert!(write_zero_run(&mut [0u8; ENTRY_LEN], &run(1, Principal::Core, 0)).is_err());
        assert!(write_zero_run(&mut [0u8; ENTRY_LEN - 1], &run(1, Principal::Core, 1)).is_err());
    }

    #[test]
    fn version_one_files_are_read_and_may_not_carry_zero_runs() {
        let (mut file, _, root) = shares_only(2, 3);
        let ring = ring_key(&root, &ID).unwrap();
        file.version = VERSION_1;
        seal_body(&mut file, &ring, &body(), [6; 24]).unwrap();
        let parsed = KeyringFile::parse(&file.to_bytes().unwrap()).unwrap();
        assert_eq!(parsed.version, VERSION_1);
        let mut plain = vec![0u8; BODY_MAX];
        assert_eq!(open_body(&parsed, &ring, &mut plain), Ok(3 * ENTRY_LEN));
        let runs = with_runs(&[run(1, Principal::Core, 5)]);
        seal_body(&mut file, &ring, &runs, [7; 24]).unwrap();
        assert_eq!(open_body(&file, &ring, &mut plain), Err(SealError::Format));
        assert!(plain[..runs.len()].iter().all(|b| *b == 0));
        file.version = VERSION;
        seal_body(&mut file, &ring, &runs, [8; 24]).unwrap();
        assert_eq!(open_body(&file, &ring, &mut plain), Ok(runs.len()));
        let mut downgraded = file.clone();
        downgraded.version = VERSION_1;
        assert_eq!(
            open_body(&downgraded, &ring, &mut plain),
            Err(SealError::AuthFailed)
        );
        let mut bytes = file.to_bytes().unwrap();
        bytes[4] = 0x03;
        assert!(KeyringFile::parse(&bytes).is_err());
        bytes[4] = 0x00;
        assert!(KeyringFile::parse(&bytes).is_err());
    }

    #[test]
    fn unlock_wraps_do_not_depend_on_the_file_version() {
        let (mut file, secrets, root) = shares_only(2, 3);
        file.version = VERSION_1;
        let mut out = [0u8; 32];
        open_with_shares(&file, &[(1, secrets[0]), (3, secrets[2])], &mut out).unwrap();
        assert_eq!(out, root);
        file.version = VERSION;
        open_with_shares(&file, &[(1, secrets[0]), (2, secrets[1])], &mut out).unwrap();
        assert_eq!(out, root);
    }

    #[test]
    fn passphrases() {
        let generated = generate_passphrase().unwrap();
        assert_eq!(generated.len(), PASSPHRASE_LEN);
        let formatted = format_passphrase(&generated);
        assert_eq!(formatted.len(), 29);
        assert_eq!(
            normalise_passphrase(formatted.as_bytes()).unwrap(),
            generated
        );
        let lower = formatted.to_ascii_lowercase().replace('-', " ");
        assert_eq!(normalise_passphrase(lower.as_bytes()).unwrap(), generated);
        assert!(normalise_passphrase(b"ABCDE").is_err());
        assert!(normalise_passphrase(b"ABCDE-FGHIJ-KLMNO-PQRST-UVWX1").is_err());
        assert!(normalise_passphrase(b"ABCDE-FGHIJ-KLMNO-PQRST-UVWXYZ").is_err());
    }

    #[test]
    fn shares_text_round_trip() {
        let secret = [0x42u8; 32];
        let text = format_share(&ID, 2, 3, 2, &secret).unwrap();
        assert!(text.starts_with("dxs1-2of3-2-"));
        let parsed = parse_share(text.as_bytes()).unwrap();
        assert_eq!((parsed.k, parsed.n, parsed.index), (2, 3, 2));
        assert_eq!(*parsed.secret, secret);
        assert!(parsed.verify(&ID));
        assert!(!parsed.verify(&[8; ID_LEN]));
        let mut typo = text.to_string();
        let at = typo.len() - 3;
        let replacement = if typo.as_bytes()[at] == b'A' {
            "B"
        } else {
            "A"
        };
        typo.replace_range(at..=at, replacement);
        assert!(parse_share(typo.as_bytes()).map_or(true, |share| !share.verify(&ID)));
        assert!(parse_share(b"dxs1-4of3-1-AAAA").is_err());
        assert!(parse_share(b"dxs1-2of3-0-AAAA").is_err());
        assert!(parse_share(b"nope").is_err());
        assert!(format!("{parsed:?}").contains("redacted"));
    }

    #[test]
    fn argon_bounds() {
        assert!(argon2id(b"x", &[1; 32], 1_024, 3).is_err());
        assert!(argon2id(b"x", &[1; 32], ARGON_M_MIN, 1).is_err());
        assert!(argon2id(b"", &[1; 32], ARGON_M_MIN, 2).is_err());
    }
}
