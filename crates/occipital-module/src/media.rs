//! Images in a chat, as the apps draw them.
//!
//! A page's image file parts carry the picture's width and height, read once
//! from the image's first bytes through the runner contract's
//! `session.media_read`, so an app can lay out a row before any picture arrives
//! ([`Sizes`]). `session.media` answers a thumbnail this module makes from the
//! runner's bytes, or the original bytes in pieces ([`answer`]). The runner
//! contract leaves thumbnails to the reader: runners keep only the original.
//!
//! Sizes and thumbnails follow the picture's EXIF orientation, so a photo taken
//! sideways reports its upright size and its thumbnail comes upright. The
//! original bytes are passed on unchanged, and a viewer applies the rotation
//! itself.
//!
//! A video's thumbnail is a still of its first key frame, with what its header
//! says about it ([`video`]). A page's video file parts carry those facts as
//! `video`, read once from the start of the video's header, so an app sizes a
//! video's tile as it draws the row, before the still arrives. A video an
//! agent sends with `say` is a prefrontal file, not a runner's: its facts and
//! still are read the same way from prefrontal's copy ([`artifact_thumb`]).
//!
//! Both caches live in memory only. A size or a video's facts cost one header
//! read to learn again after a restart, and the apps keep thumbnails by
//! `sha256` on their side.

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    io::Cursor,
    sync::{Arc, Mutex},
};

use image::{
    codecs::jpeg::JpegEncoder, metadata::Orientation, DynamicImage, ImageDecoder, ImageError,
    ImageFormat, ImageReader, Limits,
};
use occipital_app_reader::source::ReadError;
use serde_json::{json, Value};

use crate::app_reader::{Guard, SourceResolver};

mod video;

pub use video::{
    facts_of, page_facts, run_helper, serve_decode_frame, Frames, HelperError, DECODE_FRAME_FLAG,
};

pub const OPERATION: &str = "session.media";
/// The thumbnail's longest side, in pixels: a phone bubble about 240 points wide
/// is 720 pixels at the phone's 3x scale, and the desktop scales it down.
pub const THUMB_SIDE: u32 = 1024;
/// The largest piece of the original one `full` reply carries.
pub const PIECE_MAX: u64 = 1 << 20;
/// The largest image this module decodes for a thumbnail, by file size and by
/// pixels. Decoding needs about four bytes per pixel, so the pixel cap bounds the
/// memory one thumbnail can take.
pub const MAX_SOURCE_BYTES: u64 = 32 << 20;
pub const MAX_PIXELS: u64 = 50_000_000;
/// The first bytes read to learn an image's size. JPEG keeps its size after the
/// EXIF block, which a camera can fill with its own small preview.
pub const HEADER_BYTES: u64 = 256 << 10;
const JPEG_QUALITY: u8 = 80;
/// Remembered sizes, and thumbnail bytes kept, before the oldest are dropped.
const KNOWN_SIZES: usize = 8_192;
const THUMB_BYTES: usize = 64 << 20;

pub mod codes {
    /// The file isn't an image this module decodes, or its bytes don't decode.
    pub const MEDIA_NOT_IMAGE: &str = "media_not_image";
    /// The image is above [`super::MAX_SOURCE_BYTES`] or [`super::MAX_PIXELS`].
    pub const MEDIA_TOO_LARGE_TO_THUMB: &str = "media_too_large_to_thumb";
}

/// A picture's size as it is drawn, after its EXIF orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Whether `orientation` turns the picture a quarter, so its drawn width is its
/// encoded height.
fn turns(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// The drawn size of the image whose file starts with `prefix`, or `None` when
/// those bytes aren't the start of a PNG, JPEG, WebP or GIF, or don't hold its
/// header. An orientation the bytes don't reach is taken as none.
pub fn header_size(prefix: &[u8]) -> Option<Size> {
    let reader = ImageReader::new(Cursor::new(prefix))
        .with_guessed_format()
        .ok()?;
    reader.format()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Some(if turns(orientation) {
        Size {
            width: height,
            height: width,
        }
    } else {
        Size { width, height }
    })
}

/// A thumbnail: JPEG, or PNG when any pixel is transparent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbRefusal {
    NotImage,
    TooLarge,
}

impl ThumbRefusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotImage => codes::MEDIA_NOT_IMAGE,
            Self::TooLarge => codes::MEDIA_TOO_LARGE_TO_THUMB,
        }
    }
}

/// The thumbnail of the image `bytes` hold: upright, its longest side at most
/// [`THUMB_SIDE`], never larger than the original.
pub fn thumbnail(bytes: &[u8]) -> Result<Thumb, ThumbRefusal> {
    thumbnail_within(bytes, MAX_PIXELS)
}

/// [`thumbnail`], refusing images above `max_pixels` before decoding them.
fn thumbnail_within(bytes: &[u8], max_pixels: u64) -> Result<Thumb, ThumbRefusal> {
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(ThumbRefusal::TooLarge);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ThumbRefusal::NotImage)?;
    if reader.format().is_none() {
        return Err(ThumbRefusal::NotImage);
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(max_pixels.saturating_mul(4));
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| ThumbRefusal::NotImage)?;
    let (width, height) = decoder.dimensions();
    // The header names the size before any pixel is decoded, so a picture too
    // large to hold is refused before its memory is taken.
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(ThumbRefusal::TooLarge);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| match error {
        ImageError::Limits(_) => ThumbRefusal::TooLarge,
        _ => ThumbRefusal::NotImage,
    })?;
    image.apply_orientation(orientation);
    let transparent = match &image {
        // The usual form, without a copy of a picture that can take 200 MB.
        DynamicImage::ImageRgba8(image) => image.pixels().any(|pixel| pixel.0[3] < u8::MAX),
        image if image.color().has_alpha() => {
            image.to_rgba8().pixels().any(|pixel| pixel.0[3] < u8::MAX)
        }
        _ => false,
    };
    encode(image, transparent)
}

/// The thumbnail of an upright picture: scaled to at most [`THUMB_SIDE`],
/// then halved until its reply fits. PNG when `transparent`, else JPEG.
fn encode(mut image: DynamicImage, transparent: bool) -> Result<Thumb, ThumbRefusal> {
    if image.width().max(image.height()) > THUMB_SIDE {
        image = image.thumbnail(THUMB_SIDE, THUMB_SIDE);
    }
    loop {
        let mut out = Vec::new();
        let mime = if transparent {
            image
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .map_err(|_| ThumbRefusal::NotImage)?;
            "image/png"
        } else {
            JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
                .encode_image(&DynamicImage::ImageRgb8(image.to_rgb8()))
                .map_err(|_| ThumbRefusal::NotImage)?;
            "image/jpeg"
        };
        // Base64 takes four bytes per three input bytes. The fixed JSON fields,
        // including the result envelope and both dimensions, fit in 128 bytes.
        if out.len().div_ceil(3) * 4 + 128 <= occipital_app_reader::page::MAX_REPLY_BODY_BYTES {
            return Ok(Thumb {
                mime,
                width: image.width(),
                height: image.height(),
                bytes: out,
            });
        }
        let side = image.width().max(image.height()) / 2;
        if side == 0 {
            return Err(ThumbRefusal::TooLarge);
        }
        image = image.thumbnail(side, side);
    }
}

/// A map that forgets its oldest entries once it holds `cap` of them, or `cap`
/// bytes when each entry is weighed.
struct Bounded<V> {
    entries: HashMap<String, (V, usize)>,
    order: VecDeque<String>,
    held: usize,
    cap: usize,
}

impl<V: Clone> Bounded<V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            held: 0,
            cap,
        }
    }

    fn get(&self, key: &str) -> Option<V> {
        self.entries.get(key).map(|(value, _)| value.clone())
    }

    fn put(&mut self, key: &str, value: V, weight: usize) {
        if let Some((_, old)) = self.entries.insert(key.to_owned(), (value, weight)) {
            self.held -= old;
        } else {
            self.order.push_back(key.to_owned());
        }
        self.held += weight;
        while self.held > self.cap {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, weight)) = self.entries.remove(&oldest) {
                self.held -= weight;
            }
        }
    }
}

/// The drawn sizes of images and the facts of videos, by `sha256`, as runners
/// have served them.
pub struct Sizes {
    known: Mutex<Bounded<Option<Size>>>,
    videos: Mutex<Bounded<Option<Value>>>,
}

impl Default for Sizes {
    fn default() -> Self {
        Self {
            known: Mutex::new(Bounded::new(KNOWN_SIZES)),
            videos: Mutex::new(Bounded::new(KNOWN_SIZES)),
        }
    }
}

impl Sizes {
    /// `Some(None)` when the image's first bytes were read and held no size this
    /// module reads, so they are not read again; `None` when they were never read.
    pub fn get(&self, sha256: &str) -> Option<Option<Size>> {
        self.known.guard().get(sha256)
    }

    pub fn put(&self, sha256: &str, size: Option<Size>) {
        self.known.guard().put(sha256, size, 1);
    }

    /// The digests of the images in a row's `display` that have no size and
    /// whose first bytes haven't been read, in the row's order.
    pub fn unknown(&self, display: &Value) -> Vec<String> {
        let mut out = Vec::new();
        for part in image_parts(display) {
            if let Some(sha256) = part["sha256"].as_str() {
                if self.get(sha256).is_none() && !out.iter().any(|seen| seen == sha256) {
                    out.push(sha256.to_owned());
                }
            }
        }
        out
    }

    /// A video's facts, as [`video::page_facts`] answers them: `Some(None)` when
    /// its header was read and it isn't a video this module reads, so it isn't
    /// read again; `None` when it was never read.
    pub fn video(&self, sha256: &str) -> Option<Option<Value>> {
        self.videos.guard().get(sha256)
    }

    pub fn put_video(&self, sha256: &str, facts: Option<Value>) {
        self.videos.guard().put(sha256, facts, 1);
    }

    /// The digests of the videos in a row's `display` whose header hasn't been
    /// read, in the row's order.
    pub fn unknown_videos(&self, display: &Value) -> Vec<String> {
        let mut out = Vec::new();
        for part in file_parts(display).filter(|part| is_video(part)) {
            if let Some(sha256) = part["sha256"].as_str() {
                if self.video(sha256).is_none() && !out.iter().any(|seen| seen == sha256) {
                    out.push(sha256.to_owned());
                }
            }
        }
        out
    }

    /// The files of the `say` messages in a row's `display` that are videos
    /// whose header hasn't been read, by artifact id, in the row's order.
    pub fn unknown_say_videos(&self, display: &Value) -> Vec<String> {
        let mut out = Vec::new();
        for item in say_media(display).filter(|item| is_say_video(item)) {
            if let Some(artifact) = item["artifact"].as_str() {
                if self.video(artifact).is_none() && !out.iter().any(|seen| seen == artifact) {
                    out.push(artifact.to_owned());
                }
            }
        }
        out
    }

    /// Fill in `video` on each video file of the `say` messages in a row's
    /// `display` whose facts are known.
    pub fn apply_say(&self, display: &mut Value) {
        let Some(parts) = display.get_mut("parts").and_then(Value::as_array_mut) else {
            return;
        };
        for part in parts.iter_mut().filter(|part| part["type"] == "message") {
            let Some(media) = part.get_mut("media").and_then(Value::as_array_mut) else {
                continue;
            };
            for item in media.iter_mut().filter(|item| is_say_video(item)) {
                let known = item["artifact"].as_str().and_then(|id| self.video(id));
                if let Some(Some(facts)) = known {
                    item["video"] = facts;
                }
            }
        }
    }

    /// Fill in `width` and `height` on each image of a row's `display`, in its
    /// parts and its files list, whose size is known, and `video` on each video
    /// whose facts are.
    pub fn apply(&self, display: &mut Value) {
        for key in ["parts", "files"] {
            let Some(parts) = display.get_mut(key).and_then(Value::as_array_mut) else {
                continue;
            };
            for part in parts.iter_mut() {
                let Some(sha256) = part["sha256"].as_str().map(str::to_owned) else {
                    continue;
                };
                if is_unsized_image(part) {
                    if let Some(Some(size)) = self.get(&sha256) {
                        part["width"] = json!(size.width);
                        part["height"] = json!(size.height);
                    }
                } else if is_video(part) {
                    if let Some(Some(facts)) = self.video(&sha256) {
                        part["video"] = facts;
                    }
                }
            }
        }
    }
}

/// An image file without a size: a file part, or an entry of the files list,
/// whose type is an image and whose digest is known.
fn is_unsized_image(part: &Value) -> bool {
    part["type"].as_str().is_none_or(|kind| kind == "file")
        && part["mime"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("image/"))
        && part["sha256"].is_string()
        && (part.get("width").is_none() || part.get("height").is_none())
}

/// A video file without its facts yet: a file part, or an entry of the files
/// list, whose type is a video and whose digest is known.
fn is_video(part: &Value) -> bool {
    part["type"].as_str().is_none_or(|kind| kind == "file")
        && part["mime"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("video/"))
        && part["sha256"].is_string()
        && part.get("video").is_none()
}

/// A file a `say` message sends (prefrontal's record names it by artifact id)
/// that is a video without its facts yet.
fn is_say_video(item: &Value) -> bool {
    item["kind"] == "file"
        && item["mime"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("video/"))
        && item["artifact"].is_string()
        && item.get("video").is_none()
}

/// The media items of the `say` messages in a row's `display`.
pub fn say_media(display: &Value) -> impl Iterator<Item = &Value> {
    display
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "message")
        .filter_map(|part| part.get("media").and_then(Value::as_array))
        .flatten()
}

fn file_parts(display: &Value) -> impl Iterator<Item = &Value> {
    ["parts", "files"]
        .into_iter()
        .filter_map(|key| display.get(key).and_then(Value::as_array))
        .flatten()
}

fn image_parts(display: &Value) -> impl Iterator<Item = &Value> {
    file_parts(display).filter(|part| is_unsized_image(part))
}

/// The files that wait for a decode hold at most this much together: two of the
/// largest, or many usual photos.
const WAITING_MIB: usize = 2 * (MAX_SOURCE_BYTES >> 20) as usize;

/// Thumbnail replies made so far, and the decodes allowed at a time: an image
/// decode can take [`MAX_PIXELS`] times four bytes, so they run one by one; a
/// video's key frame is decoded in a process of its own, [`video::HELPERS`]
/// at a time.
pub struct Thumbs {
    made: Mutex<Bounded<Value>>,
    making: crate::key_locks::KeyLocks,
    decoding: Arc<tokio::sync::Semaphore>,
    /// How many mebibytes of files may wait here for their decode.
    waiting: Arc<tokio::sync::Semaphore>,
    frames: Frames,
    helpers: tokio::sync::Semaphore,
}

impl Default for Thumbs {
    fn default() -> Self {
        Self::with_frames(Frames::this_program())
    }
}

impl Thumbs {
    /// Thumbnails whose video frames are decoded by `frames`.
    pub fn with_frames(frames: Frames) -> Self {
        Self {
            made: Mutex::new(Bounded::new(THUMB_BYTES)),
            making: Default::default(),
            decoding: Arc::new(tokio::sync::Semaphore::new(1)),
            waiting: Arc::new(tokio::sync::Semaphore::new(WAITING_MIB)),
            frames,
            helpers: tokio::sync::Semaphore::new(video::HELPERS),
        }
    }

    /// Keep a reply, weighed by its picture's bytes.
    fn keep(&self, sha256: &str, reply: &Value) {
        let weight = reply["data"].as_str().map_or(0, str::len) + 256;
        self.made.guard().put(sha256, reply.clone(), weight);
    }
}

/// A `session.media` request.
struct MediaRequest {
    session: String,
    harness: Option<String>,
    sha256: String,
    full: bool,
    offset: u64,
    length: u64,
}

/// A `session.media` thumbnail read for a file a `say` message sends, which
/// names prefrontal's `artifact` and the `messageId` of the row sending it,
/// in place of `sha256`.
struct ArtifactRequest {
    session: String,
    harness: Option<String>,
    artifact: String,
    message_id: String,
}

impl ArtifactRequest {
    /// The request, when `params` names an `artifact`; `None` when it doesn't.
    fn parse(params: &Value) -> Option<Result<Self, ReadError>> {
        let artifact = params.get("artifact")?;
        Some((|| {
            let artifact = artifact
                .as_str()
                .filter(|artifact| {
                    artifact.starts_with("art_")
                        && artifact.len() <= 128
                        && artifact
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                })
                .ok_or_else(|| invalid("artifact", "artifact must be an art_ id"))?;
            let message_id = params["messageId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    invalid(
                        "messageId",
                        "messageId must name the message sending the file",
                    )
                })?;
            if params.get("sha256").is_some() {
                return Err(invalid("sha256", "name either sha256 or artifact"));
            }
            if params["size"] != "thumb"
                || params.get("offset").is_some()
                || params.get("length").is_some()
            {
                return Err(invalid(
                    "size",
                    "a file a say message sends is read only as size \"thumb\"",
                ));
            }
            let session = params["session"]
                .as_str()
                .filter(|session| !session.is_empty())
                .ok_or_else(|| invalid("session", "session is missing or malformed"))?;
            let harness = occipital_app_reader::page::optional_transcript_harness(params)
                .map_err(|error| ReadError::new(error.code, error.message))?;
            Ok(Self {
                session: session.to_owned(),
                harness: harness.map(str::to_owned),
                artifact: artifact.to_owned(),
                message_id: message_id.to_owned(),
            })
        })())
    }
}

fn invalid(field: &str, message: &str) -> ReadError {
    ReadError::new("invalid_params", message).with_detail(json!({"field": field}))
}

impl MediaRequest {
    fn parse(params: &Value) -> Result<Self, ReadError> {
        let session = params["session"]
            .as_str()
            .filter(|session| !session.is_empty())
            .ok_or_else(|| invalid("session", "session is missing or malformed"))?;
        let harness = occipital_app_reader::page::optional_transcript_harness(params)
            .map_err(|error| ReadError::new(error.code, error.message))?;
        let sha256 = params["sha256"]
            .as_str()
            .filter(|sha256| {
                sha256.len() == 64
                    && sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            .ok_or_else(|| invalid("sha256", "sha256 must be 64 lowercase hex characters"))?;
        let full = match params["size"].as_str() {
            Some("thumb") => false,
            Some("full") => true,
            _ => return Err(invalid("size", "size must be \"thumb\" or \"full\"")),
        };
        let number = |field: &str, default: u64| match params.get(field) {
            None => Ok(default),
            Some(value) => value
                .as_u64()
                .ok_or_else(|| invalid(field, &format!("{field} must be a whole number"))),
        };
        let (offset, length) = if full {
            (number("offset", 0)?, number("length", PIECE_MAX)?)
        } else {
            if params.get("offset").is_some() || params.get("length").is_some() {
                return Err(invalid(
                    "size",
                    "offset and length are only for size \"full\"",
                ));
            }
            (0, 0)
        };
        if full && !(1..=PIECE_MAX).contains(&length) {
            return Err(invalid(
                "length",
                &format!("length must be 1 to {PIECE_MAX} bytes"),
            ));
        }
        Ok(Self {
            session: session.to_owned(),
            harness: harness.map(str::to_owned),
            sha256: sha256.to_owned(),
            full,
            offset,
            length,
        })
    }
}

/// The runner's `session.media_read` reply, its piece decoded.
pub struct MediaPiece {
    pub mime: String,
    pub size: u64,
    pub bytes: Vec<u8>,
}

/// Decode a `session.media_read` reply.
pub fn media_piece(value: Value) -> Result<MediaPiece, ReadError> {
    let reply: cortexkit_role_llm_runner::attachments::MediaReadReply =
        serde_json::from_value(value).map_err(|error| {
            ReadError::new(
                "invalid_provider_reply",
                format!("session.media_read: {error}"),
            )
        })?;
    let bytes = match reply.data() {
        None => Vec::new(),
        Some(data) => crate::base64::decode(data).ok_or_else(|| {
            ReadError::new(
                "invalid_provider_reply",
                "session.media_read sent data that isn't canonical base64",
            )
        })?,
    };
    Ok(MediaPiece {
        mime: reply.mime().to_owned(),
        size: reply.size(),
        bytes,
    })
}

/// `length` bytes from `offset` of a file of `size` bytes, through `read`
/// (`session.media_read`), in pieces of at most a runner chunk. The caller
/// keeps the range inside the file.
async fn read_range<F, Fut>(
    read: &F,
    size: u64,
    offset: u64,
    length: u64,
) -> Result<Vec<u8>, ReadError>
where
    F: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Value, ReadError>>,
{
    let mut bytes = Vec::with_capacity(length.min(MAX_SOURCE_BYTES) as usize);
    while (bytes.len() as u64) < length {
        let done = bytes.len() as u64;
        let piece = (length - done).min(cortexkit_role_llm_runner::attachments::CHUNK_MAX as u64);
        let piece = media_piece(read(offset + done, piece).await?)?;
        if piece.bytes.is_empty() || piece.size != size {
            return Err(ReadError::new(
                "invalid_provider_reply",
                "session.media_read changed the file's size or stopped short",
            ));
        }
        bytes.extend_from_slice(&piece.bytes);
    }
    if bytes.len() as u64 != length {
        return Err(ReadError::new(
            "invalid_provider_reply",
            "session.media_read sent more bytes than were asked for",
        ));
    }
    Ok(bytes)
}

/// Answer `session.media`: a thumbnail, `{mime, width, height, data}`, or a piece
/// of the original, `{mime, size, offset, data}`, with `data` in standard base64.
/// A video's thumbnail adds `video` and may carry it alone ([`video`]). A
/// request naming an `artifact`, a picture or video a `say` message sends, gets the
/// same thumbnail read from prefrontal ([`artifact_thumb`]).
pub async fn answer(
    params: &Value,
    resolver: &dyn SourceResolver,
    thumbs: &Thumbs,
) -> Result<Value, ReadError> {
    if let Some(request) = ArtifactRequest::parse(params) {
        let request = request?;
        return resolver
            .artifact_thumb(
                &request.session,
                request.harness.as_deref(),
                &request.message_id,
                &request.artifact,
                thumbs,
            )
            .await;
    }
    let request = MediaRequest::parse(params)?;
    let read = |offset: u64, length: u64| {
        resolver.media_read(
            &request.session,
            request.harness.as_deref(),
            &request.sha256,
            offset,
            length,
        )
    };
    if request.full {
        let piece = media_piece(read(request.offset, request.length).await?)?;
        return Ok(json!({
            "mime": piece.mime, "size": piece.size, "offset": request.offset,
            "data": crate::base64::encode(&piece.bytes),
        }));
    }
    // The runner admits the read first: a digest this chat doesn't reference is
    // refused there, even when another chat's thumbnail is already made.
    let probe = media_piece(read(0, 0).await?)?;
    let _making = thumbs.making.lock(&request.sha256).await;
    if let Some(reply) = thumbs.made.guard().get(&request.sha256) {
        return Ok(reply);
    }
    if probe.mime.starts_with("video/") {
        let size = probe.size;
        let bytes = |offset, length| read_range(&read, size, offset, length);
        let (reply, keep) = video::reply(size, &bytes, thumbs).await?;
        if keep {
            thumbs.keep(&request.sha256, &reply);
        }
        return Ok(reply);
    }
    let reply = image_reply(probe.size, &probe.mime, thumbs, || {
        read_range(&read, probe.size, 0, probe.size)
    })
    .await?;
    thumbs.keep(&request.sha256, &reply);
    Ok(reply)
}

/// The thumbnail reply for an image file of `size` bytes and type `mime`, which
/// `bytes` reads whole. A file that isn't an image, or is too large, is refused
/// before it is read.
async fn image_reply<Fut>(
    size: u64,
    mime: &str,
    thumbs: &Thumbs,
    bytes: impl FnOnce() -> Fut,
) -> Result<Value, ReadError>
where
    Fut: Future<Output = Result<Vec<u8>, ReadError>>,
{
    if !mime.starts_with("image/") {
        return Err(ReadError::new(
            codes::MEDIA_NOT_IMAGE,
            format!("{mime} isn't an image"),
        ));
    }
    if size > MAX_SOURCE_BYTES {
        return Err(ReadError::new(
            codes::MEDIA_TOO_LARGE_TO_THUMB,
            format!("the image is above {MAX_SOURCE_BYTES} bytes"),
        ));
    }
    let closed = |_| ReadError::new("provider_unavailable", "thumbnails are shutting down");
    let mebibytes = (size >> 20) as u32 + 1;
    let waiting = thumbs.waiting.clone();
    let waiting = waiting
        .acquire_many_owned(mebibytes.min(WAITING_MIB as u32))
        .await
        .map_err(closed)?;
    let bytes = bytes().await?;
    let decoding = thumbs.decoding.clone();
    let decoding = decoding.acquire_owned().await.map_err(closed)?;
    // The decode goes on when nobody waits for it any more, and holds its place
    // until it's done.
    let made = tokio::task::spawn_blocking(move || {
        let _held = (waiting, decoding);
        thumbnail(&bytes)
    });
    let thumb = made
        .await
        .map_err(|_| {
            ReadError::new(
                codes::MEDIA_NOT_IMAGE,
                "the image's decoder failed on its bytes",
            )
        })?
        .map_err(|refusal| ReadError::new(refusal.code(), "no thumbnail for this image"))?;
    Ok(thumb_reply(&thumb))
}

/// The thumbnail read for a picture or video of `size` bytes and type `mime`
/// that a `say` message sends, which `bytes(offset, length)` reads exactly from
/// prefrontal: the same reply as [`answer`]'s for the person's own, kept by the
/// artifact's id. The caller has checked that the chat names it.
pub async fn artifact_thumb<B, Fut>(
    artifact: &str,
    size: u64,
    mime: &str,
    bytes: &B,
    thumbs: &Thumbs,
) -> Result<Value, ReadError>
where
    B: Fn(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, ReadError>>,
{
    let _making = thumbs.making.lock(artifact).await;
    if let Some(reply) = thumbs.made.guard().get(artifact) {
        return Ok(reply);
    }
    let (reply, keep) = if mime.starts_with("video/") {
        video::reply(size, bytes, thumbs).await?
    } else if mime.starts_with("image/") {
        let reply = image_reply(size, mime, thumbs, || bytes(0, size)).await?;
        (reply, true)
    } else {
        return Err(ReadError::new(
            codes::MEDIA_NOT_IMAGE,
            format!("{mime} isn't a video"),
        ));
    };
    if keep {
        thumbs.keep(artifact, &reply);
    }
    Ok(reply)
}

fn thumb_reply(thumb: &Thumb) -> Value {
    json!({
        "mime": thumb.mime, "width": thumb.width, "height": thumb.height,
        "data": crate::base64::encode(&thumb.bytes),
    })
}

#[cfg(test)]
mod tests;
