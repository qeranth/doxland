use std::net::IpAddr;

use doxland_core::crypto::hmac_sha256;
use doxland_core::crypto::sha256;
use doxland_core::ip::subject;
use doxland_core::pow::{self, Failure, Scope};
use doxland_core::secret::Secret32;
use doxland_core::signature::{Signed, parse_query};
use serde_json::Value;

fn load(name: &str) -> Value {
    let path = format!(
        "{}/../../../docs/vectors/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

#[test]
fn hmac_request_vectors() {
    let vectors = load("hmac.json");
    for case in vectors["requests"].as_array().unwrap() {
        let query = s(case, "query");
        let (canonical_query, _) = parse_query((!query.is_empty()).then_some(query)).unwrap();
        assert_eq!(
            canonical_query,
            s(case, "canonical_query"),
            "{}",
            s(case, "name")
        );
        let signed = Signed {
            method: s(case, "method"),
            path: s(case, "path"),
            canonical_query: &canonical_query,
            timestamp: s(case, "timestamp"),
            nonce: s(case, "nonce"),
            key_id: s(case, "key_id"),
            actor: s(case, "actor"),
            actor_name: s(case, "actor_name"),
            client_ip: s(case, "client_ip"),
            page: case["page"].as_str(),
        };
        let body = s(case, "body").as_bytes();
        assert_eq!(hex::encode(sha256(body)), s(case, "body_sha256"));
        assert_eq!(
            signed.canonical(body),
            s(case, "canonical"),
            "{}",
            s(case, "name")
        );
        let key = Secret32::from_hex(s(case, "key_hex")).unwrap();
        assert_eq!(
            signed.sign(&key, body),
            s(case, "signature"),
            "{}",
            s(case, "name")
        );
        assert!(signed.verify(&key, body, s(case, "signature")));
        let mut tampered = s(case, "signature").to_owned();
        tampered.replace_range(0..1, if tampered.starts_with('0') { "1" } else { "0" });
        assert!(!signed.verify(&key, body, &tampered));
        assert!(!signed.verify(&key, b"x", s(case, "signature")));
        let other = Signed {
            nonce: "AAAAAAAAAAAAAAAAAAAAAA",
            ..signed
        };
        assert!(!other.verify(&key, body, s(case, "signature")));
    }
}

fn ip_tag(pepper: &Secret32, ip: IpAddr) -> String {
    let mac = hmac_sha256(pepper.expose(), &[subject(ip).as_bytes()]);
    hex::encode(&mac[..16])
}

#[test]
fn ip_hash_vectors() {
    let vectors = load("hmac.json");
    let pepper = Secret32::from_hex(s(&vectors, "ip_pepper_hex")).unwrap();
    for case in vectors["ip_hashes"].as_array().unwrap() {
        let ip: IpAddr = s(case, "ip").parse().unwrap();
        assert_eq!(subject(ip), s(case, "subject"));
        assert_eq!(ip_tag(&pepper, ip), s(case, "ip_hash"));
    }
}

#[test]
fn pow_vectors() {
    let vectors = load("pow.json");
    let secret = Secret32::from_hex(s(&vectors, "pow_secret_hex")).unwrap();
    let pepper = Secret32::from_hex(s(&vectors, "ip_pepper_hex")).unwrap();
    for case in vectors["valid"].as_array().unwrap() {
        let scope = Scope::parse(s(case, "scope")).unwrap();
        let ip: IpAddr = s(case, "ip").parse().unwrap();
        let tag = ip_tag(&pepper, ip);
        assert_eq!(tag, s(case, "ip_tag"));
        let exp = case["exp"].as_i64().unwrap();
        let verified = pow::verify(
            &secret,
            scope,
            s(case, "challenge"),
            s(case, "solution_nonce"),
            &tag,
            exp - 300,
        )
        .unwrap();
        assert_eq!(verified.exp, exp);
        let digest =
            sha256(format!("{}:{}", s(case, "challenge"), s(case, "solution_nonce")).as_bytes());
        assert_eq!(hex::encode(digest), s(case, "solution_digest_hex"));
        assert_eq!(
            pow::leading_zero_bits(&digest),
            u32::try_from(case["solution_leading_zero_bits"].as_u64().unwrap()).unwrap()
        );
        assert_eq!(
            pow::verify(
                &secret,
                scope,
                s(case, "challenge"),
                s(case, "solution_nonce"),
                &tag,
                exp
            ),
            Err(Failure::Expired)
        );
        assert_eq!(
            pow::verify(
                &secret,
                scope,
                s(case, "challenge"),
                s(case, "solution_nonce"),
                &tag,
                exp - 601
            ),
            Err(Failure::Expired)
        );
    }
    for case in vectors["invalid"].as_array().unwrap() {
        let challenge = s(case, "challenge");
        let scope_text = case["expected_scope"]
            .as_str()
            .unwrap_or_else(|| challenge.split('.').nth(1).unwrap());
        let scope = Scope::parse(scope_text).unwrap();
        let ip: IpAddr = s(case, "ip").parse().unwrap();
        let tag = ip_tag(&pepper, ip);
        let result = pow::verify(
            &secret,
            scope,
            challenge,
            s(case, "nonce"),
            &tag,
            1_793_427_000,
        );
        let expected: &[Failure] = match s(case, "reason") {
            "mac_mismatch_other_ip" => &[Failure::Mac],
            "mac_mismatch_bits_lowered" => &[Failure::Format, Failure::Mac],
            "insufficient_work" => &[Failure::Work],
            "scope_mismatch" => &[Failure::Scope],
            other => panic!("unknown reason {other}"),
        };
        let failure = result.unwrap_err();
        assert!(
            expected.contains(&failure),
            "{} -> {failure:?}",
            s(case, "reason")
        );
    }
    let report = &vectors["valid"][1];
    let lowered = s(report, "challenge").replacen(".17.", ".16.", 1);
    let ip: IpAddr = s(report, "ip").parse().unwrap();
    let tag = ip_tag(&pepper, ip);
    let exp = report["exp"].as_i64().unwrap();
    assert_eq!(
        pow::verify(
            &secret,
            Scope::Report,
            &lowered,
            s(report, "solution_nonce"),
            &tag,
            exp - 300
        ),
        Err(Failure::Mac)
    );
}
