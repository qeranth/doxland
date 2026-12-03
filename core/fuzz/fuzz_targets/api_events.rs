#![no_main]

use doxland_core::api::events::hub::Hub;
use doxland_core::api::events::listen::parse;
use doxland_core::api::events::topic::{Topic, parse_list};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    if let Some(topic) = Topic::parse(&text) {
        assert_eq!(Topic::parse(&topic.name()), Some(topic));
    }
    let values: Vec<serde_json::Value> = text
        .split(',')
        .map(|part| serde_json::Value::String(part.to_owned()))
        .collect();
    if let Ok(topics) = parse_list(&values) {
        assert!(!topics.is_empty() && topics.len() <= 16);
    }
    parse(&text);
    let hub = Hub::default();
    if let Some(seq) = hub.parse_id(&text) {
        assert_eq!(hub.parse_id(&hub.id_of(seq)), Some(seq));
    }
});
