#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
pub mod sandbox;
#[cfg(target_os = "linux")]
pub mod supervise;

use std::io::{self, Read, Write};
use std::process::ExitCode;

use doxland_media::frame::REQUEST_MAX_LEN;

pub const EXIT_USAGE: u8 = 64;
pub const EXIT_IO: u8 = 74;
pub const EXIT_SANDBOX: u8 = 71;
pub const EXIT_SETUP: u8 = 78;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    Closed,
    Length,
    Memory,
}

pub fn read_frame(input: &mut impl Read) -> Result<Vec<u8>, WireError> {
    let mut prefix = [0u8; 4];
    input
        .read_exact(&mut prefix)
        .map_err(|_| WireError::Closed)?;
    let len = usize::try_from(u32::from_be_bytes(prefix)).map_err(|_| WireError::Length)?;
    if len == 0 || len > REQUEST_MAX_LEN {
        return Err(WireError::Length);
    }
    let mut frame = Vec::new();
    frame
        .try_reserve_exact(len)
        .map_err(|_| WireError::Memory)?;
    frame.resize(len, 0);
    input
        .read_exact(&mut frame)
        .map_err(|_| WireError::Closed)?;
    Ok(frame)
}

pub fn write_frame(output: &mut impl Write, response: &[u8]) -> io::Result<()> {
    let len = u32::try_from(response.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "response too long"))?;
    output.write_all(&len.to_be_bytes())?;
    output.write_all(response)?;
    output.flush()
}

pub fn serve_one(input: &mut impl Read, output: &mut impl Write) -> ExitCode {
    let Ok(frame) = read_frame(input) else {
        return ExitCode::from(EXIT_IO);
    };
    let response = doxland_media::run(&frame);
    drop(frame);
    if write_frame(output, &response).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_IO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_length_prefixed_and_bounded() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"DXMR\x01\x01").unwrap();
        assert_eq!(&wire[..4], &[0, 0, 0, 6]);
        assert_eq!(read_frame(&mut wire.as_slice()).unwrap(), b"DXMR\x01\x01");
        assert_eq!(
            read_frame(&mut &[0u8, 0, 0][..]).err(),
            Some(WireError::Closed)
        );
        assert_eq!(
            read_frame(&mut &[0u8, 0, 0, 0][..]).err(),
            Some(WireError::Length)
        );
        assert_eq!(
            read_frame(&mut &[0xFFu8, 0, 0, 0][..]).err(),
            Some(WireError::Length)
        );
        assert_eq!(
            read_frame(&mut &[0u8, 0, 0, 5, 1][..]).err(),
            Some(WireError::Closed)
        );
    }

    #[test]
    fn one_job_answers_one_response() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"not a frame").unwrap();
        let mut out = Vec::new();
        assert_eq!(serve_one(&mut wire.as_slice(), &mut out), ExitCode::SUCCESS);
        let response = read_frame(&mut out.as_slice()).unwrap();
        assert_eq!(response, b"DXMR\x01\x08");
    }
}
