use subtle::ConstantTimeEq;

use crate::error::SealError;
use crate::media::{ATT_ID_LEN, MediaIds, PASTE_ID_LEN};
use crate::tags::{first16, hmac_sha256};

pub const CAPABILITY_LABEL: &[u8] = b"doxland-photo-cap-v1\0";
pub const PAYLOAD_LEN: usize = 38;
pub const TAG_LEN: usize = 16;
pub const CAPABILITY_LEN: usize = PAYLOAD_LEN + TAG_LEN;
pub const CAPABILITY_TEXT_LEN: usize = 72;
pub const HOUR: u64 = 3_600;
pub const STAFF_LIFETIME: u64 = 600;
pub const VARIANT_MAX: u8 = 3;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    PastePhoto,
    MessagePhoto,
    StaffMessagePhoto,
    GroupPhoto,
    StaffGroupPhoto,
    GroupAvatar,
}

impl Kind {
    pub const fn code(self) -> u8 {
        match self {
            Kind::PastePhoto => 1,
            Kind::MessagePhoto => 2,
            Kind::StaffMessagePhoto => 3,
            Kind::GroupPhoto => 4,
            Kind::StaffGroupPhoto => 5,
            Kind::GroupAvatar => 6,
        }
    }

    pub const fn from_code(code: u8) -> Option<Kind> {
        match code {
            1 => Some(Kind::PastePhoto),
            2 => Some(Kind::MessagePhoto),
            3 => Some(Kind::StaffMessagePhoto),
            4 => Some(Kind::GroupPhoto),
            5 => Some(Kind::StaffGroupPhoto),
            6 => Some(Kind::GroupAvatar),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Capability {
    pub kind: Kind,
    pub object: [u8; 16],
    pub item: [u8; ATT_ID_LEN],
    pub variant: u8,
    pub expiry: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    Shape,
    Tag,
    Expired,
    Field,
}

impl Refusal {
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::Shape => "shape",
            Refusal::Tag => "tag",
            Refusal::Expired => "expired",
            Refusal::Field => "field",
        }
    }
}

pub fn paste_object(paste_id: &str) -> Result<[u8; 16], SealError> {
    if paste_id.len() != PASTE_ID_LEN || !paste_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(SealError::Binding);
    }
    let mut out = [0u8; 16];
    out[..PASTE_ID_LEN].copy_from_slice(paste_id.as_bytes());
    Ok(out)
}

pub fn hour_expiry(now: u64) -> u32 {
    u32::try_from((now / HOUR).saturating_add(2).saturating_mul(HOUR)).unwrap_or(u32::MAX)
}

pub fn staff_expiry(now: u64) -> u32 {
    u32::try_from(now.saturating_add(STAFF_LIFETIME)).unwrap_or(u32::MAX)
}

impl Capability {
    pub fn paste_photo(
        paste_id: &str,
        att_id: [u8; ATT_ID_LEN],
        variant: u8,
        now: u64,
    ) -> Result<Capability, SealError> {
        Capability {
            kind: Kind::PastePhoto,
            object: paste_object(paste_id)?,
            item: att_id,
            variant,
            expiry: hour_expiry(now),
        }
        .checked()
    }

    pub fn message_photo(
        conversation: [u8; 16],
        att_id: [u8; ATT_ID_LEN],
        variant: u8,
        now: u64,
        staff: bool,
    ) -> Result<Capability, SealError> {
        let (kind, expiry) = if staff {
            (Kind::StaffMessagePhoto, staff_expiry(now))
        } else {
            (Kind::MessagePhoto, hour_expiry(now))
        };
        Capability {
            kind,
            object: conversation,
            item: att_id,
            variant,
            expiry,
        }
        .checked()
    }

    pub fn group_photo(
        group: [u8; 16],
        att_id: [u8; ATT_ID_LEN],
        variant: u8,
        now: u64,
        staff: bool,
    ) -> Result<Capability, SealError> {
        let (kind, expiry) = if staff {
            (Kind::StaffGroupPhoto, staff_expiry(now))
        } else {
            (Kind::GroupPhoto, hour_expiry(now))
        };
        Capability {
            kind,
            object: group,
            item: att_id,
            variant,
            expiry,
        }
        .checked()
    }

    pub fn group_avatar(
        group: [u8; 16],
        att_id: [u8; ATT_ID_LEN],
        variant: u8,
        now: u64,
    ) -> Result<Capability, SealError> {
        Capability {
            kind: Kind::GroupAvatar,
            object: group,
            item: att_id,
            variant,
            expiry: hour_expiry(now),
        }
        .checked()
    }

    fn checked(self) -> Result<Capability, SealError> {
        if self.fields_valid() {
            Ok(self)
        } else {
            Err(SealError::Format)
        }
    }

    fn fields_valid(&self) -> bool {
        let object_ok = match self.kind {
            Kind::PastePhoto => {
                self.object[..PASTE_ID_LEN]
                    .iter()
                    .all(u8::is_ascii_alphanumeric)
                    && self.object[PASTE_ID_LEN..].iter().all(|b| *b == 0)
            }
            Kind::MessagePhoto
            | Kind::StaffMessagePhoto
            | Kind::GroupPhoto
            | Kind::StaffGroupPhoto
            | Kind::GroupAvatar => self.object.iter().any(|b| *b != 0),
        };
        object_ok
            && self.item.iter().any(|b| *b != 0)
            && self.variant <= VARIANT_MAX
            && self.expiry > 0
    }

    pub fn paste_id(&self) -> Option<&str> {
        match self.kind {
            Kind::PastePhoto => core::str::from_utf8(&self.object[..PASTE_ID_LEN]).ok(),
            Kind::MessagePhoto
            | Kind::StaffMessagePhoto
            | Kind::GroupPhoto
            | Kind::StaffGroupPhoto
            | Kind::GroupAvatar => None,
        }
    }

    pub fn payload(&self) -> [u8; PAYLOAD_LEN] {
        let mut out = [0u8; PAYLOAD_LEN];
        out[0] = self.kind.code();
        out[1..17].copy_from_slice(&self.object);
        out[17..33].copy_from_slice(&self.item);
        out[33] = self.variant;
        out[34..38].copy_from_slice(&self.expiry.to_be_bytes());
        out
    }

    fn from_payload(payload: &[u8; PAYLOAD_LEN]) -> Option<Capability> {
        let mut object = [0u8; 16];
        object.copy_from_slice(&payload[1..17]);
        let mut item = [0u8; ATT_ID_LEN];
        item.copy_from_slice(&payload[17..33]);
        let capability = Capability {
            kind: Kind::from_code(payload[0])?,
            object,
            item,
            variant: payload[33],
            expiry: u32::from_be_bytes([payload[34], payload[35], payload[36], payload[37]]),
        };
        capability.fields_valid().then_some(capability)
    }
}

fn tag(ids: &MediaIds, payload: &[u8; PAYLOAD_LEN]) -> [u8; TAG_LEN] {
    first16(hmac_sha256(
        ids.capability_key().expose(),
        &[CAPABILITY_LABEL, payload],
    ))
}

fn encode(bytes: &[u8; CAPABILITY_LEN]) -> String {
    let mut out = String::with_capacity(CAPABILITY_TEXT_LEN);
    for group in bytes.chunks_exact(3) {
        let n = (u32::from(group[0]) << 16) | (u32::from(group[1]) << 8) | u32::from(group[2]);
        for shift in [18u32, 12, 6, 0] {
            let at = usize::try_from((n >> shift) & 63).unwrap_or(0);
            out.push(char::from(ALPHABET[at]));
        }
    }
    out
}

fn sextet(byte: u8) -> Option<u32> {
    Some(u32::from(match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'-' => 62,
        b'_' => 63,
        _ => return None,
    }))
}

fn decode(text: &str) -> Option<[u8; CAPABILITY_LEN]> {
    let bytes = text.as_bytes();
    if bytes.len() != CAPABILITY_TEXT_LEN {
        return None;
    }
    let mut out = [0u8; CAPABILITY_LEN];
    for (group, chars) in out.chunks_exact_mut(3).zip(bytes.chunks_exact(4)) {
        let mut n = 0u32;
        for &c in chars {
            n = (n << 6) | sextet(c)?;
        }
        group.copy_from_slice(&n.to_be_bytes()[1..]);
    }
    Some(out)
}

pub fn mint(ids: &MediaIds, capability: &Capability) -> Result<String, SealError> {
    let capability = capability.checked()?;
    let payload = capability.payload();
    let mut bytes = [0u8; CAPABILITY_LEN];
    bytes[..PAYLOAD_LEN].copy_from_slice(&payload);
    bytes[PAYLOAD_LEN..].copy_from_slice(&tag(ids, &payload));
    Ok(encode(&bytes))
}

pub fn verify(ids: &MediaIds, text: &str, now: u64) -> Result<Capability, Refusal> {
    let bytes = decode(text).ok_or(Refusal::Shape)?;
    let mut payload = [0u8; PAYLOAD_LEN];
    payload.copy_from_slice(&bytes[..PAYLOAD_LEN]);
    let expected = tag(ids, &payload);
    if !bool::from(expected.ct_eq(&bytes[PAYLOAD_LEN..])) {
        return Err(Refusal::Tag);
    }
    let capability = Capability::from_payload(&payload).ok_or(Refusal::Field)?;
    if u64::from(capability.expiry) <= now {
        return Err(Refusal::Expired);
    }
    Ok(capability)
}

#[cfg(feature = "vectors")]
pub fn vectors() -> Result<serde_json::Value, SealError> {
    use serde_json::json;

    use crate::keys::PurposeKey;

    let ids = MediaIds::new(&PurposeKey::from_bytes([0x42; 32])?, 1)?;
    let now = 1_800_000_123u64;
    let paste = Capability::paste_photo("AbCdEfGh1234", [0x44; 16], 1, now)?;
    let message = Capability::message_photo([0x46; 16], [0x47; 16], 0, now, false)?;
    let staff = Capability::message_photo([0x46; 16], [0x47; 16], 2, now, true)?;
    let group = Capability::group_photo([0x48; 16], [0x49; 16], 1, now, false)?;
    let staff_group = Capability::group_photo([0x48; 16], [0x49; 16], 0, now, true)?;
    let avatar = Capability::group_avatar([0x48; 16], [0x4A; 16], 3, now)?;
    let minted = |capability: &Capability| -> Result<serde_json::Value, SealError> {
        Ok(json!({
            "kind": capability.kind.code(),
            "object_hex": hex::encode(capability.object),
            "item_hex": hex::encode(capability.item),
            "variant": capability.variant,
            "expiry": capability.expiry,
            "payload_hex": hex::encode(capability.payload()),
            "capability": mint(&ids, capability)?,
        }))
    };
    let base = mint(&ids, &paste)?;
    let changed = |at: usize| {
        let mut chars: Vec<u8> = base.bytes().collect();
        chars[at] = if chars[at] == b'A' { b'B' } else { b'A' };
        String::from_utf8(chars).unwrap_or_default()
    };
    let mut other_variant = paste;
    other_variant.variant = 2;
    let swapped = format!("{}{}", &mint(&ids, &other_variant)?[..48], &base[48..]);
    let group_changed = {
        let mut chars: Vec<u8> = mint(&ids, &group)?.bytes().collect();
        chars[3] = if chars[3] == b'A' { b'B' } else { b'A' };
        String::from_utf8(chars).unwrap_or_default()
    };
    let mut avatar_as_photo = avatar;
    avatar_as_photo.kind = Kind::GroupPhoto;
    let kind_swapped = format!(
        "{}{}",
        &mint(&ids, &avatar_as_photo)?[..48],
        &mint(&ids, &avatar)?[48..]
    );
    let unknown_kind = {
        let mut payload = group.payload();
        payload[0] = 7;
        let mut bytes = [0u8; CAPABILITY_LEN];
        bytes[..PAYLOAD_LEN].copy_from_slice(&payload);
        bytes[PAYLOAD_LEN..].copy_from_slice(&tag(&ids, &payload));
        encode(&bytes)
    };
    Ok(json!({
        "core_ids_key_hex": hex::encode([0x42u8; 32]),
        "now": now,
        "positive": [
            minted(&paste)?,
            minted(&message)?,
            minted(&staff)?,
            minted(&group)?,
            minted(&staff_group)?,
            minted(&avatar)?,
        ],
        "refusals": [
            { "name": "changed payload byte", "capability": changed(5), "now": now, "refusal": Refusal::Tag.code() },
            { "name": "changed tag byte", "capability": changed(70), "now": now, "refusal": Refusal::Tag.code() },
            { "name": "variant changed without its tag", "capability": swapped, "now": now, "refusal": Refusal::Tag.code() },
            { "name": "expired", "capability": base, "now": u64::from(paste.expiry), "refusal": Refusal::Expired.code() },
            { "name": "short", "capability": &base[..71], "now": now, "refusal": Refusal::Shape.code() },
            { "name": "padded", "capability": format!("{}=", &base[..71]), "now": now, "refusal": Refusal::Shape.code() },
            { "name": "group photo with a changed group byte", "capability": group_changed, "now": now, "refusal": Refusal::Tag.code() },
            { "name": "avatar presented as a group photo", "capability": kind_swapped, "now": now, "refusal": Refusal::Tag.code() },
            { "name": "staff group view after ten minutes", "capability": mint(&ids, &staff_group)?, "now": u64::from(staff_group.expiry), "refusal": Refusal::Expired.code() },
            { "name": "unknown kind 7 with a valid tag", "capability": unknown_kind, "now": now, "refusal": Refusal::Field.code() },
        ],
        "expiry_rule": "paste, message, group photo and avatar capabilities expire at the end of the next full UTC hour ((now / 3600 + 2) * 3600); staff capabilities (kinds 3 and 5) 600 s after minting",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::PurposeKey;

    fn ids() -> MediaIds {
        MediaIds::new(&PurposeKey::from_bytes([9; 32]).unwrap(), 1).unwrap()
    }

    #[test]
    fn capabilities_round_trip_with_72_canonical_characters() {
        let now = 1_800_000_000;
        let capability = Capability::paste_photo("AbCdEfGh1234", [3; 16], 1, now).unwrap();
        let text = mint(&ids(), &capability).unwrap();
        assert_eq!(text.len(), CAPABILITY_TEXT_LEN);
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        let back = verify(&ids(), &text, now).unwrap();
        assert_eq!(back, capability);
        assert_eq!(back.paste_id(), Some("AbCdEfGh1234"));
        let message = Capability::message_photo([5; 16], [6; 16], 3, now, false).unwrap();
        assert_eq!(
            verify(&ids(), &mint(&ids(), &message).unwrap(), now),
            Ok(message)
        );
        assert_eq!(message.paste_id(), None);
    }

    #[test]
    fn expiry_rounds_to_the_next_full_hour_and_staff_get_ten_minutes() {
        assert_eq!(hour_expiry(7_200), 14_400);
        assert_eq!(hour_expiry(10_799), 14_400);
        assert_eq!(hour_expiry(10_800), 18_000);
        assert_eq!(staff_expiry(1_000), 1_600);
        assert_eq!(hour_expiry(u64::MAX), u32::MAX);
        assert_eq!(staff_expiry(u64::MAX), u32::MAX);
        assert_eq!(hour_expiry(u64::from(u32::MAX)), u32::MAX);
        assert_eq!(staff_expiry(u64::from(u32::MAX) - STAFF_LIFETIME), u32::MAX);
        let now = 1_800_000_000;
        let a = mint(
            &ids(),
            &Capability::paste_photo("AbCdEfGh1234", [3; 16], 1, now).unwrap(),
        )
        .unwrap();
        let b = mint(
            &ids(),
            &Capability::paste_photo("AbCdEfGh1234", [3; 16], 1, now + 59).unwrap(),
        )
        .unwrap();
        assert_eq!(a, b);
        let capability = verify(&ids(), &a, now).unwrap();
        assert_eq!(
            verify(&ids(), &a, u64::from(capability.expiry)),
            Err(Refusal::Expired)
        );
        assert!(verify(&ids(), &a, u64::from(capability.expiry) - 1).is_ok());
    }

    #[test]
    fn every_change_is_refused_before_anything_else_is_read() {
        let now = 1_800_000_000;
        let text = mint(
            &ids(),
            &Capability::paste_photo("AbCdEfGh1234", [3; 16], 1, now).unwrap(),
        )
        .unwrap();
        for at in 0..CAPABILITY_TEXT_LEN {
            let mut chars: Vec<u8> = text.bytes().collect();
            chars[at] = if chars[at] == b'A' { b'B' } else { b'A' };
            let changed = String::from_utf8(chars).unwrap();
            let refused = verify(&ids(), &changed, now);
            assert!(
                matches!(refused, Err(Refusal::Tag | Refusal::Shape)),
                "{at}"
            );
        }
        let other = MediaIds::new(&PurposeKey::from_bytes([8; 32]).unwrap(), 2).unwrap();
        assert_eq!(verify(&other, &text, now), Err(Refusal::Tag));
        for bad in [
            &text[..71],
            "",
            &format!("{text}A"),
            &text.replace(char::is_alphanumeric, "+"),
        ] {
            assert_eq!(verify(&ids(), bad, now), Err(Refusal::Shape), "{bad}");
        }
    }

    #[test]
    fn fields_are_checked_at_mint_and_after_the_tag() {
        assert!(Capability::paste_photo("short", [3; 16], 1, 0).is_err());
        assert!(Capability::paste_photo("AbCdEfGh1234", [0; 16], 1, 0).is_err());
        assert!(Capability::paste_photo("AbCdEfGh1234", [3; 16], 4, 0).is_err());
        assert!(Capability::message_photo([0; 16], [3; 16], 1, 0, false).is_err());
        let mut forged = Capability::paste_photo("AbCdEfGh1234", [3; 16], 1, 0).unwrap();
        forged.variant = 9;
        assert!(mint(&ids(), &forged).is_err());
        let mut payload = forged.payload();
        payload[33] = 9;
        let mut bytes = [0u8; CAPABILITY_LEN];
        bytes[..PAYLOAD_LEN].copy_from_slice(&payload);
        bytes[PAYLOAD_LEN..].copy_from_slice(&tag(&ids(), &payload));
        assert_eq!(verify(&ids(), &encode(&bytes), 0), Err(Refusal::Field));
        assert_eq!(Kind::from_code(0), None);
        assert_eq!(Kind::from_code(7), None);
        for kind in [
            Kind::PastePhoto,
            Kind::MessagePhoto,
            Kind::StaffMessagePhoto,
            Kind::GroupPhoto,
            Kind::StaffGroupPhoto,
            Kind::GroupAvatar,
        ] {
            assert_eq!(Kind::from_code(kind.code()), Some(kind));
        }
    }

    #[test]
    fn group_kinds_bind_their_group_and_expire_as_specified() {
        let now = 1_800_000_000;
        let group = [7u8; 16];
        let photo = Capability::group_photo(group, [3; 16], 1, now, false).unwrap();
        let staff = Capability::group_photo(group, [3; 16], 1, now, true).unwrap();
        let avatar = Capability::group_avatar(group, [4; 16], 0, now).unwrap();
        assert_eq!(photo.kind.code(), 4);
        assert_eq!(staff.kind.code(), 5);
        assert_eq!(avatar.kind.code(), 6);
        assert_eq!(photo.expiry, hour_expiry(now));
        assert_eq!(staff.expiry, staff_expiry(now));
        assert_eq!(avatar.expiry, hour_expiry(now));
        for capability in [photo, staff, avatar] {
            let text = mint(&ids(), &capability).unwrap();
            assert_eq!(verify(&ids(), &text, now), Ok(capability));
            assert_eq!(capability.paste_id(), None);
            assert_eq!(capability.object, group);
        }
        let photo_text = mint(&ids(), &photo).unwrap();
        let avatar_text = mint(&ids(), &avatar).unwrap();
        assert_ne!(photo_text, avatar_text);
        let mut as_photo = avatar;
        as_photo.kind = Kind::GroupPhoto;
        let spliced = format!(
            "{}{}",
            &mint(&ids(), &as_photo).unwrap()[..48],
            &avatar_text[48..]
        );
        assert_eq!(verify(&ids(), &spliced, now), Err(Refusal::Tag));
        assert!(Capability::group_photo([0; 16], [3; 16], 1, now, false).is_err());
        assert!(Capability::group_avatar(group, [0; 16], 1, now).is_err());
        assert!(Capability::group_avatar(group, [3; 16], VARIANT_MAX + 1, now).is_err());
        let text = mint(&ids(), &staff).unwrap();
        assert_eq!(
            verify(&ids(), &text, now + STAFF_LIFETIME),
            Err(Refusal::Expired)
        );
        assert!(verify(&ids(), &text, now + STAFF_LIFETIME - 1).is_ok());
    }
}
