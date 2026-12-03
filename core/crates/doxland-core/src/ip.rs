use std::net::IpAddr;

use std::time::{SystemTime, UNIX_EPOCH};

use doxland_seal::ip::{IP_TAG_LEN, tag};
pub use doxland_seal::ip::{is_circuit, subject};
use doxland_seal::registry::{Epoch, PurposeKeyId};
use doxland_store::{IpHash, IpSubject, Keys, StoreResult};

use crate::principal::Origin;

pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

pub fn parse_canonical(value: &str) -> Option<IpAddr> {
    let parsed: IpAddr = value.parse().ok()?;
    let canonical = canonical(parsed);
    (canonical.to_string() == value).then_some(canonical)
}

pub async fn identify(keys: &Keys, ip: IpAddr) -> StoreResult<(IpHash, Origin)> {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let day = keys
        .epoch(PurposeKeyId::Ip, Epoch::Day.number(unix))
        .await?;
    let subject = subject(ip);
    let daily: [u8; IP_TAG_LEN] = tag(&day, &subject);
    let ban = keys.core_ids().await?.ban(&subject);
    Ok((
        IpHash(daily),
        Origin {
            ban: IpHash(ban),
            subject: IpSubject::new(subject),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_form_is_strict() {
        assert!(parse_canonical("203.0.113.7").is_some());
        assert!(parse_canonical("2001:db8:1:2::").is_some());
        assert!(parse_canonical("::ffff:198.51.100.23").is_none());
        assert!(parse_canonical("2001:DB8::1").is_none());
        assert!(parse_canonical("2001:db8:0:0:0:0:0:1").is_none());
        assert!(parse_canonical("203.0.113.07").is_none());
        assert!(parse_canonical(" 203.0.113.7").is_none());
        assert!(parse_canonical("fe80::1%eth0").is_none());
        assert!(parse_canonical("-").is_none());
    }

    #[test]
    fn mapped_addresses_become_ipv4() {
        let ip: IpAddr = "::ffff:198.51.100.23".parse().unwrap();
        assert_eq!(canonical(ip).to_string(), "198.51.100.23");
        assert_eq!(subject(ip), "198.51.100.23");
    }

    #[test]
    fn ipv6_subject_is_the_slash_64() {
        let ip: IpAddr = "2001:db8:1:2:aaaa:bbbb:cccc:dddd".parse().unwrap();
        assert_eq!(subject(ip), "2001:db8:1:2::");
        let ip: IpAddr = "fe80:0:0:0:1:2:3:4".parse().unwrap();
        assert_eq!(subject(ip), "fe80::");
    }

    #[test]
    fn a_circuit_address_is_a_whole_subject() {
        let ip: IpAddr = "fc00:dead:beef:4dad::12:3456".parse().unwrap();
        assert!(is_circuit(ip));
        assert_eq!(subject(ip), "fc00:dead:beef:4dad::12:3456");
        let near: IpAddr = "fc00:dead:beef:4dad:0:1:2:3".parse().unwrap();
        assert!(!is_circuit(near));
        assert_eq!(subject(near), "fc00:dead:beef:4dad::");
    }
}
