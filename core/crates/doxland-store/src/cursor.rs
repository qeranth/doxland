use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use time::OffsetDateTime;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::types::{InvalidValue, Keyset, SearchKeyset, SearchMode};

const VERSION: u8 = 1;
const SEARCH_VERSION: u8 = 2;
const MODE_FTS: u8 = 1;
const MODE_FUZZY: u8 = 2;
const TAG_LEN: usize = 16;
const ID_MAX_LEN: usize = 64;
const CURSOR_MIN_LEN: usize = 16;
const CURSOR_MAX_LEN: usize = 200;
const HMAC_BLOCK_LEN: usize = 64;

const INVALID: InvalidValue = InvalidValue("cursor");

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct CursorKey([u8; 32]);

impl fmt::Debug for CursorKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CursorKey(..)")
    }
}

impl CursorKey {
    pub fn new(bytes: [u8; 32]) -> CursorKey {
        CursorKey(bytes)
    }

    pub fn from_hex(value: &str) -> Result<CursorKey, InvalidValue> {
        let invalid = InvalidValue("cursor key");
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(invalid);
        }
        let mut out = [0u8; 32];
        hex::decode_to_slice(value, &mut out).map_err(|_| invalid)?;
        Ok(CursorKey(out))
    }

    fn mac(&self, purpose: &str, body: &[u8]) -> Hmac<Sha256> {
        let mut block = [0u8; HMAC_BLOCK_LEN];
        block[..self.0.len()].copy_from_slice(&self.0);
        let mut mac = <Hmac<Sha256> as KeyInit>::new(&block.into());
        block.zeroize();
        mac.update(purpose.as_bytes());
        mac.update(&[0]);
        mac.update(body);
        mac
    }
}

pub(crate) fn seal(key: &CursorKey, purpose: &str, mut raw: Vec<u8>) -> String {
    let tag = key.mac(purpose, &raw).finalize().into_bytes();
    raw.extend_from_slice(&tag[..TAG_LEN]);
    URL_SAFE_NO_PAD.encode(raw)
}

fn unseal(key: &CursorKey, purpose: &str, cursor: &str) -> Result<Vec<u8>, InvalidValue> {
    if !(CURSOR_MIN_LEN..=CURSOR_MAX_LEN).contains(&cursor.len())
        || !cursor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(INVALID);
    }
    let mut raw = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| INVALID)?;
    let body_len = raw.len().checked_sub(TAG_LEN).ok_or(INVALID)?;
    let (body, tag) = raw.split_at_checked(body_len).ok_or(INVALID)?;
    key.mac(purpose, body)
        .verify_truncated_left(tag)
        .map_err(|_| INVALID)?;
    raw.truncate(body_len);
    Ok(raw)
}

fn micros_of(at: OffsetDateTime) -> Result<i64, InvalidValue> {
    let nanos = at.unix_timestamp_nanos();
    if nanos % 1000 != 0 {
        return Err(INVALID);
    }
    i64::try_from(nanos / 1000).map_err(|_| INVALID)
}

fn from_micros(micros: [u8; 8]) -> Result<OffsetDateTime, InvalidValue> {
    let nanos = i128::from(i64::from_be_bytes(micros)) * 1000;
    OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| INVALID)
}

fn push_id(raw: &mut Vec<u8>, id: &str) -> Result<(), InvalidValue> {
    let id = id.as_bytes();
    if !valid_id(id) {
        return Err(INVALID);
    }
    raw.push(u8::try_from(id.len()).map_err(|_| INVALID)?);
    raw.extend_from_slice(id);
    Ok(())
}

fn take_id(rest: &[u8]) -> Result<String, InvalidValue> {
    let (&id_len, id) = rest.split_first().ok_or(INVALID)?;
    if id.len() != usize::from(id_len) || !valid_id(id) {
        return Err(INVALID);
    }
    String::from_utf8(id.to_vec()).map_err(|_| INVALID)
}

fn valid_score(score: f64) -> bool {
    score.is_finite() && !score.is_sign_negative() && score <= 1.0
}

pub fn encode_cursor(
    key: &CursorKey,
    purpose: &str,
    keyset: &Keyset,
) -> Result<String, InvalidValue> {
    let micros = i64::try_from(keyset.at.unix_timestamp_nanos() / 1000).map_err(|_| INVALID)?;
    let mut raw = Vec::with_capacity(10 + keyset.id.len() + TAG_LEN);
    raw.push(VERSION);
    raw.extend_from_slice(&micros.to_be_bytes());
    push_id(&mut raw, &keyset.id)?;
    Ok(seal(key, purpose, raw))
}

pub fn decode_cursor(key: &CursorKey, purpose: &str, cursor: &str) -> Result<Keyset, InvalidValue> {
    let body = unseal(key, purpose, cursor)?;
    let (&version, rest) = body.split_first().ok_or(INVALID)?;
    if version != VERSION {
        return Err(INVALID);
    }
    let (micros, rest) = rest.split_first_chunk::<8>().ok_or(INVALID)?;
    let id = take_id(rest)?;
    Ok(Keyset {
        at: from_micros(*micros)?,
        id,
    })
}

pub fn encode_search_cursor(
    key: &CursorKey,
    purpose: &str,
    keyset: &SearchKeyset,
) -> Result<String, InvalidValue> {
    if !valid_score(keyset.score) || keyset.as_of.nanosecond() != 0 {
        return Err(INVALID);
    }
    let mode = match keyset.mode {
        SearchMode::Fts => MODE_FTS,
        SearchMode::Fuzzy => MODE_FUZZY,
    };
    let mut raw = Vec::with_capacity(27 + keyset.id.len() + TAG_LEN);
    raw.push(SEARCH_VERSION);
    raw.push(mode);
    raw.extend_from_slice(&keyset.as_of.unix_timestamp().to_be_bytes());
    raw.extend_from_slice(&keyset.score.to_bits().to_be_bytes());
    raw.extend_from_slice(&micros_of(keyset.at)?.to_be_bytes());
    push_id(&mut raw, &keyset.id)?;
    Ok(seal(key, purpose, raw))
}

pub fn decode_search_cursor(
    key: &CursorKey,
    purpose: &str,
    cursor: &str,
) -> Result<SearchKeyset, InvalidValue> {
    let body = unseal(key, purpose, cursor)?;
    let (&version, rest) = body.split_first().ok_or(INVALID)?;
    if version != SEARCH_VERSION {
        return Err(INVALID);
    }
    let (&mode, rest) = rest.split_first().ok_or(INVALID)?;
    let mode = match mode {
        MODE_FTS => SearchMode::Fts,
        MODE_FUZZY => SearchMode::Fuzzy,
        _ => return Err(INVALID),
    };
    let (as_of, rest) = rest.split_first_chunk::<8>().ok_or(INVALID)?;
    let (score, rest) = rest.split_first_chunk::<8>().ok_or(INVALID)?;
    let (micros, rest) = rest.split_first_chunk::<8>().ok_or(INVALID)?;
    let score = f64::from_bits(u64::from_be_bytes(*score));
    if !valid_score(score) {
        return Err(INVALID);
    }
    let as_of =
        OffsetDateTime::from_unix_timestamp(i64::from_be_bytes(*as_of)).map_err(|_| INVALID)?;
    Ok(SearchKeyset {
        mode,
        as_of,
        score,
        at: from_micros(*micros)?,
        id: take_id(rest)?,
    })
}

fn valid_id(id: &[u8]) -> bool {
    (1..=ID_MAX_LEN).contains(&id.len())
        && id.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn key() -> CursorKey {
        CursorKey::new([7u8; 32])
    }

    fn keyset() -> Keyset {
        Keyset {
            at: OffsetDateTime::from_unix_timestamp_nanos(1_793_427_200_123_456_000).unwrap(),
            id: "Ab3dE5gH9jK1".to_owned(),
        }
    }

    #[test]
    fn round_trip() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        assert!(cursor.len() >= CURSOR_MIN_LEN && cursor.len() <= CURSOR_MAX_LEN);
        assert_eq!(decode_cursor(&key(), "archive", &cursor).unwrap(), keyset());
    }

    #[test]
    fn uuid_ids_round_trip() {
        let keyset = Keyset {
            at: OffsetDateTime::UNIX_EPOCH,
            id: "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b".to_owned(),
        };
        let cursor = encode_cursor(&key(), "reports:open", &keyset).unwrap();
        assert_eq!(
            decode_cursor(&key(), "reports:open", &cursor).unwrap(),
            keyset
        );
    }

    #[test]
    fn tag_is_hmac_sha256_over_purpose_and_body() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        let raw = URL_SAFE_NO_PAD.decode(&cursor).unwrap();
        let (body, tag) = raw.split_at(raw.len() - TAG_LEN);
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&[7u8; 32]).unwrap();
        mac.update(b"archive\0");
        mac.update(body);
        let expected = mac.finalize().into_bytes();
        assert_eq!(tag, &expected[..TAG_LEN]);
        assert_eq!(body[0], VERSION);
        assert_eq!(&body[1..9], &1_793_427_200_123_456_i64.to_be_bytes());
        assert_eq!(body[9], 12);
        assert_eq!(&body[10..], b"Ab3dE5gH9jK1");
    }

    #[test]
    fn other_purpose_is_rejected() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        assert_eq!(decode_cursor(&key(), "search:x", &cursor), Err(INVALID));
    }

    #[test]
    fn other_key_is_rejected() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        let other = CursorKey::new([8u8; 32]);
        assert_eq!(decode_cursor(&other, "archive", &cursor), Err(INVALID));
    }

    #[test]
    fn every_flipped_bit_is_rejected() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        let raw = URL_SAFE_NO_PAD.decode(&cursor).unwrap();
        for index in 0..raw.len() {
            for bit in 0..8 {
                let mut tampered = raw.clone();
                tampered[index] ^= 1 << bit;
                let encoded = URL_SAFE_NO_PAD.encode(&tampered);
                assert_eq!(decode_cursor(&key(), "archive", &encoded), Err(INVALID));
            }
        }
    }

    #[test]
    fn malformed_cursors_are_rejected() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        let mut padded = cursor.clone();
        padded.push('=');
        let mut truncated = cursor.clone();
        truncated.pop();
        let long = "A".repeat(201);
        for bad in [
            "",
            "short",
            padded.as_str(),
            truncated.as_str(),
            long.as_str(),
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "../../../../etc/passwd/AAAA",
            "AAAAAAAAAAAAAAAAAAAA AAAAAAAAAAAAAAA",
        ] {
            assert_eq!(decode_cursor(&key(), "archive", bad), Err(INVALID), "{bad}");
        }
    }

    #[test]
    fn non_canonical_trailing_bits_are_rejected() {
        let cursor = encode_cursor(&key(), "archive", &keyset()).unwrap();
        let raw = URL_SAFE_NO_PAD.decode(&cursor).unwrap();
        assert_ne!(raw.len() % 3, 0);
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let last = cursor.as_bytes()[cursor.len() - 1];
        let position = alphabet.iter().position(|&c| c == last).unwrap();
        let mut tweaked = cursor.into_bytes();
        let end = tweaked.len() - 1;
        tweaked[end] = alphabet[position ^ 1];
        let tweaked = String::from_utf8(tweaked).unwrap();
        assert_eq!(decode_cursor(&key(), "archive", &tweaked), Err(INVALID));
    }

    #[test]
    fn forged_body_with_bad_id_is_rejected_even_with_valid_tag() {
        let mut raw = vec![VERSION];
        raw.extend_from_slice(&0i64.to_be_bytes());
        raw.push(3);
        raw.extend_from_slice(b"a/b");
        let tag = key().mac("archive", &raw).finalize().into_bytes();
        raw.extend_from_slice(&tag[..TAG_LEN]);
        let encoded = URL_SAFE_NO_PAD.encode(&raw);
        assert_eq!(decode_cursor(&key(), "archive", &encoded), Err(INVALID));
    }

    #[test]
    fn encode_rejects_bad_ids() {
        for id in ["", "a/b", "x".repeat(65).as_str(), "ü"] {
            let keyset = Keyset {
                at: OffsetDateTime::UNIX_EPOCH,
                id: id.to_owned(),
            };
            assert_eq!(encode_cursor(&key(), "archive", &keyset), Err(INVALID));
        }
    }

    #[test]
    fn key_from_hex_is_strict() {
        assert!(CursorKey::from_hex(&"ab".repeat(32)).is_ok());
        assert!(CursorKey::from_hex(&"AB".repeat(32)).is_err());
        assert!(CursorKey::from_hex(&"ab".repeat(31)).is_err());
        assert!(CursorKey::from_hex(&"zz".repeat(32)).is_err());
        assert_eq!(format!("{:?}", key()), "CursorKey(..)");
    }

    fn search_keyset() -> SearchKeyset {
        SearchKeyset {
            mode: SearchMode::Fts,
            as_of: OffsetDateTime::from_unix_timestamp(1_793_437_200).unwrap(),
            score: 0.512_345,
            at: keyset().at,
            id: "Ab3dE5gH9jK1".to_owned(),
        }
    }

    #[test]
    fn search_cursor_round_trips_and_has_the_v2_layout() {
        let cursor = encode_search_cursor(&key(), "search2:rust", &search_keyset()).unwrap();
        assert_eq!(
            decode_search_cursor(&key(), "search2:rust", &cursor).unwrap(),
            search_keyset()
        );
        let raw = URL_SAFE_NO_PAD.decode(&cursor).unwrap();
        assert_eq!(raw[0], SEARCH_VERSION);
        assert_eq!(raw[1], MODE_FTS);
        assert_eq!(&raw[2..10], &1_793_437_200_i64.to_be_bytes());
        assert_eq!(&raw[10..18], &0.512_345_f64.to_bits().to_be_bytes());
        assert_eq!(&raw[18..26], &1_793_427_200_123_456_i64.to_be_bytes());
        assert_eq!(raw[26], 12);
        assert_eq!(&raw[27..39], b"Ab3dE5gH9jK1");
        assert_eq!(raw.len(), 39 + TAG_LEN);
        let fuzzy = SearchKeyset {
            mode: SearchMode::Fuzzy,
            score: 0.0,
            ..search_keyset()
        };
        let cursor = encode_search_cursor(&key(), "search2:rust", &fuzzy).unwrap();
        assert_eq!(
            decode_search_cursor(&key(), "search2:rust", &cursor).unwrap(),
            fuzzy
        );
    }

    #[test]
    fn search_and_listing_cursors_never_cross() {
        let listing = encode_cursor(&key(), "search2:rust", &keyset()).unwrap();
        assert_eq!(
            decode_search_cursor(&key(), "search2:rust", &listing),
            Err(INVALID)
        );
        let search = encode_search_cursor(&key(), "search2:rust", &search_keyset()).unwrap();
        assert_eq!(decode_cursor(&key(), "search2:rust", &search), Err(INVALID));
        assert_eq!(
            decode_search_cursor(&key(), "search2:go", &search),
            Err(INVALID)
        );
        assert_eq!(
            decode_search_cursor(&key(), "search:rust", &search),
            Err(INVALID)
        );
    }

    #[test]
    fn search_cursor_values_are_validated_on_both_sides() {
        for score in [f64::NAN, f64::INFINITY, -0.0, -0.1, 1.000_001] {
            let bad = SearchKeyset {
                score,
                ..search_keyset()
            };
            assert_eq!(
                encode_search_cursor(&key(), "p", &bad),
                Err(INVALID),
                "{score}"
            );
            let mut raw = vec![SEARCH_VERSION, MODE_FUZZY];
            raw.extend_from_slice(&0i64.to_be_bytes());
            raw.extend_from_slice(&score.to_bits().to_be_bytes());
            raw.extend_from_slice(&0i64.to_be_bytes());
            raw.push(1);
            raw.push(b'a');
            let forged = seal(&key(), "p", raw);
            assert_eq!(
                decode_search_cursor(&key(), "p", &forged),
                Err(INVALID),
                "{score}"
            );
        }
        let fractional = SearchKeyset {
            as_of: search_keyset().as_of + time::Duration::milliseconds(5),
            ..search_keyset()
        };
        assert_eq!(encode_search_cursor(&key(), "p", &fractional), Err(INVALID));
        let nanos = SearchKeyset {
            at: search_keyset().at + time::Duration::nanoseconds(1),
            ..search_keyset()
        };
        assert_eq!(encode_search_cursor(&key(), "p", &nanos), Err(INVALID));
        let mut raw = vec![SEARCH_VERSION, 3];
        raw.extend_from_slice(&[0u8; 24]);
        raw.push(1);
        raw.push(b'a');
        assert_eq!(
            decode_search_cursor(&key(), "p", &seal(&key(), "p", raw)),
            Err(INVALID)
        );
        let mut raw = vec![SEARCH_VERSION, MODE_FTS];
        raw.extend_from_slice(&i64::MAX.to_be_bytes());
        raw.extend_from_slice(&0.5f64.to_bits().to_be_bytes());
        raw.extend_from_slice(&0i64.to_be_bytes());
        raw.push(1);
        raw.push(b'a');
        assert_eq!(
            decode_search_cursor(&key(), "p", &seal(&key(), "p", raw)),
            Err(INVALID)
        );
    }

    #[test]
    fn every_flipped_bit_of_a_search_cursor_is_rejected() {
        let cursor = encode_search_cursor(&key(), "search2:x", &search_keyset()).unwrap();
        let raw = URL_SAFE_NO_PAD.decode(&cursor).unwrap();
        for index in 0..raw.len() {
            for bit in 0..8 {
                let mut tampered = raw.clone();
                tampered[index] ^= 1 << bit;
                let encoded = URL_SAFE_NO_PAD.encode(&tampered);
                assert_eq!(
                    decode_search_cursor(&key(), "search2:x", &encoded),
                    Err(INVALID)
                );
            }
        }
    }

    proptest! {
        #[test]
        fn arbitrary_strings_never_decode(input in "[A-Za-z0-9_-]{16,200}") {
            prop_assert_eq!(decode_cursor(&key(), "archive", &input), Err(INVALID));
        }

        #[test]
        fn arbitrary_keysets_round_trip(
            micros in -62_000_000_000_000_000i64..250_000_000_000_000_000i64,
            id in "[0-9A-Za-z-]{1,64}",
            purpose in "[a-z:0-9]{1,40}",
        ) {
            let keyset = Keyset {
                at: OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1000).unwrap(),
                id,
            };
            let cursor = encode_cursor(&key(), &purpose, &keyset).unwrap();
            prop_assert!(cursor.len() <= CURSOR_MAX_LEN);
            prop_assert_eq!(decode_cursor(&key(), &purpose, &cursor).unwrap(), keyset);
        }

        #[test]
        fn arbitrary_search_keysets_round_trip(
            fts in any::<bool>(),
            as_of in -62_000_000_000i64..250_000_000_000i64,
            score in 0.0f64..=1.0,
            micros in -62_000_000_000_000_000i64..250_000_000_000_000_000i64,
            id in "[0-9A-Za-z-]{1,64}",
            purpose in "search2:[a-z 0-9]{1,100}",
        ) {
            let keyset = SearchKeyset {
                mode: if fts { SearchMode::Fts } else { SearchMode::Fuzzy },
                as_of: OffsetDateTime::from_unix_timestamp(as_of).unwrap(),
                score,
                at: OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1000).unwrap(),
                id,
            };
            let cursor = encode_search_cursor(&key(), &purpose, &keyset).unwrap();
            prop_assert!(cursor.len() <= CURSOR_MAX_LEN);
            prop_assert!(cursor.len() >= CURSOR_MIN_LEN);
            prop_assert_eq!(decode_search_cursor(&key(), &purpose, &cursor).unwrap(), keyset);
        }

        #[test]
        fn arbitrary_strings_never_decode_as_search_cursors(input in "[A-Za-z0-9_-]{16,200}") {
            prop_assert_eq!(decode_search_cursor(&key(), "search2:x", &input), Err(INVALID));
        }
    }
}
