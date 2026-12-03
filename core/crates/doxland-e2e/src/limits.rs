pub const MAGIC: [u8; 4] = *b"DXE2";
pub const VERSION: u8 = 2;
pub const KIND_PASTE: u8 = 1;
pub const KIND_COMMENT: u8 = 2;

pub const TAG_COMMIT: u8 = 1;
pub const TAG_TITLE: u8 = 2;
pub const TAG_META: u8 = 3;
pub const TAG_BODY: u8 = 4;
pub const TAG_TEXT: u8 = 5;

pub const KEY_LEN: usize = 32;
pub const SALT_LEN: usize = 32;
pub const ID_LEN: usize = 32;
pub const ANCHOR_LEN: usize = 16;
pub const NONCE_PREFIX_LEN: usize = 7;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub const COMMIT_LEN: usize = 32;
pub const FIELD_HEAD_LEN: usize = 5;

pub const CHUNK_LEN: usize = 65_536;
pub const CONTENT_MAX_BYTES: usize = 2_097_152;
pub const BODY_MIN_LEN: usize = 4096;

pub const TITLE_MAX_CHARS: usize = 120;
pub const TITLE_MAX_BYTES: usize = 480;
pub const TITLE_RECORD_LEN: usize = 512;
pub const META_RECORD_LEN: usize = 64;
pub const SYNTAX_MAX_BYTES: usize = 32;
pub const EXPIRES_AT_MAX: u64 = 253_402_300_799;
pub const FLAG_BURN_AFTER_READ: u8 = 1;

pub const COMMENT_MAX_CHARS: usize = 2000;
pub const COMMENT_MAX_BYTES: usize = 8000;
pub const COMMENT_BODY_MIN_LEN: usize = 256;
pub const COMMENT_BODY_MAX_LEN: usize = 8192;

pub const CONTEXT_LEN: usize = 45;
pub const PASTE_HEADER_LEN: usize = 124;
pub const COMMENT_HEADER_LEN: usize = 54;

pub const PASTE_FIXED_LEN: usize = PASTE_HEADER_LEN
    + FIELD_HEAD_LEN
    + COMMIT_LEN
    + FIELD_HEAD_LEN
    + TITLE_RECORD_LEN
    + TAG_LEN
    + FIELD_HEAD_LEN
    + META_RECORD_LEN
    + TAG_LEN
    + FIELD_HEAD_LEN;
pub const PASTE_ENVELOPE_MAX: usize =
    PASTE_FIXED_LEN + CONTENT_MAX_BYTES + TAG_LEN * CONTENT_MAX_BYTES.div_ceil(CHUNK_LEN);
pub const COMMENT_FIXED_LEN: usize =
    COMMENT_HEADER_LEN + FIELD_HEAD_LEN + COMMIT_LEN + FIELD_HEAD_LEN + TAG_LEN;
pub const COMMENT_ENVELOPE_MAX: usize = COMMENT_FIXED_LEN + COMMENT_BODY_MAX_LEN;
pub const ARMOR_MAX_CHARS: usize = armored_len(PASTE_ENVELOPE_MAX);
pub const SITE_ARMOR_MAX_CHARS: usize = 2_097_152;
pub const SITE_CONTENT_MAX_BYTES: usize = 1_540_096;
pub const COMMENT_ARMOR_MIN_CHARS: usize = armored_len(COMMENT_FIXED_LEN + COMMENT_BODY_MIN_LEN);
pub const COMMENT_ARMOR_MAX_CHARS: usize = armored_len(COMMENT_ENVELOPE_MAX);

pub const fn armored_len(bytes: usize) -> usize {
    let rest = bytes % 3;
    bytes / 3 * 4 + if rest == 0 { 0 } else { rest + 1 }
}

pub const PASSPHRASE_MAX_BYTES: usize = 1024;
pub const PASSPHRASE_ONLY_MIN_CHARS: usize = 12;

pub const ARGON_M_MIN_KIB: u32 = 32_768;
pub const ARGON_M_MAX_KIB: u32 = 1_048_576;
pub const ARGON_M_STEP_KIB: u32 = 1024;
pub const ARGON_T_MIN: u32 = 2;
pub const ARGON_T_MAX: u32 = 10;
pub const ARGON_P: u32 = 1;
pub const ARGON_COST_MAX: u64 = 4_194_304;
pub const PASSPHRASE_ONLY_M_MIN_KIB: u32 = 131_072;
pub const PASSPHRASE_ONLY_T_MIN: u32 = 3;
pub const KEY_PASSPHRASE_DEFAULT: (u32, u32) = (65_536, 3);
pub const PASSPHRASE_ONLY_DEFAULT: (u32, u32) = (262_144, 3);

pub const REVIEW_MAGIC: [u8; 4] = *b"DXR2";
pub const REVIEW_PASTE_LEN: usize = 5 + ID_LEN + 3 * KEY_LEN;
pub const REVIEW_COMMENT_LEN: usize = 5 + ID_LEN + KEY_LEN;

pub const FRAGMENT_MAX_BYTES: usize = 8192;
pub const V1_ENVELOPE_MAX_BYTES: usize = 2_097_152;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_sizes_match_the_specification() {
        assert_eq!(PASTE_FIXED_LEN, 784);
        assert_eq!(PASTE_ENVELOPE_MAX, 2_098_448);
        assert_eq!(COMMENT_FIXED_LEN, 112);
        assert_eq!(COMMENT_ENVELOPE_MAX, 8304);
        assert_eq!(ARMOR_MAX_CHARS, 2_797_931);
        assert_eq!(REVIEW_PASTE_LEN, 133);
        assert_eq!(REVIEW_COMMENT_LEN, 69);
        assert_eq!(
            base64::encoded_len(PASTE_ENVELOPE_MAX, false),
            Some(ARMOR_MAX_CHARS)
        );
        assert_eq!(COMMENT_ARMOR_MIN_CHARS, 491);
        assert_eq!(COMMENT_ARMOR_MAX_CHARS, 11_072);
    }

    #[test]
    fn site_content_limit_is_the_largest_that_fits_the_content_cap() {
        let armored = |content: usize| {
            let body = crate::padme::body_len(content);
            armored_len(PASTE_FIXED_LEN + crate::padme::body_ciphertext_len(body))
        };
        assert!(armored(SITE_CONTENT_MAX_BYTES) <= SITE_ARMOR_MAX_CHARS);
        assert!(armored(SITE_CONTENT_MAX_BYTES + 1) > SITE_ARMOR_MAX_CHARS);
        assert_eq!(
            crate::padme::body_len(SITE_CONTENT_MAX_BYTES),
            SITE_CONTENT_MAX_BYTES
        );
    }
}
