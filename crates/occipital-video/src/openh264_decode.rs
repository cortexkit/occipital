//! H.264 key frames on Windows and Linux, through OpenH264 built from source.
//!
//! OpenH264 reads an Annex B stream: each unit after a start code. A stored
//! sample prefixes each unit with its length instead, and keeps the parameter
//! sets in the track's `avcC` box, so both are rewritten before decoding.

use image::RgbImage;
use openh264::{decoder::Decoder, formats::YUVSource};

use crate::{
    frame::{DecodeError, Request},
    mp4::{self, Codec},
};

const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// The parameter sets, then the sample's units, each after a start code.
fn annex_b(request: &Request) -> Option<Vec<u8>> {
    let sets = mp4::avc_parameter_sets(&request.config)?;
    let units = mp4::sample_units(&request.sample, sets.length_size)?;
    let mut stream = Vec::with_capacity(request.config.len() + request.sample.len() + 64);
    for unit in sets.sets.iter().map(Vec::as_slice).chain(units) {
        stream.extend_from_slice(&START_CODE);
        stream.extend_from_slice(unit);
    }
    Some(stream)
}

pub(crate) fn decode(request: &Request) -> Result<RgbImage, DecodeError> {
    if request.codec != Codec::H264 {
        return Err(DecodeError::Unsupported);
    }
    let stream = annex_b(request).ok_or(DecodeError::Failed)?;
    let mut decoder = Decoder::new().map_err(|_| DecodeError::Failed)?;
    let picture = |frame: &openh264::decoder::DecodedYUV<'_>| -> Result<RgbImage, DecodeError> {
        let (width, height) = frame.dimensions();
        let pixels = (width as u64)
            .checked_mul(height as u64)
            .filter(|pixels| *pixels > 0 && *pixels <= crate::frame::MAX_PIXELS)
            .ok_or(DecodeError::Failed)?;
        let mut rgb = vec![0u8; pixels as usize * 3];
        frame.write_rgb8(&mut rgb);
        RgbImage::from_raw(width as u32, height as u32, rgb).ok_or(DecodeError::Failed)
    };
    if let Some(frame) = decoder.decode(&stream).map_err(|_| DecodeError::Failed)? {
        return picture(&frame);
    }
    // A stream with reordered frames holds the first picture back until it is
    // flushed.
    let frames = decoder.flush_remaining().map_err(|_| DecodeError::Failed)?;
    frames.first().map_or(Err(DecodeError::Failed), picture)
}
