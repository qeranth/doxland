use crate::crypto::{b64url, b64url_decode_exact, ct_eq, hmac_sha256, random_bytes, sha256};
use crate::secret::Secret32;

pub const MIN_BITS: u8 = 16;
pub const MAX_BITS: u8 = 24;
pub const TTL_SECS: i64 = 600;
const MAX_CHALLENGE_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Paste,
    Report,
    Register,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Paste => "paste",
            Scope::Report => "report",
            Scope::Register => "register",
        }
    }

    pub fn parse(value: &str) -> Option<Scope> {
        match value {
            "paste" => Some(Scope::Paste),
            "report" => Some(Scope::Report),
            "register" => Some(Scope::Register),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub text: String,
    pub bits: u8,
    pub exp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Format,
    Scope,
    Expired,
    Mac,
    Work,
}

impl Failure {
    pub fn as_str(self) -> &'static str {
        match self {
            Failure::Format => "format",
            Failure::Scope => "scope",
            Failure::Expired => "expired",
            Failure::Mac => "mac",
            Failure::Work => "work",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub exp: i64,
    pub challenge_hash: String,
}

fn mac(
    secret: &Secret32,
    scope: &str,
    bits: &str,
    exp: &str,
    salt: &str,
    ip_tag: &str,
) -> [u8; 32] {
    hmac_sha256(
        secret.expose(),
        &[
            b"doxland-pow-v1|",
            scope.as_bytes(),
            b"|",
            bits.as_bytes(),
            b"|",
            exp.as_bytes(),
            b"|",
            salt.as_bytes(),
            b"|",
            ip_tag.as_bytes(),
        ],
    )
}

pub fn issue(secret: &Secret32, scope: Scope, bits: u8, now: i64, ip_tag: &str) -> Challenge {
    let bits = bits.clamp(MIN_BITS, MAX_BITS);
    let exp = now + TTL_SECS;
    let salt = b64url(&random_bytes::<16>());
    let tag = mac(
        secret,
        scope.as_str(),
        &bits.to_string(),
        &exp.to_string(),
        &salt,
        ip_tag,
    );
    Challenge {
        text: format!("v1.{}.{bits}.{exp}.{salt}.{}", scope.as_str(), b64url(&tag)),
        bits,
        exp,
    }
}

fn canonical_decimal(value: &str, max_digits: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_digits
        && value.bytes().all(|b| b.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
}

pub fn leading_zero_bits(digest: &[u8]) -> u32 {
    let mut bits = 0;
    for byte in digest {
        if *byte == 0 {
            bits += 8;
        } else {
            bits += byte.leading_zeros();
            break;
        }
    }
    bits
}

pub fn verify(
    secret: &Secret32,
    scope: Scope,
    challenge: &str,
    nonce: &str,
    ip_tag: &str,
    now: i64,
) -> Result<Verified, Failure> {
    if challenge.len() > MAX_CHALLENGE_LEN
        || !canonical_decimal(nonce, 20)
        || nonce.parse::<u64>().is_err()
    {
        return Err(Failure::Format);
    }
    let parts: Vec<&str> = challenge.split('.').collect();
    let [version, scope_text, bits_text, exp_text, salt, tag] = parts[..] else {
        return Err(Failure::Format);
    };
    if version != "v1" || Scope::parse(scope_text).is_none() {
        return Err(Failure::Format);
    }
    if scope_text != scope.as_str() {
        return Err(Failure::Scope);
    }
    let bits = canonical_decimal(bits_text, 2)
        .then(|| bits_text.parse::<u8>().ok())
        .flatten()
        .filter(|b| (MIN_BITS..=MAX_BITS).contains(b))
        .ok_or(Failure::Format)?;
    let exp = canonical_decimal(exp_text, 12)
        .then(|| exp_text.parse::<i64>().ok())
        .flatten()
        .ok_or(Failure::Format)?;
    let tag = b64url_decode_exact::<32>(tag).ok_or(Failure::Format)?;
    if b64url_decode_exact::<16>(salt).is_none() {
        return Err(Failure::Format);
    }
    if !(now < exp && exp <= now + TTL_SECS) {
        return Err(Failure::Expired);
    }
    let expected = mac(secret, scope_text, bits_text, exp_text, salt, ip_tag);
    if !ct_eq(&expected, &tag) {
        return Err(Failure::Mac);
    }
    let digest = sha256(format!("{challenge}:{nonce}").as_bytes());
    if leading_zero_bits(&digest) < u32::from(bits) {
        return Err(Failure::Work);
    }
    Ok(Verified {
        exp,
        challenge_hash: hex::encode(sha256(challenge.as_bytes())),
    })
}

pub fn difficulty(issued_before: i64, anon_creates_last_minute: i64) -> u8 {
    let ramp = (issued_before.saturating_sub(5) / 5).clamp(0, 4);
    let mut bits = 16 + ramp;
    if anon_creates_last_minute > 60 {
        bits += 2;
    }
    if anon_creates_last_minute > 240 {
        bits += 2;
    }
    u8::try_from(bits.min(i64::from(MAX_BITS))).unwrap_or(MAX_BITS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_canonical_and_capped() {
        assert!(canonical_decimal("0", 1));
        assert!(canonical_decimal("1234", 4));
        for (value, max) in [
            ("", 4),
            ("12345", 4),
            ("01", 4),
            ("00", 4),
            ("-1", 4),
            ("+1", 4),
            ("1 ", 4),
            ("1a", 4),
        ] {
            assert!(!canonical_decimal(value, max), "{value}");
        }
    }

    #[test]
    fn difficulty_stays_in_range_for_every_counter_value() {
        for issued in [i64::MIN, -1, 0, 5, 9, 10, 29, 30, i64::MAX] {
            for creates in [i64::MIN, 0, 60, 61, 240, 241, i64::MAX] {
                let bits = difficulty(issued, creates);
                assert!((16..=MAX_BITS).contains(&bits), "{issued} {creates} {bits}");
            }
        }
        assert_eq!(difficulty(0, 0), 16);
        assert_eq!(difficulty(10, 0), 17);
        assert_eq!(difficulty(i64::MAX, i64::MAX), 24.min(MAX_BITS));
    }

    fn solve(challenge: &str, bits: u8) -> Option<String> {
        (0..u64::MAX).map(|n| n.to_string()).find(|nonce| {
            leading_zero_bits(&sha256(format!("{challenge}:{nonce}").as_bytes())) >= u32::from(bits)
        })
    }

    fn secret() -> Secret32 {
        Secret32::from_hex(&"a5".repeat(32)).unwrap()
    }

    #[test]
    fn issued_challenges_verify_once_solved() {
        let tag = "440ba7e5aa58adf3e12236d2b9caea51";
        let challenge = issue(&secret(), Scope::Report, 16, 1_000_000, tag);
        assert_eq!(challenge.exp, 1_000_600);
        let nonce = solve(&challenge.text, 16).unwrap();
        let verified = verify(
            &secret(),
            Scope::Report,
            &challenge.text,
            &nonce,
            tag,
            1_000_001,
        )
        .unwrap();
        assert_eq!(verified.exp, 1_000_600);
        assert_eq!(
            verify(
                &secret(),
                Scope::Paste,
                &challenge.text,
                &nonce,
                tag,
                1_000_001
            ),
            Err(Failure::Scope)
        );
        assert_eq!(
            verify(
                &secret(),
                Scope::Report,
                &challenge.text,
                &nonce,
                tag,
                1_000_600
            ),
            Err(Failure::Expired)
        );
        assert_eq!(
            verify(
                &secret(),
                Scope::Report,
                &challenge.text,
                &nonce,
                "00",
                1_000_001
            ),
            Err(Failure::Mac)
        );
    }

    #[test]
    fn rejects_malformed_nonces_and_challenges() {
        let tag = "440ba7e5aa58adf3e12236d2b9caea51";
        let challenge = issue(&secret(), Scope::Paste, 16, 1_000_000, tag).text;
        for nonce in ["", "01", "-1", "1.0", "18446744073709551616", " 1", "abc"] {
            assert_eq!(
                verify(&secret(), Scope::Paste, &challenge, nonce, tag, 1_000_001),
                Err(Failure::Format),
                "{nonce}"
            );
        }
        for bad in [
            challenge.replacen("v1", "v2", 1),
            challenge.replacen(".16.", ".016.", 1),
            challenge.replacen(".16.", ".25.", 1),
            format!("{challenge}.x"),
            "v1.paste.16".to_owned(),
            "x".repeat(200),
        ] {
            assert_eq!(
                verify(&secret(), Scope::Paste, &bad, "1", tag, 1_000_001),
                Err(Failure::Format),
                "{bad}"
            );
        }
    }

    #[test]
    fn far_future_expiry_is_refused() {
        let tag = "440ba7e5aa58adf3e12236d2b9caea51";
        let challenge = issue(&secret(), Scope::Paste, 16, 2_000_000, tag);
        let nonce = solve(&challenge.text, 16).unwrap();
        assert_eq!(
            verify(
                &secret(),
                Scope::Paste,
                &challenge.text,
                &nonce,
                tag,
                1_000_000
            ),
            Err(Failure::Expired)
        );
    }

    #[test]
    fn adaptive_difficulty_matches_the_formula() {
        assert_eq!(difficulty(0, 0), 16);
        assert_eq!(difficulty(9, 0), 16);
        assert_eq!(difficulty(10, 0), 17);
        assert_eq!(difficulty(25, 0), 20);
        assert_eq!(difficulty(1000, 0), 20);
        assert_eq!(difficulty(0, 61), 18);
        assert_eq!(difficulty(0, 241), 20);
        assert_eq!(difficulty(1000, 1000), 24);
    }

    #[test]
    fn leading_zero_bit_count() {
        assert_eq!(leading_zero_bits(&[0, 0, 0x0f, 0xff]), 20);
        assert_eq!(leading_zero_bits(&[0x80]), 0);
        assert_eq!(leading_zero_bits(&[0, 1]), 15);
        assert_eq!(leading_zero_bits(&[0; 4]), 32);
    }
}
