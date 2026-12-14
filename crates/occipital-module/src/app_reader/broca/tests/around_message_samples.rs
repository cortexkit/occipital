//! The sample set `phone-reader-around-message-v1`: a chat opened at a stored
//! message with `aroundMessageId`, as Analytics opens a run at its first
//! reply. Its README says what each file shows.
//!
//! Each runner's recording is its own real replies to one synthetic chat of two
//! turns, copied unchanged with their checksums: `role.describe`,
//! `session.head`, the whole chat's `session.read`, and `session.history
//! {from_mid, limit: 1}` for each turn's first reply and a refusal for an id
//! the chat never had. Model Runner's recording keeps each request beside its
//! reply; Thalamus's keeps one folder per host with the bare answers. Chat
//! Views finds the message through that history answer, so the recorded
//! answers stand in for the runner, and every reply byte is what the module's
//! handlers serve.

use super::ordered_samples::{host_chat, store};
use super::say_samples::{OneChat, OneRoute, SESSION};
use super::served_samples::{decoded, Served};
use super::*;
use std::path::{Path, PathBuf};
use subc_protocol::FrameType;

const SET: &str = "phone-reader-around-message-v1";

/// One runner's recording: the name its files take in the set, its folder
/// (and a host's folder in it), the first digits of its checksum file's own
/// digest, and the harness the app names.
struct Recording {
    name: &'static str,
    folder: &'static str,
    host: Option<&'static str>,
    sums: &'static str,
    harness: &'static str,
}

const THALAMUS: &str = "thalamus-around-message-v1";
const THALAMUS_SUMS: &str = "83ab4d8856a4fd18";

const RECORDINGS: &[Recording] = &[
    Recording {
        name: "model-runner",
        folder: "broca-around-message-v1",
        host: None,
        sums: "5ffe5fb2dc3335bf",
        harness: "broca",
    },
    Recording {
        name: "opencode2",
        folder: THALAMUS,
        host: Some("opencode2"),
        sums: THALAMUS_SUMS,
        harness: "opencode2",
    },
    Recording {
        name: "pi",
        folder: THALAMUS,
        host: Some("pi"),
        sums: THALAMUS_SUMS,
        harness: "pi",
    },
    Recording {
        name: "claude-code",
        folder: THALAMUS,
        host: Some("claude-code"),
        sums: THALAMUS_SUMS,
        harness: "claude-code",
    },
];

/// The id that stands for one the chat never had in Thalamus's recording,
/// which keeps its refusal but not the request.
const NEVER_HAD: &str = "msg_never_in_this_chat";

fn folder(recording: &Recording) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(recording.folder)
}

fn recorded(recording: &Recording, name: &str) -> Value {
    let path = match recording.host {
        Some(host) => folder(recording).join(host).join(name),
        None => folder(recording).join(name),
    };
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_around_message_recordings_keep_their_checksums() {
    for recording in RECORDINGS {
        let sums = std::fs::read(folder(recording).join("SHA256SUMS")).unwrap();
        assert!(
            format!("{:x}", Sha256::digest(&sums)).starts_with(recording.sums),
            "{}",
            recording.name
        );
        for line in String::from_utf8(sums).unwrap().lines() {
            let (expected, file) = line.split_once("  ").unwrap();
            let bytes = std::fs::read(folder(recording).join(file)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{file}");
        }
    }
}

/// A runner's recorded answers: its description, head and whole-chat read,
/// and for each history seek (turn one's first reply, turn two's, an id the
/// chat never had) the id it names and its answer or refusal.
struct Replies {
    describe: Value,
    head: Value,
    read: Value,
    seeks: [(String, Result<Value, Value>); 3],
}

fn replies(recording: &Recording) -> Replies {
    if recording.host.is_none() {
        let seek = |turn: &str| {
            let request = recorded(recording, &format!("session.history.{turn}.request.json"));
            let reply = recorded(recording, &format!("session.history.{turn}.reply.json"));
            let mid = request["params"]["from_mid"].as_str().unwrap().to_owned();
            let answer = match reply.get("result") {
                Some(result) => Ok(result.clone()),
                None => Err(reply),
            };
            (mid, answer)
        };
        return Replies {
            describe: recorded(recording, "role.describe.reply.json")["result"].clone(),
            head: recorded(recording, "session.head.reply.json")["result"].clone(),
            read: recorded(recording, "session.read.reply.json")["result"].clone(),
            seeks: [seek("turn-1"), seek("turn-2"), seek("unknown-mid")],
        };
    }
    let found = |name: &str| {
        let reply = recorded(recording, name);
        let mid = reply["messages"][0]["mid"].as_str().unwrap().to_owned();
        (mid, Ok(reply))
    };
    Replies {
        describe: recorded(recording, "01-role-describe.json"),
        head: recorded(recording, "02-session-head.json"),
        read: recorded(recording, "03-session-read.json"),
        seeks: [
            found("04-turn-1-history-from-first-assistant.json"),
            found("05-turn-2-history-from-first-assistant.json"),
            (
                NEVER_HAD.to_owned(),
                Err(recorded(recording, "06-unknown-mid-refusal.json")),
            ),
        ],
    }
}

/// The chat of `recording`, served from its recorded replies.
fn chat(recording: &Recording) -> (Arc<super::super::super::AppReader>, Arc<FakeRoute>) {
    let (app, route) = if recording.harness == "broca" {
        let route = FakeRoute::new();
        let app = Arc::new(super::super::super::AppReader::new(Arc::new(
            BrocaSources::new(
                Arc::new(Resolver::new(Arc::new(OneChat))),
                Arc::new(OneRoute(route.clone())),
            ),
        )));
        (app, route)
    } else {
        host_chat(recording.harness)
    };
    let replies = replies(recording);
    *route.describe.lock().unwrap() = Some(replies.describe);
    store(&route, &replies.read);
    *route.head_extra.lock().unwrap() = replies.head.as_object().unwrap().clone();
    for (mid, answer) in replies.seeks {
        let answer = answer.map_err(|refusal| {
            super::read_call_error(
                ReadOp::History,
                BROCA_RUNNER_MODULE_ID,
                CallError::Module(serde_json::from_value(refusal).unwrap()),
            )
        });
        route.anchor_replies.lock().unwrap().insert(mid, answer);
    }
    (app, route)
}

/// The id each history seek names: turn one's first reply, turn two's, and
/// the one the chat never had.
fn seeks(recording: &Recording) -> [String; 3] {
    replies(recording).seeks.map(|(mid, _)| mid)
}

#[tokio::test]
async fn the_around_message_samples_are_what_the_reader_serves() {
    let mut served: Option<Served> = None;
    let mut corr = 0;
    for recording in RECORDINGS {
        let (app, _route) = chat(recording);
        let served = match served.as_mut() {
            Some(served) => {
                served.serve_with(app);
                served
            }
            None => served.insert(Served::new(SET, app)),
        };
        let page = |extra: Value| {
            let mut params = json!({"session": SESSION, "harness": recording.harness});
            for (name, value) in extra.as_object().unwrap() {
                params[name] = value.clone();
            }
            json!({"method": super::super::super::TRANSCRIPT_PAGE, "params": params})
        };
        let [turn_one, turn_two, unknown] = seeks(recording);
        let stored = replies(recording).read["messages"]
            .as_array()
            .unwrap()
            .clone();
        let ordinal_of = |mid: &str| {
            stored
                .iter()
                .find(|entry| entry["mid"] == mid)
                .and_then(|entry| entry["ordinal"].as_u64())
                .unwrap()
        };

        // 01: the newest page, every stored message, newest last.
        corr += 1;
        let request = page(json!({"limit": 20}));
        let reply = served.read(corr, &request).await;
        let ids: Vec<Value> = decoded(&reply)["result"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["messageId"].clone())
            .collect();
        assert!(
            ids.contains(&json!(turn_one)) && ids.contains(&json!(turn_two)),
            "{ids:?}"
        );
        served.keep(
            &format!("{}-01-newest-page", recording.name),
            &request,
            reply,
        );

        // 02 and 03: each turn's first reply, with up to two messages on
        // either side, anchored at its ordinal.
        for (n, mid) in [(2, &turn_one), (3, &turn_two)] {
            corr += 1;
            let request = page(json!({"aroundMessageId": mid, "limit": 2}));
            let reply = served.read(corr, &request).await;
            let body = decoded(&reply)["result"].clone();
            assert_eq!(body["anchorOrdinal"], ordinal_of(mid), "{body}");
            assert!(
                body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["messageId"] == **mid),
                "{body}"
            );
            served.keep(
                &format!("{}-{n:02}-around-turn-{}", recording.name, n - 1),
                &request,
                reply,
            );
        }

        // 04: an id the chat never had: not in this version of the chat.
        corr += 1;
        let request = page(json!({"aroundMessageId": unknown, "limit": 2}));
        served.send(corr, &request).await;
        let (ty, reply) = served.next(corr, Duration::from_secs(5)).await.unwrap();
        assert_eq!(ty, FrameType::Error, "{}", String::from_utf8_lossy(&reply));
        assert_eq!(
            decoded(&reply)["code"],
            "message_not_found",
            "{}",
            String::from_utf8_lossy(&reply)
        );
        served.keep(
            &format!("{}-04-around-unknown", recording.name),
            &request,
            reply,
        );
    }
    served.unwrap().check();
}
