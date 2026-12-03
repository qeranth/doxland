pub const MAGIC: &[u8; 4] = b"DXIM";
pub const VERSION: u16 = 1;
pub const KIND_LANG: u8 = 1;
pub const KIND_CODE: u8 = 2;
pub const HEADER_LEN: usize = 16;

pub fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn unwrap(bytes: &[u8], kind: u8) -> Option<&[u8]> {
    let header = bytes.get(..HEADER_LEN)?;
    if &header[..4] != MAGIC
        || u16::from_le_bytes([header[4], header[5]]) != VERSION
        || header[6] != kind
        || header[7] != 0
    {
        return None;
    }
    let length = usize::try_from(u32::from_le_bytes([
        header[8], header[9], header[10], header[11],
    ]))
    .ok()?;
    let checksum = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let body = bytes.get(HEADER_LEN..)?;
    (body.len() == length && fnv1a(body) == checksum).then_some(body)
}

#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}
