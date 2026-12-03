use doxland_store::PasteId;
use uuid::Uuid;

use crate::error::ApiError;
use crate::validate::lowercase_uuid;

pub const TOPICS_MAX: usize = 16;
pub const PASTE_TOPICS_MAX: usize = 8;
pub const DEVICE_TOPICS_MAX: usize = 4;
pub const TOPIC_MAX_BYTES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Topic {
    Me,
    Device(Uuid),
    Paste(PasteId),
    Live,
    Staff,
}

impl Topic {
    pub fn parse(text: &str) -> Option<Topic> {
        if text.len() > TOPIC_MAX_BYTES {
            return None;
        }
        match text {
            "me" => Some(Topic::Me),
            "live" => Some(Topic::Live),
            "staff" => Some(Topic::Staff),
            _ => {
                if let Some(device) = text.strip_prefix("device:") {
                    return lowercase_uuid(device).map(Topic::Device);
                }
                text.strip_prefix("paste:")
                    .and_then(|id| PasteId::parse(id).ok())
                    .map(Topic::Paste)
            }
        }
    }

    pub fn name(&self) -> String {
        match self {
            Topic::Me => "me".to_owned(),
            Topic::Live => "live".to_owned(),
            Topic::Staff => "staff".to_owned(),
            Topic::Device(device) => format!("device:{}", device.hyphenated()),
            Topic::Paste(id) => format!("paste:{}", id.as_str()),
        }
    }
}

pub fn parse_list(values: &[serde_json::Value]) -> Result<Vec<Topic>, ApiError> {
    if values.is_empty() || values.len() > TOPICS_MAX {
        return Err(ApiError::field("topics", "invalid"));
    }
    let mut topics = Vec::with_capacity(values.len());
    for value in values {
        let topic = value
            .as_str()
            .and_then(Topic::parse)
            .ok_or_else(|| ApiError::field("topics", "invalid"))?;
        if topics.contains(&topic) {
            return Err(ApiError::field("topics", "duplicate"));
        }
        topics.push(topic);
    }
    let pastes = topics
        .iter()
        .filter(|t| matches!(t, Topic::Paste(_)))
        .count();
    let devices = topics
        .iter()
        .filter(|t| matches!(t, Topic::Device(_)))
        .count();
    if pastes > PASTE_TOPICS_MAX || devices > DEVICE_TOPICS_MAX {
        return Err(ApiError::field("topics", "too_many"));
    }
    topics.sort();
    Ok(topics)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn topics_parse_exactly_and_round_trip() {
        for text in [
            "me",
            "live",
            "staff",
            "paste:Ab3dE5gH9jK1",
            "device:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b",
        ] {
            assert_eq!(Topic::parse(text).unwrap().name(), text);
        }
        for bad in [
            "",
            "Me",
            "paste:",
            "paste:short",
            "device:0199A2B4-1C3D-7E5F-8A9B-0C1D2E3F4A5B",
            "device:x",
            "group:abc",
            &"paste:".repeat(20),
        ] {
            assert!(Topic::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn lists_are_bounded_and_unique() {
        assert!(parse_list(&[]).is_err());
        assert!(parse_list(&[json!("me"), json!("me")]).is_err());
        assert!(parse_list(&[json!(5)]).is_err());
        let pastes: Vec<_> = (0..9)
            .map(|n| json!(format!("paste:Ab3dE5gH9jK{n}")))
            .collect();
        assert_eq!(parse_list(&pastes).unwrap_err().code(), "validation_failed");
        let devices: Vec<_> = (0..5)
            .map(|n| json!(format!("device:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5{n}")))
            .collect();
        assert!(parse_list(&devices).is_err());
        let many: Vec<_> = (0..17).map(|_| json!("live")).collect();
        assert!(parse_list(&many).is_err());
        let ok = parse_list(&[json!("live"), json!("me")]).unwrap();
        assert_eq!(ok, vec![Topic::Me, Topic::Live]);
    }
}
