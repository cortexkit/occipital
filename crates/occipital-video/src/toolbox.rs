//! H.264 and HEVC key frames on macOS, through the system's VideoToolbox.
//!
//! VideoToolbox takes a stored sample as it is (each unit after its length),
//! with a format description built from the track's parameter sets. It hands
//! the decoded picture to a callback; asking for 32-bit BGRA makes that one
//! plane to copy.

#![allow(unsafe_code)]

use std::{
    ffi::{c_int, c_void},
    ptr::{self, NonNull},
};

use image::RgbImage;
use objc2_core_foundation::{kCFAllocatorNull, CFDictionary, CFNumber, CFRetained, CFString};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets,
    CMVideoFormatDescriptionCreateFromHEVCParameterSets,
};
use objc2_core_video::{
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVImageBuffer,
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession,
};

use crate::{
    frame::{DecodeError, Request, MAX_PIXELS},
    mp4::{self, Codec, ParameterSets},
};

/// The format description of a track with these parameter sets.
fn format(
    codec: Codec,
    sets: &ParameterSets,
) -> Result<CFRetained<CMFormatDescription>, DecodeError> {
    if sets.sets.is_empty() || sets.sets.iter().any(Vec::is_empty) {
        return Err(DecodeError::Failed);
    }
    let pointers: Vec<NonNull<u8>> = sets.sets.iter().map(|set| NonNull::from(&set[0])).collect();
    let sizes: Vec<usize> = sets.sets.iter().map(Vec::len).collect();
    let mut out: *const CMFormatDescription = ptr::null();
    let pointers_at = NonNull::new(pointers.as_ptr().cast_mut()).ok_or(DecodeError::Failed)?;
    let sizes_at = NonNull::new(sizes.as_ptr().cast_mut()).ok_or(DecodeError::Failed)?;
    // SAFETY: both arrays hold `sets.sets.len()` entries and outlive the call,
    // each pointer names a set of the matching size, and `out` is a live
    // local the call writes one retained description into.
    let status = unsafe {
        match codec {
            Codec::H264 => CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                pointers.len(),
                pointers_at,
                sizes_at,
                c_int::from(sets.length_size),
                NonNull::from(&mut out),
            ),
            Codec::Hevc => CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                None,
                pointers.len(),
                pointers_at,
                sizes_at,
                c_int::from(sets.length_size),
                None,
                NonNull::from(&mut out),
            ),
            _ => return Err(DecodeError::Unsupported),
        }
    };
    let out = NonNull::new(out.cast_mut()).ok_or(DecodeError::Failed)?;
    // SAFETY: a "Create" call hands its result over retained, once.
    let description = unsafe { CFRetained::from_raw(out) };
    if status != 0 {
        return Err(DecodeError::Failed);
    }
    Ok(description)
}

/// Where the callback leaves the picture.
type Output = Option<Result<RgbImage, DecodeError>>;

/// Copy a decoded BGRA picture into RGB.
///
/// # Safety
///
/// `image` must be a live pixel buffer for the length of the call.
unsafe fn copy_picture(image: &CVImageBuffer) -> Result<RgbImage, DecodeError> {
    if CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_32BGRA {
        return Err(DecodeError::Failed);
    }
    let width = CVPixelBufferGetWidth(image);
    let height = CVPixelBufferGetHeight(image);
    let pixels = (width as u64).saturating_mul(height as u64);
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(DecodeError::Failed);
    }
    // SAFETY: the buffer is live, and a read-only lock is released below on
    // every path.
    if unsafe { CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return Err(DecodeError::Failed);
    }
    let base = CVPixelBufferGetBaseAddress(image).cast::<u8>();
    let row = CVPixelBufferGetBytesPerRow(image);
    let result = if base.is_null() || row < width.saturating_mul(4) {
        Err(DecodeError::Failed)
    } else {
        let mut rgb = Vec::with_capacity(pixels as usize * 3);
        for y in 0..height {
            // SAFETY: while locked, the base address names `height` rows of
            // `row` bytes each, and each row holds `width` BGRA pixels.
            let line = unsafe { std::slice::from_raw_parts(base.add(y * row), width * 4) };
            for [blue, green, red, _] in line.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[*red, *green, *blue]);
            }
        }
        RgbImage::from_raw(width as u32, height as u32, rgb).ok_or(DecodeError::Failed)
    };
    // SAFETY: the lock taken above, with the same flags.
    unsafe { CVPixelBufferUnlockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) };
    result
}

/// VideoToolbox's output callback: keeps the first picture, or why it failed.
///
/// # Safety
///
/// `refcon` is the `Output` [`decode`] passed in the callback record, which
/// outlives the session.
unsafe extern "C-unwind" fn received(
    refcon: *mut c_void,
    _source: *mut c_void,
    status: i32,
    _flags: VTDecodeInfoFlags,
    image: *mut CVImageBuffer,
    _presentation: CMTime,
    _duration: CMTime,
) {
    // SAFETY: see the function's contract.
    let Some(out) = (unsafe { refcon.cast::<Output>().as_mut() }) else {
        return;
    };
    if out.is_some() {
        return;
    }
    // SAFETY: the image buffer lives for the length of the callback.
    let picture = match (status, unsafe { image.as_ref() }) {
        (0, Some(image)) => unsafe { copy_picture(image) },
        _ => Err(DecodeError::Failed),
    };
    *out = Some(picture);
}

pub(crate) fn decode(request: &Request) -> Result<RgbImage, DecodeError> {
    let sets = match request.codec {
        Codec::H264 => mp4::avc_parameter_sets(&request.config),
        Codec::Hevc => mp4::hevc_parameter_sets(&request.config),
        _ => return Err(DecodeError::Unsupported),
    }
    .ok_or(DecodeError::Failed)?;
    if request.sample.is_empty() {
        return Err(DecodeError::Failed);
    }
    let description = format(request.codec, &sets)?;

    // Ask for one BGRA plane.
    // SAFETY: an extern constant the framework defines.
    let key: &CFString = unsafe { kCVPixelBufferPixelFormatTypeKey };
    let value = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
    let attributes = CFDictionary::<CFString, CFNumber>::from_slices(&[key], &[&value]);

    let mut output: Output = None;
    let record = VTDecompressionOutputCallbackRecord {
        decompressionOutputCallback: Some(received),
        decompressionOutputRefCon: ptr::from_mut(&mut output).cast(),
    };
    let mut session: *mut VTDecompressionSession = ptr::null_mut();
    // SAFETY: the description and attributes are live, the record points at
    // `received` and at `output`, which outlives the session (it is
    // invalidated below before `output` is read), and `session` is a live
    // local the call writes one retained session into.
    let status = unsafe {
        VTDecompressionSession::create(
            None,
            &description,
            None,
            Some(attributes.as_opaque()),
            &record,
            NonNull::from(&mut session),
        )
    };
    let session = NonNull::new(session).ok_or(DecodeError::Failed)?;
    // SAFETY: a "Create" call hands its result over retained, once.
    let session = unsafe { CFRetained::from_raw(session) };
    if status != 0 {
        return Err(DecodeError::Failed);
    }

    let result = decode_sample(&session, &description, &request.sample);
    // SAFETY: the session is live; invalidating it ends every callback, so
    // nothing writes `output` after this.
    unsafe { session.invalidate() };
    result?;
    output.unwrap_or(Err(DecodeError::Failed))
}

/// Hand one sample to the session and wait until its picture is out.
fn decode_sample(
    session: &VTDecompressionSession,
    description: &CMFormatDescription,
    sample: &[u8],
) -> Result<(), DecodeError> {
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    // SAFETY: the block buffer refers to `sample` without copying it, and
    // `kCFAllocatorNull` tells it never to free that memory. `sample`
    // outlives both buffers, which are released before this returns.
    let status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            sample.as_ptr().cast_mut().cast(),
            sample.len(),
            kCFAllocatorNull,
            ptr::null(),
            0,
            sample.len(),
            0,
            NonNull::from(&mut block),
        )
    };
    let block = NonNull::new(block).ok_or(DecodeError::Failed)?;
    // SAFETY: a "Create" call hands its result over retained, once.
    let block = unsafe { CFRetained::from_raw(block) };
    if status != 0 {
        return Err(DecodeError::Failed);
    }
    let mut buffer: *mut CMSampleBuffer = ptr::null_mut();
    let size = sample.len();
    // SAFETY: one sample of `size` bytes in `block`, no timing, and `buffer`
    // is a live local the call writes one retained sample buffer into.
    let status = unsafe {
        CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(description),
            1,
            0,
            ptr::null(),
            1,
            &size,
            NonNull::from(&mut buffer),
        )
    };
    let buffer = NonNull::new(buffer).ok_or(DecodeError::Failed)?;
    // SAFETY: a "Create" call hands its result over retained, once.
    let buffer = unsafe { CFRetained::from_raw(buffer) };
    if status != 0 {
        return Err(DecodeError::Failed);
    }
    // SAFETY: the session and buffer are live. Without the asynchronous flag
    // the call decodes before it returns; flushing and waiting then deliver
    // any picture the decoder held back for reordering.
    unsafe {
        if session.decode_frame(
            &buffer,
            VTDecodeFrameFlags(0),
            ptr::null_mut(),
            ptr::null_mut(),
        ) != 0
        {
            return Err(DecodeError::Failed);
        }
        session.finish_delayed_frames();
        session.wait_for_asynchronous_frames();
    }
    Ok(())
}
