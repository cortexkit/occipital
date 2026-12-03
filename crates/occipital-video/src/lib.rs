//! Video files in a chat, as the apps draw their tiles: what a video's header
//! says (its length, the size it is shown at, its codec) and a still frame
//! from its first key frame.
//!
//! [`mp4`] reads MP4, MOV and M4V headers without reading the media data, and
//! [`frame`] decodes one key frame in a process of its own. Decoding uses the
//! system's VideoToolbox on macOS (H.264 and HEVC) and OpenH264 elsewhere
//! (H.264 only); every other codec gets its facts without a frame.

#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod frame;
pub mod mp4;

#[cfg(not(target_os = "macos"))]
mod openh264_decode;
#[cfg(target_os = "macos")]
mod toolbox;
