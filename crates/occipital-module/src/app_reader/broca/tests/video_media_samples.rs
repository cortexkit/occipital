//! The video samples the apps pin, `phone-reader-media-video-v3`: a video's
//! tile as an app reads it. The chat is a test OpenCode 2 session on a runner
//! that takes files, with one message per clip the person attached. A clip's
//! file part on the page carries its header's facts (`video`), and its
//! thumbnail read answers the same facts and, when a frame can be made, a
//! still of its first key frame beside them. `served_samples` says how the set
//! is checked and rewritten. `v2` is the same set before pages carried the
//! facts.
//!
//! The frames here come from [`crate::media::Frames::Pattern`]: the clips'
//! own picture (blue, a red top-left quarter) at each clip's stored size, so
//! the set is the same bytes on every system. A real decode gives the same
//! picture, as `media::tests` checks; this set pins the reply's shape, the
//! turn and the sizes.

use super::served_samples::{decoded, Served};
use super::*;

/// Routes to the test session, an OpenCode 2 one.
struct OpenCode2(Arc<FakeRoute>);

#[async_trait]
impl BrocaRoutes for OpenCode2 {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        assert_eq!(resolved.harness, "opencode2");
        Ok(self.0.clone())
    }
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// The clips: the name the person's phone gave each, its type, and its bytes.
/// `IMG_0042.MOV` is the clip the earlier video sample sets used (the one the
/// upload samples send from a phone); the others are the video reader's test
/// clips (`occipital-video/tests/data/`).
fn clips() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let clip = |name| read(&format!("../occipital-video/tests/data/{name}"));
    vec![
        ("IMG_0043.MOV", "video/quicktime", clip("hevc-portrait.mov")),
        ("clip.mp4", "video/mp4", clip("h264.mp4")),
        ("turned.mp4", "video/mp4", clip("h264-rotated-ccw.mp4")),
        ("clip-av1.mp4", "video/mp4", clip("av1.mp4")),
        ("clip.webm", "video/webm", clip("vp9.webm")),
        (
            "IMG_0042.MOV",
            "video/quicktime",
            read("../occipital-app-reader/test-vectors/phone-uploads-video-v1/IMG_0042.MOV"),
        ),
    ]
}

#[tokio::test]
async fn the_video_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&["attachments"]));
    let clips = clips();
    let mut entries = Vec::new();
    let mut digests = Vec::new();
    for (at, (name, mime, bytes)) in clips.iter().enumerate() {
        let ordinal = at as u64 + 1;
        let mid = format!("msg_clip{ordinal}");
        let at_ms = 1_793_365_570_000_u64 + ordinal * 1000;
        entries.push(json!({"mid": mid, "ordinal": ordinal, "written_at": at_ms,
            "message": {"type": "user", "id": mid, "text": format!("Clip {ordinal}"),
                "time": {"created": at_ms},
                "files": [{"data": crate::base64::encode(bytes), "mime": mime,
                    "source": {"type": "inline"}, "name": name}]}}));
        digests.push(route.hold_media(mime, bytes));
    }
    *route.entries.lock().unwrap() = entries;
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(
        super::super::super::AppReader::new(Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(OpenCode2(route.clone())),
        )))
        .with_thumbs(crate::media::Thumbs::with_frames(
            crate::media::Frames::Pattern,
        )),
    );
    let mut served = Served::new("phone-reader-media-video-v3", app);
    for (name, _, bytes) in &clips {
        served.keep_file(name, bytes.clone());
    }
    let session = json!({"session": "ses_head", "harness": "opencode2"});

    let mut page_request =
        json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": session});
    page_request["params"]["limit"] = json!(50);
    let page = served.read(1, &page_request).await;
    // Each clip is a file part with its digest, its size in bytes and no
    // picture size; a video this module reads carries its facts as `video`,
    // and so does the message's files list. They are checked against the
    // thumbnail reads below.
    let mut on_page = HashMap::new();
    for message in decoded(&page)["result"]["messages"].as_array().unwrap() {
        let file = message["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["type"] == "file")
            .unwrap();
        assert!(file["sha256"].is_string() && file.get("width").is_none());
        assert_eq!(message["files"][0]["video"], file["video"], "{message}");
        on_page.insert(
            file["sha256"].as_str().unwrap().to_owned(),
            file["video"].clone(),
        );
    }
    served.keep("01-newest-page", &page_request, page);

    let media = |sha256: &str, size: &str| {
        let mut request = json!({"method": super::super::super::MEDIA, "params": session.clone()});
        request["params"]["sha256"] = json!(sha256);
        request["params"]["size"] = json!(size);
        request
    };
    let facts = |width: u32, height: u32, codec: &str, duration: Option<u64>| -> Value {
        let mut facts = json!({"width": width, "height": height, "codec": codec});
        if let Some(duration) = duration {
            facts["durationMs"] = json!(duration);
        }
        facts
    };
    // (sample, clip, the facts, whether a still comes with them)
    let cases = [
        (
            "02-thumb-iphone-portrait",
            0,
            facts(32, 64, "hevc", Some(1000)),
            true,
        ),
        ("03-thumb-h264", 1, facts(64, 64, "h264", Some(1000)), true),
        (
            "04-thumb-turned",
            2,
            facts(32, 64, "h264", Some(1000)),
            true,
        ),
        (
            "05-thumb-no-decoder",
            3,
            facts(64, 64, "av1", Some(1000)),
            false,
        ),
    ];
    let mut corr = 2;
    for (name, clip, expected, still) in cases {
        let request = media(&digests[clip], "thumb");
        let reply = served.read(corr, &request).await;
        let result = decoded(&reply)["result"].clone();
        assert_eq!(result["video"], expected, "{name}");
        assert_eq!(on_page[&digests[clip]], expected, "{name}");
        assert_eq!(result.get("data").is_some(), still, "{name}");
        if still {
            assert_eq!(
                (&result["mime"], &result["width"], &result["height"]),
                (
                    &json!("image/jpeg"),
                    &expected["width"],
                    &expected["height"]
                ),
                "{name}"
            );
        }
        served.keep(name, &request, reply);
        corr += 1;
    }

    let webm = media(&digests[4], "thumb");
    served.send(corr, &webm).await;
    let (_, refused) = served.next(corr, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&refused)["code"], "media_not_image");
    assert_eq!(on_page[&digests[4]], Value::Null);
    served.keep("06-thumb-webm-refused", &webm, refused);
    corr += 1;

    // A QuickTime clip in a codec no app plays as video: its facts, `other`.
    let other = media(&digests[5], "thumb");
    let reply = served.read(corr, &other).await;
    assert_eq!(decoded(&reply)["result"]["video"]["codec"], "other");
    assert_eq!(on_page[&digests[5]], decoded(&reply)["result"]["video"]);
    served.keep("07-thumb-other-codec", &other, reply);
    corr += 1;

    let full_request = media(&digests[1], "full");
    let full = served.read(corr, &full_request).await;
    let result = decoded(&full)["result"].clone();
    assert_eq!(
        crate::base64::decode(result["data"].as_str().unwrap()).unwrap(),
        clips[1].2
    );
    served.keep("08-full", &full_request, full);
    served.check();
}
