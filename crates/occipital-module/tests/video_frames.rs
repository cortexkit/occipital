//! The built `ck-occipital` in its decode-only mode, started as the module
//! starts it for a video's key frame.

use occipital_module::media::{run_helper, HelperError, DECODE_FRAME_FLAG};
use occipital_video::{frame, mp4};

fn clip(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../occipital-video/tests/data")
            .join(name),
    )
    .unwrap()
}

/// The H.264 file's key frame request, read as the module reads it.
fn request() -> Vec<u8> {
    let bytes = clip("h264.mp4");
    let size = bytes.len() as u64;
    let movie = futures_ready(mp4::read_movie(size, |offset, length| {
        let piece = bytes[offset as usize..(offset + length) as usize].to_vec();
        async move { Ok::<_, ()>(piece) }
    }))
    .unwrap();
    let video = mp4::parse_movie(&movie).unwrap();
    let sample = video.key_frame.unwrap();
    frame::encode_request(&frame::Request {
        codec: video.codec,
        config: video.config.unwrap(),
        sample: bytes[sample.offset as usize..(sample.offset + sample.size) as usize].to_vec(),
    })
}

fn futures_ready<T>(future: impl std::future::Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    match future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(waker))
    {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("an in-memory read never waits"),
    }
}

#[tokio::test]
async fn the_program_decodes_a_key_frame_in_a_process_of_its_own() {
    let program = std::path::Path::new(env!("CARGO_BIN_EXE_ck-occipital"));
    let response = run_helper(program, &request()).await.unwrap();
    let image = frame::decode_response(&response).unwrap();
    assert_eq!(image.dimensions(), (64, 64));
    let [red, _, blue] = image.get_pixel(1, 1).0;
    assert!(red > 200 && blue < 80);
}

#[tokio::test]
async fn a_bad_request_gets_a_refusal_not_a_picture() {
    let program = std::path::Path::new(env!("CARGO_BIN_EXE_ck-occipital"));
    let response = run_helper(program, b"OCVF\x01\x01junk").await.unwrap();
    assert_eq!(
        frame::decode_response(&response),
        Err(frame::DecodeError::Failed)
    );
}

#[tokio::test]
async fn a_program_that_cant_start_says_so() {
    assert_eq!(
        run_helper(
            std::path::Path::new("/nonexistent/ck-occipital"),
            &request()
        )
        .await,
        Err(HelperError::Start)
    );
    assert_eq!(DECODE_FRAME_FLAG, "--decode-frame");
}
