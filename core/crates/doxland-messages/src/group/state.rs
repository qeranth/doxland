use core::fmt;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{AeadInOut, KeyInit};
use zeroize::Zeroizing;

use crate::bytes::{ID_LEN, Id, KEY_LEN, NONCE_LEN, Reader, SIGNATURE_LEN, TAG_LEN, is_zero, t_g};
use crate::crew::{LogKind, Role};
use crate::error::{Error, Result};
use crate::group::{GROUP_VERSION, state_key};
use crate::history::CrewHistory;
use crate::identity::{IdentitySecrets, verify};
use crate::record::{PhotoSet, encode_photo_set, parse_photo_set};
use crate::text::{
    GROUP_NAME_MAX_BYTES, GROUP_TOPIC_MAX_BYTES, is_valid_group_name, is_valid_group_topic,
};

pub const STATE_MAGIC: [u8; 4] = *b"DXGS";
pub const STATE_HEADER_LEN: usize = 4 + 1 + ID_LEN + 4 + 4;
pub const STATE_PLAIN_LEN: usize = 2_048;
pub const STATE_LEN: usize = STATE_HEADER_LEN + NONCE_LEN + STATE_PLAIN_LEN + TAG_LEN;
pub const CONTENT_VERSION: u8 = 0x01;
pub const CONTENT_FIXED_LEN: usize = 1 + ID_LEN + 4 + 8 + ID_LEN + 3 * 2;
pub const AVATAR_MAX: usize = 256;
pub const CONTENT_MAX: usize =
    CONTENT_FIXED_LEN + GROUP_NAME_MAX_BYTES + GROUP_TOPIC_MAX_BYTES + AVATAR_MAX;
const AVATAR_VARIANTS: [u8; 2] = [0, 1];

#[derive(Clone, PartialEq, Eq)]
pub struct StateContent {
    pub group: Id,
    pub state_version: u32,
    pub log_seq: u64,
    pub editor: Id,
    pub name: Zeroizing<String>,
    pub topic: Zeroizing<String>,
    pub avatar: Option<PhotoSet>,
}

impl fmt::Debug for StateContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateContent")
            .field("state_version", &self.state_version)
            .field("log_seq", &self.log_seq)
            .finish_non_exhaustive()
    }
}

fn avatar_ok(set: &PhotoSet) -> bool {
    match set.entries.as_slice() {
        [entry] => {
            entry.alt.is_empty()
                && entry
                    .variants
                    .iter()
                    .map(|variant| variant.variant)
                    .eq(AVATAR_VARIANTS)
        }
        _ => false,
    }
}

fn text_field(reader: &mut Reader<'_>, max: usize) -> Result<Zeroizing<String>> {
    let len = usize::from(reader.u16()?);
    if len > max {
        return Err(Error::GroupState);
    }
    core::str::from_utf8(reader.take(len)?)
        .map(|text| Zeroizing::new(text.to_owned()))
        .map_err(|_| Error::GroupState)
}

impl StateContent {
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let avatar = match &self.avatar {
            Some(set) if avatar_ok(set) => encode_photo_set(set).map_err(|_| Error::GroupState)?,
            Some(_) => return Err(Error::GroupState),
            None => Zeroizing::new(Vec::new()),
        };
        if !is_valid_group_name(&self.name)
            || !is_valid_group_topic(&self.topic)
            || avatar.len() > AVATAR_MAX
            || self.state_version == 0
            || is_zero(&self.group)
            || is_zero(&self.editor)
        {
            return Err(Error::GroupState);
        }
        let mut out = Zeroizing::new(Vec::with_capacity(
            CONTENT_FIXED_LEN + self.name.len() + self.topic.len() + avatar.len(),
        ));
        out.push(CONTENT_VERSION);
        out.extend_from_slice(&self.group);
        out.extend_from_slice(&self.state_version.to_be_bytes());
        out.extend_from_slice(&self.log_seq.to_be_bytes());
        out.extend_from_slice(&self.editor);
        for field in [
            self.name.as_bytes(),
            self.topic.as_bytes(),
            avatar.as_slice(),
        ] {
            let len = u16::try_from(field.len()).map_err(|_| Error::GroupState)?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(field);
        }
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<StateContent> {
        if !(CONTENT_FIXED_LEN..=CONTENT_MAX).contains(&bytes.len()) {
            return Err(Error::GroupState);
        }
        let mut reader = Reader::new(bytes, Error::GroupState);
        if reader.u8()? != CONTENT_VERSION {
            return Err(Error::GroupState);
        }
        let group: Id = reader.array()?;
        let state_version = reader.u32()?;
        let log_seq = reader.u64()?;
        let editor: Id = reader.array()?;
        let name = text_field(&mut reader, GROUP_NAME_MAX_BYTES)?;
        let topic = text_field(&mut reader, GROUP_TOPIC_MAX_BYTES)?;
        let avatar_len = usize::from(reader.u16()?);
        if avatar_len > AVATAR_MAX {
            return Err(Error::GroupState);
        }
        let avatar_bytes = reader.take(avatar_len)?;
        reader.finish()?;
        let avatar = if avatar_bytes.is_empty() {
            None
        } else {
            let set = parse_photo_set(avatar_bytes).map_err(|_| Error::GroupState)?;
            if !avatar_ok(&set) {
                return Err(Error::GroupState);
            }
            Some(set)
        };
        let content = StateContent {
            group,
            state_version,
            log_seq,
            editor,
            name,
            topic,
            avatar,
        };
        if content.encode()?.as_slice() == bytes {
            Ok(content)
        } else {
            Err(Error::GroupState)
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SignedState {
    pub content: StateContent,
    bytes: Zeroizing<Vec<u8>>,
    pub signature: [u8; SIGNATURE_LEN],
}

impl fmt::Debug for SignedState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedState")
            .field("content", &self.content)
            .finish_non_exhaustive()
    }
}

impl SignedState {
    pub fn sign(content: StateContent, editor: &IdentitySecrets) -> Result<SignedState> {
        let bytes = content.encode()?;
        let signature = editor.sign(&t_g("state"), &bytes);
        Ok(SignedState {
            content,
            bytes,
            signature,
        })
    }

    pub fn from_parts(content: &[u8], signature: &[u8; SIGNATURE_LEN]) -> Result<SignedState> {
        Ok(SignedState {
            content: StateContent::parse(content)?,
            bytes: Zeroizing::new(content.to_vec()),
            signature: *signature,
        })
    }

    pub fn content_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn verify_by(&self, editor_aik: &[u8; KEY_LEN]) -> Result<()> {
        verify(
            editor_aik,
            &t_g("state"),
            &self.bytes,
            &self.signature,
            Error::GroupState,
        )
    }

    pub fn check(&self, history: &CrewHistory, highest_seen: u32) -> Result<()> {
        let content = &self.content;
        let head = history.head_seq().map_err(|_| Error::GroupState)?;
        let editor = history
            .member_at(content.log_seq, &content.editor)
            .ok_or(Error::GroupState)?;
        if history.kind() != LogKind::Group
            || history.state().crew != content.group
            || content.log_seq > head
            || content.state_version < highest_seen
            || editor.role < Role::Admin
        {
            return Err(Error::GroupState);
        }
        self.verify_by(&editor.keys.aik)
    }
}

pub fn verify_state_content(
    content: &[u8],
    signature: &[u8; SIGNATURE_LEN],
    editor_aik: &[u8; KEY_LEN],
) -> Result<StateContent> {
    let signed = SignedState::from_parts(content, signature)?;
    signed.verify_by(editor_aik)?;
    Ok(signed.content)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateHeader {
    pub group: Id,
    pub epoch: u32,
    pub state_version: u32,
    pub nonce: [u8; NONCE_LEN],
}

pub fn state_header(bytes: &[u8]) -> Result<StateHeader> {
    if bytes.len() != STATE_LEN {
        return Err(Error::GroupState);
    }
    let mut reader = Reader::new(bytes, Error::GroupState);
    reader.magic(STATE_MAGIC, GROUP_VERSION)?;
    let header = StateHeader {
        group: reader.array()?,
        epoch: reader.u32()?,
        state_version: reader.u32()?,
        nonce: reader.array()?,
    };
    if is_zero(&header.group)
        || header.epoch == 0
        || header.state_version == 0
        || is_zero(&header.nonce)
    {
        return Err(Error::GroupState);
    }
    Ok(header)
}

fn state_aad(group: &Id, epoch: u32, state_version: u32) -> [u8; STATE_HEADER_LEN] {
    let mut out = [0u8; STATE_HEADER_LEN];
    out[..4].copy_from_slice(&STATE_MAGIC);
    out[4] = GROUP_VERSION;
    out[5..21].copy_from_slice(group);
    out[21..25].copy_from_slice(&epoch.to_be_bytes());
    out[25..29].copy_from_slice(&state_version.to_be_bytes());
    out
}

pub fn state_plaintext(signed: &SignedState) -> Result<Zeroizing<[u8; STATE_PLAIN_LEN]>> {
    let content = signed.content_bytes();
    let len = u16::try_from(content.len()).map_err(|_| Error::GroupState)?;
    if content.len() > CONTENT_MAX {
        return Err(Error::GroupState);
    }
    let mut out = Zeroizing::new([0u8; STATE_PLAIN_LEN]);
    out[..2].copy_from_slice(&len.to_be_bytes());
    out[2..2 + content.len()].copy_from_slice(content);
    out[2 + content.len()..2 + content.len() + SIGNATURE_LEN].copy_from_slice(&signed.signature);
    Ok(out)
}

pub fn seal_state_with(
    gsk: &[u8; KEY_LEN],
    epoch: u32,
    signed: &SignedState,
    nonce: [u8; NONCE_LEN],
) -> Result<[u8; STATE_LEN]> {
    if is_zero(&nonce) {
        return Err(Error::Random);
    }
    let group = signed.content.group;
    let version = signed.content.state_version;
    let key = state_key(gsk, &group, epoch)?;
    let mut plain = state_plaintext(signed)?;
    let aad = state_aad(&group, epoch, version);
    let tag = Aes256Gcm::new((&*key).into())
        .encrypt_inout_detached((&nonce).into(), &aad, plain.as_mut_slice().into())
        .map_err(|_| Error::GroupState)?;
    let mut out = [0u8; STATE_LEN];
    out[..STATE_HEADER_LEN].copy_from_slice(&aad);
    out[STATE_HEADER_LEN..STATE_HEADER_LEN + NONCE_LEN].copy_from_slice(&nonce);
    out[STATE_HEADER_LEN + NONCE_LEN..STATE_LEN - TAG_LEN].copy_from_slice(plain.as_slice());
    out[STATE_LEN - TAG_LEN..].copy_from_slice(&tag);
    Ok(out)
}

#[cfg(feature = "client")]
pub fn seal_state(
    gsk: &[u8; KEY_LEN],
    epoch: u32,
    signed: &SignedState,
) -> Result<[u8; STATE_LEN]> {
    seal_state_with(gsk, epoch, signed, crate::random::bytes()?)
}

pub fn open_state(
    gsk: &[u8; KEY_LEN],
    bytes: &[u8],
    group: &Id,
    epoch: u32,
) -> Result<SignedState> {
    let header = state_header(bytes)?;
    if header.group != *group || header.epoch != epoch {
        return Err(Error::GroupState);
    }
    let key = state_key(gsk, group, epoch)?;
    let mut plain = Zeroizing::new([0u8; STATE_PLAIN_LEN]);
    plain.copy_from_slice(&bytes[STATE_HEADER_LEN + NONCE_LEN..STATE_LEN - TAG_LEN]);
    let tag: [u8; TAG_LEN] = bytes[STATE_LEN - TAG_LEN..]
        .try_into()
        .map_err(|_| Error::GroupState)?;
    Aes256Gcm::new((&*key).into())
        .decrypt_inout_detached(
            (&header.nonce).into(),
            &bytes[..STATE_HEADER_LEN],
            plain.as_mut_slice().into(),
            (&tag).into(),
        )
        .map_err(|_| Error::GroupState)?;
    let len = usize::from(u16::from_be_bytes([plain[0], plain[1]]));
    if len > CONTENT_MAX || !is_zero(&plain[2 + len + SIGNATURE_LEN..]) {
        return Err(Error::GroupState);
    }
    let signature: [u8; SIGNATURE_LEN] = plain[2 + len..2 + len + SIGNATURE_LEN]
        .try_into()
        .map_err(|_| Error::GroupState)?;
    let signed = SignedState::from_parts(&plain[2..2 + len], &signature)?;
    if signed.content.group != header.group || signed.content.state_version != header.state_version
    {
        return Err(Error::GroupState);
    }
    Ok(signed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crew::Action;
    use crate::group::tests::{GROUP, founded};
    use crate::record::{PhotoEntry, VariantEntry};

    pub(crate) fn avatar() -> PhotoSet {
        PhotoSet {
            root: Zeroizing::new([0x5C; 32]),
            entries: vec![PhotoEntry {
                att_id: [0x3B; 16],
                content_type: 1,
                width: 512,
                height: 512,
                variants: vec![
                    VariantEntry {
                        variant: 0,
                        width: 320,
                        height: 320,
                        body_len: 16_384,
                        envelope_id: [0x41; 32],
                    },
                    VariantEntry {
                        variant: 1,
                        width: 512,
                        height: 512,
                        body_len: 65_536,
                        envelope_id: [0x42; 32],
                    },
                ],
                alt: String::new(),
            }],
        }
    }

    pub(crate) fn content(editor: Id, log_seq: u64, version: u32) -> StateContent {
        StateContent {
            group: GROUP,
            state_version: version,
            log_seq,
            editor,
            name: Zeroizing::new("night owls".to_owned()),
            topic: Zeroizing::new("birds\nand stars".to_owned()),
            avatar: Some(avatar()),
        }
    }

    #[test]
    fn states_seal_open_and_verify_under_their_editor() {
        let (mut script, people) = founded();
        let head = script.log.head_seq().unwrap_or(0);
        let signed = SignedState::sign(content(people[0].0, head, 1), &people[0].1)
            .unwrap_or_else(|_| unreachable!());
        let gsk = [0x77u8; 32];
        let sealed = seal_state_with(&gsk, 1, &signed, [9; 12]).unwrap_or_else(|_| unreachable!());
        assert_eq!(sealed.len(), STATE_LEN);
        let header = state_header(&sealed).unwrap_or_else(|_| unreachable!());
        assert_eq!(
            (header.group, header.epoch, header.state_version),
            (GROUP, 1, 1)
        );
        let opened = open_state(&gsk, &sealed, &GROUP, 1).unwrap_or_else(|_| unreachable!());
        assert_eq!(opened, signed);
        assert_eq!(opened.check(&script.log, 1), Ok(()));
        assert_eq!(opened.check(&script.log, 2), Err(Error::GroupState));
        assert_eq!(open_state(&gsk, &sealed, &GROUP, 2), Err(Error::GroupState));
        assert_eq!(
            open_state(&gsk, &sealed, &[1; 16], 1),
            Err(Error::GroupState)
        );
        assert_eq!(
            open_state(&[0x78; 32], &sealed, &GROUP, 1),
            Err(Error::GroupState)
        );
        for index in [0, 4, 5, 21, 25, 29, 40, 41, 1_000, STATE_LEN - 1] {
            let mut bad = sealed;
            bad[index] ^= 0x01;
            assert!(open_state(&gsk, &bad, &GROUP, 1).is_err(), "{index}");
        }
        let resealed =
            seal_state_with(&[0x79; 32], 2, &opened, [8; 12]).unwrap_or_else(|_| unreachable!());
        let reopened =
            open_state(&[0x79; 32], &resealed, &GROUP, 2).unwrap_or_else(|_| unreachable!());
        assert_eq!(reopened.signature, signed.signature);
        assert_eq!(
            verify_state_content(
                signed.content_bytes(),
                &signed.signature,
                &people[0].1.aik()
            )
            .map(|content| content.state_version),
            Ok(1)
        );
        assert_eq!(
            verify_state_content(
                signed.content_bytes(),
                &signed.signature,
                &people[1].1.aik()
            ),
            Err(Error::GroupState)
        );
        let by_member = SignedState::sign(content(people[1].0, head, 2), &people[1].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(by_member.check(&script.log, 1), Err(Error::GroupState));
        let impostor = SignedState::sign(content(people[0].0, head, 2), &people[1].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(impostor.check(&script.log, 1), Err(Error::GroupState));
        let ahead = SignedState::sign(content(people[0].0, head + 1, 2), &people[0].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(ahead.check(&script.log, 1), Err(Error::GroupState));
        let owner = (&people[0].0, &people[0].1);
        script
            .push(owner, Action::Role, (&people[1].0, None), Role::Admin)
            .unwrap_or_else(|_| unreachable!());
        let promoted = SignedState::sign(content(people[1].0, head + 1, 2), &people[1].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(promoted.check(&script.log, 1), Ok(()));
        let stale = SignedState::sign(content(people[1].0, head, 2), &people[1].1)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(stale.check(&script.log, 1), Err(Error::GroupState));
    }

    #[test]
    fn contents_follow_the_text_and_avatar_rules() {
        let editor = [7u8; 16];
        let good = content(editor, 3, 1);
        let encoded = good.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(StateContent::parse(&encoded), Ok(good.clone()));
        assert!(encoded.len() <= CONTENT_MAX);
        let longest = StateContent {
            name: Zeroizing::new("\u{1F989}".repeat(64)),
            topic: Zeroizing::new("\u{1F31F}".repeat(300)),
            ..good.clone()
        };
        let longest_bytes = longest.encode().unwrap_or_else(|_| unreachable!());
        assert!(longest_bytes.len() <= CONTENT_MAX);
        let plain_room = STATE_PLAIN_LEN - 2 - SIGNATURE_LEN;
        assert!(CONTENT_MAX <= plain_room);
        for broken in [
            StateContent {
                name: Zeroizing::new(String::new()),
                ..good.clone()
            },
            StateContent {
                name: Zeroizing::new("two\nlines".to_owned()),
                ..good.clone()
            },
            StateContent {
                topic: Zeroizing::new(" padded".to_owned()),
                ..good.clone()
            },
            StateContent {
                state_version: 0,
                ..good.clone()
            },
            StateContent {
                editor: [0; 16],
                ..good.clone()
            },
        ] {
            assert_eq!(broken.encode().err(), Some(Error::GroupState));
        }
        let mut with_alt = avatar();
        with_alt.entries[0].alt = "a face".to_owned();
        let mut three = avatar();
        three.entries[0].variants.push(VariantEntry {
            variant: 2,
            width: 512,
            height: 512,
            body_len: 65_536,
            envelope_id: [0x43; 32],
        });
        for set in [with_alt, three] {
            let bad = StateContent {
                avatar: Some(set),
                ..good.clone()
            };
            assert_eq!(bad.encode().err(), Some(Error::GroupState));
        }
        let without = StateContent {
            avatar: None,
            ..good.clone()
        };
        let bytes = without.encode().unwrap_or_else(|_| unreachable!());
        assert_eq!(
            StateContent::parse(&bytes).map(|c| c.avatar.is_none()),
            Ok(true)
        );
        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert_eq!(
            StateContent::parse(&trailing).err(),
            Some(Error::GroupState)
        );
        assert_eq!(
            StateContent::parse(&bytes[..bytes.len() - 1]).err(),
            Some(Error::GroupState)
        );
        let mut version = bytes.to_vec();
        version[0] = 2;
        assert_eq!(StateContent::parse(&version).err(), Some(Error::GroupState));
    }

    #[test]
    fn padding_and_lengths_inside_the_seal_are_checked() {
        let secrets = IdentitySecrets::new([5; 32], [6; 32]).unwrap_or_else(|_| unreachable!());
        let signed =
            SignedState::sign(content([7; 16], 1, 1), &secrets).unwrap_or_else(|_| unreachable!());
        let gsk = [0x55u8; 32];
        let key = state_key(&gsk, &GROUP, 1).unwrap_or_else(|_| unreachable!());
        let seal_plain = |plain: &[u8; STATE_PLAIN_LEN]| {
            let mut body = *plain;
            let aad = state_aad(&GROUP, 1, 1);
            let tag = Aes256Gcm::new((&*key).into())
                .encrypt_inout_detached((&[3u8; 12]).into(), &aad, body.as_mut_slice().into())
                .unwrap_or_default();
            let mut out = Vec::with_capacity(STATE_LEN);
            out.extend_from_slice(&aad);
            out.extend_from_slice(&[3u8; 12]);
            out.extend_from_slice(&body);
            out.extend_from_slice(&tag);
            out
        };
        let plain = state_plaintext(&signed).unwrap_or_else(|_| unreachable!());
        assert!(open_state(&gsk, &seal_plain(&plain), &GROUP, 1).is_ok());
        let mut dirty = *plain;
        dirty[STATE_PLAIN_LEN - 1] = 1;
        assert_eq!(
            open_state(&gsk, &seal_plain(&dirty), &GROUP, 1).err(),
            Some(Error::GroupState)
        );
        let mut long = *plain;
        long[..2].copy_from_slice(&u16::MAX.to_be_bytes());
        assert_eq!(
            open_state(&gsk, &seal_plain(&long), &GROUP, 1).err(),
            Some(Error::GroupState)
        );
        let other_version = state_aad(&GROUP, 1, 2);
        let mut moved = seal_plain(&plain);
        moved[..STATE_HEADER_LEN].copy_from_slice(&other_version);
        assert!(open_state(&gsk, &moved, &GROUP, 1).is_err());
    }
}
