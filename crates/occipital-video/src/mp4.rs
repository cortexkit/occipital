//! What an MP4 or QuickTime file says about its video, read from its movie
//! header (`moov`) alone.
//!
//! An MP4, MOV or M4V file is a list of boxes: an 8-byte header (size, then a
//! four-letter type; a size of 1 means a 64-bit size follows, 0 means "to the
//! end of the file") and a body. The media data (`mdat`) can be gigabytes, so
//! [`read_movie`] walks only the top-level box headers until it finds the
//! movie header, which can sit at the start or the end, and reads that box.
//! [`parse_movie`] then finds the first video track in it: its length, the
//! size it is shown at, how it is turned, its codec and the codec's setup, and
//! where its first key frame sits in the file. A tile needs less than that:
//! [`read_movie_start`] and [`parse_facts`] read only the start of the movie
//! header, where each track's description comes before its sample tables.
//!
//! Every read is bounded by the bytes it is given: a malformed box ends the
//! walk with an error, never a panic or an unbounded loop.

use std::future::Future;

/// The largest movie header read: it holds the sample tables of every track,
/// about 12 bytes per frame, so an hour of 60 fps video fits.
pub const MOVIE_MAX: u64 = 16 << 20;
/// The largest key frame handed to a decoder.
pub const KEY_FRAME_MAX: u64 = 8 << 20;
/// The bytes read for one top-level box header: the 8-byte header and its
/// 64-bit size.
pub const BOX_HEADER_BYTES: u64 = 16;
/// Top-level boxes walked before the file is taken as something else. A real
/// file has a handful (`ftyp`, `wide`, `mdat`, `moov`, `free`).
const TOP_LEVEL_BOXES: usize = 64;

/// A box's type and the bytes its header and body take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxHeader {
    pub kind: [u8; 4],
    /// 8, or 16 with a 64-bit size.
    pub header_len: u64,
    /// The whole box, header included, or `None` when it runs to the end of
    /// the file.
    pub size: Option<u64>,
}

/// The header of the box that `bytes` start with, or `None` when they don't
/// hold one or its size is smaller than its own header.
pub fn box_header(bytes: &[u8]) -> Option<BoxHeader> {
    let size = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
    let kind: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
    let (header_len, size) = match size {
        0 => (8, None),
        1 => {
            let large = u64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?);
            (16, Some(large))
        }
        size => (8, Some(u64::from(size))),
    };
    if size.is_some_and(|size| size < header_len) {
        return None;
    }
    Some(BoxHeader {
        kind,
        header_len,
        size,
    })
}

/// Why [`read_movie`] found no movie header.
#[derive(Debug, PartialEq, Eq)]
pub enum FindError<E> {
    /// Reading the file failed.
    Read(E),
    /// The file isn't a list of boxes holding a movie header.
    NotMp4,
    /// The movie header is above [`MOVIE_MAX`].
    MovieTooLarge,
}

/// The movie header's body, from a file of `size` bytes that `read(offset,
/// length)` reads. `read` must answer exactly the bytes asked for.
pub async fn read_movie<E, F, Fut>(size: u64, mut read: F) -> Result<Vec<u8>, FindError<E>>
where
    F: FnMut(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, E>>,
{
    let (offset, body) = find_movie(size, &mut read).await?;
    if body > MOVIE_MAX {
        return Err(FindError::MovieTooLarge);
    }
    read(offset, body).await.map_err(FindError::Read)
}

/// At most the first `cap` bytes of the movie header's body, as
/// [`read_movie`] finds it, and whether they are the whole body.
pub async fn read_movie_start<E, F, Fut>(
    size: u64,
    cap: u64,
    mut read: F,
) -> Result<(Vec<u8>, bool), FindError<E>>
where
    F: FnMut(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, E>>,
{
    let (offset, body) = find_movie(size, &mut read).await?;
    let start = read(offset, body.min(cap)).await.map_err(FindError::Read)?;
    Ok((start, body <= cap))
}

/// Where the movie header's body sits: its offset and length. Only the
/// top-level box headers are read.
async fn find_movie<E, F, Fut>(size: u64, read: &mut F) -> Result<(u64, u64), FindError<E>>
where
    F: FnMut(u64, u64) -> Fut,
    Fut: Future<Output = Result<Vec<u8>, E>>,
{
    let mut offset = 0u64;
    for _ in 0..TOP_LEVEL_BOXES {
        if offset >= size {
            break;
        }
        let head = read(offset, BOX_HEADER_BYTES.min(size - offset))
            .await
            .map_err(FindError::Read)?;
        let header = box_header(&head).ok_or(FindError::NotMp4)?;
        let end = match header.size {
            Some(box_size) => offset.checked_add(box_size).ok_or(FindError::NotMp4)?,
            None => size,
        };
        if end > size {
            return Err(FindError::NotMp4);
        }
        if &header.kind == b"moov" {
            return Ok((offset + header.header_len, end - offset - header.header_len));
        }
        offset = end;
    }
    Err(FindError::NotMp4)
}

/// A video's codec, by its sample entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
    Vp9,
    Mpeg4,
    ProRes,
    Other,
}

impl Codec {
    fn of(entry: &[u8; 4]) -> Self {
        match entry {
            b"avc1" | b"avc3" => Self::H264,
            b"hvc1" | b"hev1" => Self::Hevc,
            b"av01" => Self::Av1,
            b"vp09" => Self::Vp9,
            b"mp4v" => Self::Mpeg4,
            b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => Self::ProRes,
            _ => Self::Other,
        }
    }

    /// The name the apps read.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
            Self::Vp9 => "vp9",
            Self::Mpeg4 => "mpeg4",
            Self::ProRes => "prores",
            Self::Other => "other",
        }
    }
}

/// How far a track is turned clockwise when it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Rotation {
    /// The turn a track header's matrix asks for. The matrix maps a stored
    /// pixel to where it is shown; only its four turning entries matter here,
    /// and a matrix that mirrors or skews is shown unturned.
    fn of(a: i32, b: i32, c: i32, d: i32) -> Self {
        match (a.signum(), b.signum(), c.signum(), d.signum()) {
            (0, 1, -1, 0) => Self::Quarter,
            (-1, 0, 0, -1) => Self::Half,
            (0, -1, 1, 0) => Self::ThreeQuarters,
            _ => Self::None,
        }
    }

    /// Whether the shown width is the stored height.
    pub fn turns_sideways(self) -> bool {
        matches!(self, Self::Quarter | Self::ThreeQuarters)
    }
}

/// Where one sample sits in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub offset: u64,
    pub size: u64,
}

/// A movie's first video track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    /// The movie's length, when its header names one.
    pub duration_ms: Option<u64>,
    /// The size the video is shown at, after its rotation.
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
    pub codec: Codec,
    /// The size its frames are stored at, from the sample entry.
    pub coded_width: u32,
    pub coded_height: u32,
    /// The codec's setup box body (`avcC` or `hvcC`), for the codecs a decoder
    /// here may take.
    pub config: Option<Vec<u8>>,
    /// The first key frame, when the sample tables place one.
    pub key_frame: Option<Sample>,
}

/// What a video's tile is drawn from before its frame: the first video
/// track's length, the size it is shown at, and its codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub duration_ms: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub codec: Codec,
}

impl From<&Video> for Facts {
    fn from(video: &Video) -> Self {
        Self {
            duration_ms: video.duration_ms,
            width: video.width,
            height: video.height,
            codec: video.codec,
        }
    }
}

/// Why [`parse_movie`] or [`parse_facts`] found no video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// The movie header has no video track.
    NoVideo,
    /// A box in it is cut short or names a size it doesn't have.
    Malformed,
    /// The start of the movie header [`parse_facts`] was given ends before
    /// the boxes the facts are in.
    CutShort,
}

/// Bounds-checked big-endian reads over a box body.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn skip(&mut self, len: usize) -> Option<()> {
        self.take(len).map(|_| ())
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn rest(&mut self) -> &'a [u8] {
        let out = self.bytes.get(self.at..).unwrap_or_default();
        self.at = self.bytes.len();
        out
    }
}

/// A child box: its type and body.
type Child<'a> = ([u8; 4], &'a [u8]);

/// The child boxes in a box body, in order. A child whose size runs past the
/// body ends the list with an error.
fn children(body: &[u8]) -> Result<Vec<Child<'_>>, ParseError> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < body.len() {
        let rest = &body[at..];
        if rest.len() < 8 {
            // Some writers pad a container with a few zero bytes.
            if rest.iter().all(|byte| *byte == 0) {
                break;
            }
            return Err(ParseError::Malformed);
        }
        let header = box_header(rest).ok_or(ParseError::Malformed)?;
        let size = match header.size {
            Some(size) => usize::try_from(size).map_err(|_| ParseError::Malformed)?,
            None => rest.len(),
        };
        let header_len = header.header_len as usize;
        let child = rest.get(header_len..size).ok_or(ParseError::Malformed)?;
        out.push((header.kind, child));
        at += size;
    }
    Ok(out)
}

/// A child box in the start of a body that may be cut off: its type, as much
/// of its body as the start holds, and whether that is all of it.
#[derive(Clone, Copy)]
struct Leading<'a> {
    kind: [u8; 4],
    body: &'a [u8],
    whole: bool,
}

/// The child boxes in the start of a body that may be cut off, in order. Only
/// the last one can be cut off; a header the cut runs through ends the list.
/// A box that runs to the end of its parent counts as cut off, since a cut
/// start doesn't show where that end is.
fn leading(body: &[u8]) -> Vec<Leading<'_>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(header) = body.get(at..).and_then(box_header) {
        let Some(rest) = body.get(at + header.header_len as usize..) else {
            break;
        };
        let length = header
            .size
            .and_then(|size| usize::try_from(size - header.header_len).ok())
            .filter(|length| *length <= rest.len());
        match length {
            Some(length) => {
                out.push(Leading {
                    kind: header.kind,
                    body: &rest[..length],
                    whole: true,
                });
                at += header.header_len as usize + length;
            }
            None => {
                out.push(Leading {
                    kind: header.kind,
                    body: rest,
                    whole: false,
                });
                break;
            }
        }
    }
    out
}

/// The first `kind` box in `boxes`, the children of a body that is whole or
/// cut off as `whole` says. `None` when a whole body holds none; when a cut
/// body holds none yet, it may come after the cut, so [`ParseError::CutShort`].
fn leading_child<'a>(
    boxes: &[Leading<'a>],
    kind: &[u8; 4],
    whole: bool,
) -> Result<Option<Leading<'a>>, ParseError> {
    match boxes.iter().find(|found| &found.kind == kind) {
        Some(found) => Ok(Some(*found)),
        None if whole => Ok(None),
        None => Err(ParseError::CutShort),
    }
}

/// As [`leading_child`], for a box whose whole body is needed.
fn whole_child<'a>(
    boxes: &[Leading<'a>],
    kind: &[u8; 4],
    whole: bool,
) -> Result<Option<&'a [u8]>, ParseError> {
    match leading_child(boxes, kind, whole)? {
        Some(found) if found.whole => Ok(Some(found.body)),
        Some(_) => Err(ParseError::CutShort),
        None => Ok(None),
    }
}

fn child<'a>(body: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, ParseError> {
    Ok(children(body)?
        .into_iter()
        .find(|(found, _)| found == kind)
        .map(|(_, child)| child))
}

fn required<'a>(body: &'a [u8], kind: &[u8; 4]) -> Result<&'a [u8], ParseError> {
    child(body, kind)?.ok_or(ParseError::Malformed)
}

/// A full box's version, with its flags skipped.
fn version(reader: &mut Reader<'_>) -> Option<u8> {
    let version = reader.u8()?;
    reader.skip(3)?;
    Some(version)
}

/// `(timescale, duration)` from an `mvhd` or `mdhd` body.
fn timing(body: &[u8]) -> Option<(u32, u64)> {
    let mut reader = Reader::new(body);
    if version(&mut reader)? == 1 {
        reader.skip(16)?;
        Some((reader.u32()?, reader.u64()?))
    } else {
        reader.skip(8)?;
        Some((reader.u32()?, u64::from(reader.u32()?)))
    }
}

fn milliseconds((timescale, duration): (u32, u64)) -> Option<u64> {
    // A duration of all ones means "unknown"; a fragmented file leaves zero.
    if timescale == 0 || duration == 0 || duration == u64::MAX || duration == u64::from(u32::MAX) {
        return None;
    }
    Some((u128::from(duration) * 1000 / u128::from(timescale)) as u64)
}

/// `(rotation, width, height)` from a `tkhd` body: its size before turning.
fn track_header(body: &[u8]) -> Option<(Rotation, u32, u32)> {
    let mut reader = Reader::new(body);
    let skip = if version(&mut reader)? == 1 { 32 } else { 20 };
    // Times and ids, then reserved, layer, group, volume and reserved.
    reader.skip(skip + 16)?;
    let a = reader.i32()?;
    let b = reader.i32()?;
    reader.skip(4)?;
    let c = reader.i32()?;
    let d = reader.i32()?;
    reader.skip(16)?;
    // 16.16 fixed point.
    let width = reader.u32()?.saturating_add(0x8000) >> 16;
    let height = reader.u32()?.saturating_add(0x8000) >> 16;
    Some((Rotation::of(a, b, c, d), width, height))
}

/// The handler type of an `hdlr` body: `vide` for video.
fn handler(body: &[u8]) -> Option<[u8; 4]> {
    let mut reader = Reader::new(body);
    reader.skip(8)?;
    reader.take(4)?.try_into().ok()
}

/// A track's first sample entry.
struct Entry {
    codec: Codec,
    /// The size frames are stored at.
    width: u32,
    height: u32,
    /// The codec's setup box body.
    config: Option<Vec<u8>>,
}

/// The first sample entry of an `stsd` body.
fn sample_entry(body: &[u8]) -> Result<Entry, ParseError> {
    let mut reader = Reader::new(body);
    version(&mut reader).ok_or(ParseError::Malformed)?;
    if reader.u32().ok_or(ParseError::Malformed)? == 0 {
        return Err(ParseError::NoVideo);
    }
    let entries = children(reader.rest())?;
    let (kind, entry) = entries.first().ok_or(ParseError::Malformed)?;
    let codec = Codec::of(kind);
    // Reserved and data reference, pre-defined and reserved fields, then the
    // stored size; the visual sample entry's fixed part is 78 bytes.
    let mut fixed = Reader::new(entry);
    fixed.skip(24).ok_or(ParseError::Malformed)?;
    let width = u32::from(fixed.u16().ok_or(ParseError::Malformed)?);
    let height = u32::from(fixed.u16().ok_or(ParseError::Malformed)?);
    let config_kind = match codec {
        Codec::H264 => Some(b"avcC"),
        Codec::Hevc => Some(b"hvcC"),
        _ => None,
    };
    let config = match (config_kind, entry.get(78..)) {
        (Some(kind), Some(boxes)) => child(boxes, kind)?.map(<[u8]>::to_vec),
        _ => None,
    };
    Ok(Entry {
        codec,
        width,
        height,
        config,
    })
}

/// Where the first key frame sits, from a sample table (`stbl`) body.
fn first_key_frame(table: &[u8]) -> Option<Sample> {
    // The first sync sample, numbered from 1. Without `stss` every sample is
    // a key frame.
    let number = match child(table, b"stss").ok()? {
        Some(body) => {
            let mut reader = Reader::new(body);
            version(&mut reader)?;
            if reader.u32()? == 0 {
                return None;
            }
            reader.u32()?
        }
        None => 1,
    };
    let index = number.checked_sub(1)?;

    // Every sample's size: one for all, or a table of 32-bit sizes.
    let sizes_body = child(table, b"stsz").ok()??;
    let mut sizes = Reader::new(sizes_body);
    version(&mut sizes)?;
    let fixed = sizes.u32()?;
    let count = sizes.u32()?;
    if index >= count {
        return None;
    }
    let size_of = |sample: u32| -> Option<u64> {
        if fixed != 0 {
            return Some(u64::from(fixed));
        }
        let at = 12usize.checked_add(usize::try_from(sample).ok()?.checked_mul(4)?)?;
        let bytes = sizes_body.get(at..at.checked_add(4)?)?;
        Some(u64::from(u32::from_be_bytes(bytes.try_into().ok()?)))
    };

    // Each chunk's offset, from a table of 32-bit (`stco`) or 64-bit
    // (`co64`) offsets.
    let (offsets, width) = match child(table, b"stco").ok()? {
        Some(body) => (body, 4usize),
        None => (child(table, b"co64").ok()??, 8usize),
    };
    let chunk_offset = |chunk: u32| -> Option<u64> {
        let at = 8usize.checked_add(usize::try_from(chunk).ok()?.checked_mul(width)?)?;
        let bytes = offsets.get(at..at.checked_add(width)?)?;
        Some(match width {
            4 => u64::from(u32::from_be_bytes(bytes.try_into().ok()?)),
            _ => u64::from_be_bytes(bytes.try_into().ok()?),
        })
    };

    // Which chunk holds the sample: `stsc` gives runs of chunks, each run's
    // chunks holding the same number of samples.
    let mut runs = Reader::new(child(table, b"stsc").ok()??);
    version(&mut runs)?;
    let run_count = runs.u32()?;
    let mut entries = Vec::new();
    for _ in 0..run_count {
        let first_chunk = runs.u32()?;
        let per_chunk = runs.u32()?;
        runs.skip(4)?;
        entries.push((first_chunk, per_chunk));
    }
    let mut first_sample = 0u64;
    for (at, &(first_chunk, per_chunk)) in entries.iter().enumerate() {
        let next = entries.get(at + 1).map(|&(next, _)| next);
        if per_chunk == 0 || first_chunk == 0 {
            return None;
        }
        let in_run = match next {
            Some(next) => u64::from(next.checked_sub(first_chunk)?) * u64::from(per_chunk),
            None => u64::MAX,
        };
        let wanted = u64::from(index);
        if wanted < first_sample.saturating_add(in_run) {
            let into = wanted - first_sample;
            let chunk = u64::from(first_chunk - 1) + into / u64::from(per_chunk);
            let before = into % u64::from(per_chunk);
            let mut offset = chunk_offset(u32::try_from(chunk).ok()?)?;
            let chunk_start = index.checked_sub(u32::try_from(before).ok()?)?;
            for sample in chunk_start..index {
                offset = offset.checked_add(size_of(sample)?)?;
            }
            return Some(Sample {
                offset,
                size: size_of(index)?,
            });
        }
        first_sample = first_sample.saturating_add(in_run);
    }
    None
}

/// The first video track of a movie header's body.
pub fn parse_movie(moov: &[u8]) -> Result<Video, ParseError> {
    let boxes = children(moov)?;
    let movie_ms = boxes
        .iter()
        .find(|(kind, _)| kind == b"mvhd")
        .and_then(|(_, body)| timing(body))
        .and_then(milliseconds);
    for (_, track) in boxes.iter().filter(|(kind, _)| kind == b"trak") {
        let media = required(track, b"mdia")?;
        if handler(required(media, b"hdlr")?) != Some(*b"vide") {
            continue;
        }
        let (rotation, track_width, track_height) =
            track_header(required(track, b"tkhd")?).ok_or(ParseError::Malformed)?;
        let track_ms = child(media, b"mdhd")?
            .and_then(timing)
            .and_then(milliseconds);
        let table = required(required(media, b"minf")?, b"stbl")?;
        let entry = sample_entry(required(table, b"stsd")?)?;
        let (width, height) = shown_size(rotation, track_width, track_height, &entry)?;
        return Ok(Video {
            duration_ms: movie_ms.or(track_ms),
            width,
            height,
            rotation,
            codec: entry.codec,
            coded_width: entry.width,
            coded_height: entry.height,
            config: entry.config,
            key_frame: first_key_frame(table).filter(|sample| sample.size > 0),
        });
    }
    Err(ParseError::NoVideo)
}

/// The size a track is shown at: its track header's size, or else its sample
/// entry's, turned as the track is.
fn shown_size(
    rotation: Rotation,
    track_width: u32,
    track_height: u32,
    entry: &Entry,
) -> Result<(u32, u32), ParseError> {
    let (width, height) = if track_width > 0 && track_height > 0 {
        (track_width, track_height)
    } else {
        (entry.width, entry.height)
    };
    if width == 0 || height == 0 {
        return Err(ParseError::Malformed);
    }
    Ok(if rotation.turns_sideways() {
        (height, width)
    } else {
        (width, height)
    })
}

/// The facts of the first video track, from the start of a movie header's
/// body as [`read_movie_start`] reads it, `whole` when that start is the
/// whole body. A cut start gives the same facts as the whole body when the
/// boxes they are in fit in it, since each track's header, handler, media
/// header and sample description come before its sample tables; when they
/// don't, [`ParseError::CutShort`].
pub fn parse_facts(start: &[u8], whole: bool) -> Result<Facts, ParseError> {
    if whole {
        return parse_movie(start).map(|video| Facts::from(&video));
    }
    let boxes = leading(start);
    let movie_ms = whole_child(&boxes, b"mvhd", false)?
        .and_then(timing)
        .and_then(milliseconds);
    for track in boxes.iter().filter(|found| &found.kind == b"trak") {
        let parts = leading(track.body);
        let media = leading_child(&parts, b"mdia", track.whole)?.ok_or(ParseError::Malformed)?;
        let inner = leading(media.body);
        let handled = whole_child(&inner, b"hdlr", media.whole)?.ok_or(ParseError::Malformed)?;
        if handler(handled) != Some(*b"vide") {
            continue;
        }
        let (rotation, track_width, track_height) =
            track_header(whole_child(&parts, b"tkhd", track.whole)?.ok_or(ParseError::Malformed)?)
                .ok_or(ParseError::Malformed)?;
        let track_ms = whole_child(&inner, b"mdhd", media.whole)?
            .and_then(timing)
            .and_then(milliseconds);
        let info = leading_child(&inner, b"minf", media.whole)?.ok_or(ParseError::Malformed)?;
        let table = leading_child(&leading(info.body), b"stbl", info.whole)?
            .ok_or(ParseError::Malformed)?;
        let entry = sample_entry(
            whole_child(&leading(table.body), b"stsd", table.whole)?
                .ok_or(ParseError::Malformed)?,
        )?;
        let (width, height) = shown_size(rotation, track_width, track_height, &entry)?;
        return Ok(Facts {
            duration_ms: movie_ms.or(track_ms),
            width,
            height,
            codec: entry.codec,
        });
    }
    // Every track before the cut is something else; the video's comes after.
    Err(ParseError::CutShort)
}

/// A codec's parameter sets and how its samples prefix each unit's length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterSets {
    /// 1, 2 or 4 bytes.
    pub length_size: u8,
    /// Each set as a bare unit, without a start code or length.
    pub sets: Vec<Vec<u8>>,
}

fn length_size(byte: u8) -> Option<u8> {
    match (byte & 0b11) + 1 {
        3 => None,
        size => Some(size),
    }
}

/// The parameter sets in an `avcC` body.
pub fn avc_parameter_sets(config: &[u8]) -> Option<ParameterSets> {
    let mut reader = Reader::new(config);
    if reader.u8()? != 1 {
        return None;
    }
    reader.skip(3)?;
    let length_size = length_size(reader.u8()?)?;
    let mut sets = Vec::new();
    for count_mask in [0b1_1111, 0xff] {
        let count = reader.u8()? & count_mask;
        for _ in 0..count {
            let len = usize::from(reader.u16()?);
            sets.push(reader.take(len)?.to_vec());
        }
    }
    Some(ParameterSets { length_size, sets })
}

/// The parameter sets in an `hvcC` body.
pub fn hevc_parameter_sets(config: &[u8]) -> Option<ParameterSets> {
    let mut reader = Reader::new(config);
    if reader.u8()? != 1 {
        return None;
    }
    reader.skip(20)?;
    let length_size = length_size(reader.u8()?)?;
    let mut sets = Vec::new();
    for _ in 0..reader.u8()? {
        reader.skip(1)?;
        for _ in 0..reader.u16()? {
            let len = usize::from(reader.u16()?);
            sets.push(reader.take(len)?.to_vec());
        }
    }
    Some(ParameterSets { length_size, sets })
}

/// The units of a sample whose units each start with their length in
/// `length_size` bytes, or `None` when a length runs past the sample.
pub fn sample_units(sample: &[u8], length_size: u8) -> Option<Vec<&[u8]>> {
    let mut reader = Reader::new(sample);
    let mut units = Vec::new();
    while reader.at < sample.len() {
        let len = match length_size {
            1 => usize::from(reader.u8()?),
            2 => usize::from(reader.u16()?),
            4 => usize::try_from(reader.u32()?).ok()?,
            _ => return None,
        };
        units.push(reader.take(len)?);
    }
    Some(units)
}

#[cfg(test)]
pub(crate) mod tests;
