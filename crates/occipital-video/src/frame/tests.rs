//! Key frames from the files in `tests/data/` decoded on this system, and the
//! messages the module and its decode-only process exchange.

use super::*;
use crate::mp4::tests::{key_frame, video};

fn request(name: &str) -> Request {
    let (bytes, video) = video(name);
    Request {
        codec: video.codec,
        config: video.config.clone().unwrap(),
        sample: key_frame(&bytes, &video),
    }
}

/// Whether the pixel is the files' red or blue.
fn is_red(image: &RgbImage, x: u32, y: u32) -> bool {
    let [red, _, blue] = image.get_pixel(x, y).0;
    red > 200 && blue < 80
}

fn assert_red_quadrant_top_left(image: &RgbImage) {
    let (width, height) = image.dimensions();
    assert!(is_red(image, 1, 1));
    assert!(!is_red(image, width - 2, 1));
    assert!(!is_red(image, 1, height - 2));
    assert!(!is_red(image, width - 2, height - 2));
}

#[test]
fn an_h264_key_frame_decodes_as_stored() {
    // Unturned: the caller applies the track's rotation.
    for (name, size) in [("h264.mp4", (64, 64)), ("h264-portrait.mp4", (64, 32))] {
        let image = decode(&request(name)).unwrap();
        assert_eq!(image.dimensions(), size, "{name}");
        assert_red_quadrant_top_left(&image);
    }
}

#[test]
fn an_hevc_key_frame_decodes_only_on_macos() {
    let result = decode(&request("hevc.mov"));
    if cfg!(target_os = "macos") {
        let image = result.unwrap();
        assert_eq!(image.dimensions(), (64, 64));
        assert_red_quadrant_top_left(&image);
    } else {
        assert_eq!(result, Err(DecodeError::Unsupported));
    }
}

#[test]
fn other_codecs_and_broken_frames_are_refused() {
    let mut av1 = request("h264.mp4");
    av1.codec = Codec::Av1;
    assert_eq!(decode(&av1), Err(DecodeError::Unsupported));
    let mut empty = request("h264.mp4");
    empty.sample.clear();
    assert_eq!(decode(&empty), Err(DecodeError::Failed));
    let mut garbage = request("h264.mp4");
    garbage.config = vec![1, 2, 3];
    assert_eq!(decode(&garbage), Err(DecodeError::Failed));
}

#[test]
fn the_decode_only_process_answers_one_request() {
    let mut output = Vec::new();
    assert!(serve(
        &encode_request(&request("h264.mp4"))[..],
        &mut output
    ));
    let image = decode_response(&output).unwrap();
    assert_eq!(image.dimensions(), (64, 64));
    assert_red_quadrant_top_left(&image);

    for input in [
        Vec::new(),
        b"OCVF\x02\x01".to_vec(),
        // A request with bytes after its sample.
        [encode_request(&request("h264.mp4")), vec![0]].concat(),
    ] {
        let mut output = Vec::new();
        assert!(serve(&input[..], &mut output));
        assert_eq!(decode_response(&output), Err(DecodeError::Failed));
    }
}

#[test]
fn a_request_reads_back_as_written() {
    let request = request("h264.mp4");
    assert_eq!(read_request(&encode_request(&request)), Some(request));
}

#[test]
fn a_response_reads_back_only_whole() {
    let image = RgbImage::from_pixel(3, 2, image::Rgb([1, 2, 3]));
    let bytes = encode_response(Ok(&image));
    assert_eq!(decode_response(&bytes), Ok(image));
    assert_eq!(
        decode_response(&encode_response(Err(DecodeError::Unsupported))),
        Err(DecodeError::Unsupported)
    );
    for bad in [
        &bytes[..bytes.len() - 1],
        &bytes[..10],
        b"OCVR\x02\x00",
        b"nope",
    ] {
        assert_eq!(decode_response(bad), Err(DecodeError::Failed));
    }
}

#[test]
fn a_large_frame_is_scaled_to_fit() {
    let image = fit(RgbImage::new(4000, 3000));
    assert_eq!(image.dimensions(), (1024, 768));
    let image = fit(RgbImage::new(10, 5000));
    assert_eq!(image.dimensions(), (2, 1024));
    assert_eq!(fit(RgbImage::new(64, 32)).dimensions(), (64, 32));
}
