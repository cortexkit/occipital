//! Decoding one key frame, kept apart from the process that serves chats.
//!
//! The decoders here run C code or a system framework on bytes anyone could
//! have sent, so the module never calls [`decode`] itself: it starts its own
//! program in a decode-only mode, writes a [`Request`] to its input with
//! [`encode_request`], and reads the picture back with [`decode_response`].
//! That process calls [`serve`]. A crash or hang there ends only that process.
//!
//! The picture comes back scaled to at most [`MAX_SIDE`] on its longest side
//! and unturned: the caller applies the track's rotation.
//!
//! Both messages start with a four-byte tag and a version, so a program on
//! disk that a newer build replaced answers an older caller with an error
//! rather than bytes it misreads.

use std::io::{Read, Write};

use image::{imageops::FilterType, RgbImage};

use crate::mp4::{self, Codec};

/// The longest side of the picture handed back, in pixels.
pub const MAX_SIDE: u32 = 1024;
/// The most pixels a frame may have, checked against the stored size before
/// decoding and against the decoded size after.
pub const MAX_PIXELS: u64 = 50_000_000;
/// The largest codec setup a request carries.
pub const CONFIG_MAX: usize = 1 << 20;

const REQUEST_TAG: &[u8; 4] = b"OCVF";
const RESPONSE_TAG: &[u8; 4] = b"OCVR";
const VERSION: u8 = 1;
/// The largest response: the tag, version, status, both sides and the pixels.
pub const RESPONSE_MAX: usize = 4 + 1 + 1 + 8 + (MAX_SIDE as usize * MAX_SIDE as usize * 3);

/// Why no picture came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// No decoder for this codec on this system.
    Unsupported,
    /// The decoder refused the bytes, or they aren't what the container says.
    Failed,
}

/// One key frame to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub codec: Codec,
    /// The `avcC` or `hvcC` body.
    pub config: Vec<u8>,
    /// The key frame as stored: its units, each after its length.
    pub sample: Vec<u8>,
}

/// Whether this system has a decoder for `codec`.
pub fn decodes(codec: Codec) -> bool {
    codec == Codec::H264 || (codec == Codec::Hevc && cfg!(target_os = "macos"))
}

/// The request's bytes.
pub fn encode_request(request: &Request) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 2 + 8 + request.config.len() + request.sample.len());
    out.extend_from_slice(REQUEST_TAG);
    out.push(VERSION);
    out.push(match request.codec {
        Codec::H264 => 1,
        Codec::Hevc => 2,
        _ => 0,
    });
    for part in [&request.config, &request.sample] {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

fn read_request(bytes: &[u8]) -> Option<Request> {
    let rest = bytes.strip_prefix(REQUEST_TAG)?;
    let (&version, rest) = rest.split_first()?;
    let (&codec, mut rest) = rest.split_first()?;
    if version != VERSION {
        return None;
    }
    let codec = match codec {
        1 => Codec::H264,
        2 => Codec::Hevc,
        _ => return None,
    };
    let mut parts = Vec::with_capacity(2);
    for cap in [CONFIG_MAX, mp4::KEY_FRAME_MAX as usize] {
        let (len, tail) = rest.split_at_checked(4)?;
        let len = u32::from_be_bytes(len.try_into().ok()?) as usize;
        if len > cap {
            return None;
        }
        let (part, tail) = tail.split_at_checked(len)?;
        parts.push(part.to_vec());
        rest = tail;
    }
    if !rest.is_empty() {
        return None;
    }
    let sample = parts.pop()?;
    let config = parts.pop()?;
    Some(Request {
        codec,
        config,
        sample,
    })
}

fn encode_response(result: Result<&RgbImage, DecodeError>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(RESPONSE_TAG);
    out.push(VERSION);
    match result {
        Ok(image) => {
            out.push(0);
            out.extend_from_slice(&image.width().to_be_bytes());
            out.extend_from_slice(&image.height().to_be_bytes());
            out.extend_from_slice(image.as_raw());
        }
        Err(DecodeError::Unsupported) => out.push(1),
        Err(DecodeError::Failed) => out.push(2),
    }
    out
}

/// The picture a response carries, or why there is none. Bytes that aren't a
/// whole response of this version read as [`DecodeError::Failed`].
pub fn decode_response(bytes: &[u8]) -> Result<RgbImage, DecodeError> {
    let rest = bytes
        .strip_prefix(RESPONSE_TAG)
        .ok_or(DecodeError::Failed)?;
    match rest {
        [VERSION, 0, rest @ ..] => {
            let side = |at: usize| -> Option<u32> {
                Some(u32::from_be_bytes(rest.get(at..at + 4)?.try_into().ok()?))
            };
            let (width, height) = side(0).zip(side(4)).ok_or(DecodeError::Failed)?;
            if width == 0 || height == 0 || width.max(height) > MAX_SIDE {
                return Err(DecodeError::Failed);
            }
            let pixels = rest.get(8..).ok_or(DecodeError::Failed)?;
            if pixels.len() as u64 != u64::from(width) * u64::from(height) * 3 {
                return Err(DecodeError::Failed);
            }
            RgbImage::from_raw(width, height, pixels.to_vec()).ok_or(DecodeError::Failed)
        }
        [VERSION, 1] => Err(DecodeError::Unsupported),
        _ => Err(DecodeError::Failed),
    }
}

/// The decode-only mode: read one request from `input`, write one response
/// to `output`. Returns whether the response was written.
pub fn serve(mut input: impl Read, mut output: impl Write) -> bool {
    let mut bytes = Vec::new();
    let cap = 4 + 2 + 8 + CONFIG_MAX + mp4::KEY_FRAME_MAX as usize;
    let read = input.by_ref().take(cap as u64 + 1).read_to_end(&mut bytes);
    let result = match (read, read_request(&bytes)) {
        (Ok(_), Some(request)) => decode(&request),
        _ => Err(DecodeError::Failed),
    };
    let response = encode_response(result.as_ref().map_err(|error| *error));
    output.write_all(&response).is_ok() && output.flush().is_ok()
}

/// Decode the key frame and scale it to at most [`MAX_SIDE`].
pub fn decode(request: &Request) -> Result<RgbImage, DecodeError> {
    if !decodes(request.codec) {
        return Err(DecodeError::Unsupported);
    }
    let image = platform::decode(request)?;
    if image.width() == 0
        || image.height() == 0
        || u64::from(image.width()) * u64::from(image.height()) > MAX_PIXELS
    {
        return Err(DecodeError::Failed);
    }
    Ok(fit(image))
}

fn fit(image: RgbImage) -> RgbImage {
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= MAX_SIDE {
        return image;
    }
    let scale = |side: u32| ((u64::from(side) * u64::from(MAX_SIDE)) / u64::from(longest)).max(1);
    image::imageops::resize(
        &image,
        scale(width) as u32,
        scale(height) as u32,
        FilterType::Triangle,
    )
}

#[cfg(target_os = "macos")]
use crate::toolbox as platform;

#[cfg(not(target_os = "macos"))]
use crate::openh264_decode as platform;

#[cfg(test)]
mod tests;
