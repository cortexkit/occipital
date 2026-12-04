//! The header reader on small files ffmpeg wrote (`tests/data/`, see its
//! README), and on boxes built here for the cases those files don't reach.

use super::*;
use std::{future::Future, path::Path, pin::pin, task};

/// Run a future whose reads answer at once.
pub(crate) fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut task::Context::from_waker(task::Waker::noop()))
    {
        task::Poll::Ready(value) => value,
        task::Poll::Pending => panic!("an in-memory read never waits"),
    }
}

pub(crate) fn file(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name),
    )
    .unwrap()
}

/// A movie header found, and each `(offset, length)` read to find it.
type Found = (Result<Vec<u8>, FindError<()>>, Vec<(u64, u64)>);

/// The movie header of `bytes`, read as the module reads one, with each read
/// recorded.
fn movie_with_reads(bytes: &[u8]) -> Found {
    let mut reads = Vec::new();
    let movie = ready(read_movie(bytes.len() as u64, |offset, length| {
        reads.push((offset, length));
        let range = offset as usize..(offset + length) as usize;
        let piece = bytes.get(range).map(<[u8]>::to_vec).ok_or(());
        async move { piece }
    }));
    (movie, reads)
}

pub(crate) fn video(name: &str) -> (Vec<u8>, Video) {
    let bytes = file(name);
    let moov = movie_with_reads(&bytes).0.unwrap();
    let video = parse_movie(&moov).unwrap();
    (bytes, video)
}

/// The key frame's bytes, as the module reads them.
pub(crate) fn key_frame(bytes: &[u8], video: &Video) -> Vec<u8> {
    let sample = video.key_frame.unwrap();
    bytes[sample.offset as usize..(sample.offset + sample.size) as usize].to_vec()
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

fn full(kind: &[u8; 4], words: &[u32]) -> Vec<u8> {
    let mut body = vec![0; 4];
    for word in words {
        body.extend_from_slice(&word.to_be_bytes());
    }
    boxed(kind, &body)
}

#[test]
fn a_box_header_names_its_size_and_type() {
    assert_eq!(
        box_header(b"\0\0\0\x10moovrest"),
        Some(BoxHeader {
            kind: *b"moov",
            header_len: 8,
            size: Some(16)
        })
    );
    let mut large = b"\0\0\0\x01mdat".to_vec();
    large.extend_from_slice(&(5u64 << 32).to_be_bytes());
    assert_eq!(
        box_header(&large),
        Some(BoxHeader {
            kind: *b"mdat",
            header_len: 16,
            size: Some(5 << 32)
        })
    );
    assert_eq!(
        box_header(b"\0\0\0\0mdat").map(|header| header.size),
        Some(None)
    );
    // A size below its own header, and too few bytes.
    assert_eq!(box_header(b"\0\0\0\x07moov"), None);
    assert_eq!(box_header(b"\0\0\0\x01mdat\0\0\0\0\0\0\0\x0f"), None);
    assert_eq!(box_header(b"\0\0\0"), None);
}

#[test]
fn the_movie_header_is_found_at_the_start_or_the_end() {
    for name in ["h264.mp4", "h264-moov-at-end.mp4"] {
        let bytes = file(name);
        let (movie, reads) = movie_with_reads(&bytes);
        let movie = movie.unwrap();
        // Only box headers and the movie header itself are read.
        let (offset, length) = *reads.last().unwrap();
        assert_eq!(length as usize, movie.len(), "{name}");
        assert_eq!(&bytes[offset as usize - 4..offset as usize], b"moov");
        assert!(reads[..reads.len() - 1]
            .iter()
            .all(|(_, length)| *length <= BOX_HEADER_BYTES));
    }
    // The second file keeps its media data before its movie header.
    let (_, reads) = movie_with_reads(&file("h264-moov-at-end.mp4"));
    assert!(reads.len() > 3, "{reads:?}");
}

#[test]
fn a_file_that_isnt_a_list_of_boxes_has_no_movie() {
    for bytes in [
        file("vp9.webm"),
        Vec::new(),
        b"\0\0\0\x08ftyp".to_vec(),
        b"\0\0\0\x09ftyp".to_vec(),
        // A box that claims more than the file holds.
        b"\0\0\x10\0ftypisom".to_vec(),
    ] {
        assert_eq!(movie_with_reads(&bytes).0, Err(FindError::NotMp4));
    }
}

#[test]
fn a_movie_header_above_the_cap_is_never_read() {
    let mut bytes = boxed(b"ftyp", b"isom");
    bytes.extend_from_slice(&((MOVIE_MAX + 9) as u32).to_be_bytes());
    bytes.extend_from_slice(b"moov");
    let size = bytes.len() as u64 + MOVIE_MAX + 1;
    let mut reads = Vec::new();
    let movie = ready(read_movie(size, |offset, length| {
        reads.push(length);
        let piece = bytes
            .get(offset as usize..)
            .map(|rest| rest[..rest.len().min(length as usize)].to_vec())
            .ok_or(());
        async move { piece }
    }));
    assert_eq!(movie, Err(FindError::MovieTooLarge));
    assert!(reads.iter().all(|length| *length <= BOX_HEADER_BYTES));
}

#[test]
fn a_read_failure_ends_the_walk() {
    let movie = ready(read_movie(100, |_, _| async { Err::<Vec<u8>, _>("gone") }));
    assert_eq!(movie, Err(FindError::Read("gone")));
}

#[test]
fn each_file_s_video_is_read_as_ffprobe_reads_it() {
    // (file, codec, shown width, shown height, rotation)
    for (name, codec, width, height, rotation) in [
        ("h264.mp4", Codec::H264, 64, 64, Rotation::None),
        ("h264-moov-at-end.mp4", Codec::H264, 64, 64, Rotation::None),
        ("h264-portrait.mp4", Codec::H264, 32, 64, Rotation::Quarter),
        ("h264-upside-down.mp4", Codec::H264, 64, 32, Rotation::Half),
        (
            "h264-rotated-ccw.mp4",
            Codec::H264,
            32,
            64,
            Rotation::ThreeQuarters,
        ),
        ("hevc.mov", Codec::Hevc, 64, 64, Rotation::None),
        ("hevc-portrait.mov", Codec::Hevc, 32, 64, Rotation::Quarter),
        ("av1.mp4", Codec::Av1, 64, 64, Rotation::None),
        ("vp9.mp4", Codec::Vp9, 64, 64, Rotation::None),
    ] {
        let (bytes, video) = video(name);
        assert_eq!(video.codec, codec, "{name}");
        assert_eq!((video.width, video.height), (width, height), "{name}");
        assert_eq!(video.rotation, rotation, "{name}");
        assert_eq!(video.duration_ms, Some(1000), "{name}");
        assert_eq!(
            video.config.is_some(),
            matches!(codec, Codec::H264 | Codec::Hevc),
            "{name}"
        );
        // The stored size is the size before turning.
        let (stored_width, stored_height) = if rotation.turns_sideways() {
            (height, width)
        } else {
            (width, height)
        };
        assert_eq!(
            (video.coded_width, video.coded_height),
            (stored_width, stored_height)
        );
        assert!(!key_frame(&bytes, &video).is_empty(), "{name}");
    }
}

#[test]
fn the_key_frame_holds_whole_units_and_a_picture_that_needs_no_other() {
    let (bytes, avc) = video("h264.mp4");
    let sets = avc_parameter_sets(avc.config.as_deref().unwrap()).unwrap();
    assert_eq!(sets.length_size, 4);
    let kinds: Vec<u8> = sets.sets.iter().map(|set| set[0] & 0x1f).collect();
    assert_eq!(kinds, [7, 8], "a sequence and a picture parameter set");
    let sample = key_frame(&bytes, &avc);
    let units = sample_units(&sample, sets.length_size).unwrap();
    assert!(units.iter().any(|unit| unit[0] & 0x1f == 5), "an IDR slice");

    let (bytes, hevc) = video("hevc.mov");
    let sets = hevc_parameter_sets(hevc.config.as_deref().unwrap()).unwrap();
    let kinds: Vec<u8> = sets.sets.iter().map(|set| (set[0] >> 1) & 0x3f).collect();
    assert!(kinds.starts_with(&[32, 33, 34]), "{kinds:?}");
    let sample = key_frame(&bytes, &hevc);
    let units = sample_units(&sample, sets.length_size).unwrap();
    assert!(units
        .iter()
        .any(|unit| (16..=21).contains(&((unit[0] >> 1) & 0x3f))));
}

#[test]
fn a_unit_length_past_the_sample_reads_as_none() {
    assert_eq!(sample_units(b"\0\0\0\x02ab\0\0\0\x05abc", 4), None);
    assert_eq!(sample_units(b"\0\x01a\x01b", 2), None);
    assert_eq!(
        sample_units(b"\0\x01a\0\x02bc", 2),
        Some(vec![&b"a"[..], &b"bc"[..]])
    );
    assert_eq!(sample_units(b"\x01a", 3), None);
}

#[test]
fn a_key_frame_inside_a_chunk_is_placed_after_the_samples_before_it() {
    // Samples 1-3 in chunk 1, 4-6 in chunk 2 (at 64-bit offsets), each
    // sample 10 + its number bytes; the first key frame is sample 5.
    let table = [
        full(b"stss", &[1, 5]),
        full(b"stsz", &[0, 6, 11, 12, 13, 14, 15, 16]),
        full(b"stsc", &[1, 1, 3, 1]),
        {
            let mut body = vec![0, 0, 0, 0, 0, 0, 0, 2];
            body.extend_from_slice(&(1u64 << 33).to_be_bytes());
            body.extend_from_slice(&((1u64 << 33) + 100).to_be_bytes());
            boxed(b"co64", &body)
        },
    ]
    .concat();
    assert_eq!(
        first_key_frame(&table),
        Some(Sample {
            offset: (1 << 33) + 100 + 14,
            size: 15
        })
    );
    // Without `stss` the first sample is the key frame; a fixed size applies
    // to every sample.
    let table = [
        full(b"stsz", &[7, 4]),
        full(b"stsc", &[2, 1, 2, 1, 3, 2, 1]),
        full(b"stco", &[2, 40, 90]),
    ]
    .concat();
    assert_eq!(
        first_key_frame(&table),
        Some(Sample {
            offset: 40,
            size: 7
        })
    );
    // A sync sample past the size table, or a chunk past the offsets.
    for table in [
        [
            full(b"stss", &[1, 9]),
            full(b"stsz", &[7, 4]),
            full(b"stsc", &[1, 1, 1, 1]),
            full(b"stco", &[1, 40]),
        ]
        .concat(),
        [
            full(b"stsz", &[7, 4]),
            full(b"stsc", &[1, 5, 1, 1]),
            full(b"stco", &[1, 40]),
        ]
        .concat(),
        [
            full(b"stsz", &[7, 4]),
            full(b"stsc", &[1, 0, 1, 1]),
            full(b"stco", &[1, 40]),
        ]
        .concat(),
    ] {
        assert_eq!(first_key_frame(&table), None);
    }
}

#[test]
fn a_movie_without_a_video_track_has_no_video() {
    let audio = boxed(
        b"trak",
        &boxed(
            b"mdia",
            &[boxed(
                b"hdlr",
                &[0; 8].iter().chain(b"soun").copied().collect::<Vec<_>>(),
            )]
            .concat(),
        ),
    );
    let moov = [full(b"mvhd", &[0, 0, 1000, 5000]), audio].concat();
    assert_eq!(parse_movie(&moov), Err(ParseError::NoVideo));
    assert_eq!(parse_movie(b""), Err(ParseError::NoVideo));
}

#[test]
fn a_damaged_movie_header_is_refused_without_a_panic() {
    for name in ["h264.mp4", "hevc-portrait.mov", "av1.mp4"] {
        let bytes = file(name);
        let moov = movie_with_reads(&bytes).0.unwrap();
        for end in 0..moov.len() {
            let _ = parse_movie(&moov[..end]);
        }
        for at in 0..moov.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut damaged = moov.clone();
                damaged[at] ^= flip;
                for end in [at + 1, moov.len()] {
                    let _ = parse_facts(&damaged[..end], false);
                }
                if let Ok(video) = parse_movie(&damaged) {
                    if let Some(config) = video.config {
                        let _ = avc_parameter_sets(&config);
                        let _ = hevc_parameter_sets(&config);
                    }
                }
            }
        }
    }
}

/// A movie header read from its start: each test file's start, cut at every
/// length, gives its whole header's facts or says it is cut short, never other
/// facts; and the facts come well before the whole header has been read, since
/// they sit before the sample tables.
#[test]
fn the_facts_from_a_movie_header_s_start_are_its_whole_header_s() {
    for name in [
        "h264.mp4",
        "h264-moov-at-end.mp4",
        "h264-rotated-ccw.mp4",
        "hevc-portrait.mov",
        "av1.mp4",
        "vp9.mp4",
    ] {
        let (bytes, video) = video(name);
        let moov = movie_with_reads(&bytes).0.unwrap();
        let expected = Facts::from(&video);
        assert_eq!(parse_facts(&moov, true), Ok(expected), "{name}");
        let mut first = None;
        for end in 0..=moov.len() {
            match parse_facts(&moov[..end], false) {
                Ok(facts) => {
                    assert_eq!(facts, expected, "{name} cut at {end}");
                    first.get_or_insert(end);
                }
                Err(error) => assert_eq!(error, ParseError::CutShort, "{name} cut at {end}"),
            }
        }
        // Once the facts are in the start, a longer start keeps them.
        let first = first.unwrap();
        assert!(
            (first..=moov.len()).all(|end| parse_facts(&moov[..end], false).is_ok()),
            "{name}"
        );
        assert!(first < moov.len(), "{name}");
    }
}

/// A video track after an audio one whose sample tables the cut runs into
/// can't be read from that start.
#[test]
fn a_cut_before_the_video_track_is_cut_short() {
    let audio = boxed(
        b"trak",
        &boxed(
            b"mdia",
            &[
                boxed(
                    b"hdlr",
                    &[0; 8].iter().chain(b"soun").copied().collect::<Vec<_>>(),
                ),
                boxed(b"minf", &[0; 64]),
            ]
            .concat(),
        ),
    );
    let moov = [full(b"mvhd", &[0, 0, 1000, 5000]), audio].concat();
    assert_eq!(
        parse_facts(&moov[..moov.len() - 8], false),
        Err(ParseError::CutShort)
    );
    assert_eq!(parse_facts(&moov, true), Err(ParseError::NoVideo));
}

/// Only box headers and the asked-for start of the movie header are read.
#[test]
fn a_movie_header_s_start_is_read_up_to_its_cap() {
    let bytes = file("h264-moov-at-end.mp4");
    let whole = movie_with_reads(&bytes).0.unwrap();
    for (cap, expected) in [(100, false), (whole.len() as u64, true), (1 << 20, true)] {
        let mut reads = Vec::new();
        let (start, is_whole) = ready(read_movie_start(
            bytes.len() as u64,
            cap,
            |offset, length| {
                reads.push(length);
                let piece = bytes[offset as usize..(offset + length) as usize].to_vec();
                async move { Ok::<_, ()>(piece) }
            },
        ))
        .unwrap();
        assert_eq!(is_whole, expected, "{cap}");
        assert_eq!(start, whole[..whole.len().min(cap as usize)], "{cap}");
        let (last, headers) = reads.split_last().unwrap();
        assert_eq!(*last as usize, start.len());
        assert!(headers.iter().all(|length| *length <= BOX_HEADER_BYTES));
    }
}
