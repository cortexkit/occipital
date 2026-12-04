//! Videos in a chat, as the apps draw their tiles.
//!
//! `session.media` with `size: "thumb"` on a video answers what its header
//! says, `video: {durationMs, width, height, codec}`, and when a frame can be
//! made, a still of its first key frame beside it as a thumbnail
//! (`mime`, `width`, `height`, `data`), upright, at most [`super::THUMB_SIDE`]
//! on its longest side. A video of up to 2 GiB is never read whole: only its
//! top-level box headers, its movie header (at most
//! [`occipital_video::mp4::MOVIE_MAX`]) and that one key frame (at most
//! [`occipital_video::mp4::KEY_FRAME_MAX`]).
//!
//! The key frame is decoded in this program run again with
//! [`DECODE_FRAME_FLAG`], never in the process that serves every chat: the
//! decoder is C code or a system framework reading bytes anyone could have
//! sent. That process gets [`HELPER_TIMEOUT`], and at most [`HELPERS`] run at
//! once. When it can't start or runs out of time, the reply carries the facts
//! alone and isn't kept, so a later ask tries again.
//!
//! A page carries the same facts on a video's file part ([`page_facts`]),
//! read from the start of the movie header alone, so an app can size the
//! tile before it asks for the still.

use std::{future::Future, path::Path, path::PathBuf, process::ExitCode, time::Duration};

use image::{imageops, DynamicImage, RgbImage};
use occipital_app_reader::source::ReadError;
use occipital_video::{
    frame,
    mp4::{self, Facts, FindError, Rotation, Video},
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{codes, encode, read_range, Thumb, Thumbs};

/// The argument that starts this program in its decode-only mode.
pub const DECODE_FRAME_FLAG: &str = "--decode-frame";
/// How many decode-only processes run at once.
pub(super) const HELPERS: usize = 2;
/// How long one may take before it is stopped.
pub const HELPER_TIMEOUT: Duration = Duration::from_secs(10);

/// Where a video's key frame is decoded.
#[derive(Debug, Clone)]
pub enum Frames {
    /// In this program, started again with [`DECODE_FRAME_FLAG`].
    Helper(PathBuf),
    /// In the test's own process.
    #[cfg(test)]
    InProcess,
    /// No decoder: every codec's key frame reads as a blue picture with a red
    /// top-left quarter at the video's stored size, the picture the test clips
    /// hold. The sample sets the apps pin then come out the same on every
    /// system, whatever its decoder and colour conversion.
    #[cfg(test)]
    Pattern,
    /// Nowhere: videos get their facts without a frame.
    Off,
}

impl Frames {
    /// The running program, as the decode-only process to start.
    pub fn this_program() -> Self {
        std::env::current_exe().map_or(Self::Off, Self::Helper)
    }
}

/// The decode-only mode: one request on standard input, one response on
/// standard output.
pub fn serve_decode_frame() -> ExitCode {
    if frame::serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Why the decode-only process gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperError {
    /// It couldn't be started.
    Start,
    /// It ran past [`HELPER_TIMEOUT`] and was stopped.
    TimedOut,
}

/// Run `program` in its decode-only mode on one request, and return what it
/// wrote, at most [`frame::RESPONSE_MAX`] bytes and one more. The process is
/// stopped when it runs out of time or this future is dropped.
pub async fn run_helper(program: &Path, request: &[u8]) -> Result<Vec<u8>, HelperError> {
    let mut command = tokio::process::Command::new(program);
    command
        .arg(DECODE_FRAME_FLAG)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    // Without this a console program started from a service opens a window.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child =
        subc_os::child_spawn::tokio_spawn(&mut command).map_err(|_| HelperError::Start)?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(HelperError::Start);
    };
    let exchange = async move {
        let write = async move {
            // A process that stops reading early answers anyway, or not at
            // all; either way its output decides.
            let _ = input.write_all(request).await;
        };
        let read = async move {
            let mut out = Vec::new();
            let _ = output
                .take(frame::RESPONSE_MAX as u64 + 1)
                .read_to_end(&mut out)
                .await;
            out
        };
        let ((), out) = tokio::join!(write, read);
        let _ = child.wait().await;
        out
    };
    tokio::time::timeout(HELPER_TIMEOUT, exchange)
        .await
        .map_err(|_| HelperError::TimedOut)
}

/// A refusal for a file whose video can't be read.
fn not_video(message: &str) -> ReadError {
    ReadError::new(codes::MEDIA_NOT_IMAGE, message)
}

/// The tile's facts, as the thumbnail read and a page's file part carry them.
fn facts(facts: Facts) -> Value {
    let mut out = json!({
        "width": facts.width, "height": facts.height, "codec": facts.codec.name(),
    });
    if let Some(duration) = facts.duration_ms {
        out["durationMs"] = json!(duration);
    }
    out
}

/// The most of a movie header a page reads for a video's facts. Each track's
/// description comes before its sample tables, which grow with the video's
/// length, so a header's first mebibyte holds the facts of all but very long
/// videos whose video track comes after another track.
pub const FACTS_BYTES: u64 = 1 << 20;

/// A video's facts for a page's file part, from its box headers and at most
/// [`FACTS_BYTES`] of its movie header, through `read` (`session.media_read`).
/// `Ok(None)` when the file isn't a video this module reads, or its facts
/// don't fit in that start, so the page carries none and the app draws the
/// file; a read that fails is an error, so the facts are asked for again on a
/// later page.
pub async fn page_facts<F, Fut>(read: &F) -> Result<Option<Value>, ReadError>
where
    F: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Value, ReadError>>,
{
    let size = super::media_piece(read(0, 0).await?)?.size;
    facts_of(size, &|offset, length| {
        read_range(read, size, offset, length)
    })
    .await
}

/// [`page_facts`] for a file of `size` bytes that `bytes(offset, length)`
/// reads exactly.
pub async fn facts_of<B, Fut>(size: u64, bytes: &B) -> Result<Option<Value>, ReadError>
where
    B: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, ReadError>>,
{
    let found = mp4::read_movie_start(size, FACTS_BYTES, bytes).await;
    match found {
        Ok((start, whole)) => Ok(mp4::parse_facts(&start, whole).ok().map(facts)),
        Err(FindError::Read(error)) => Err(error),
        Err(FindError::NotMp4 | FindError::MovieTooLarge) => Ok(None),
    }
}

/// The reply for a video of `size` bytes that `bytes(offset, length)` reads
/// exactly, and whether to keep it.
pub(super) async fn reply<B, Fut>(
    size: u64,
    bytes: &B,
    thumbs: &Thumbs,
) -> Result<(Value, bool), ReadError>
where
    B: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, ReadError>>,
{
    let movie = mp4::read_movie(size, bytes)
        .await
        .map_err(|error| match error {
            FindError::Read(error) => error,
            FindError::NotMp4 => not_video("the file isn't an MP4 or QuickTime video"),
            FindError::MovieTooLarge => not_video("the video's header is too large to read"),
        })?;
    let video =
        mp4::parse_movie(&movie).map_err(|_| not_video("the video's header holds no video"))?;
    let (thumb, keep) = still(&video, size, bytes, thumbs).await?;
    let mut reply = thumb.as_ref().map_or_else(|| json!({}), super::thumb_reply);
    reply["video"] = facts(Facts::from(&video));
    Ok((reply, keep))
}

/// The still frame of the video's first key frame, or `None`; and whether
/// that answer holds for later asks.
async fn still<B, Fut>(
    video: &Video,
    size: u64,
    bytes: &B,
    thumbs: &Thumbs,
) -> Result<(Option<Thumb>, bool), ReadError>
where
    B: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, ReadError>>,
{
    let (Some(config), Some(sample)) = (&video.config, video.key_frame) else {
        return Ok((None, true));
    };
    let stored = u64::from(video.coded_width.max(video.width))
        * u64::from(video.coded_height.max(video.height));
    #[cfg(test)]
    let decodes = frame::decodes(video.codec) || matches!(thumbs.frames, Frames::Pattern);
    #[cfg(not(test))]
    let decodes = frame::decodes(video.codec);
    if !decodes
        || matches!(thumbs.frames, Frames::Off)
        || stored > frame::MAX_PIXELS
        || sample.size > mp4::KEY_FRAME_MAX
        || sample
            .offset
            .checked_add(sample.size)
            .is_none_or(|end| end > size)
    {
        return Ok((None, true));
    }
    let request = frame::Request {
        codec: video.codec,
        config: config.clone(),
        sample: bytes(sample.offset, sample.size).await?,
    };
    let _permit = thumbs
        .helpers
        .acquire()
        .await
        .map_err(|_| ReadError::new("provider_unavailable", "thumbnails are shutting down"))?;
    let decoded = match &thumbs.frames {
        Frames::Helper(program) => {
            match run_helper(program, &frame::encode_request(&request)).await {
                Ok(response) => frame::decode_response(&response),
                Err(error) => {
                    tracing::warn!(target: "media", ?error, "the video frame decoder gave no answer");
                    return Ok((None, false));
                }
            }
        }
        #[cfg(test)]
        Frames::InProcess => tokio::task::spawn_blocking(move || frame::decode(&request))
            .await
            .unwrap_or(Err(frame::DecodeError::Failed)),
        #[cfg(test)]
        Frames::Pattern => {
            let (width, height) = (video.coded_width, video.coded_height);
            Ok(RgbImage::from_fn(width, height, |x, y| {
                if x < width / 2 && y < height / 2 {
                    image::Rgb([255, 0, 0])
                } else {
                    image::Rgb([0, 0, 255])
                }
            }))
        }
        Frames::Off => return Ok((None, true)),
    };
    let Ok(image) = decoded else {
        return Ok((None, true));
    };
    let rotation = video.rotation;
    let thumb = tokio::task::spawn_blocking(move || {
        encode(DynamicImage::ImageRgb8(turn(image, rotation)), false)
    })
    .await
    .ok()
    .and_then(Result::ok);
    Ok((thumb, true))
}

/// The picture as it is shown: turned clockwise by the track's rotation.
fn turn(image: RgbImage, rotation: Rotation) -> RgbImage {
    match rotation {
        Rotation::None => image,
        Rotation::Quarter => imageops::rotate90(&image),
        Rotation::Half => imageops::rotate180(&image),
        Rotation::ThreeQuarters => imageops::rotate270(&image),
    }
}
