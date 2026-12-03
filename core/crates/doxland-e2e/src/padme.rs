use crate::limits::{
    BODY_MIN_LEN, CHUNK_LEN, COMMENT_BODY_MAX_LEN, COMMENT_BODY_MIN_LEN, CONTENT_MAX_BYTES, TAG_LEN,
};

pub const fn padme(len: usize) -> usize {
    if len < 2 {
        return len;
    }
    let exponent = usize::BITS - 1 - len.leading_zeros();
    let significant = u32::BITS - exponent.leading_zeros();
    let low = exponent - significant;
    let mask = (1usize << low) - 1;
    len.saturating_add(mask) & !mask
}

pub const fn body_len(content_len: usize) -> usize {
    padme(if content_len < BODY_MIN_LEN {
        BODY_MIN_LEN
    } else {
        content_len
    })
}

pub const fn comment_body_len(text_len: usize) -> usize {
    let record = text_len + 2;
    padme(if record < COMMENT_BODY_MIN_LEN {
        COMMENT_BODY_MIN_LEN
    } else {
        record
    })
}

pub const fn is_body_len(len: usize) -> bool {
    len >= BODY_MIN_LEN && len <= CONTENT_MAX_BYTES && padme(len) == len
}

pub const fn is_comment_body_len(len: usize) -> bool {
    len >= COMMENT_BODY_MIN_LEN && len <= COMMENT_BODY_MAX_LEN && padme(len) == len
}

pub const fn chunk_count(body_len: usize) -> usize {
    body_len.div_ceil(CHUNK_LEN)
}

pub const fn body_ciphertext_len(body_len: usize) -> usize {
    body_len + TAG_LEN * chunk_count(body_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::COMMENT_MAX_BYTES;

    fn floor_log2(mut value: usize) -> usize {
        let mut log = 0;
        while value > 1 {
            value >>= 1;
            log += 1;
        }
        log
    }

    fn reference(len: usize) -> usize {
        let e = floor_log2(len);
        let s = floor_log2(e) + 1;
        let mask = (1usize << (e - s)) - 1;
        (len + mask) & !mask
    }

    #[test]
    fn matches_the_published_definition() {
        for len in (2..70_000).chain([65_535, 65_536, 65_537, 1 << 20, (1 << 21) - 1, 1 << 21]) {
            assert_eq!(padme(len), reference(len), "{len}");
        }
    }

    #[test]
    fn lengths_near_the_top_never_overflow() {
        for len in [usize::MAX, usize::MAX - 1, usize::MAX - (1 << 56)] {
            assert!(padme(len) < len);
            assert!(!is_body_len(len));
            assert!(!is_comment_body_len(len));
        }
        assert_eq!(padme(1 << 40), 1 << 40);
    }

    #[test]
    fn known_values() {
        assert_eq!(body_len(0), 4096);
        assert_eq!(body_len(1), 4096);
        assert_eq!(body_len(4096), 4096);
        assert_eq!(body_len(4097), 4352);
        assert_eq!(body_len(65_536), 65_536);
        assert_eq!(body_len(65_537), 67_584);
        assert_eq!(body_len(CONTENT_MAX_BYTES), CONTENT_MAX_BYTES);
        assert_eq!(body_len(CONTENT_MAX_BYTES - 1), CONTENT_MAX_BYTES);
        assert_eq!(comment_body_len(1), 256);
        assert_eq!(comment_body_len(COMMENT_MAX_BYTES), COMMENT_BODY_MAX_LEN);
        assert_eq!(chunk_count(4096), 1);
        assert_eq!(chunk_count(65_536), 1);
        assert_eq!(chunk_count(67_584), 2);
        assert_eq!(chunk_count(CONTENT_MAX_BYTES), 32);
    }

    #[test]
    fn idempotent_and_bounded() {
        for len in (BODY_MIN_LEN..=CONTENT_MAX_BYTES).step_by(997) {
            let padded = body_len(len);
            assert!(padded >= len);
            assert!(is_body_len(padded));
            assert_eq!(padme(padded), padded);
            assert!(padded - len <= len / 8 + 1);
        }
        assert!(!is_body_len(4097));
        assert!(!is_body_len(2048));
        assert!(!is_body_len(CONTENT_MAX_BYTES + 32_768));
    }
}
