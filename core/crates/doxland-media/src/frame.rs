use core::fmt;

use crate::limits::{ASCII_MAX_COLS, ASCII_MIN_COLS, MEDIA_MAX_INPUT, MEDIA_MAX_PIXELS};

pub const REQUEST_MAGIC: [u8; 4] = *b"DXMJ";
pub const RESPONSE_MAGIC: [u8; 4] = *b"DXMR";
pub const VERSION: u8 = 0x01;
pub const REQUEST_HEAD_LEN: usize = 22;
pub const RESPONSE_HEAD_LEN: usize = 6;
pub const REQUEST_MAX_LEN: usize = REQUEST_HEAD_LEN + MEDIA_MAX_INPUT as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Ok,
    Format,
    TooLarge,
    Pixels,
    Decode,
    Trailing,
    Output,
    Memory,
    Options,
}

impl Status {
    pub const ALL: [Status; 9] = [
        Status::Ok,
        Status::Format,
        Status::TooLarge,
        Status::Pixels,
        Status::Decode,
        Status::Trailing,
        Status::Output,
        Status::Memory,
        Status::Options,
    ];

    pub const fn code(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Format => 1,
            Status::TooLarge => 2,
            Status::Pixels => 3,
            Status::Decode => 4,
            Status::Trailing => 5,
            Status::Output => 6,
            Status::Memory => 7,
            Status::Options => 8,
        }
    }

    pub const fn from_code(code: u8) -> Option<Status> {
        Some(match code {
            0 => Status::Ok,
            1 => Status::Format,
            2 => Status::TooLarge,
            3 => Status::Pixels,
            4 => Status::Decode,
            5 => Status::Trailing,
            6 => Status::Output,
            7 => Status::Memory,
            8 => Status::Options,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Format => "format",
            Status::TooLarge => "too_large",
            Status::Pixels => "pixels",
            Status::Decode => "decode",
            Status::Trailing => "trailing",
            Status::Output => "output",
            Status::Memory => "memory",
            Status::Options => "options",
        }
    }

    pub const fn failure(self) -> Option<&'static str> {
        match self {
            Status::Ok => None,
            Status::Format => Some("format"),
            Status::TooLarge | Status::Output => Some("too_large"),
            Status::Pixels | Status::Memory => Some("pixels"),
            Status::Decode | Status::Trailing => Some("decode"),
            Status::Options => Some("worker"),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl std::error::Error for Status {}

pub type MediaResult<T> = Result<T, Status>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Probe,
    Strip,
    Transcode,
    Ascii,
}

impl Op {
    pub const fn code(self) -> u8 {
        match self {
            Op::Probe => 0x01,
            Op::Strip => 0x02,
            Op::Transcode => 0x03,
            Op::Ascii => 0x04,
        }
    }

    pub const fn from_code(code: u8) -> Option<Op> {
        Some(match code {
            0x01 => Op::Probe,
            0x02 => Op::Strip,
            0x03 => Op::Transcode,
            0x04 => Op::Ascii,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    ProtectedPhoto,
    PublicPhoto,
    MessagePhoto,
}

impl Role {
    pub const fn code(self) -> u8 {
        match self {
            Role::ProtectedPhoto => 0x01,
            Role::PublicPhoto => 0x02,
            Role::MessagePhoto => 0x03,
        }
    }

    pub const fn from_code(code: u8) -> Option<Role> {
        Some(match code {
            0x01 => Role::ProtectedPhoto,
            0x02 => Role::PublicPhoto,
            0x03 => Role::MessagePhoto,
            _ => return None,
        })
    }

    pub const fn is_public(self) -> bool {
        matches!(self, Role::PublicPhoto)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    pub op: Op,
    pub role: Option<Role>,
    pub orientation: u8,
    pub max_input: u32,
    pub max_pixels: u32,
    pub cols: u16,
    pub input: &'a [u8],
}

fn field<const N: usize>(frame: &[u8], at: usize) -> MediaResult<[u8; N]> {
    let end = at.checked_add(N).ok_or(Status::Options)?;
    frame
        .get(at..end)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(Status::Options)
}

impl<'a> Request<'a> {
    pub fn new(op: Op, role: Option<Role>, input: &'a [u8]) -> Request<'a> {
        Request {
            op,
            role,
            orientation: 0,
            max_input: MEDIA_MAX_INPUT,
            max_pixels: MEDIA_MAX_PIXELS,
            cols: 0,
            input,
        }
    }

    fn check(&self) -> MediaResult<()> {
        let role_ok = match self.op {
            Op::Transcode => self.role.is_some(),
            Op::Probe | Op::Strip | Op::Ascii => self.role.is_none(),
        };
        let orientation_ok = match self.orientation {
            0 => true,
            1..=8 => self.op == Op::Transcode && self.role == Some(Role::PublicPhoto),
            _ => false,
        };
        let cols_ok = match self.op {
            Op::Ascii => (ASCII_MIN_COLS..=ASCII_MAX_COLS).contains(&self.cols),
            Op::Probe | Op::Strip | Op::Transcode => self.cols == 0,
        };
        let caps_ok = (1..=MEDIA_MAX_INPUT).contains(&self.max_input)
            && (1..=MEDIA_MAX_PIXELS).contains(&self.max_pixels);
        if role_ok && orientation_ok && cols_ok && caps_ok {
            Ok(())
        } else {
            Err(Status::Options)
        }
    }

    pub fn parse(frame: &'a [u8]) -> MediaResult<Request<'a>> {
        if frame.len() < REQUEST_HEAD_LEN || frame[..4] != REQUEST_MAGIC || frame[4] != VERSION {
            return Err(Status::Options);
        }
        let op = Op::from_code(frame[5]).ok_or(Status::Options)?;
        let role = match frame[6] {
            0 => None,
            code => Some(Role::from_code(code).ok_or(Status::Options)?),
        };
        let request = Request {
            op,
            role,
            orientation: frame[7],
            max_input: u32::from_be_bytes(field(frame, 8)?),
            max_pixels: u32::from_be_bytes(field(frame, 12)?),
            cols: u16::from_be_bytes(field(frame, 16)?),
            input: &frame[REQUEST_HEAD_LEN..],
        };
        request.check()?;
        let declared = u32::from_be_bytes(field(frame, 18)?);
        if u32::try_from(request.input.len()).ok() != Some(declared) {
            return Err(Status::Options);
        }
        if declared > request.max_input {
            return Err(Status::TooLarge);
        }
        Ok(request)
    }

    pub fn encode(&self) -> MediaResult<Vec<u8>> {
        self.check()?;
        let input_len = u32::try_from(self.input.len()).map_err(|_| Status::TooLarge)?;
        if input_len > self.max_input {
            return Err(Status::TooLarge);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(REQUEST_HEAD_LEN + self.input.len())
            .map_err(|_| Status::Memory)?;
        out.extend_from_slice(&REQUEST_MAGIC);
        out.push(VERSION);
        out.push(self.op.code());
        out.push(self.role.map_or(0, Role::code));
        out.push(self.orientation);
        out.extend_from_slice(&self.max_input.to_be_bytes());
        out.extend_from_slice(&self.max_pixels.to_be_bytes());
        out.extend_from_slice(&self.cols.to_be_bytes());
        out.extend_from_slice(&input_len.to_be_bytes());
        out.extend_from_slice(self.input);
        Ok(out)
    }
}

pub fn response_head(status: Status) -> [u8; RESPONSE_HEAD_LEN] {
    let mut out = [0u8; RESPONSE_HEAD_LEN];
    out[..4].copy_from_slice(&RESPONSE_MAGIC);
    out[4] = VERSION;
    out[5] = status.code();
    out
}

pub fn refusal(status: Status) -> Vec<u8> {
    response_head(status).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_truncated_head_is_refused_with_options() {
        let frame = request(Op::Probe, None).encode().unwrap();
        for len in 0..REQUEST_HEAD_LEN {
            assert_eq!(
                Request::parse(&frame[..len]).err(),
                Some(Status::Options),
                "{len}"
            );
        }
        assert!(Request::parse(&frame).is_ok());
        assert_eq!(
            field::<4>(&frame, REQUEST_HEAD_LEN + 2),
            Err(Status::Options)
        );
        assert_eq!(field::<4>(&frame, usize::MAX - 1), Err(Status::Options));
        assert_eq!(field::<2>(&frame, 16), Ok([0, 0]));
    }

    fn request(op: Op, role: Option<Role>) -> Request<'static> {
        let mut request = Request::new(op, role, b"abc");
        if op == Op::Ascii {
            request.cols = 80;
        }
        request
    }

    #[test]
    fn requests_round_trip_with_a_22_byte_head() {
        let mut public = request(Op::Transcode, Some(Role::PublicPhoto));
        public.orientation = 6;
        for original in [
            request(Op::Probe, None),
            request(Op::Strip, None),
            request(Op::Transcode, Some(Role::ProtectedPhoto)),
            request(Op::Transcode, Some(Role::MessagePhoto)),
            public,
            request(Op::Ascii, None),
        ] {
            let bytes = original.encode().unwrap();
            assert_eq!(bytes.len(), REQUEST_HEAD_LEN + 3);
            assert_eq!(&bytes[..5], b"DXMJ\x01");
            assert_eq!(Request::parse(&bytes).unwrap(), original);
        }
    }

    #[test]
    fn every_field_rule_is_enforced() {
        let good = request(Op::Transcode, Some(Role::PublicPhoto))
            .encode()
            .unwrap();
        let broken = |at: usize, value: u8| {
            let mut bytes = good.clone();
            bytes[at] = value;
            Request::parse(&bytes).err()
        };
        assert_eq!(broken(0, b'X'), Some(Status::Options));
        assert_eq!(broken(4, 2), Some(Status::Options));
        assert_eq!(broken(5, 0), Some(Status::Options));
        assert_eq!(broken(5, 5), Some(Status::Options));
        assert_eq!(broken(6, 0), Some(Status::Options));
        assert_eq!(broken(6, 4), Some(Status::Options));
        assert_eq!(broken(7, 9), Some(Status::Options));
        assert_eq!(broken(8, 0x80), Some(Status::Options));
        assert_eq!(broken(12, 0x80), Some(Status::Options));
        assert_eq!(broken(17, 40), Some(Status::Options));
        assert_eq!(broken(21, 4), Some(Status::Options));
        assert_eq!(broken(21, 2), Some(Status::Options));
        assert_eq!(Request::parse(&good[..21]).err(), Some(Status::Options));
        let mut bytes = good.clone();
        bytes.push(0);
        assert_eq!(Request::parse(&bytes).err(), Some(Status::Options));
    }

    #[test]
    fn roles_ops_orientation_and_columns_must_agree() {
        let refuse = |request: Request<'_>| {
            assert_eq!(request.encode().err(), Some(Status::Options));
        };
        refuse(request(Op::Transcode, None));
        refuse(request(Op::Probe, Some(Role::PublicPhoto)));
        let mut protected = request(Op::Transcode, Some(Role::ProtectedPhoto));
        protected.orientation = 3;
        refuse(protected);
        let mut probe = request(Op::Probe, None);
        probe.orientation = 1;
        refuse(probe);
        let mut ascii = request(Op::Ascii, None);
        ascii.cols = 39;
        refuse(ascii);
        ascii.cols = 161;
        refuse(ascii);
        let mut strip = request(Op::Strip, None);
        strip.cols = 80;
        refuse(strip);
        let mut wide = request(Op::Probe, None);
        wide.max_input = MEDIA_MAX_INPUT + 1;
        refuse(wide);
        wide.max_input = 0;
        refuse(wide);
        let mut pixels = request(Op::Probe, None);
        pixels.max_pixels = MEDIA_MAX_PIXELS + 1;
        refuse(pixels);
    }

    #[test]
    fn inputs_above_the_host_cap_are_too_large() {
        let mut small = request(Op::Probe, None);
        small.max_input = 3;
        let mut bytes = small.encode().unwrap();
        bytes[8..12].copy_from_slice(&2u32.to_be_bytes());
        assert_eq!(Request::parse(&bytes).err(), Some(Status::TooLarge));
        small.max_input = 2;
        assert_eq!(small.encode().err(), Some(Status::TooLarge));
    }

    #[test]
    fn statuses_map_to_upload_failures() {
        for status in Status::ALL {
            assert_eq!(Status::from_code(status.code()), Some(status));
        }
        assert_eq!(Status::from_code(9), None);
        assert_eq!(Status::Format.failure(), Some("format"));
        assert_eq!(Status::TooLarge.failure(), Some("too_large"));
        assert_eq!(Status::Output.failure(), Some("too_large"));
        assert_eq!(Status::Pixels.failure(), Some("pixels"));
        assert_eq!(Status::Memory.failure(), Some("pixels"));
        assert_eq!(Status::Decode.failure(), Some("decode"));
        assert_eq!(Status::Trailing.failure(), Some("decode"));
        assert_eq!(Status::Options.failure(), Some("worker"));
        assert_eq!(Status::Ok.failure(), None);
        assert_eq!(refusal(Status::Pixels), b"DXMR\x01\x03");
    }
}
