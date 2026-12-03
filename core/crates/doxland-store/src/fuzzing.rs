use crate::blob;
use crate::cursor::{self, CursorKey};
use crate::error::StoreResult;
use crate::search::Prepared;
use crate::types::{BlobHash, SearchMode};
use crate::validate;

pub fn seal_cursor(key: &CursorKey, purpose: &str, body: Vec<u8>) -> String {
    cursor::seal(key, purpose, body)
}

pub fn decode_blob(stored: &[u8], size: usize, hash: &BlobHash) -> StoreResult<String> {
    blob::decode(stored, size, hash)
}

pub fn encode_blob(content: &[u8]) -> StoreResult<Vec<u8>> {
    blob::compress(content).map(|frame| frame.bytes)
}

pub fn frame_window(stored: &[u8]) -> Option<(u64, Option<u64>, bool)> {
    blob::frame_header(stored).map(|header| (header.window, header.content_size, header.dictionary))
}

pub fn search_terms(query: &str, mode: SearchMode) -> Option<(String, Vec<String>, Vec<String>)> {
    Prepared::new(query).ok().map(|prepared| {
        (
            prepared.text.clone(),
            doxland_seal::search::bigrams(&prepared.text),
            prepared.terms(mode),
        )
    })
}

#[derive(Debug, Default)]
pub struct Fields {
    pub revision_message: Option<String>,
    pub collection_title: Option<String>,
    pub collection_description: Option<String>,
    pub collection_note: Option<String>,
    pub appeal_reason: Option<String>,
    pub decision_note: Option<String>,
    pub note_body: Option<String>,
    pub comment_envelope: bool,
    pub envelope_id: bool,
}

pub fn check_fields(input: &str) -> Fields {
    let owned = |result: Result<&str, crate::types::InvalidValue>| result.ok().map(str::to_owned);
    Fields {
        revision_message: owned(validate::revision_message(input)),
        collection_title: owned(validate::collection_title(input)),
        collection_description: owned(validate::collection_description(input)),
        collection_note: owned(validate::collection_note(input)),
        appeal_reason: owned(validate::appeal_reason(input)),
        decision_note: owned(validate::decision_note(input, true)),
        note_body: owned(validate::note_body(input)),
        comment_envelope: validate::comment_envelope(input).is_ok(),
        envelope_id: validate::envelope_id(input).is_ok(),
    }
}

pub fn e2e_object_size(data: &[u8]) -> Option<usize> {
    let value: serde_json::Value = serde_json::from_slice(data).ok()?;
    let object = value.as_object()?;
    validate::e2e_object(object).ok()?;
    serde_json::to_vec(object).ok().map(|bytes| bytes.len())
}
