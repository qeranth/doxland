#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]

pub mod frame;
pub mod limits;
pub mod response;

#[cfg(feature = "codecs")]
pub mod ascii;
#[cfg(feature = "codecs")]
mod decode;
#[cfg(feature = "codecs")]
pub mod document;
#[cfg(feature = "codecs")]
mod encode;
#[cfg(feature = "codecs")]
pub mod exif;
#[cfg(feature = "fixtures")]
pub mod fixtures;
#[cfg(feature = "codecs")]
pub mod hash;
#[cfg(all(target_arch = "wasm32", feature = "codecs"))]
pub mod host;
#[cfg(feature = "codecs")]
pub mod pixels;
#[cfg(feature = "codecs")]
pub mod probe;
#[cfg(feature = "codecs")]
pub mod resample;
#[cfg(feature = "codecs")]
mod strip;
#[cfg(feature = "codecs")]
mod transcode;
#[cfg(feature = "vectors")]
pub mod vectors;

pub use frame::{MediaResult, Op, Request, Role, Status};
pub use limits::{ContentType, Format, Variant};
pub use response::{AsciiArt, Encoded, ProbeInfo, Stripped, Transcoded};

#[cfg(feature = "codecs")]
pub fn run(frame: &[u8]) -> Vec<u8> {
    match Request::parse(frame).and_then(|request| execute(&request)) {
        Ok(response) => response,
        Err(status) => frame::refusal(status),
    }
}

#[cfg(feature = "codecs")]
pub fn execute(request: &Request<'_>) -> MediaResult<Vec<u8>> {
    if request.input.len() > usize::try_from(request.max_input).map_err(|_| Status::Options)? {
        return Err(Status::TooLarge);
    }
    let probed = probe::probe(request.input, request.max_pixels)?;
    let orientation = match request.orientation {
        0 => probed.orientation,
        given => given,
    };
    match request.op {
        Op::Probe => {
            let (width, height) = probed.oriented_size(orientation);
            response::encode_probe(&ProbeInfo {
                format: probed.format,
                width,
                height,
                frames: probed.frames,
                alpha: probed.alpha,
                orientation,
                container_len: u32::try_from(probed.container_len).map_err(|_| Status::TooLarge)?,
            })
        }
        Op::Strip => response::encode_strip(&Stripped {
            format: probed.format,
            orientation: probed.orientation,
            bytes: strip::strip(request.input, &probed, request.max_pixels)?,
        }),
        Op::Transcode => {
            response::encode_transcode(&transcode::transcode(request, &probed, orientation)?)
        }
        Op::Ascii => {
            let image = decode::first_frame(request.input, &probed)?.orient(orientation)?;
            response::encode_ascii(&ascii::render(&image, request.cols)?)
        }
    }
}
