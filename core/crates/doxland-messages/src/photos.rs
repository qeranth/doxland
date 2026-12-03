use core::fmt;

use doxland_e2e::photo::{
    ATT_ID_LEN, PaddingHeader, PhotoRandom, PhotoRoot, message_slot_count, padding_fill_len,
    padding_variant, photo_envelope_id, validate_photo,
};
use zeroize::Zeroizing;

use crate::bytes::is_zero;
use crate::error::{Error, Result};
use crate::record::{PHOTOS_MAX, PhotoEntry, PhotoSet, VariantEntry, encode_photo_set, variant_ok};
use crate::text::clean_alt;

const VARIANTS: u8 = 4;
const AVATAR_VARIANTS: [u8; 2] = [0, 1];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedVariant {
    pub att_id: [u8; ATT_ID_LEN],
    pub variant: u8,
    pub envelope: Vec<u8>,
    pub envelope_id: [u8; 32],
}

pub trait Entropy {
    fn att_id(&mut self) -> Result<[u8; ATT_ID_LEN]>;
    fn variant(&mut self) -> Result<PhotoRandom>;
    fn fill(&mut self, out: &mut [u8]) -> Result<()>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemEntropy;

impl Entropy for SystemEntropy {
    fn att_id(&mut self) -> Result<[u8; ATT_ID_LEN]> {
        crate::random::bytes()
    }

    fn variant(&mut self) -> Result<PhotoRandom> {
        PhotoRandom::generate().map_err(|_| Error::Random)
    }

    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        getrandom::fill(out).map_err(|_| Error::Random)?;
        if is_zero(out) {
            return Err(Error::Random);
        }
        Ok(())
    }
}

pub struct PhotoDraft<E: Entropy = SystemEntropy> {
    root: PhotoRoot,
    entries: Vec<PhotoEntry>,
    entropy: E,
}

impl<E: Entropy> fmt::Debug for PhotoDraft<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhotoDraft")
            .field("photos", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl PhotoDraft<SystemEntropy> {
    pub fn new() -> Result<PhotoDraft<SystemEntropy>> {
        let root = doxland_e2e::random_photo_root().map_err(|_| Error::Random)?;
        Ok(PhotoDraft::with_parts(root, SystemEntropy))
    }
}

impl<E: Entropy> PhotoDraft<E> {
    pub fn with_parts(root: PhotoRoot, entropy: E) -> PhotoDraft<E> {
        PhotoDraft {
            root,
            entries: Vec::new(),
            entropy,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn slots(&self) -> Result<usize> {
        message_slot_count(self.entries.len()).ok_or(Error::Text)
    }

    pub fn add_photo(
        &mut self,
        content_type: u8,
        width: u16,
        height: u16,
        alt: &str,
    ) -> Result<[u8; ATT_ID_LEN]> {
        if self.entries.len() >= PHOTOS_MAX {
            return Err(Error::Text);
        }
        let alt = clean_alt(alt)?;
        let mut att_id = self.entropy.att_id()?;
        while self.entries.iter().any(|entry| entry.att_id == att_id) {
            att_id = self.entropy.att_id()?;
        }
        if is_zero(&att_id)
            || !matches!(content_type, 0x01 | 0x02)
            || width == 0
            || height == 0
            || width > crate::record::ORIGINAL_EDGE_MAX
            || height > crate::record::ORIGINAL_EDGE_MAX
        {
            return Err(Error::Text);
        }
        self.entries.push(PhotoEntry {
            att_id,
            content_type,
            width,
            height,
            variants: Vec::new(),
            alt: alt.to_string(),
        });
        Ok(att_id)
    }

    pub fn seal_variant(
        &mut self,
        att_id: &[u8; ATT_ID_LEN],
        variant: u8,
        width: u16,
        height: u16,
        image: &[u8],
    ) -> Result<SealedVariant> {
        let random = self.entropy.variant()?;
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.att_id == *att_id)
            .ok_or(Error::Text)?;
        if variant >= VARIANTS || entry.variants.iter().any(|known| known.variant == variant) {
            return Err(Error::Text);
        }
        let envelope = self
            .root
            .seal_variant(*att_id, variant, image, &random)
            .map_err(|_| Error::Text)?;
        let parsed = validate_photo(&envelope).map_err(|_| Error::Text)?;
        let envelope_id = photo_envelope_id(&envelope);
        let added = VariantEntry {
            variant,
            width,
            height,
            body_len: parsed.header.body_len,
            envelope_id,
        };
        if !variant_ok(variant, &added) {
            return Err(Error::Text);
        }
        let at = entry
            .variants
            .iter()
            .position(|known| known.variant > variant)
            .unwrap_or(entry.variants.len());
        entry.variants.insert(at, added);
        Ok(SealedVariant {
            att_id: *att_id,
            variant,
            envelope,
            envelope_id,
        })
    }

    pub fn padding(&mut self) -> Result<Vec<SealedVariant>> {
        let real = self.entries.len();
        let slots = self.slots()?;
        let mut out = Vec::new();
        for index in 0..slots - real {
            let pattern: Vec<(u8, u32)> = self.entries[index % real]
                .variants
                .iter()
                .map(|variant| (variant.variant, variant.body_len))
                .collect();
            let att_id = self.entropy.att_id()?;
            for (variant, body_len) in pattern {
                let random = self.entropy.variant()?;
                let len = usize::try_from(body_len).map_err(|_| Error::Text)?;
                let mut fill = Zeroizing::new(vec![0u8; padding_fill_len(len)]);
                self.entropy.fill(&mut fill)?;
                let envelope = padding_variant(
                    &PaddingHeader {
                        att_id,
                        variant,
                        body_len,
                        att_salt: random.att_salt,
                        nonce_prefix: random.nonce_prefix,
                    },
                    &fill,
                )
                .map_err(|_| Error::Text)?;
                let envelope_id = photo_envelope_id(&envelope);
                out.push(SealedVariant {
                    att_id,
                    variant,
                    envelope,
                    envelope_id,
                });
            }
        }
        Ok(out)
    }

    pub fn photo_set(&self) -> Result<PhotoSet> {
        let set = PhotoSet {
            root: Zeroizing::new(*self.root.bytes()),
            entries: self.entries.clone(),
        };
        encode_photo_set(&set)?;
        Ok(set)
    }

    pub fn avatar(&self) -> Result<PhotoSet> {
        let set = self.photo_set()?;
        let fits = matches!(set.entries.as_slice(), [entry]
            if entry.alt.is_empty()
                && entry.variants.iter().map(|variant| variant.variant).eq(AVATAR_VARIANTS));
        if fits { Ok(set) } else { Err(Error::Text) }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use doxland_e2e::photo::PhotoSet as E2ePhotoSet;

    pub(crate) struct Counter(pub u8);

    impl Entropy for Counter {
        fn att_id(&mut self) -> Result<[u8; ATT_ID_LEN]> {
            self.0 = self.0.wrapping_add(1);
            Ok([self.0; ATT_ID_LEN])
        }

        fn variant(&mut self) -> Result<PhotoRandom> {
            self.0 = self.0.wrapping_add(1);
            Ok(PhotoRandom {
                att_salt: [self.0; 32],
                nonce_prefix: [self.0; 7],
            })
        }

        fn fill(&mut self, out: &mut [u8]) -> Result<()> {
            self.0 = self.0.wrapping_add(1);
            out.fill(self.0);
            Ok(())
        }
    }

    pub(crate) fn image(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|index| seed.wrapping_add(u8::try_from(index % 251).unwrap_or(0)))
            .collect()
    }

    pub(crate) fn draft(photos: usize) -> PhotoDraft<Counter> {
        let root = PhotoRoot::new([0x52; 32]).unwrap_or_else(|_| unreachable!());
        let mut draft = PhotoDraft::with_parts(root, Counter(0));
        for index in 0..photos {
            let att_id = draft
                .add_photo(1, 1_200, 900, "a quiet street")
                .unwrap_or_else(|_| unreachable!());
            let seed = u8::try_from(index).unwrap_or(0);
            draft
                .seal_variant(&att_id, 1, 1_200, 900, &image(9_000, seed))
                .unwrap_or_else(|_| unreachable!());
            draft
                .seal_variant(&att_id, 0, 320, 240, &image(3_000, seed))
                .unwrap_or_else(|_| unreachable!());
        }
        draft
    }

    #[test]
    fn drafts_seal_variants_that_open_under_their_root() {
        let mut draft = draft(3);
        let set = draft.photo_set().unwrap_or_else(|_| unreachable!());
        assert_eq!(set.entries.len(), 3);
        assert!(
            set.entries
                .iter()
                .all(|entry| entry.variants.len() == 2 && entry.variants[0].variant == 0)
        );
        let root = PhotoRoot::new(*set.root).unwrap_or_else(|_| unreachable!());
        let mut fresh = PhotoDraft::with_parts(
            PhotoRoot::new([0x52; 32]).unwrap_or_else(|_| unreachable!()),
            Counter(0),
        );
        let att_id = fresh
            .add_photo(1, 1_200, 900, "x")
            .unwrap_or_else(|_| unreachable!());
        let sealed = fresh
            .seal_variant(&att_id, 1, 1_200, 900, &image(9_000, 0))
            .unwrap_or_else(|_| unreachable!());
        let opened = root
            .open_variant(&sealed.envelope, &sealed.envelope_id)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(opened.as_slice(), image(9_000, 0).as_slice());
        assert_eq!(
            fresh
                .seal_variant(&att_id, 1, 1_200, 900, &image(9_000, 0))
                .err(),
            Some(Error::Text)
        );
        assert_eq!(
            fresh
                .seal_variant(&[9; 16], 1, 1_200, 900, &image(9_000, 0))
                .err(),
            Some(Error::Text)
        );
        let padding = draft.padding().unwrap_or_else(|_| unreachable!());
        assert_eq!(padding.len(), 2);
        assert!(
            padding
                .iter()
                .all(|slot| validate_photo(&slot.envelope).is_ok())
        );
        assert_eq!(draft.slots(), Ok(4));
        let encoded = encode_photo_set(&set).unwrap_or_else(|_| unreachable!());
        let shared =
            E2ePhotoSet::decode(&encoded, PHOTOS_MAX).map(|decoded| decoded.encode(PHOTOS_MAX));
        assert_eq!(
            shared
                .and_then(std::result::Result::ok)
                .map(|bytes| bytes.to_vec()),
            Some(encoded.to_vec())
        );
    }

    #[test]
    fn drafts_hold_at_most_four_photos_and_build_avatars() {
        let mut draft = draft(4);
        assert_eq!(draft.add_photo(1, 10, 10, "").err(), Some(Error::Text));
        assert!(draft.padding().is_ok_and(|slots| slots.is_empty()));
        let one = self::draft(1);
        assert_eq!(one.avatar().err(), Some(Error::Text));
        let root = PhotoRoot::new([0x53; 32]).unwrap_or_else(|_| unreachable!());
        let mut avatar = PhotoDraft::with_parts(root, Counter(40));
        let att_id = avatar
            .add_photo(2, 512, 512, "")
            .unwrap_or_else(|_| unreachable!());
        assert!(avatar.avatar().is_err());
        assert!(
            avatar
                .seal_variant(&att_id, 1, 512, 512, &image(6_000, 3))
                .is_ok()
        );
        assert!(
            avatar
                .seal_variant(&att_id, 0, 320, 320, &image(3_000, 3))
                .is_ok()
        );
        assert!(avatar.avatar().is_ok());
        let mut bad = PhotoDraft::with_parts(
            PhotoRoot::new([0x54; 32]).unwrap_or_else(|_| unreachable!()),
            Counter(80),
        );
        assert_eq!(bad.add_photo(3, 10, 10, "").err(), Some(Error::Text));
        assert_eq!(bad.add_photo(1, 0, 10, "").err(), Some(Error::Text));
        assert_eq!(
            bad.add_photo(1, 10, 10, "a\u{202E}b").err(),
            Some(Error::Text)
        );
        assert!(bad.photo_set().is_err());
    }
}
