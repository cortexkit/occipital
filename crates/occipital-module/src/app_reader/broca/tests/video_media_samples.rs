//! The video samples the apps pin, `phone-reader-media-video-v1`: what an app
//! reads today for a video the person attached. The chat is a test OpenCode 2
//! session on a runner that takes files, with one message holding text and a
//! short QuickTime clip (`IMG_0042.MOV`, the clip of `phone-uploads-video-v1`).
//! Occipital decodes no video, so the clip's file part has a digest and a size
//! in bytes but no picture size, its thumbnail read is refused
//! `media_not_image`, and its original bytes read in pieces like any file's.
//! `served_samples` says how the set is checked and rewritten.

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

/// The clip, as the phone uploads it in `phone-uploads-video-v1`.
fn clip() -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../occipital-app-reader/test-vectors/phone-uploads-video-v1/IMG_0042.MOV");
    std::fs::read(path).unwrap()
}

#[tokio::test]
async fn the_video_samples_are_what_the_reader_serves() {
    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&["attachments"]));
    let clip = clip();
    *route.entries.lock().unwrap() = vec![json!({"mid": "msg_clip", "ordinal": 1,
        "written_at": 1_793_365_570_000_u64,
        "message": {"type": "user", "id": "msg_clip", "text": "The clip from the demo",
            "time": {"created": 1_793_365_570_000_u64},
            "files": [{"data": crate::base64::encode(&clip), "mime": "video/quicktime",
                "source": {"type": "inline"}, "name": "IMG_0042.MOV"}]}})];
    let clip_sha = route.hold_media("video/quicktime", &clip);
    *route.run_state.lock().unwrap() = Value::Null;
    let app = Arc::new(super::super::super::AppReader::new(Arc::new(
        BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(super::ByHarness(Some(
                THALAMUS_RUNNER_MODULE_ID,
            ))))),
            Arc::new(OpenCode2(route.clone())),
        ),
    )));
    let mut served = Served::new("phone-reader-media-video-v1", app);
    served.keep_file("IMG_0042.MOV", clip.clone());
    let session = json!({"session": "ses_head", "harness": "opencode2"});

    let mut page_request =
        json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": session});
    page_request["params"]["limit"] = json!(50);
    let page = served.read(1, &page_request).await;
    let message = decoded(&page)["result"]["messages"][0].clone();
    let file = message["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["type"] == "file")
        .cloned()
        .unwrap();
    // A digest and a size in bytes, and no picture size: Occipital reads no
    // video.
    assert_eq!(
        file,
        json!({"type": "file", "partKey": "1", "partIndex": 1, "mime": "video/quicktime",
            "filename": "IMG_0042.MOV", "byteCount": clip.len(), "sha256": clip_sha})
    );
    served.keep("01-video-newest-page", &page_request, page);

    let media = |sha256: &str, size: &str| {
        let mut request = json!({"method": super::super::super::MEDIA, "params": session.clone()});
        request["params"]["sha256"] = json!(sha256);
        request["params"]["size"] = json!(size);
        request
    };
    let thumb_request = media(&clip_sha, "thumb");
    served.send(2, &thumb_request).await;
    let (_, thumb) = served.next(2, Duration::from_secs(5)).await.unwrap();
    assert_eq!(decoded(&thumb)["code"], "media_not_image");
    served.keep("02-thumb-refused", &thumb_request, thumb);

    let full_request = media(&clip_sha, "full");
    let full = served.read(3, &full_request).await;
    let result = decoded(&full)["result"].clone();
    assert_eq!(
        crate::base64::decode(result["data"].as_str().unwrap()).unwrap(),
        clip
    );
    assert_eq!(
        (&result["mime"], &result["size"], &result["offset"]),
        (&json!("video/quicktime"), &json!(clip.len()), &json!(0))
    );
    served.keep("03-full", &full_request, full);
    served.check();
}
