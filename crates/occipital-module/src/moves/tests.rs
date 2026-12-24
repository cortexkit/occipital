use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use cortexkit_test_support::ScratchDir;
use serde_json::{json, Value};
use subc_client_rs::HandlerOutcome;
use subc_protocol::Principal;

use super::rows::tests::{exported, opened, seed, Opened};
use super::*;

/// One clock for every computer here, so a later step always reads later.
fn tick() -> i64 {
    static NOW: AtomicI64 = AtomicI64::new(1_000);
    NOW.fetch_add(1, Ordering::SeqCst)
}

/// Entorhinal and Engram's session door as a move sees them, shared by the
/// computers of one test. The door keeps each admitted stream, and a read with
/// a cut id serves what was admitted under that handle.
struct Fleet {
    /// The session refs each cut moves, and the session each ref is bound to.
    plans: Mutex<HashMap<String, Vec<(String, String)>>>,
    paused_cut: Mutex<Option<String>>,
    resume: tokio::sync::Notify,
    bindings: Mutex<HashMap<(String, String), Session>>,
    streams: Mutex<HashMap<String, Vec<u8>>>,
    /// Bytes the door serves in place of a stream's own, to break a read.
    tampered: Mutex<Option<Vec<u8>>>,
    /// Refuse the admission that starts at this offset, once.
    refuse_admit_at: Mutex<Option<u64>>,
    /// What `agent.waiting_for` answers: the cut Occipital's data waits
    /// under, `None` when nothing waits, or the code it is refused with.
    waiting: Mutex<Result<Option<String>, String>>,
    /// The code an unbound door read is refused with.
    refuse_unbound_read: Mutex<Option<String>>,
    /// The calls each session's history holds.
    calls: Mutex<HashMap<String, Vec<HeldCall>>>,
    /// How each of the next reads of a history is refused.
    refuse_history: Mutex<Vec<&'static str>>,
    /// How long the next read of a history takes.
    history_takes: Mutex<std::time::Duration>,
}

/// A call in a history: the runner that minted its key, the key and its pin.
type HeldCall = (String, String, String);

/// The histories of `Fleet`, read into one computer's display store.
#[derive(Default)]
struct Histories {
    display: Option<Arc<DisplayStore>>,
    fleet: Option<Arc<Fleet>>,
}

#[async_trait::async_trait]
impl Chats for Histories {
    async fn name_calls(
        &self,
        session: &Session,
        _: i64,
        _: &mut NamedCalls,
    ) -> Result<(), ReadError> {
        let (Some(display), Some(fleet)) = (&self.display, &self.fleet) else {
            return Ok(());
        };
        let takes = std::mem::take(&mut *fleet.history_takes.lock().unwrap());
        tokio::time::sleep(takes).await;
        if let Some(code) = fleet.refuse_history.lock().unwrap().pop() {
            return Err(ReadError::new(code, "no history now"));
        }
        let calls = fleet.calls.lock().unwrap();
        let named: Vec<_> = calls
            .get(&session.session)
            .into_iter()
            .flatten()
            .map(|(runner, key, pin)| {
                (
                    runner.clone(),
                    key.clone(),
                    session.session.clone(),
                    pin.clone(),
                )
            })
            .collect();
        display.keep_call_pins(&named, 1).unwrap();
        Ok(())
    }
}

impl Default for Fleet {
    fn default() -> Self {
        Self {
            plans: Mutex::default(),
            paused_cut: Mutex::default(),
            resume: tokio::sync::Notify::new(),
            bindings: Mutex::default(),
            streams: Mutex::default(),
            tampered: Mutex::default(),
            refuse_admit_at: Mutex::default(),
            waiting: Mutex::new(Ok(None)),
            refuse_unbound_read: Mutex::default(),
            calls: Mutex::default(),
            refuse_history: Mutex::default(),
            history_takes: Mutex::default(),
        }
    }
}

impl Fleet {
    fn moves(&self, cut_id: &str, sessions: &[Session]) {
        let mut refs = Vec::new();
        for (i, session) in sessions.iter().enumerate() {
            let reference = ("broca-session".to_owned(), format!("{cut_id}-ref-{i}"));
            self.bindings
                .lock()
                .unwrap()
                .insert(reference.clone(), session.clone());
            refs.push(reference);
        }
        self.plans.lock().unwrap().insert(cut_id.into(), refs);
    }
}

fn failure(code: &str) -> CallFailure {
    CallFailure {
        code: Some(code.into()),
        message: code.into(),
    }
}

#[async_trait::async_trait]
impl Remote for Fleet {
    async fn move_refs(
        &self,
        cut_id: &str,
        _agent: &str,
    ) -> Result<Vec<(String, String)>, CallFailure> {
        let paused = self.paused_cut.lock().unwrap().as_deref() == Some(cut_id);
        if paused {
            self.resume.notified().await;
        }
        self.plans
            .lock()
            .unwrap()
            .get(cut_id)
            .cloned()
            .ok_or_else(|| failure("not_found"))
    }

    async fn session_for_ref(
        &self,
        ref_kind: &str,
        reference: &str,
    ) -> Result<Option<Session>, CallFailure> {
        Ok(self
            .bindings
            .lock()
            .unwrap()
            .get(&(ref_kind.to_owned(), reference.to_owned()))
            .cloned())
    }

    async fn waiting_for(
        &self,
        agent: &str,
    ) -> Result<cortexkit_role_agent_data::waiting_for::WaitingForReply, CallFailure> {
        let waiting = self.waiting.lock().unwrap().clone();
        let reply = match waiting {
            Ok(Some(cut)) => {
                json!({"agent_id": agent, "waiting": true, "since_ms": 1, "cut_id": cut})
            }
            Ok(None) => json!({"agent_id": agent, "waiting": false}),
            Err(code) => return Err(failure(&code)),
        };
        super::remote::waiting_for(reply, agent)
    }

    async fn door(&self, method: &str, params: Value) -> Result<Value, CallFailure> {
        let handle = params["sessionRef"].as_str().unwrap_or_default().to_owned();
        let mut streams = self.streams.lock().unwrap();
        match method {
            // As Engram answers on a computer without cloud backup, where a
            // move between two computers of one hub must still go through.
            "session.offsets" => {
                let end = streams.get(&handle).map_or(0, |bytes| bytes.len());
                Ok(json!({"durableOffset": end, "cloudOffset": 0, "cloudBackup": false}))
            }
            "session.admit" => {
                let stream = streams.entry(handle).or_default();
                if params["fromOffset"].as_u64() != Some(stream.len() as u64) {
                    return Err(failure("offset_mismatch"));
                }
                let mut refuse = self.refuse_admit_at.lock().unwrap();
                if *refuse == Some(stream.len() as u64) {
                    *refuse = None;
                    return Err(failure("unavailable"));
                }
                stream.extend(payload::unhex(params["bytes"].as_str().unwrap()).unwrap());
                Ok(json!({"durableOffset": stream.len()}))
            }
            // An unbound read of a carried stream: the bytes and where they
            // end, without the cut's digest.
            "session.read" if params.get("cutId").is_none() => {
                if let Some(code) = self.refuse_unbound_read.lock().unwrap().clone() {
                    return Err(failure(&code));
                }
                let stream = streams.get(&handle).cloned().unwrap_or_default();
                let served = self
                    .tampered
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or(stream.clone());
                let from = params["fromOffset"].as_u64().unwrap() as usize;
                let limit = params["limit"].as_u64().unwrap() as usize;
                let end = (from + limit).min(served.len());
                Ok(json!({
                    "fromOffset": from,
                    "endOffset": end,
                    "streamEnd": stream.len(),
                    "bytes": payload::hex(&served[from..end]),
                }))
            }
            "session.read" => {
                assert!(params["cutId"].is_string(), "a receiver reads by cut");
                let Some(stream) = streams.get(&handle) else {
                    return Err(failure("cut_item_missing"));
                };
                let digest = payload::hex(&Sha256::digest(stream));
                let served = self
                    .tampered
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or(stream.clone());
                let from = params["fromOffset"].as_u64().unwrap() as usize;
                let limit = params["limit"].as_u64().unwrap() as usize;
                let end = (from + limit).min(served.len());
                Ok(json!({
                    "fromOffset": from,
                    "endOffset": end,
                    "streamEnd": stream.len(),
                    "digest": digest,
                    "bytes": payload::hex(&served[from..end]),
                }))
            }
            other => panic!("the door has no {other}"),
        }
    }
}

/// A participant over fresh stores in `dir`, with no move planned, for tests
/// of how requests reach it.
pub(crate) fn participant(dir: &ScratchDir) -> Arc<Moves> {
    let opened = opened(dir);
    let cuts = Arc::new(Cuts::open(opened.main.data_root()).unwrap());
    Arc::new(Moves::new(
        cuts,
        Arc::new(Fleet::default()),
        Arc::new(Histories::default()),
        Arc::new(Stores {
            display: opened.display.clone(),
            notices: opened.notices.clone(),
            store: opened.shared.clone(),
        }),
        tick,
    ))
}

/// One computer: its stores, and Occipital's participant over them.
struct Computer {
    _dir: ScratchDir,
    opened: Opened,
    cuts: Arc<Cuts>,
    moves: Moves,
}

fn computer(name: &str, fleet: &Arc<Fleet>) -> Computer {
    let dir = ScratchDir::new(name);
    let opened = opened(&dir);
    let cuts = Arc::new(Cuts::open(opened.main.data_root()).unwrap());
    let moves = Moves::new(
        cuts.clone(),
        fleet.clone(),
        Arc::new(Histories {
            display: Some(opened.display.clone()),
            fleet: Some(fleet.clone()),
        }),
        Arc::new(Stores {
            display: opened.display.clone(),
            notices: opened.notices.clone(),
            store: opened.shared.clone(),
        }),
        tick,
    );
    Computer {
        _dir: dir,
        opened,
        cuts,
        moves,
    }
}

fn entorhinal() -> Principal {
    Principal::Reserved {
        module_id: "entorhinal".into(),
    }
}

const AGENT: &str = "agent_0000000000000101";

fn cut_id(n: u8) -> String {
    format!("{n:032x}")
}

fn refs() -> Value {
    json!([{"ref_kind": "agent", "ref": AGENT}])
}

impl Computer {
    async fn call_as(
        &self,
        caller: Option<&Principal>,
        method: &str,
        params: Value,
    ) -> Result<Value, (String, Value)> {
        let body = serde_json::to_vec(&json!({"method": method, "params": params})).unwrap();
        match self.moves.serve(caller, &body).await {
            HandlerOutcome::Response(bytes) => {
                let mut reply: Value = serde_json::from_slice(&bytes).unwrap();
                Ok(reply["result"].take())
            }
            HandlerOutcome::Error { code, .. } => Err((code, Value::Null)),
            HandlerOutcome::ErrorWithDetail { code, detail, .. } => Err((code, detail)),
            HandlerOutcome::Streamed => panic!("an agent-data op never streams"),
        }
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, (String, Value)> {
        self.call_as(Some(&entorhinal()), method, params).await
    }

    async fn op(&self, method: &str, cut: &str) -> Result<Value, (String, Value)> {
        self.call(method, json!({"refs": refs(), "cutId": cut}))
            .await
    }

    fn files(&self) -> super::rows::Files<'_> {
        self.opened.files()
    }
}

fn session(name: &str) -> Session {
    Session {
        runner: "broca".into(),
        harness: "broca".into(),
        session: name.into(),
    }
}

/// Only Entorhinal is answered, before the request is read.
#[tokio::test]
async fn only_entorhinal_is_answered() {
    let fleet = Arc::new(Fleet::default());
    let here = computer("moves-caller", &fleet);
    for caller in [
        None,
        Some(Principal::Direct),
        Some(Principal::Reserved {
            module_id: "broca".into(),
        }),
    ] {
        let refused = here
            .call_as(caller.as_ref(), "agent_data.describe", json!({}))
            .await
            .unwrap_err();
        assert_eq!(refused.0, "caller_forbidden", "{caller:?}");
    }
    let described = here.call("agent_data.describe", json!({})).await.unwrap();
    assert_eq!(described["ref_kinds"], json!(["agent"]));
    assert_eq!(described["external"], false);
    assert_eq!(described["optional"], true);
    assert_eq!(described["archive"], true);
    assert_eq!(
        described["formats"],
        json!({"writes": {"agent": payload::FORMAT}, "reads": [payload::FORMAT]})
    );
    // A runner's session kind is never Occipital's to take.
    let refused = here
        .call(
            "agent_data.busy",
            json!({"refs": [{"ref_kind": "broca-session", "ref": "x"}]}),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.0, "invalid_request");
}

/// A whole move: the moved session's rows reach the receiver, sends to it are
/// held while it moves and refused naming the new computer once it has moved,
/// and the session that didn't move keeps its rows and its sends.
#[tokio::test]
async fn a_move_carries_the_moved_sessions_rows_and_holds_their_sends() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-source", &fleet);
    let receiver = computer("moves-receiver", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    seed(&source.files(), "stays", "broca", "stays-call");
    let cut = cut_id(1);
    fleet.moves(&cut, &[session("moved")]);
    let before = exported(&source.files(), "moved");

    let prepared = source.op("agent_data.prepare", &cut).await.unwrap();
    let item = &prepared["items"][0];
    assert_eq!(item["ref_kind"], "agent");
    assert_eq!(item["stream"], "reserved:occipital");
    assert_eq!(item["format"], payload::FORMAT);
    assert_eq!(prepared["items"].as_array().unwrap().len(), 1);
    assert_eq!(source.cuts.hold("moved"), Some(Hold::Moving));
    assert_eq!(source.cuts.hold("stays"), None);
    // A repeat answers the first reply.
    assert_eq!(
        source.op("agent_data.prepare", &cut).await.unwrap(),
        prepared
    );

    let exported_reply = source.op("agent_data.export", &cut).await.unwrap();
    assert_eq!(exported_reply["items"][0]["endOffset"], item["endOffset"]);

    let diverged = receiver.op("agent_data.diverged", &cut).await.unwrap();
    assert_eq!(diverged, json!({"refs": [{"state": "at_cut"}]}));
    let imported = receiver.op("agent_data.import", &cut).await.unwrap();
    assert_eq!(imported["items"][0]["digest"], item["digest"]);
    // Nothing is live before activation.
    assert!(exported(&receiver.files(), "moved").is_empty());
    assert_eq!(
        receiver.op("agent_data.activate", &cut).await.unwrap(),
        json!({})
    );
    assert_eq!(exported(&receiver.files(), "moved"), before);
    assert_eq!(
        receiver.op("agent_data.status", &cut).await.unwrap(),
        json!({"step": "activated"})
    );

    // A malformed box id is refused before anything changes.
    let malformed = source
        .call(
            "agent_data.release",
            json!({"refs": refs(), "cutId": cut, "holder": "author-b", "holderBox": "B0X"}),
        )
        .await
        .unwrap_err();
    assert_eq!(malformed.0, "invalid_request");
    let release = json!({"refs": refs(), "cutId": cut, "holder": "author-b",
        "holderBox": HOLDER_BOX});
    let released = source
        .call("agent_data.release", release.clone())
        .await
        .unwrap();
    assert_eq!(released, json!({"enforced": true}));
    assert_eq!(
        source.call("agent_data.release", release).await.unwrap(),
        released
    );
    // The waiting sends are the receiver's to follow now; the display rows
    // stay here for a move back.
    let left: Vec<String> = exported(&source.files(), "moved")
        .into_iter()
        .map(|(table, _)| table)
        .collect();
    assert!(
        !left
            .iter()
            .any(|t| ["queued_sends", "send_waits", "send_words"].contains(&t.as_str())),
        "{left:?}"
    );
    assert_eq!(left.len(), super::rows::TABLES.len() - 3);
    assert_eq!(
        exported(&source.files(), "stays").len(),
        super::rows::TABLES.len()
    );
    // A refused send names the new computer by its box id, never by the
    // `holder` pseudonym.
    assert_eq!(
        source.cuts.hold("moved"),
        Some(Hold::Elsewhere {
            holder: HOLDER_BOX.into()
        })
    );
    let refusal = refusal(&source.cuts.hold("moved").unwrap());
    assert_eq!(refusal.code, SESSION_HELD_ELSEWHERE);
    assert_eq!(refusal.detail, Some(json!({"holder": HOLDER_BOX})));
    // A release naming another holder, or adding, dropping or changing the
    // box id, is another request.
    for other in [
        json!({"holder": "author-c", "holderBox": HOLDER_BOX}),
        json!({"holder": "author-b"}),
        json!({"holder": "author-b", "holderBox": "fedcba9876543210fedcba9876543210"}),
    ] {
        let mut request = json!({"refs": refs(), "cutId": cut});
        request
            .as_object_mut()
            .unwrap()
            .extend(other.as_object().unwrap().clone());
        let refused = source
            .call("agent_data.release", request)
            .await
            .unwrap_err();
        assert_eq!(refused.0, "id_reused", "{other}");
    }
}

/// An agent worked on its own since an app last opened its chat, so nothing
/// here says yet whose its newest call is. The move reads the chat and takes
/// the call's records along.
#[tokio::test]
async fn a_move_carries_the_records_of_calls_no_app_read() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-unread", &fleet);
    let receiver = computer("moves-unread-receiver", &fleet);
    seed(&source.files(), "moved", "broca", "unread-call");
    let whole = exported(&source.files(), "moved");
    let pin = unread(&source, "unread-call");
    assert!(exported(&source.files(), "moved").len() < whole.len());
    fleet.calls.lock().unwrap().insert(
        "moved".into(),
        vec![("broca".into(), "unread-call".into(), pin)],
    );
    let cut = cut_id(1);
    fleet.moves(&cut, &[session("moved")]);
    source.op("agent_data.prepare", &cut).await.unwrap();
    receiver.op("agent_data.import", &cut).await.unwrap();
    receiver.op("agent_data.activate", &cut).await.unwrap();
    let tables = |rows: &[(String, Vec<rusqlite::types::Value>)]| {
        rows.iter()
            .map(|(table, _)| table.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        tables(&exported(&receiver.files(), "moved")),
        tables(&whole)
    );
}

/// A runner that can't answer now holds the move up before anything stands
/// still, and the driver asks again. One that never can doesn't stop it: the
/// agent moves without the records nothing says are its own.
#[tokio::test]
async fn a_history_that_cannot_be_read_holds_a_move_up_only_so_often() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-unreadable", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let cut = cut_id(1);
    fleet.moves(&cut, &[session("moved")]);
    *fleet.refuse_history.lock().unwrap() = vec!["provider_unavailable"; 50];
    for _ in 1..READ_TRIES {
        let refused = source.op("agent_data.prepare", &cut).await.unwrap_err();
        assert_eq!(refused.0, "unavailable");
        assert_eq!(source.cuts.hold("moved"), None);
    }
    source.op("agent_data.prepare", &cut).await.unwrap();
    assert_eq!(source.cuts.hold("moved"), Some(Hold::Moving));

    // A chat that isn't this module's to read never holds a move up.
    let other = cut_id(2);
    let elsewhere = computer("moves-not-readable", &fleet);
    fleet.moves(&other, &[session("moved")]);
    *fleet.refuse_history.lock().unwrap() = vec!["chat_not_readable"; 2];
    elsewhere.op("agent_data.prepare", &other).await.unwrap();
}

/// A very long chat takes longer to read than Entorhinal waits for an answer.
/// It is told so in time, the reading goes on meanwhile, and nothing stands
/// still until it is done.
#[tokio::test(start_paused = true)]
async fn a_long_chat_is_read_on_while_the_driver_asks_again() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-long-chat", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let cut = cut_id(1);
    fleet.moves(&cut, &[session("moved")]);
    *fleet.history_takes.lock().unwrap() = std::time::Duration::from_secs(40);
    let refused = source.op("agent_data.prepare", &cut).await.unwrap_err();
    assert_eq!(refused.0, "unavailable");
    assert_eq!(source.cuts.hold("moved"), None);
    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    source.op("agent_data.prepare", &cut).await.unwrap();
    assert_eq!(source.cuts.hold("moved"), Some(Hold::Moving));
}

/// Forget whose `call` is, as if no app had read it. Answers its pin.
fn unread(computer: &Computer, call: &str) -> String {
    computer
        .files()
        .records
        .with_conn_fenced(|tx| {
            let pin = tx.query_row(
                "SELECT pin FROM display_call_pins WHERE call_key = ?1",
                [call],
                |row| row.get(0),
            )?;
            tx.execute("DELETE FROM display_call_pins WHERE call_key = ?1", [call])?;
            Ok(pin)
        })
        .unwrap()
}

/// The new computer's box id, as the driver names it in a release.
const HOLDER_BOX: &str = "0123456789abcdef0123456789abcdef";

/// The archive id, as the driver names it in a release to an archive file.
const ARCHIVE: &str = "00112233445566778899aabbccddeeff";

/// Archiving: the release names an archive file, sends are refused naming it,
/// and a repeat naming another destination is refused. Bringing the agent back
/// on the computer that archived it reads the stream the archiving cut wrote,
/// under the restore's own cut, puts back what the release dropped and lifts
/// the hold. A restore given up after import changes nothing. On a computer
/// that never held the agent it's a plain import.
#[tokio::test]
async fn an_archive_holds_sends_and_a_restore_brings_the_rows_back() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-archive-source", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let archived = cut_id(20);
    fleet.moves(&archived, &[session("moved")]);
    let before = exported(&source.files(), "moved");
    let prepared = source.op("agent_data.prepare", &archived).await.unwrap();
    source.op("agent_data.export", &archived).await.unwrap();
    let release = json!({"refs": refs(), "cutId": archived, "archive": ARCHIVE});
    for _ in 0..2 {
        assert_eq!(
            source
                .call("agent_data.release", release.clone())
                .await
                .unwrap(),
            json!({"enforced": true})
        );
    }
    let held = Hold::Archived {
        archive: ARCHIVE.into(),
    };
    assert_eq!(source.cuts.hold("moved"), Some(held.clone()));
    let refused = refusal(&held);
    assert_eq!(refused.code, SESSION_HELD_ELSEWHERE);
    assert_eq!(refused.message, "this chat's agent is archived");
    assert_eq!(refused.detail, Some(json!({"archive": ARCHIVE})));
    for other in [
        json!({"archive": "fedcba9876543210fedcba9876543210"}),
        json!({"holder": "author-b", "holderBox": HOLDER_BOX}),
    ] {
        let mut request = json!({"refs": refs(), "cutId": archived});
        request
            .as_object_mut()
            .unwrap()
            .extend(other.as_object().unwrap().clone());
        let refused = source
            .call("agent_data.release", request)
            .await
            .unwrap_err();
        assert_eq!(refused.0, "id_reused", "{other}");
    }
    let archived_rows = exported(&source.files(), "moved");
    assert_ne!(archived_rows, before, "the release drops the waiting sends");

    let from_archive = |cut: &str| json!({"refs": refs(), "cutId": cut, "sourceCutId": archived});
    // `sourceCutId` belongs to import, activate and abort only.
    for method in ["agent_data.prepare", "agent_data.diverged"] {
        let refused = source
            .call(method, from_archive(&cut_id(21)))
            .await
            .unwrap_err();
        assert_eq!(refused.0, "invalid_request", "{method}");
    }

    let given_up = cut_id(22);
    assert_eq!(
        source.op("agent_data.diverged", &given_up).await.unwrap(),
        json!({"refs": [{"state": "at_cut"}]})
    );
    source
        .call("agent_data.import", from_archive(&given_up))
        .await
        .unwrap();
    source
        .call("agent_data.abort", from_archive(&given_up))
        .await
        .unwrap();
    assert_eq!(exported(&source.files(), "moved"), archived_rows);
    assert_eq!(source.cuts.hold("moved"), Some(held));

    let restore = cut_id(23);
    let imported = source
        .call("agent_data.import", from_archive(&restore))
        .await
        .unwrap();
    assert_eq!(
        imported["items"][0]["digest"],
        prepared["items"][0]["digest"]
    );
    for _ in 0..2 {
        source
            .call("agent_data.activate", from_archive(&restore))
            .await
            .unwrap();
    }
    assert_eq!(exported(&source.files(), "moved"), before);
    assert_eq!(source.cuts.hold("moved"), None);

    let other = computer("moves-archive-other", &fleet);
    let elsewhere = cut_id(24);
    other
        .call("agent_data.import", from_archive(&elsewhere))
        .await
        .unwrap();
    other
        .call("agent_data.activate", from_archive(&elsewhere))
        .await
        .unwrap();
    assert_eq!(exported(&other.files(), "moved"), before);
}

/// A release without a box id names no computer to a refused send: the
/// `holder` pseudonym is never shown.
#[tokio::test]
async fn a_release_without_a_box_id_names_no_computer() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-unnamed-source", &fleet);
    let receiver = computer("moves-unnamed-receiver", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let cut = cut_id(9);
    fleet.moves(&cut, &[session("moved")]);
    source.op("agent_data.prepare", &cut).await.unwrap();
    source.op("agent_data.export", &cut).await.unwrap();
    receiver.op("agent_data.import", &cut).await.unwrap();
    receiver.op("agent_data.activate", &cut).await.unwrap();
    source
        .call(
            "agent_data.release",
            json!({"refs": refs(), "cutId": cut, "holder": "author-b"}),
        )
        .await
        .unwrap();
    let refusal = refusal(&source.cuts.hold("moved").unwrap());
    assert_eq!(refusal.code, SESSION_HELD_ELSEWHERE);
    assert_eq!(refusal.detail, None);
}

/// An agent with no rows here carries no stream: its cut has no item of
/// Occipital's, and the receiver imports nothing, so a computer without
/// Occipital doesn't block its move.
#[tokio::test]
async fn an_agent_with_no_rows_carries_nothing() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-empty-source", &fleet);
    let receiver = computer("moves-empty-receiver", &fleet);
    let cut = cut_id(2);
    fleet.moves(&cut, &[session("quiet")]);
    let prepared = source.op("agent_data.prepare", &cut).await.unwrap();
    assert_eq!(prepared, json!({"items": [], "external": []}));
    // Its sends are held all the same, so none lands after the cut.
    assert_eq!(source.cuts.hold("quiet"), Some(Hold::Moving));
    assert_eq!(
        source.op("agent_data.export", &cut).await.unwrap(),
        json!({"items": []})
    );
    assert_eq!(
        receiver.op("agent_data.import", &cut).await.unwrap(),
        json!({"items": []})
    );
    assert_eq!(
        receiver.op("agent_data.activate", &cut).await.unwrap(),
        json!({})
    );
}

/// Aborting lifts the source's hold; an abort of a cut never seen records it,
/// so a late prepare is refused; an abort after release is refused.
#[tokio::test]
async fn abort_lifts_the_hold_and_closes_the_cut() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-abort", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let cut = cut_id(3);
    fleet.moves(&cut, &[session("moved")]);
    source.op("agent_data.prepare", &cut).await.unwrap();
    assert_eq!(source.cuts.hold("moved"), Some(Hold::Moving));
    assert_eq!(
        source.op("agent_data.abort", &cut).await.unwrap(),
        json!({})
    );
    assert_eq!(source.cuts.hold("moved"), None);
    assert_eq!(
        exported(&source.files(), "moved").len(),
        super::rows::TABLES.len()
    );

    let unseen = cut_id(4);
    fleet.moves(&unseen, &[session("moved")]);
    assert_eq!(
        source.op("agent_data.abort", &unseen).await.unwrap(),
        json!({})
    );
    let refused = source.op("agent_data.prepare", &unseen).await.unwrap_err();
    assert_eq!(refused.0, "invalid_state");
    assert_eq!(refused.1["step"], "aborted");
}

/// The agent coming back here lifts the hold its move away left, even for a
/// session the incoming stream holds no rows for.
#[tokio::test]
async fn a_move_back_lifts_the_hold() {
    let fleet = Arc::new(Fleet::default());
    let mut home = computer("moves-home", &fleet);
    let away = computer("moves-away", &fleet);
    seed(&home.files(), "moved", "broca", "moved-call");
    let out = cut_id(5);
    fleet.moves(&out, &[session("moved"), session("quiet")]);
    for op in ["agent_data.prepare", "agent_data.export"] {
        home.op(op, &out).await.unwrap();
    }
    away.op("agent_data.import", &out).await.unwrap();
    away.op("agent_data.activate", &out).await.unwrap();
    home.call(
        "agent_data.release",
        json!({"refs": refs(), "cutId": out, "holder": "author-b"}),
    )
    .await
    .unwrap();
    assert!(matches!(
        home.cuts.hold("quiet"),
        Some(Hold::Elsewhere { .. })
    ));

    let back = cut_id(6);
    fleet.moves(&back, &[session("moved"), session("quiet")]);
    for op in ["agent_data.prepare", "agent_data.export"] {
        away.op(op, &back).await.unwrap();
    }
    home.moves.clock = || 0;
    home.op("agent_data.import", &back).await.unwrap();
    home.op("agent_data.activate", &back).await.unwrap();
    assert_eq!(home.cuts.hold("moved"), None);
    assert_eq!(home.cuts.hold("quiet"), None);
    assert_eq!(
        exported(&home.files(), "moved").len(),
        super::rows::TABLES.len()
    );
}

/// A stream longer than one admission goes through the door in pieces; when
/// one is refused, `prepare` is refused and its repeat carries on from where
/// the door's copy ends, so the receiver reads the whole stream once.
#[tokio::test]
async fn a_long_stream_goes_in_pieces_and_resumes() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-long-source", &fleet);
    let receiver = computer("moves-long-receiver", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let big = vec![b'x'; 3 * DOOR_CHUNK as usize / 2];
    source
        .files()
        .details
        .with_conn_fenced(|tx| {
            tx.execute(
                "INSERT INTO display_writes (key, writer, runner, call_key, kind, schema_pin, body, stored_at_ms)
                 SELECT key || X'00', writer, runner, call_key, 'detail', schema_pin, ?1, stored_at_ms
                 FROM display_writes",
                [&big],
            )
        })
        .unwrap();
    let cut = cut_id(8);
    fleet.moves(&cut, &[session("moved")]);
    *fleet.refuse_admit_at.lock().unwrap() = Some(DOOR_CHUNK);
    let refused = source.op("agent_data.prepare", &cut).await.unwrap_err();
    assert_eq!(refused.0, "unavailable");
    assert_eq!(source.cuts.hold("moved"), Some(Hold::Moving));
    let prepared = source.op("agent_data.prepare", &cut).await.unwrap();
    let end = prepared["items"][0]["endOffset"].as_u64().unwrap();
    assert!(end > 2 * DOOR_CHUNK, "{end}");
    assert_eq!(
        fleet.streams.lock().unwrap().values().next().unwrap().len() as u64,
        end
    );
    source.op("agent_data.export", &cut).await.unwrap();
    receiver.op("agent_data.import", &cut).await.unwrap();
    receiver.op("agent_data.activate", &cut).await.unwrap();
    assert_eq!(
        exported(&receiver.files(), "moved"),
        exported(&source.files(), "moved")
    );
}

/// A stream whose bytes don't hash to the cut's digest is never imported.
#[tokio::test]
async fn a_changed_stream_is_refused() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-tamper-source", &fleet);
    let receiver = computer("moves-tamper-receiver", &fleet);
    seed(&source.files(), "moved", "broca", "moved-call");
    let cut = cut_id(7);
    fleet.moves(&cut, &[session("moved")]);
    source.op("agent_data.prepare", &cut).await.unwrap();
    let mut bytes = fleet
        .streams
        .lock()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    let last = bytes.len() - 2;
    bytes[last] ^= 1;
    *fleet.tampered.lock().unwrap() = Some(bytes);
    let refused = receiver.op("agent_data.import", &cut).await.unwrap_err();
    assert_eq!(refused.0, "digest_mismatch");
    assert_eq!(
        receiver.op("agent_data.status", &cut).await.unwrap()["step"],
        "none"
    );
}

/// A stream in a format this build doesn't read is refused as needing an
/// upgrade, decided from its first line.
#[test]
fn another_format_is_an_upgrade() {
    let stream = b"{\"agent\":\"a\",\"format\":\"occipital-chat-display/v9\"}\n";
    let dir = ScratchDir::new("moves-format");
    let path = dir.path().join("stream");
    std::fs::write(&path, stream).unwrap();
    let refused = read_stream(&path).err().unwrap();
    assert_eq!(refused.code, "incompatible_version");
    assert_eq!(
        refused.detail,
        Some(json!({"found": "occipital-chat-display/v9", "required": payload::FORMAT}))
    );
}

/// One request and its answer, as Entorhinal sends and reads it.
fn exchange(principal: &Principal, method: &str, params: Value, outcome: HandlerOutcome) -> Value {
    let reply = match outcome {
        HandlerOutcome::Response(bytes) => serde_json::from_slice(&bytes).unwrap(),
        HandlerOutcome::Error { code, message } => {
            json!({"code": code, "message": message, "detail": null})
        }
        HandlerOutcome::ErrorWithDetail {
            code,
            message,
            detail,
        } => json!({"code": code, "message": message, "detail": detail}),
        HandlerOutcome::Streamed => panic!("an agent-data op never streams"),
    };
    json!({
        "op": method,
        "principal": principal,
        "request": {"method": method, "params": params},
        "reply": reply,
    })
}

impl Computer {
    async fn record(&self, principal: &Principal, method: &str, params: Value) -> Value {
        let body = serde_json::to_vec(&json!({"method": method, "params": params})).unwrap();
        let outcome = self.moves.serve(Some(principal), &body).await;
        exchange(principal, method, params, outcome)
    }
}

/// The participant's samples, `test-vectors/agent-data-v5/`: one move of an
/// agent with display rows, as Entorhinal's driver sees it on each computer,
/// an archive of it and its restore on another computer, carried imports of
/// its rows (late, and inside a later move), plus the refusals a driver must
/// place. Run with
/// `OCCIPITAL_BLESS_VECTORS=1` to rewrite them; without it this fails when a
/// reply's bytes would change.
#[tokio::test]
async fn the_participant_samples_are_what_it_serves() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-samples-source", &fleet);
    let receiver = computer("moves-samples-receiver", &fleet);
    seed(&source.files(), "ses_moved", "broca", "moved-call");
    seed(&source.files(), "ses_stays", "broca", "stays-call");
    let cut = cut_id(9);
    fleet.moves(&cut, &[session("ses_moved")]);
    let ento = entorhinal();
    let at_cut = || json!({"refs": refs(), "cutId": cut});

    let mut files: Vec<(&str, Vec<Value>)> = Vec::new();
    files.push((
        "source.json",
        vec![
            source.record(&ento, "agent_data.describe", json!({})).await,
            source
                .record(&ento, "agent_data.busy", json!({"refs": refs()}))
                .await,
            source.record(&ento, "agent_data.prepare", at_cut()).await,
            source.record(&ento, "agent_data.export", at_cut()).await,
            source.record(&ento, "agent_data.status", at_cut()).await,
        ],
    ));
    files.push((
        "receiver.json",
        vec![
            receiver
                .record(&ento, "agent_data.diverged", at_cut())
                .await,
            receiver.record(&ento, "agent_data.import", at_cut()).await,
            receiver
                .record(&ento, "agent_data.activate", at_cut())
                .await,
            receiver.record(&ento, "agent_data.status", at_cut()).await,
        ],
    ));
    files.push((
        "release.json",
        vec![
            source
                .record(
                    &ento,
                    "agent_data.release",
                    json!({"refs": refs(), "cutId": cut, "holder": "author-b"}),
                )
                .await,
        ],
    ));
    let empty = cut_id(10);
    fleet.moves(&empty, &[session("ses_quiet")]);
    files.push((
        "empty-agent.json",
        vec![
            source
                .record(
                    &ento,
                    "agent_data.prepare",
                    json!({"refs": refs(), "cutId": empty}),
                )
                .await,
            receiver
                .record(
                    &ento,
                    "agent_data.import",
                    json!({"refs": refs(), "cutId": empty}),
                )
                .await,
        ],
    ));
    let broca = Principal::Reserved {
        module_id: "broca".into(),
    };
    let unseen = cut_id(11);
    files.push((
        "refusals.json",
        vec![
            source
                .record(&broca, "agent_data.describe", json!({}))
                .await,
            source
                .record(
                    &ento,
                    "agent_data.busy",
                    json!({"refs": [{"ref_kind": "broca-session", "ref": "ses_moved"}]}),
                )
                .await,
            source
                .record(
                    &ento,
                    "agent_data.export",
                    json!({"refs": refs(), "cutId": unseen}),
                )
                .await,
            source
                .record(
                    &ento,
                    "agent_data.release",
                    json!({"refs": refs(), "cutId": cut, "holder": "author-c"}),
                )
                .await,
        ],
    ));

    let archiving = computer("moves-samples-archiving", &fleet);
    let restoring = computer("moves-samples-restoring", &fleet);
    seed(&archiving.files(), "ses_archived", "broca", "archived-call");
    let archived = cut_id(12);
    fleet.moves(&archived, &[session("ses_archived")]);
    let at_archive = || json!({"refs": refs(), "cutId": archived});
    archiving
        .record(&ento, "agent_data.prepare", at_archive())
        .await;
    archiving
        .record(&ento, "agent_data.export", at_archive())
        .await;
    let release = json!({"refs": refs(), "cutId": archived, "archive": ARCHIVE});
    files.push((
        "archive.json",
        vec![
            archiving
                .record(&ento, "agent_data.release", release.clone())
                .await,
            archiving
                .record(&ento, "agent_data.status", at_archive())
                .await,
            archiving
                .record(
                    &ento,
                    "agent_data.release",
                    json!({"refs": refs(), "cutId": archived, "holder": "author-b"}),
                )
                .await,
        ],
    ));
    let restore = cut_id(13);
    let from_archive = || json!({"refs": refs(), "cutId": restore, "sourceCutId": archived});
    files.push((
        "restore.json",
        vec![
            restoring
                .record(
                    &ento,
                    "agent_data.diverged",
                    json!({"refs": refs(), "cutId": restore}),
                )
                .await,
            restoring
                .record(&ento, "agent_data.import", from_archive())
                .await,
            restoring
                .record(&ento, "agent_data.activate", from_archive())
                .await,
            restoring
                .record(
                    &ento,
                    "agent_data.status",
                    json!({"refs": refs(), "cutId": restore}),
                )
                .await,
            restoring
                .record(&ento, "agent_data.prepare", from_archive())
                .await,
        ],
    ));

    // Carried (agent-data §7.11): the agent's rows from `cut` waited on a
    // computer where Occipital wasn't installed. Once it is, the driver
    // imports them late under that cut; on another computer the agent's next
    // move carries them.
    let stream = {
        let prepared = source.op("agent_data.prepare", &cut).await.unwrap();
        let item = &prepared["items"][0];
        json!({"sessionRef": item["sessionRef"], "floor": 0,
            "end": item["endOffset"], "digest": item["digest"]})
    };
    let carried =
        |kind: &str, stream: &Value| json!({"kind": kind, "agent_id": AGENT, "streams": [stream]});
    let late = computer("moves-samples-late", &fleet);
    let late_import = json!({"refs": refs(), "cutId": cut, "carried": carried("late", &stream)});
    *fleet.waiting.lock().unwrap() = Ok(Some(cut.clone()));
    let onward = computer("moves-samples-onward", &fleet);
    let moved_on = cut_id(14);
    let carried_move =
        json!({"refs": refs(), "cutId": moved_on, "carried": carried("move", &stream)});
    files.push((
        "carried.json",
        vec![
            late.record(&ento, "agent_data.describe", json!({})).await,
            late.record(&ento, "agent_data.import", late_import.clone())
                .await,
            late.record(&ento, "agent_data.activate", late_import.clone())
                .await,
            late.record(&ento, "agent_data.status", at_cut()).await,
            onward
                .record(&ento, "agent_data.diverged", carried_move.clone())
                .await,
            onward
                .record(&ento, "agent_data.import", carried_move.clone())
                .await,
            onward
                .record(&ento, "agent_data.activate", carried_move.clone())
                .await,
        ],
    ));
    let refusing = computer("moves-samples-carried-refusals", &fleet);
    let mut trimmed = stream.clone();
    trimmed["floor"] = json!(9);
    let stale = cut_id(15);
    fleet.moves(&stale, &[session("ses_stale")]);
    let mut refusals =
        vec![refusing
        .record(
            &ento,
            "agent_data.import",
            json!({"refs": refs(), "cutId": moved_on, "carried": carried("move", &trimmed)}),
        )
        .await];
    *fleet.waiting.lock().unwrap() = Ok(None);
    refusals.push(
        refusing
            .record(&ento, "agent_data.import", late_import.clone())
            .await,
    );
    refusals.push(
        onward
            .record(
                &ento,
                "agent_data.activate",
                json!({"refs": refs(), "cutId": moved_on}),
            )
            .await,
    );
    *fleet.waiting.lock().unwrap() = Ok(Some(cut.clone()));
    refusals.push(
        refusing
            .record(
                &ento,
                "agent_data.prepare",
                json!({"refs": refs(), "cutId": stale}),
            )
            .await,
    );
    files.push(("carried-refusals.json", refusals));

    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test-vectors/agent-data-v5");
    let bless = std::env::var_os("OCCIPITAL_BLESS_VECTORS").is_some();
    let mut sums = String::new();
    for (name, cases) in &files {
        let mut bytes = serde_json::to_vec_pretty(cases).unwrap();
        bytes.push(b'\n');
        sums.push_str(&format!(
            "{}  {name}\n",
            payload::hex(&Sha256::digest(&bytes))
        ));
        let path = folder.join(name);
        if bless {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(&path, &bytes).unwrap();
        } else {
            assert_eq!(
                std::fs::read(&path).unwrap_or_default(),
                bytes,
                "{name} changed; rerun with OCCIPITAL_BLESS_VECTORS=1"
            );
        }
    }
    let sums_path = folder.join("SHA256SUMS");
    if bless {
        std::fs::write(&sums_path, &sums).unwrap();
    } else {
        assert_eq!(
            std::fs::read_to_string(&sums_path).unwrap_or_default(),
            sums
        );
    }
}

#[tokio::test]
async fn release_preserves_waiting_sends_written_after_export() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-late-send", &fleet);
    seed(&source.files(), "moved", "broca", "call");
    let cut = cut_id(1);
    fleet.moves(&cut, &[session("moved")]);
    source.op("agent_data.prepare", &cut).await.unwrap();
    source.op("agent_data.export", &cut).await.unwrap();
    source.files().store.with_conn_fenced(|tx| tx.execute("INSERT INTO harness_app_send_queue (session,client_message_id,harness,send_id,accepted_at,state) VALUES ('moved','late','broca','late',8,'queued')", [])).unwrap();
    source
        .call(
            "agent_data.release",
            json!({"refs": refs(), "cutId": cut, "holder":"author-b"}),
        )
        .await
        .unwrap();
    let left = exported(&source.files(), "moved");
    assert_eq!(
        left.iter()
            .filter(|(t, _)| t == "queued_sends")
            .map(|(_, row)| &row[1])
            .collect::<Vec<_>>(),
        [&rusqlite::types::Value::Text("late".into())]
    );
}

#[tokio::test]
async fn partial_activation_refuses_abort_and_can_finish_after_restart() {
    let fleet = Arc::new(Fleet::default());
    let src = computer("moves-partial-src", &fleet);
    let mut dst = computer("moves-partial-dst", &fleet);
    let cut = cut_id(1);
    seed(&src.files(), "s", "broca", "c");
    fleet.moves(&cut, &[session("s")]);
    src.op("agent_data.prepare", &cut).await.unwrap();
    dst.op("agent_data.import", &cut).await.unwrap();
    dst.files().details.with_conn_fenced(|tx| tx.execute_batch("CREATE TRIGGER stop BEFORE INSERT ON display_writes BEGIN SELECT RAISE(ABORT,'busy'); END")).unwrap();
    dst.op("agent_data.activate", &cut).await.unwrap_err();
    assert_eq!(
        dst.opened
            .display
            .call_pin("broca", "c")
            .unwrap()
            .unwrap()
            .0,
        "s"
    );
    dst.moves.cuts = Arc::new(Cuts::open(dst.opened.main.data_root()).unwrap());
    assert_eq!(
        dst.op("agent_data.status", &cut).await.unwrap()["step"],
        "imported"
    );
    assert_eq!(
        dst.op("agent_data.abort", &cut).await.unwrap_err().0,
        "invalid_state"
    );
    dst.files()
        .details
        .with_conn_fenced(|tx| tx.execute_batch("DROP TRIGGER stop"))
        .unwrap();
    dst.op("agent_data.activate", &cut).await.unwrap();
    assert_eq!(exported(&src.files(), "s"), exported(&dst.files(), "s"));
}

#[tokio::test(start_paused = true)]
async fn a_slow_prepare_does_not_block_status_or_other_agents() {
    let fleet = Arc::new(Fleet::default());
    let source = computer("moves-independent", &fleet);
    let cut = cut_id(1);
    let other = cut_id(2);
    fleet.moves(&cut, &[]);
    fleet.moves(&other, &[]);
    *fleet.paused_cut.lock().unwrap() = Some(cut.clone());
    let pending = source.op("agent_data.prepare", &cut);
    tokio::pin!(pending);
    assert!(futures_util::poll!(&mut pending).is_pending());
    let quick = std::time::Duration::from_secs(1);
    tokio::time::timeout(quick, source.op("agent_data.status", &cut))
        .await
        .unwrap()
        .unwrap();
    let same = source.op("agent_data.prepare", &other);
    tokio::pin!(same);
    assert!(futures_util::poll!(&mut same).is_pending());
    let unrelated = cut_id(3);
    fleet.moves(&unrelated, &[]);
    let params =
        json!({"refs":[{"ref_kind":"agent","ref":"agent_0000000000000102"}],"cutId":unrelated});
    tokio::time::timeout(quick, source.call("agent_data.prepare", params))
        .await
        .unwrap()
        .unwrap();
    fleet.resume.notify_one();
    pending.await.unwrap();
    same.await.unwrap();
}

/// A door read refused by Engram's recorded codes (`engram-session-door-v1.2`):
/// a cut the door doesn't know yet, or whose stream the receiver hasn't
/// imported, is retried, as the door being down is; one that was aborted or
/// released, or a range this computer no longer holds, ends the import.
#[test]
fn a_refused_door_read_is_retried_only_while_the_cut_may_still_arrive() {
    let recorded = |name: &str| {
        let sample = std::fs::read(format!(
            "{}/tests/data/engram-session-door-v1.2/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let sample: Value = serde_json::from_slice(&sample).unwrap();
        assert_eq!(sample["request"]["method"], "session.read", "{name}");
        sample["reply"]["code"].as_str().unwrap().to_owned()
    };
    for (code, expected) in [
        ("unavailable".to_owned(), "cut_not_ready"),
        (recorded("read-cut-not-published"), "cut_not_ready"),
        (recorded("read-cut-import-pending"), "cut_not_ready"),
        (recorded("read-cut-takeover-closed"), "participant_failed"),
        (recorded("read-cut-closed-released"), "participant_failed"),
        (recorded("read-cut-closed-aborted"), "participant_failed"),
        (
            recorded("read-cut-closed-source-aborted"),
            "participant_failed",
        ),
        (recorded("read-cut-range-not-local"), "participant_failed"),
        ("not_found".to_owned(), "participant_failed"),
        ("busy".to_owned(), "unavailable"),
        ("restore_recovery_pending".to_owned(), "participant_failed"),
    ] {
        let refused = super::read_refused(failure(&code));
        assert_eq!(refused.code, expected, "{code}");
        if expected == "participant_failed" {
            assert_eq!(refused.detail, Some(json!({"reason": code})), "{code}");
        }
    }
    let lost = CallFailure {
        code: None,
        message: "route closed".into(),
    };
    assert_eq!(super::read_refused(lost).code, "unavailable");
}

/// A refused door write ends the move only on the contract's stop codes: a
/// write the door can never take, or a door waiting for a person to repair a
/// restore it was recovering. Its retry codes, and any other, are retried.
#[test]
fn a_refused_door_write_stops_the_move_only_on_the_contract_s_stop_codes() {
    for (code, expected) in [
        ("record_too_large", "participant_failed"),
        ("invalid_request", "participant_failed"),
        ("restore_recovery_pending", "participant_failed"),
        ("lease_acquiring", "unavailable"),
        ("busy", "unavailable"),
        ("unavailable", "unavailable"),
    ] {
        let refused = super::write_refused(failure(code));
        assert_eq!(refused.code, expected, "{code}");
        if expected == "participant_failed" {
            assert_eq!(refused.detail, Some(json!({"reason": code})), "{code}");
        }
    }
}

mod admitted;
mod carried;
