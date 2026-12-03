use crate::dxw1::{WRAPPED_LEN, Wrapped};
use crate::error::SealError;
use crate::keys::KEY_LEN;
use crate::reference::{REF_MAX, Ref};
use crate::registry::Domain;

pub const MAGIC: &[u8; 4] = b"DXK1";
pub const FRAME_MAX: usize = 32_768;
pub const LENGTH_LEN: usize = 4;
pub const HEADER_LEN: usize = 4 + 1 + 4;
pub const BATCH_MAX: usize = 256;
pub const PASSPHRASE_MAX: usize = 1_024;
pub const SHARE_MAX: usize = 128;
pub const ITEM_MAX: usize = 1 + 1 + REF_MAX + WRAPPED_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Hello,
    NewDek,
    Unwrap,
    Rewrap,
    PurposeKey,
    GenUsage,
    Status,
    UnsealPassphrase,
    UnsealShare,
    Seal,
    KekRotate,
    KekRetire,
    KekDestroy,
    PurposeRotate,
    RekeyRoot,
    PurposeRetire,
}

impl Op {
    pub const fn byte(self) -> u8 {
        match self {
            Op::Hello => 0x01,
            Op::NewDek => 0x02,
            Op::Unwrap => 0x03,
            Op::Rewrap => 0x04,
            Op::PurposeKey => 0x05,
            Op::GenUsage => 0x06,
            Op::Status => 0x81,
            Op::UnsealPassphrase => 0x82,
            Op::UnsealShare => 0x83,
            Op::Seal => 0x84,
            Op::KekRotate => 0x85,
            Op::KekRetire => 0x86,
            Op::KekDestroy => 0x87,
            Op::PurposeRotate => 0x88,
            Op::RekeyRoot => 0x89,
            Op::PurposeRetire => 0x8A,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Op> {
        Some(match byte {
            0x01 => Op::Hello,
            0x02 => Op::NewDek,
            0x03 => Op::Unwrap,
            0x04 => Op::Rewrap,
            0x05 => Op::PurposeKey,
            0x06 => Op::GenUsage,
            0x81 => Op::Status,
            0x82 => Op::UnsealPassphrase,
            0x83 => Op::UnsealShare,
            0x84 => Op::Seal,
            0x85 => Op::KekRotate,
            0x86 => Op::KekRetire,
            0x87 => Op::KekDestroy,
            0x88 => Op::PurposeRotate,
            0x89 => Op::RekeyRoot,
            0x8A => Op::PurposeRetire,
            _ => return None,
        })
    }

    pub const fn is_admin(self) -> bool {
        self.byte() & 0x80 != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Ok,
    Sealed,
    Denied,
    Malformed,
    UnknownGeneration,
    RetiredGeneration,
    AuthFailed,
    Limit,
    Busy,
}

impl Status {
    pub const fn byte(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Sealed => 1,
            Status::Denied => 2,
            Status::Malformed => 3,
            Status::UnknownGeneration => 4,
            Status::RetiredGeneration => 5,
            Status::AuthFailed => 6,
            Status::Limit => 7,
            Status::Busy => 8,
        }
    }

    pub const fn from_byte(byte: u8) -> Option<Status> {
        Some(match byte {
            0 => Status::Ok,
            1 => Status::Sealed,
            2 => Status::Denied,
            3 => Status::Malformed,
            4 => Status::UnknownGeneration,
            5 => Status::RetiredGeneration,
            6 => Status::AuthFailed,
            7 => Status::Limit,
            8 => Status::Busy,
            _ => return None,
        })
    }

    pub const fn code(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Sealed => "sealed",
            Status::Denied => "denied",
            Status::Malformed => "malformed",
            Status::UnknownGeneration => "unknown_generation",
            Status::RetiredGeneration => "retired_generation",
            Status::AuthFailed => "auth_failed",
            Status::Limit => "limit",
            Status::Busy => "busy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

impl From<SealError> for Malformed {
    fn from(_: SealError) -> Self {
        Malformed
    }
}

#[derive(Debug)]
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8], Malformed> {
        let end = self.pos.checked_add(len).ok_or(Malformed)?;
        let slice = self.data.get(self.pos..end).ok_or(Malformed)?;
        self.pos = end;
        Ok(slice)
    }

    pub fn array<const N: usize>(&mut self) -> Result<&'a [u8; N], Malformed> {
        self.take(N)?.try_into().map_err(|_| Malformed)
    }

    pub fn u8(&mut self) -> Result<u8, Malformed> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16, Malformed> {
        Ok(u16::from_be_bytes(*self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, Malformed> {
        Ok(u32::from_be_bytes(*self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, Malformed> {
        Ok(u64::from_be_bytes(*self.array()?))
    }

    pub fn domain(&mut self) -> Result<Domain, Malformed> {
        Ok(Domain::new(self.u8()?))
    }

    pub fn reference(&mut self) -> Result<Ref<'a>, Malformed> {
        let len = usize::from(self.u8()?);
        Ok(Ref::from_bytes(self.take(len)?)?)
    }

    pub fn wrapped(&mut self) -> Result<Wrapped, Malformed> {
        Ok(Wrapped::parse(self.take(WRAPPED_LEN)?)?)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let rest = &self.data[self.pos..];
        self.pos = self.data.len();
        rest
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn finish(&self) -> Result<(), Malformed> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(Malformed)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Batch<'a> {
    count: usize,
    items: &'a [u8],
}

impl<'a> Batch<'a> {
    fn parse(cursor: &mut Cursor<'a>) -> Result<Batch<'a>, Malformed> {
        let count = usize::from(cursor.u16()?);
        if !(1..=BATCH_MAX).contains(&count) {
            return Err(Malformed);
        }
        let start = cursor.pos;
        for _ in 0..count {
            cursor.domain()?;
            cursor.reference()?;
            cursor.wrapped()?;
        }
        Ok(Batch {
            count,
            items: &cursor.data[start..cursor.pos],
        })
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = (Domain, Ref<'a>, Wrapped)> + 'a {
        let mut cursor = Cursor::new(self.items);
        (0..self.count).map_while(move |_| {
            let domain = cursor.domain().ok()?;
            let reference = cursor.reference().ok()?;
            let wrapped = cursor.wrapped().ok()?;
            Some((domain, reference, wrapped))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RekeyMethods {
    pub passphrase: bool,
    pub shares: Option<(u8, u8)>,
}

impl RekeyMethods {
    pub fn valid(&self) -> bool {
        let shares_ok = match self.shares {
            None => true,
            Some((k, n)) => k >= 1 && k <= n && n <= 7,
        };
        shares_ok && (self.passphrase || self.shares.is_some())
    }

    pub fn byte(&self) -> u8 {
        u8::from(self.passphrase) | (u8::from(self.shares.is_some()) << 1)
    }
}

#[derive(Debug)]
pub enum Request<'a> {
    Hello,
    NewDek {
        domain: Domain,
        reference: Ref<'a>,
    },
    Unwrap(Batch<'a>),
    Rewrap(Batch<'a>),
    PurposeKey {
        key: u8,
        version: u32,
    },
    GenUsage {
        generation: u32,
        domain: Domain,
        rows: u64,
    },
    Status,
    UnsealPassphrase(&'a [u8]),
    UnsealShare(&'a [u8]),
    Seal,
    KekRotate,
    KekRetire(u32),
    KekDestroy(u32),
    PurposeRotate(u8),
    RekeyRoot(RekeyMethods),
    PurposeRetire {
        key: u8,
        version: u32,
    },
}

impl Request<'_> {
    pub fn op(&self) -> Op {
        match self {
            Request::Hello => Op::Hello,
            Request::NewDek { .. } => Op::NewDek,
            Request::Unwrap(_) => Op::Unwrap,
            Request::Rewrap(_) => Op::Rewrap,
            Request::PurposeKey { .. } => Op::PurposeKey,
            Request::GenUsage { .. } => Op::GenUsage,
            Request::Status => Op::Status,
            Request::UnsealPassphrase(_) => Op::UnsealPassphrase,
            Request::UnsealShare(_) => Op::UnsealShare,
            Request::Seal => Op::Seal,
            Request::KekRotate => Op::KekRotate,
            Request::KekRetire(_) => Op::KekRetire,
            Request::KekDestroy(_) => Op::KekDestroy,
            Request::PurposeRotate(_) => Op::PurposeRotate,
            Request::RekeyRoot(_) => Op::RekeyRoot,
            Request::PurposeRetire { .. } => Op::PurposeRetire,
        }
    }
}

pub fn request_id(body: &[u8]) -> u32 {
    match body.get(5..9) {
        Some(bytes) => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => 0,
    }
}

pub fn parse_request(body: &[u8]) -> Result<(u32, Request<'_>), Malformed> {
    if body.is_empty() || body.len() > FRAME_MAX {
        return Err(Malformed);
    }
    let mut cursor = Cursor::new(body);
    if cursor.array::<4>()? != MAGIC {
        return Err(Malformed);
    }
    let op = Op::from_byte(cursor.u8()?).ok_or(Malformed)?;
    let id = cursor.u32()?;
    let request = match op {
        Op::Hello => Request::Hello,
        Op::NewDek => Request::NewDek {
            domain: cursor.domain()?,
            reference: cursor.reference()?,
        },
        Op::Unwrap => Request::Unwrap(Batch::parse(&mut cursor)?),
        Op::Rewrap => Request::Rewrap(Batch::parse(&mut cursor)?),
        Op::PurposeKey => Request::PurposeKey {
            key: cursor.u8()?,
            version: cursor.u32()?,
        },
        Op::GenUsage => Request::GenUsage {
            generation: cursor.u32()?,
            domain: cursor.domain()?,
            rows: cursor.u64()?,
        },
        Op::Status => Request::Status,
        Op::UnsealPassphrase => {
            let len = usize::from(cursor.u16()?);
            if !(1..=PASSPHRASE_MAX).contains(&len) {
                return Err(Malformed);
            }
            Request::UnsealPassphrase(cursor.take(len)?)
        }
        Op::UnsealShare => {
            let len = usize::from(cursor.u8()?);
            if !(1..=SHARE_MAX).contains(&len) {
                return Err(Malformed);
            }
            Request::UnsealShare(cursor.take(len)?)
        }
        Op::Seal => Request::Seal,
        Op::KekRotate => Request::KekRotate,
        Op::KekRetire => Request::KekRetire(cursor.u32()?),
        Op::KekDestroy => Request::KekDestroy(cursor.u32()?),
        Op::PurposeRotate => Request::PurposeRotate(cursor.u8()?),
        Op::RekeyRoot => {
            let flags = cursor.u8()?;
            if flags & !0b11 != 0 {
                return Err(Malformed);
            }
            let shares = if flags & 0b10 != 0 {
                Some((cursor.u8()?, cursor.u8()?))
            } else {
                None
            };
            let methods = RekeyMethods {
                passphrase: flags & 1 != 0,
                shares,
            };
            if !methods.valid() {
                return Err(Malformed);
            }
            Request::RekeyRoot(methods)
        }
        Op::PurposeRetire => Request::PurposeRetire {
            key: cursor.u8()?,
            version: cursor.u32()?,
        },
    };
    cursor.finish()?;
    Ok((id, request))
}

#[derive(Debug)]
pub struct Writer<'a> {
    buf: &'a mut [u8],
    len: usize,
    overflow: bool,
}

impl<'a> Writer<'a> {
    pub fn response(buf: &'a mut [u8], status: Status, id: u32) -> Writer<'a> {
        let mut writer = Writer {
            buf,
            len: LENGTH_LEN,
            overflow: false,
        };
        writer.bytes(MAGIC);
        writer.u8(status.byte());
        writer.u32(id);
        writer
    }

    pub fn request(buf: &'a mut [u8], op: Op, id: u32) -> Writer<'a> {
        let mut writer = Writer {
            buf,
            len: LENGTH_LEN,
            overflow: false,
        };
        writer.bytes(MAGIC);
        writer.u8(op.byte());
        writer.u32(id);
        writer
    }

    pub fn bytes(&mut self, data: &[u8]) {
        let end = self.len + data.len();
        if end > self.buf.len() || end > LENGTH_LEN + FRAME_MAX {
            self.overflow = true;
            return;
        }
        self.buf[self.len..end].copy_from_slice(data);
        self.len = end;
    }

    pub fn slot(&mut self, len: usize) -> Option<&mut [u8]> {
        let end = self.len + len;
        if end > self.buf.len() || end > LENGTH_LEN + FRAME_MAX {
            self.overflow = true;
            return None;
        }
        let start = self.len;
        self.len = end;
        Some(&mut self.buf[start..end])
    }

    pub fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    pub fn u16(&mut self, value: u16) {
        self.bytes(&value.to_be_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes(&value.to_be_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes(&value.to_be_bytes());
    }

    pub fn reference(&mut self, reference: Ref<'_>) {
        self.u8(reference.len_byte());
        self.bytes(reference.as_bytes());
    }

    pub fn finish(self) -> Result<usize, Malformed> {
        if self.overflow {
            return Err(Malformed);
        }
        let body = u32::try_from(self.len - LENGTH_LEN).map_err(|_| Malformed)?;
        self.buf[..LENGTH_LEN].copy_from_slice(&body.to_be_bytes());
        Ok(self.len)
    }
}

pub fn frame_len(prefix: [u8; LENGTH_LEN]) -> Result<usize, Malformed> {
    let len = usize::try_from(u32::from_be_bytes(prefix)).map_err(|_| Malformed)?;
    if (1..=FRAME_MAX).contains(&len) {
        Ok(len)
    } else {
        Err(Malformed)
    }
}

pub fn parse_response(body: &[u8]) -> Result<(Status, u32, &[u8]), Malformed> {
    let mut cursor = Cursor::new(body);
    if cursor.array::<4>()? != MAGIC {
        return Err(Malformed);
    }
    let status = Status::from_byte(cursor.u8()?).ok_or(Malformed)?;
    let id = cursor.u32()?;
    Ok((status, id, cursor.rest()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub unsealed: bool,
    pub principal: u8,
    pub current_gen: u32,
    pub keyring_revision: u64,
    pub ip_epoch: u32,
    pub cache_epoch: u32,
}

impl Hello {
    pub const LEN: usize = 1 + 1 + 4 + 8 + 4 + 4;

    pub fn write(&self, writer: &mut Writer<'_>) {
        writer.u8(u8::from(self.unsealed));
        writer.u8(self.principal);
        writer.u32(self.current_gen);
        writer.u64(self.keyring_revision);
        writer.u32(self.ip_epoch);
        writer.u32(self.cache_epoch);
    }

    pub fn parse(fields: &[u8]) -> Result<Hello, Malformed> {
        let mut cursor = Cursor::new(fields);
        let state = cursor.u8()?;
        if state > 1 {
            return Err(Malformed);
        }
        let hello = Hello {
            unsealed: state == 1,
            principal: cursor.u8()?,
            current_gen: cursor.u32()?,
            keyring_revision: cursor.u64()?,
            ip_epoch: cursor.u32()?,
            cache_epoch: cursor.u32()?,
        };
        cursor.finish()?;
        Ok(hello)
    }
}

pub const NEW_DEK_LEN: usize = KEY_LEN + WRAPPED_LEN;
pub const UNWRAP_ITEM_LEN: usize = 1 + KEY_LEN;
pub const REWRAP_ITEM_LEN: usize = 1 + WRAPPED_LEN;
pub const PURPOSE_KEY_LEN: usize = 4 + KEY_LEN + 8;

pub fn item_len(reference: Ref<'_>) -> usize {
    1 + 1 + reference.as_bytes().len() + WRAPPED_LEN
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxw1::{WrapKey, wrap};
    use crate::keys::{DataKey, Kek};

    fn frame_of(op: Op, id: u32, fill: impl FnOnce(&mut Writer<'_>)) -> Vec<u8> {
        let mut buf = vec![0u8; LENGTH_LEN + FRAME_MAX];
        let mut writer = Writer::request(&mut buf, op, id);
        fill(&mut writer);
        let len = writer.finish().unwrap();
        buf.truncate(len);
        buf
    }

    fn sample_wrapped(reference: &str) -> Wrapped {
        let key = WrapKey::derive(&Kek::from_bytes([1; 32]).unwrap()).unwrap();
        let dek = DataKey::from_bytes([2; 32]).unwrap();
        wrap(
            &key,
            1,
            Domain::PASTE,
            Ref::new(reference).unwrap(),
            &dek,
            [3; 24],
        )
        .unwrap()
    }

    #[test]
    fn requests_round_trip() {
        let frame = frame_of(Op::NewDek, 77, |w| {
            w.u8(Domain::PASTE.id());
            w.reference(Ref::new("AbCdEfGh1234").unwrap());
        });
        assert_eq!(
            frame_len(frame[..4].try_into().unwrap()).unwrap(),
            frame.len() - 4
        );
        let (id, request) = parse_request(&frame[4..]).unwrap();
        assert_eq!(id, 77);
        match request {
            Request::NewDek { domain, reference } => {
                assert_eq!(domain, Domain::PASTE);
                assert_eq!(reference.as_str(), "AbCdEfGh1234");
            }
            other => panic!("{other:?}"),
        }
        let wrapped = sample_wrapped("x");
        let frame = frame_of(Op::Unwrap, 1, |w| {
            w.u16(2);
            for _ in 0..2 {
                w.u8(1);
                w.reference(Ref::new("x").unwrap());
                w.bytes(wrapped.as_bytes());
            }
        });
        let (_, request) = parse_request(&frame[4..]).unwrap();
        let Request::Unwrap(batch) = request else {
            panic!("not unwrap")
        };
        assert_eq!(batch.len(), 2);
        assert_eq!(batch.iter().count(), 2);
        assert!(
            batch
                .iter()
                .all(|(_, r, w)| r.as_str() == "x" && w == wrapped)
        );
    }

    #[test]
    fn malformed_requests_are_refused() {
        let ok = frame_of(Op::Hello, 1, |_| {});
        assert!(parse_request(&ok[4..]).is_ok());
        let mut trailing = ok.clone();
        trailing.push(0);
        assert!(parse_request(&trailing[4..]).is_err());
        let mut bad_magic = ok.clone();
        bad_magic[4] = b'X';
        assert!(parse_request(&bad_magic[4..]).is_err());
        let mut bad_op = ok.clone();
        bad_op[8] = 0x7f;
        assert!(parse_request(&bad_op[4..]).is_err());
        assert!(parse_request(&[]).is_err());
        let zero = frame_of(Op::Unwrap, 1, |w| w.u16(0));
        assert!(parse_request(&zero[4..]).is_err());
        let too_many = frame_of(Op::Unwrap, 1, |w| w.u16(257));
        assert!(parse_request(&too_many[4..]).is_err());
        let short = frame_of(Op::Unwrap, 1, |w| {
            w.u16(2);
            w.u8(1);
            w.reference(Ref::new("x").unwrap());
            w.bytes(sample_wrapped("x").as_bytes());
        });
        assert!(parse_request(&short[4..]).is_err());
        let bad_ref = frame_of(Op::NewDek, 1, |w| {
            w.u8(1);
            w.u8(3);
            w.bytes(b"a b");
        });
        assert!(parse_request(&bad_ref[4..]).is_err());
        let empty_pass = frame_of(Op::UnsealPassphrase, 1, |w| w.u16(0));
        assert!(parse_request(&empty_pass[4..]).is_err());
        let rekey = frame_of(Op::RekeyRoot, 1, |w| {
            w.u8(0b10);
            w.u8(3);
            w.u8(2);
        });
        assert!(parse_request(&rekey[4..]).is_err());
        let rekey_none = frame_of(Op::RekeyRoot, 1, |w| w.u8(0));
        assert!(parse_request(&rekey_none[4..]).is_err());
        let rekey_ok = frame_of(Op::RekeyRoot, 1, |w| {
            w.u8(0b11);
            w.u8(2);
            w.u8(3);
        });
        assert!(parse_request(&rekey_ok[4..]).is_ok());
        assert!(frame_len([0, 0, 0, 0]).is_err());
        assert!(frame_len([0, 0, 0x80, 1]).is_err());
        assert_eq!(request_id(&ok[4..]), 1);
        assert_eq!(request_id(&[1, 2]), 0);
    }

    #[test]
    fn writer_refuses_overflow() {
        let mut buf = vec![0u8; 16];
        let mut writer = Writer::response(&mut buf, Status::Ok, 1);
        writer.bytes(&[0; 8]);
        assert!(writer.finish().is_err());
    }

    #[test]
    fn hello_round_trip() {
        let hello = Hello {
            unsealed: true,
            principal: 1,
            current_gen: 3,
            keyring_revision: 9,
            ip_epoch: 20_000,
            cache_epoch: 480_000,
        };
        let mut buf = vec![0u8; 64];
        let mut writer = Writer::response(&mut buf, Status::Ok, 5);
        hello.write(&mut writer);
        let len = writer.finish().unwrap();
        let (status, id, fields) = parse_response(&buf[4..len]).unwrap();
        assert_eq!((status, id), (Status::Ok, 5));
        assert_eq!(Hello::parse(fields).unwrap(), hello);
        assert!(Hello::parse(&fields[..fields.len() - 1]).is_err());
    }

    #[test]
    fn ops_and_statuses_round_trip() {
        for byte in 0..=255u8 {
            if let Some(op) = Op::from_byte(byte) {
                assert_eq!(op.byte(), byte);
                assert_eq!(op.is_admin(), byte >= 0x80);
            }
            if let Some(status) = Status::from_byte(byte) {
                assert_eq!(status.byte(), byte);
                assert!(!status.code().is_empty());
            }
        }
    }
}
