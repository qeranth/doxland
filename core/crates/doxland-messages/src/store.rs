use crate::bytes::{ID_LEN, Id, is_zero, t_a};
use crate::error::{Error, Result};

pub const STORES: [&str; 14] = [
    "device",
    "identity",
    "sessions",
    "seen",
    "crews",
    "outbox",
    "messages",
    "photos",
    "deferred",
    "groups",
    "group_sessions",
    "group_outbound",
    "group_pending",
    "group_messages",
];
pub const RECORD_ID_MAX: usize = 160;

fn checked<'a>(store: &'a str, record: &'a str) -> Result<(&'a str, &'a str)> {
    let record_ok = !record.is_empty()
        && record.len() <= RECORD_ID_MAX
        && record
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'/' | b'_' | b'.'));
    if STORES.contains(&store) && record_ok {
        Ok((store, record))
    } else {
        Err(Error::Header)
    }
}

fn label(user: &Id, device: Option<&Id>, store: &str, record: &str) -> Result<Vec<u8>> {
    let (store, record) = checked(store, record)?;
    if is_zero(user) {
        return Err(Error::Header);
    }
    let prefix = t_a("dm-store");
    let mut out = Vec::with_capacity(prefix.len() + 2 * ID_LEN + store.len() + record.len() + 10);
    out.extend_from_slice(&prefix);
    out.extend_from_slice(user);
    if let Some(device) = device {
        out.extend_from_slice(device);
    }
    out.extend_from_slice(store.as_bytes());
    out.push(0);
    out.extend_from_slice(record.as_bytes());
    out.push(0);
    Ok(out)
}

pub fn store_info(user: &Id, store: &str, record: &str) -> Result<Vec<u8>> {
    label(user, None, store, record)
}

pub fn store_aad(
    user: &Id,
    device: &Id,
    store: &str,
    record: &str,
    version: u64,
) -> Result<Vec<u8>> {
    if version == 0 {
        return Err(Error::Header);
    }
    let mut out = label(user, Some(device), store, record)?;
    out.extend_from_slice(&version.to_be_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_device_store_layout() {
        let info = store_info(&[1; 16], "sessions", "0f/ab-cd").unwrap_or_default();
        let mut expected = b"doxland-account-v1 dm-store\0".to_vec();
        expected.extend_from_slice(&[1; 16]);
        expected.extend_from_slice(b"sessions\x000f/ab-cd\0");
        assert_eq!(info, expected);
        let aad = store_aad(&[1; 16], &[2; 16], "device", "self", 3).unwrap_or_default();
        let mut expected = b"doxland-account-v1 dm-store\0".to_vec();
        expected.extend_from_slice(&[1; 16]);
        expected.extend_from_slice(&[2; 16]);
        expected.extend_from_slice(b"device\0self\0");
        expected.extend_from_slice(&3u64.to_be_bytes());
        assert_eq!(aad, expected);
        assert!(store_info(&[1; 16], "keys", "self").is_err());
        for store in [
            "deferred",
            "groups",
            "group_sessions",
            "group_outbound",
            "group_pending",
            "group_messages",
        ] {
            assert!(store_info(&[1; 16], store, "0f").is_ok(), "{store}");
        }
        assert!(store_info(&[1; 16], "group", "0f").is_err());
        assert!(store_info(&[1; 16], "device", "").is_err());
        assert!(store_info(&[1; 16], "device", "a\0b").is_err());
        assert!(store_info(&[1; 16], "device", &"x".repeat(RECORD_ID_MAX + 1)).is_err());
        assert!(store_info(&[0; 16], "device", "self").is_err());
        assert!(store_aad(&[1; 16], &[2; 16], "device", "self", 0).is_err());
    }
}
