use vodozemac::olm::OlmMessage;

use crate::bytes::{ID_LEN, Id, KEY_LEN, Reader, is_zero};
use crate::error::{Error, Result};

pub const ENVELOPE_MAGIC: [u8; 4] = *b"DXDM";
pub const ENVELOPE_VERSION: u8 = 0x01;
pub const ENVELOPE_HEADER_LEN: usize = 4 + 1 + 1 + ID_LEN + 4;
pub const OLM_MAX: usize = 22_016;
pub const ENVELOPE_MAX: usize = ENVELOPE_HEADER_LEN + OLM_MAX;
pub const CHAIN_INDEX_MAX: u64 = i32::MAX as u64;
const OLM_MAC_TRUNCATED_VERSION: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OlmType {
    PreKey,
    Normal,
}

impl OlmType {
    pub const fn byte(self) -> u8 {
        match self {
            OlmType::PreKey => 0x00,
            OlmType::Normal => 0x01,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<OlmType> {
        match byte {
            0x00 => Some(OlmType::PreKey),
            0x01 => Some(OlmType::Normal),
            _ => None,
        }
    }

    const fn parts(self) -> usize {
        match self {
            OlmType::PreKey => 0,
            OlmType::Normal => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope<'a> {
    pub olm_type: OlmType,
    pub sender_device: Id,
    pub olm: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OlmHeader {
    pub olm_type: OlmType,
    pub ratchet_key: [u8; KEY_LEN],
    pub chain_index: u64,
    pub sender_identity: Option<[u8; KEY_LEN]>,
}

pub fn build_envelope(olm_type: OlmType, sender_device: &Id, olm: &[u8]) -> Result<Vec<u8>> {
    if olm.is_empty() || olm.len() > OLM_MAX || is_zero(sender_device) {
        return Err(Error::Header);
    }
    let len = u32::try_from(olm.len()).map_err(|_| Error::Header)?;
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + olm.len());
    out.extend_from_slice(&ENVELOPE_MAGIC);
    out.push(ENVELOPE_VERSION);
    out.push(olm_type.byte());
    out.extend_from_slice(sender_device);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(olm);
    Ok(out)
}

pub fn parse_envelope(bytes: &[u8]) -> Result<Envelope<'_>> {
    if bytes.len() <= ENVELOPE_HEADER_LEN || bytes.len() > ENVELOPE_MAX {
        return Err(Error::Header);
    }
    let mut reader = Reader::new(bytes, Error::Header);
    reader.magic(ENVELOPE_MAGIC, ENVELOPE_VERSION)?;
    let olm_type = OlmType::from_byte(reader.u8()?).ok_or(Error::Header)?;
    let sender_device: Id = reader.array()?;
    let len = usize::try_from(reader.u32()?).map_err(|_| Error::Header)?;
    if len == 0 || len > OLM_MAX || is_zero(&sender_device) {
        return Err(Error::Header);
    }
    let olm = reader.take(len)?;
    reader.finish()?;
    Ok(Envelope {
        olm_type,
        sender_device,
        olm,
    })
}

pub fn parse_olm(olm_type: OlmType, olm: &[u8]) -> Result<OlmMessage> {
    parse_olm_within(olm_type, olm, OLM_MAX)
}

pub fn parse_olm_within(olm_type: OlmType, olm: &[u8], max: usize) -> Result<OlmMessage> {
    if olm.is_empty() || olm.len() > max.min(OLM_MAX) {
        return Err(Error::Header);
    }
    let message = OlmMessage::from_parts(olm_type.parts(), olm).map_err(|_| Error::Header)?;
    let (_, canonical) = message.to_parts();
    if canonical.as_slice() == olm {
        Ok(message)
    } else {
        Err(Error::Header)
    }
}

pub fn olm_message(envelope: &Envelope<'_>) -> Result<OlmMessage> {
    parse_olm(envelope.olm_type, envelope.olm)
}

pub fn olm_header(envelope: &Envelope<'_>) -> Result<OlmHeader> {
    checked_header(envelope.olm_type, &olm_message(envelope)?)
}

pub fn checked_header(olm_type: OlmType, message: &OlmMessage) -> Result<OlmHeader> {
    let (inner, sender_identity) = match message {
        OlmMessage::Normal(inner) => (inner, None),
        OlmMessage::PreKey(pre_key) => (pre_key.message(), Some(pre_key.identity_key().to_bytes())),
    };
    let header = OlmHeader {
        olm_type,
        ratchet_key: inner.ratchet_key().to_bytes(),
        chain_index: inner.chain_index(),
        sender_identity,
    };
    if inner.version() != OLM_MAC_TRUNCATED_VERSION
        || header.chain_index > CHAIN_INDEX_MAX
        || is_zero(&header.ratchet_key)
        || header.sender_identity.is_some_and(|key| is_zero(&key))
    {
        return Err(Error::Header);
    }
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_round_trips_and_bounds_the_length() {
        let olm = vec![9u8; 40];
        let built = build_envelope(OlmType::Normal, &[5; 16], &olm).unwrap_or_default();
        assert_eq!(built.len(), ENVELOPE_HEADER_LEN + 40);
        let parsed = parse_envelope(&built).unwrap_or_else(|_| unreachable!());
        assert_eq!(parsed.olm_type, OlmType::Normal);
        assert_eq!(parsed.sender_device, [5; 16]);
        assert_eq!(parsed.olm, olm.as_slice());
        assert_eq!(
            build_envelope(OlmType::Normal, &[0; 16], &olm),
            Err(Error::Header)
        );
        assert_eq!(
            build_envelope(OlmType::Normal, &[5; 16], &[]),
            Err(Error::Header)
        );
        assert_eq!(
            build_envelope(OlmType::Normal, &[5; 16], &vec![1; OLM_MAX + 1]),
            Err(Error::Header)
        );
        assert!(build_envelope(OlmType::PreKey, &[5; 16], &vec![1; OLM_MAX]).is_ok());
        assert_eq!(
            parse_envelope(&built[..built.len() - 1]),
            Err(Error::Header)
        );
        let mut longer = built.clone();
        longer.push(0);
        assert_eq!(parse_envelope(&longer), Err(Error::Header));
        for (index, value) in [(0, b'X'), (4, 2), (5, 2)] {
            let mut bad = built.clone();
            bad[index] = value;
            assert_eq!(parse_envelope(&bad), Err(Error::Header), "{index}");
        }
        assert_eq!(olm_header(&parsed), Err(Error::Header));
    }
}
