//! Pictures in an Antigravity chat, a person's and a tool's
//! (`thalamus-antigravity-pictures-v1`, agent 1.6.1, copied unchanged): two
//! messages with a picture each, the second sent while a tool ran, and a call
//! whose answer is a text and two pictures.

use super::antigravity_samples::keeps_checksums;
use super::ordered_samples::{host_chat, store};
use super::say_samples::SESSION;
use super::served_samples::{decoded, Served};
use super::*;

const SET: &str = "thalamus-antigravity-pictures-v1";
const PERSONS: [&str; 2] = [
    "6e559f2daeb4e45546f808456db3aac64e14154870058b54fc9d9319d7e5dc30",
    "45868f1e527751c668c906f6c543b253f8626613bb3ff8a3250b5317c267920b",
];
const TOOLS: [(&str, u64); 2] = [
    (
        "8b6afd82652864a96a6545f94179534bc6408653086436b61c84ce0272b75ea0",
        73,
    ),
    (
        "cf421e2dc1ec3f6e66102c50f09cc355aca92fc06fcbf10628e8e885aef144a9",
        1_800_000,
    ),
];

fn answer(name: &str) -> Value {
    answer_in(SET, name)
}

fn answer_in(set: &str, name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(set)
        .join(name);
    let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    body.get("result").cloned().unwrap_or(body)
}

fn chat() -> (Arc<crate::app_reader::AppReader>, Arc<FakeRoute>) {
    let (app, route) = host_chat("antigravity");
    let describe = answer("role-describe.reply.json");
    let checked = check_describe(&describe).unwrap();
    for group in ["attachments", "media_refs", "tool_media_refs"] {
        assert!(checked.declares(group), "{group}");
    }
    *route.describe.lock().unwrap() = Some(describe);
    store(&route, &answer("session-read-media-refs.reply.json"));
    (app, route)
}

/// The digests of the pictures in a message's parts.
fn pictures(parts: &Value) -> Vec<String> {
    let parts = parts.as_array().into_iter().flatten();
    parts
        .filter(|part| part["type"] == "file")
        .map(|part| part["sha256"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_antigravity_picture_samples_keep_their_checksums() {
    keeps_checksums(SET, "15504254c0049b2d", 27);
}

#[tokio::test]
async fn pictures_in_an_antigravity_chat_reach_the_apps() {
    let (app, _route) = chat();
    // Served only to read the replies; this test keeps no sample set.
    let mut served = Served::new("thalamus-antigravity-pictures", app);
    let page = |params: Value| {
        let mut request = json!({"method": super::super::super::TRANSCRIPT_PAGE,
            "params": {"session": SESSION, "harness": "antigravity"}});
        let into = request["params"].as_object_mut().unwrap();
        into.extend(params.as_object().unwrap().clone());
        request
    };
    let reply = served.read(1, &page(json!({"limit": 20}))).await;
    let result = decoded(&reply)["result"].clone();
    let rows = result["messages"].as_array().unwrap();
    for (row, text, picture) in [
        (
            &rows[2],
            "ANTIGRAVITY_READER_SAMPLE: Please echo the sample text.",
            PERSONS[0],
        ),
        (&rows[5], "And this one?", PERSONS[1]),
    ] {
        assert_eq!(row["role"], "user", "{row}");
        assert_eq!(row["text"], text, "{row}");
        assert_eq!(pictures(&row["parts"]), [picture], "{row}");
    }

    let reply = served.read(2, &page(json!({"messageOrdinal": 4}))).await;
    let result = decoded(&reply)["result"].clone();
    let row = &result["messages"][0];
    let call = &row["parts"][1];
    assert_eq!(call["type"], "tool", "{row}");
    assert_eq!(call["content"], "SEEN", "{call}");
    let media: Vec<_> = call["media"].as_array().unwrap().iter().collect();
    assert_eq!(media.len(), TOOLS.len(), "{call}");
    for (media, (sha256, bytes)) in media.iter().zip(TOOLS) {
        assert_eq!(media["sha256"], sha256, "{call}");
        assert_eq!(media["byteCount"], bytes, "{call}");
        assert_eq!(media["mime"], "image/png", "{call}");
    }
}

#[tokio::test]
async fn pictures_in_an_antigravity_chat_stand_in_the_list() {
    let (app, _route) = chat();
    let ask = json!({"session": SESSION, "harness": "antigravity", "count": 50});
    let answer = crate::app_reader::chat_list::read(&app, &ask)
        .await
        .unwrap();
    let entries = answer["entries"].as_array().unwrap();
    let of = |ordinal: u64| {
        let entry = entries.iter().find(|entry| entry["ordinal"] == ordinal);
        entry.unwrap_or_else(|| panic!("no entry of {ordinal}: {answer}"))
    };
    for (ordinal, picture) in [(3, PERSONS[0]), (6, PERSONS[1])] {
        let entry = of(ordinal);
        assert_eq!(entry["kind"], "person", "{entry}");
        assert_eq!(pictures(&entry["content"]["parts"]), [picture], "{entry}");
    }
}

/// `session.media` answers with a picture's bytes, whoever sent it.
#[tokio::test]
async fn pictures_in_an_antigravity_chat_can_be_loaded() {
    let (app, route) = chat();
    let mut served = Served::new("thalamus-antigravity-pictures", app);
    for (corr, name) in [
        (1, "session-media-read-person"),
        (2, "session-media-read-tool"),
    ] {
        let asked = answer(&format!("{name}.request.json"));
        let sha256 = asked["params"]["sha256"].as_str().unwrap_or_else(|| {
            asked["sha256"]
                .as_str()
                .unwrap_or_else(|| panic!("{asked}"))
        });
        let media = answer(&format!("{name}.reply.json"));
        let bytes = crate::base64::decode(media["data"].as_str().unwrap()).unwrap();
        assert_eq!(route.hold_media("image/png", &bytes), sha256);
        let request = json!({"method": crate::media::OPERATION,
            "params": {"session": SESSION, "harness": "antigravity",
                "sha256": sha256, "size": "full"}});
        let reply = served.read(corr, &request).await;
        assert!(
            !String::from_utf8_lossy(&reply).contains("\"error\""),
            "{name}: {}",
            String::from_utf8_lossy(&reply)
        );
    }
}

/// The feed holds no picture, but every word and call around them arrives.
#[tokio::test(start_paused = true)]
async fn the_live_words_around_the_pictures_all_arrive() {
    let (app, route) = super::ordered_samples::plain_chat("antigravity");
    *route.describe.lock().unwrap() = Some(answer("role-describe.reply.json"));
    let mut served = Served::new("thalamus-antigravity-pictures", app);
    let events: Vec<Value> =
        serde_json::from_value(answer("session-subscribe.reply.json")).unwrap();
    let watched = super::ordered_samples::watch_case_on(
        &mut served,
        &route,
        "antigravity",
        "live",
        1,
        &events,
    )
    .await;
    let frames = watched.iter().flat_map(|body| {
        let frames = decoded(body)["frames"].as_array().cloned();
        frames.unwrap_or_default()
    });
    let seen: Vec<String> = frames
        .map(|sequenced| {
            let frame = &sequenced["frame"];
            let of = |name: &str| frame[name].as_str().unwrap_or("-").to_owned();
            match frame["kind"].as_str().unwrap() {
                "display" => format!("{} {}", of("messageID"), of("chunk")),
                "tool" => format!("{} {} {}", of("messageID"), of("tool"), of("phase")),
                kind => kind.to_owned(),
            }
        })
        // One ends the live words of each stored message.
        .filter(|frame| frame != "display_end")
        .collect();
    assert_eq!(
        seen,
        [
            "step-1 Stand-in final response.",
            "step-3 I will echo the sample text.",
            "step-3 echo running",
            "step-3 echo answered",
            "step-6 Stand-in final response.",
        ]
    );
}

/// A picture sent without a word stands in the list as that message alone, with
/// no words in its place (`thalamus-antigravity-photo-alone-v1`): one that began
/// a turn, and one that joined it.
#[tokio::test]
async fn a_picture_without_words_stands_alone_in_the_list() {
    let set = "thalamus-antigravity-photo-alone-v1";
    keeps_checksums(set, "0bd19c2298b042ce", 2);
    let (app, route) = host_chat("antigravity");
    let describe = answer_in(set, "role-describe.reply.json");
    assert!(check_describe(&describe)
        .unwrap()
        .declares("media_only_send"));
    *route.describe.lock().unwrap() = Some(describe);
    store(
        &route,
        &answer_in(set, "session-read-media-refs.reply.json"),
    );
    let ask = json!({"session": SESSION, "harness": "antigravity", "count": 50});
    let list = crate::app_reader::chat_list::read(&app, &ask)
        .await
        .unwrap();
    let entries = list["entries"].as_array().unwrap();
    for (ordinal, picture) in [(3, PERSONS[0]), (6, PERSONS[1])] {
        let entry = entries
            .iter()
            .find(|entry| entry["ordinal"] == ordinal)
            .unwrap();
        assert_eq!(entry["kind"], "person", "{entry}");
        let content = &entry["content"];
        assert_eq!(content["text"].as_str().unwrap_or_default(), "", "{entry}");
        assert_eq!(content["parts"].as_array().unwrap().len(), 1, "{entry}");
        assert_eq!(pictures(&content["parts"]), [picture], "{entry}");
    }
}

/// The descriptions of the runner's hosts that name what a reply refers to, and
/// of Antigravity once it orders its feed, pass this reader's check.
#[test]
fn the_newest_descriptions_pass() {
    keeps_checksums("thalamus-output-refs-v1", "ad8e0e168162bb04", 3);
    for host in ["antigravity", "claude-code", "pi"] {
        let file = format!("{host}/role-describe.reply.json");
        let checked = check_describe(&answer_in("thalamus-output-refs-v1", &file)).unwrap();
        assert!(checked.declares("output_refs"), "{host}");
    }
    let ordered = "thalamus-antigravity-ordered-feed-v1";
    keeps_checksums(ordered, "09ecf70ddd23ad9c", 4);
    let checked = check_describe(&answer_in(ordered, "role-describe.reply.json")).unwrap();
    assert!(checked.declares("block_order"));
    let sealed = "thalamus-sealed-history-describe-v5.4";
    keeps_checksums(sealed, "e4f849975ba32ed9", 3);
    for (file, reads_sealed) in [("with", true), ("without", false)] {
        let file = format!("{file}-sealed-history.json");
        let checked = check_describe(&answer_in(sealed, &file)).unwrap();
        assert_eq!(checked.declares("sealed_history"), reads_sealed, "{file}");
        for group in ["pre_user_replace", "saved_output", "scope_end_wait"] {
            assert!(checked.declares(group), "{file} {group}");
        }
    }
}
