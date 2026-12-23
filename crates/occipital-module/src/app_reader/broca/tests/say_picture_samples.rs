//! The small picture of a picture an agent sends with `say`.
//!
//! Prefrontal's record names it in the message's `media` as `{kind: "image",
//! artifact, mime, byteCount, width, height}`. Its thumbnail comes from
//! `session.media` naming the artifact and the message that sends it, as a
//! sent video's still does (`say_video_samples`), so an app needn't load the
//! whole file to draw a chat.
//!
//! `phone-reader-say-picture-v1` is the sample set the apps pin; its README says
//! what each file shows.

use super::say_video_samples::{app, message_record, say, sent, SentFile, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use cortexkit_test_support::ScratchDir;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

/// A `width` by `height` picture: blue, with a red top-left quarter.
fn quarters(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        if x < width / 2 && y < height / 2 {
            Rgb([220, 40, 40])
        } else {
            Rgb([40, 70, 200])
        }
    })
}

fn encoded(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn files() -> Vec<SentFile> {
    let glass = RgbaImage::from_pixel(120, 80, Rgba([0, 160, 90, 128]));
    vec![
        (
            "art_00000000000000b1",
            "wide.png",
            "image/png",
            encoded(quarters(2048, 1024).into(), ImageFormat::Png),
        ),
        (
            "art_00000000000000b2",
            "glass.png",
            "image/png",
            encoded(glass.into(), ImageFormat::Png),
        ),
        (
            "art_00000000000000b3",
            "drawing.svg",
            "image/svg+xml",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n".to_vec(),
        ),
    ]
}

/// The items prefrontal's record holds for those files, each with its size.
fn images(sizes: &[(usize, u32, u32)]) -> Vec<Value> {
    let files = files();
    sizes
        .iter()
        .map(|(at, width, height)| {
            let (artifact, _, mime, bytes) = &files[*at];
            json!({"kind": "image", "artifact": artifact, "mime": mime,
                "byteCount": bytes.len(), "width": width, "height": height})
        })
        .collect()
}

#[tokio::test]
async fn the_say_picture_samples_are_what_the_reader_serves() {
    let dir = ScratchDir::new("occipital-say-picture");
    let entries = vec![
        json!({"mid": "m1", "ordinal": 1, "written_at": 1_000,
            "message": {"role": "user", "content": [{"type": "text", "text": "Show me the drafts."}]}}),
        say(2, "call_drafts", "ck_drafts", "Here are two drafts."),
        sent(3, "call_drafts"),
        say(4, "call_vector", "ck_vector", "And the same as a drawing."),
        sent(5, "call_vector"),
    ];
    let records = vec![
        message_record("ck_drafts", images(&[(0, 2048, 1024), (1, 120, 80)])),
        message_record("ck_vector", images(&[(2, 300, 200)])),
    ];
    let mut served = Served::new(
        "phone-reader-say-picture-v1",
        app(&dir, entries, records, files()),
    );
    for (_, name, _, bytes) in files() {
        served.keep_file(name, bytes);
    }
    let newest = json!({"method": super::super::super::TRANSCRIPT_PAGE,
        "params": {"session": SESSION, "limit": 50}});
    let reply = served.read(1, &newest).await;
    served.keep("01-newest-page", &newest, reply);

    let thumb = |artifact: &str, mid: &str| {
        json!({"method": super::super::super::MEDIA, "params": {"session": SESSION,
            "artifact": artifact, "messageId": mid, "size": "thumb"}})
    };
    let mut corr = 2;
    for (name, artifact, mime, size) in [
        // Larger than a thumbnail, so made smaller.
        (
            "02-thumb-large",
            "art_00000000000000b1",
            "image/jpeg",
            (1024, 512),
        ),
        // One that lets the ground show through keeps that.
        (
            "03-thumb-see-through",
            "art_00000000000000b2",
            "image/png",
            (120, 80),
        ),
    ] {
        let request = thumb(artifact, "m2");
        let reply = served.read(corr, &request).await;
        let result = decoded(&reply)["result"].clone();
        assert_eq!(result["mime"], mime, "{name}");
        assert_eq!(result["width"], size.0, "{name}");
        assert_eq!(result["height"], size.1, "{name}");
        let data = crate::base64::decode(result["data"].as_str().unwrap()).unwrap();
        let drawn = image::load_from_memory(&data).unwrap();
        assert_eq!((drawn.width(), drawn.height()), size, "{name}");
        served.keep(name, &request, reply);
        corr += 1;
    }
    for (name, artifact, mid, code) in [
        (
            "04-thumb-svg-refused",
            "art_00000000000000b3",
            "m4",
            "media_not_image",
        ),
        // A picture the named message doesn't send, though another one does,
        // also when its thumbnail is already made.
        (
            "05-thumb-other-message-refused",
            "art_00000000000000b1",
            "m4",
            "unknown_media",
        ),
    ] {
        let request = thumb(artifact, mid);
        served.send(corr, &request).await;
        let (_, refused) = served.next(corr, Duration::from_secs(5)).await.unwrap();
        assert_eq!(decoded(&refused)["code"], code, "{name}");
        served.keep(name, &request, refused);
        corr += 1;
    }
    served.check();
}
