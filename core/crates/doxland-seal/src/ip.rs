use std::net::{IpAddr, Ipv6Addr};

use crate::keys::EpochKey;
use crate::tags::{first16, hmac_sha256};

pub const IP_TAG_LEN: usize = 16;

const CIRCUIT_PREFIX: [u16; 6] = [0xfc00, 0xdead, 0xbeef, 0x4dad, 0, 0];

pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

pub fn is_circuit(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v6) if circuit(v6))
}

fn circuit(v6: Ipv6Addr) -> bool {
    v6.segments()[..6] == CIRCUIT_PREFIX
}

pub fn subject(ip: IpAddr) -> String {
    match canonical(ip) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) if circuit(v6) => v6.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0).to_string()
        }
    }
}

pub fn tag(day_key: &EpochKey, ip_subject: &str) -> [u8; IP_TAG_LEN] {
    first16(hmac_sha256(
        day_key.expose(),
        &[b"doxland-ip-v1\0", ip_subject.as_bytes()],
    ))
}

pub fn tag_of(day_key: &EpochKey, ip: IpAddr) -> [u8; IP_TAG_LEN] {
    tag(day_key, &subject(ip))
}

#[cfg(test)]
mod tests {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    use super::*;

    #[test]
    fn subjects() {
        let mapped: IpAddr = "::ffff:198.51.100.23".parse().unwrap();
        assert_eq!(subject(mapped), "198.51.100.23");
        let v6: IpAddr = "2001:db8:1:2:aaaa:bbbb:cccc:dddd".parse().unwrap();
        assert_eq!(subject(v6), "2001:db8:1:2::");
        let v4: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(subject(v4), "203.0.113.7");
    }

    #[test]
    fn circuit_addresses_are_their_own_subject() {
        let circuit: IpAddr = "fc00:dead:beef:4dad::12:3456".parse().unwrap();
        let neighbour: IpAddr = "fc00:dead:beef:4dad::12:3457".parse().unwrap();
        assert!(is_circuit(circuit));
        assert_eq!(subject(circuit), "fc00:dead:beef:4dad::12:3456");
        let today = EpochKey::from_bytes([1; 32]).unwrap();
        assert_ne!(tag_of(&today, circuit), tag_of(&today, neighbour));
        for (outside, slash_64) in [
            ("fc00:dead:beef:4dad:0:1:2:3", "fc00:dead:beef:4dad::"),
            ("fc00:dead:beef:4dad:1::", "fc00:dead:beef:4dad::"),
            ("fd00:dead:beef:4dad::1", "fd00:dead:beef:4dad::"),
        ] {
            let ip: IpAddr = outside.parse().unwrap();
            assert!(!is_circuit(ip), "{outside}");
            assert_eq!(subject(ip), slash_64, "{outside}");
        }
        for other in ["203.0.113.7", "::ffff:203.0.113.7", "::"] {
            assert!(!is_circuit(other.parse().unwrap()), "{other}");
        }
    }

    #[test]
    fn tags_follow_the_day_and_the_slash_64() {
        let today = EpochKey::from_bytes([1; 32]).unwrap();
        let yesterday = EpochKey::from_bytes([2; 32]).unwrap();
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2::ffff".parse().unwrap();
        assert_eq!(tag_of(&today, a), tag_of(&today, b));
        assert_ne!(tag_of(&today, a), tag_of(&yesterday, a));
        let mapped: IpAddr = "::ffff:203.0.113.7".parse().unwrap();
        let plain: IpAddr = "203.0.113.7".parse().unwrap();
        assert_eq!(tag_of(&today, mapped), tag_of(&today, plain));
    }

    #[test]
    fn padded_key_hmac_matches_the_library() {
        let key = [0x5au8; 32];
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&key).unwrap();
        mac.update(b"doxland-ip-v1\0");
        mac.update(b"203.0.113.7");
        let expected: [u8; 32] = mac.finalize().into_bytes().into();
        assert_eq!(
            hmac_sha256(&key, &[b"doxland-ip-v1\0", b"203.0.113.7"]),
            expected
        );
    }
}
