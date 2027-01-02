//! Keeping each call's pin as its runner stored it, while pages are built.
//!
//! An app asks for a call's records by its call key, and the join needs the
//! call's pin from the runner (tool-display §6), never from the app or the
//! write. The app holds a call key only because a page carried it, and every
//! page is built here from the runner's read, so building the page is where
//! the pin is learned. It's kept in the display store, since the app may ask
//! about a chat it cached long before this process started.
//!
//! A call is filed under the runner that minted its key: the page's runner,
//! or for a call moved here from another runner with its history, the one
//! its `call_carrier` names. Providers wrote its records under that runner,
//! so the join finds them there. A call seen in another session follows it,
//! as when another runner imports the chat and gives it a new session id.
//!
//! Page building never waits on this: sightings go to a task through a
//! bounded queue, and one that doesn't fit is dropped. A dropped call is kept
//! the next time a page carrying it is built.
//!
//! Page building also reads prefrontal's message record for each `say` call
//! here, since only the store holds it and a message is drawn from it in the
//! page itself (`occipital_app_reader::say`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use occipital_app_reader::tool_times::CallIdentity;
use tokio::sync::{mpsc, oneshot};

use crate::key_digest::{key_digest, KeyDigest};

use super::store::{now_ms, DisplayStore};
use super::views::Fetcher;

/// How many pages' sightings wait to be kept before more are dropped.
const QUEUE: usize = 256;

/// How many calls are remembered as already kept, so a page read again and
/// again costs no store write. Past this the memory starts over.
const REMEMBERED: usize = 100_000;

/// How long a reader waits for the calls it reported to be kept.
const KEEP_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The calls one built page carries: its session, and each call's minting
/// runner, key and pin, if the page names one.
struct Sighting {
    session: String,
    calls: Vec<(String, String, Option<String>)>,
    /// Told once this and everything reported before it is kept.
    kept: Option<oneshot::Sender<()>>,
}

/// Where page building reports calls, once the display store is open.
pub type CallPinSlot = Arc<OnceLock<CallPins>>;

pub struct CallPins {
    queue: mpsc::Sender<Sighting>,
    /// The display store, also read while a page is built for the message
    /// records of its `say` calls ([`CallPins::message_record`]).
    store: Arc<DisplayStore>,
    /// How many reports aren't dealt with yet.
    waiting: Arc<AtomicUsize>,
    /// Last session queued for each (minting runner, call key).
    kept: Arc<Mutex<HashMap<KeyDigest, KeyDigest>>>,
}

/// What a call is remembered as. One seen without its pin is another entry
/// than the same call with it, which still has to be kept.
fn memory((minted_by, call_key, pin): &(String, String, Option<String>)) -> KeyDigest {
    match pin {
        Some(_) => key_digest(&[minted_by, call_key]),
        None => key_digest(&[minted_by, call_key, ""]),
    }
}

impl CallPins {
    /// Report the calls a page of `runner`'s `session` carries. Calls already
    /// kept in that session are skipped; never waits.
    pub fn seen(&self, runner: &str, session: &str, calls: Vec<CallIdentity>) {
        let Ok(mut kept) = self.kept.lock() else {
            return;
        };
        let owner = key_digest(&[session]);
        let fresh: Vec<(String, String, Option<String>)> = calls
            .into_iter()
            .map(|call| {
                let minted_by = call.carrier.unwrap_or_else(|| runner.to_owned());
                (minted_by, call.call_key, call.schema_pin)
            })
            .filter(|call| kept.get(&memory(call)) != Some(&owner))
            .collect();
        if fresh.is_empty() {
            return;
        }
        if kept.len() + fresh.len() > REMEMBERED {
            kept.clear();
        }
        // Remembered only once queued, so a dropped sighting is reported again.
        let remembered: Vec<_> = fresh.iter().map(|call| (memory(call), owner)).collect();
        let sighting = Sighting {
            session: session.to_owned(),
            calls: fresh,
            kept: None,
        };
        self.waiting.fetch_add(1, Ordering::AcqRel);
        if self.queue.try_send(sighting).is_ok() {
            kept.extend(remembered);
        } else {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Waits until the calls reported so far are kept, or [`KEEP_WAIT`] has
    /// passed. A call's record joins it only through its kept pin, so a record
    /// read before that would be missed.
    pub async fn kept(&self) {
        if self.waiting.load(Ordering::Acquire) == 0 {
            return;
        }
        let (told, kept) = oneshot::channel();
        let sighting = Sighting {
            session: String::new(),
            calls: Vec::new(),
            kept: Some(told),
        };
        if self.queue.try_send(sighting).is_ok() {
            let _ = tokio::time::timeout(KEEP_WAIT, kept).await;
        }
    }

    /// The one call of `sessions` whose key ends with each of `ids`, the id its
    /// model gave it. An id that several calls have is left out.
    pub async fn calls_by_id(
        &self,
        sessions: Vec<String>,
        ids: HashSet<String>,
    ) -> HashMap<String, CallIdentity> {
        let store = self.store.clone();
        let read = tokio::task::spawn_blocking(move || store.calls_by_id(&sessions, &ids));
        match read.await {
            Ok(Ok(calls)) => calls,
            Ok(Err(error)) => {
                tracing::warn!(%error, "cannot read the calls of earlier chats");
                HashMap::new()
            }
            Err(_) => HashMap::new(),
        }
    }

    /// Prefrontal's message record for the `say` call `call_key` that `runner`
    /// minted, as the store kept it after checking it, or `None` when there is
    /// none yet or it can't be read. The call still draws as a message from its
    /// own input then, without the record's reply, quote and media.
    ///
    /// A message record is kept in the records file, so the details file is
    /// never read here: building a page's rows must not wait on it while its
    /// pruning holds it, as at every start.
    pub fn message_record(&self, runner: &str, call_key: &str) -> Option<serde_json::Value> {
        let runner = subc_protocol::Principal::Reserved {
            module_id: runner.to_owned(),
        };
        let writes = match self.store.call_writes(&runner, call_key, false) {
            Ok(writes) => writes,
            Err(error) => {
                tracing::warn!(%error, "cannot read say message records");
                return None;
            }
        };
        writes
            .into_iter()
            .find(|stored| stored.kind == cortexkit_role_tool_display::DisplayKind::Message)
            .and_then(|stored| serde_json::from_slice(&stored.body).ok())
    }
}

/// Start keeping reported calls in `store`. Each new pin is also wanted from
/// the modules that serve views, so a call's view is usually fetched before
/// any app asks for it, whether or not a provider ever writes for the call.
pub fn start(
    store: Arc<DisplayStore>,
    views: Option<Fetcher>,
) -> (CallPins, tokio::task::JoinHandle<()>) {
    let (queue, mut sightings) = mpsc::channel::<Sighting>(QUEUE);
    let store_for_reads = store.clone();
    let kept = Arc::new(Mutex::new(HashMap::new()));
    let remembered = kept.clone();
    let waiting = Arc::new(AtomicUsize::new(0));
    let reported = waiting.clone();
    let task = tokio::spawn(async move {
        let mut wanted: HashSet<String> = HashSet::new();
        while let Some(first) = sightings.recv().await {
            let mut batch = vec![first];
            while let Ok(next) = sightings.try_recv() {
                batch.push(next);
            }
            let mut rows: Vec<(String, String, String, String)> = Vec::new();
            let mut moved: Vec<(String, String, String)> = Vec::new();
            for sighting in &batch {
                for (minted_by, call_key, pin) in &sighting.calls {
                    let (runner, call) = (minted_by.clone(), call_key.clone());
                    let session = sighting.session.clone();
                    match pin {
                        Some(pin) => rows.push((runner, call, session, pin.clone())),
                        None => moved.push((runner, call, session)),
                    }
                }
            }
            if let Some(views) = &views {
                for (_, _, _, pin) in &rows {
                    if wanted.len() >= REMEMBERED {
                        wanted.clear();
                    }
                    if wanted.insert(pin.clone()) {
                        views.want_pin(pin);
                    }
                }
            }
            let store = store.clone();
            let kept = tokio::task::spawn_blocking(move || {
                store.keep_call_pins(&rows, now_ms())?;
                store.follow_calls(&moved)
            });
            let kept = kept.await;
            let reports = batch.iter().filter(|sighting| !sighting.calls.is_empty());
            reported.fetch_sub(reports.count(), Ordering::AcqRel);
            for sighting in &mut batch {
                if let Some(told) = sighting.kept.take() {
                    let _ = told.send(());
                }
            }
            match kept {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => tracing::warn!(%error, "cannot keep call pins"),
                Err(error) => tracing::warn!(%error, "keeping call pins stopped early"),
            }
            if let Ok(mut remembered) = remembered.lock() {
                for sighting in batch {
                    for call in &sighting.calls {
                        remembered.remove(&memory(call));
                    }
                }
            }
        }
    });
    (
        CallPins {
            queue,
            store: store_for_reads,
            waiting,
            kept,
        },
        task,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_test_support::ScratchDir;

    fn call(key: &str, pin: &str) -> CallIdentity {
        CallIdentity {
            call_key: key.to_owned(),
            schema_pin: Some(pin.to_owned()),
            carrier: None,
        }
    }

    /// A page's calls are kept with their runner and session, each new pin is
    /// wanted once from the modules that serve views, and a page built again
    /// costs nothing.
    #[tokio::test]
    async fn a_pages_calls_are_kept_and_their_pins_wanted_once() {
        let dir = ScratchDir::new("occipital-call-pins");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
        let (queue, mut wanted) = mpsc::channel(16);
        let (pins, _task) = start(store.clone(), Some(Fetcher::from_queue(queue)));
        pins.seen(
            "thalamus-harness",
            "ses_1",
            vec![call("ck_1", "tp1:bash:00:1"), call("ck_2", "tp1:bash:00:1")],
        );
        pins.seen(
            "thalamus-harness",
            "ses_1",
            vec![call("ck_1", "tp1:bash:00:1")],
        );
        pins.seen("broca", "alfonso:bg_1", vec![call("ck_9", "tp1:read:00:1")]);
        for _ in 0..1_000 {
            if store.call_pin("broca", "ck_9").unwrap().is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert_eq!(
            store.call_pin("thalamus-harness", "ck_2").unwrap(),
            Some(("ses_1".into(), "tp1:bash:00:1".into()))
        );
        assert_eq!(
            store.call_pin("broca", "ck_9").unwrap(),
            Some(("alfonso:bg_1".into(), "tp1:read:00:1".into()))
        );
        let mut pins_wanted = Vec::new();
        while let Ok(want) = wanted.try_recv() {
            pins_wanted.push(want);
        }
        assert_eq!(
            pins_wanted,
            [
                super::super::views::Want::Pin("tp1:bash:00:1".into()),
                super::super::views::Want::Pin("tp1:read:00:1".into())
            ]
        );
    }

    /// A chat's sealed messages can name an old call's key without its pin. The
    /// call was kept with its pin before, and follows the chat all the same; one
    /// never kept isn't until a page names its pin.
    #[tokio::test]
    async fn a_known_call_follows_its_chat_without_its_pin() {
        let dir = ScratchDir::new("occipital-call-pins-follow");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
        let (pins, _task) = start(store.clone(), None);
        let unpinned = |key: &str| CallIdentity {
            schema_pin: None,
            ..call(key, "")
        };
        let runner = "thalamus-harness";
        pins.seen(runner, "before", vec![call("ck_1", "tp1:ask:00:1")]);
        pins.seen(runner, "after", vec![unpinned("ck_1"), unpinned("ck_2")]);
        pins.seen(runner, "after", vec![call("ck_2", "tp1:ask:00:1")]);
        // A new pin is kept a moment before a known call moves, so each is
        // waited for. The limit only ends a test that hangs.
        let expected = Some(("after".to_owned(), "tp1:ask:00:1".to_owned()));
        let kept = async {
            for key in ["ck_1", "ck_2"] {
                while store.call_pin(runner, key).unwrap() != expected {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
            }
        };
        let limit = std::time::Duration::from_secs(120);
        tokio::time::timeout(limit, kept).await.unwrap();
    }

    /// A `say` call's message record is read from the records file alone, so
    /// building a page's rows doesn't wait while the details file is held, as
    /// pruning holds it for seconds at every start.
    #[tokio::test]
    async fn a_message_record_is_read_while_the_details_file_is_held() {
        let dir = ScratchDir::new("occipital-call-pins-details-held");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
        let prefrontal = subc_protocol::Principal::Reserved {
            module_id: "prefrontal".into(),
        };
        let runner = subc_protocol::Principal::Reserved {
            module_id: "broca".into(),
        };
        let body = serde_json::json!({"v": 1, "reply_to": "m1", "media": [], "level": "chat"});
        let record = cortexkit_role_tool_display::DisplayWrite::new(
            runner,
            "ck_say",
            cortexkit_role_tool_display::DisplayKind::Message,
            "tp1:say:0123:1",
            body.as_object().unwrap().clone(),
        );
        store.write(&prefrontal, &record, 1).unwrap();
        let (pins, _task) = start(store.clone(), None);

        let (held, holding) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = store.clone();
        let holder = std::thread::spawn(move || {
            holder
                .files()
                .details
                .with_conn_fenced(|_| {
                    held.send(()).unwrap();
                    released.recv().ok();
                    Ok(())
                })
                .unwrap();
        });
        holding.recv().unwrap();
        let (read, answer) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || read.send(pins.message_record("broca", "ck_say")));
        let found = answer.recv_timeout(std::time::Duration::from_secs(5));
        release.send(()).unwrap();
        holder.join().unwrap();
        reader.join().unwrap().unwrap();
        assert_eq!(found.expect("waited on the details file"), Some(body));
    }

    /// A call already kept in one session is kept again when a page of another session
    /// carries it, as after its history moved, so the store follows it there.
    #[tokio::test]
    async fn a_call_seen_in_another_session_is_kept_again() {
        let dir = ScratchDir::new("occipital-call-pins-moved");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
        let (pins, _task) = start(store.clone(), None);
        let kept_in = |session: &'static str| {
            let store = store.clone();
            async move {
                for _ in 0..1_000 {
                    if store.call_pin("thalamus-harness", "ck_1").unwrap()
                        == Some((session.into(), "tp1:bash:00:1".into()))
                    {
                        return true;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
                false
            }
        };
        pins.seen(
            "thalamus-harness",
            "ses_1",
            vec![call("ck_1", "tp1:bash:00:1")],
        );
        assert!(kept_in("ses_1").await);
        pins.seen(
            "thalamus-harness",
            "ses_2",
            vec![call("ck_1", "tp1:bash:00:1")],
        );
        assert!(kept_in("ses_2").await);
        pins.seen(
            "thalamus-harness",
            "ses_1",
            vec![call("ck_1", "tp1:bash:00:1")],
        );
        assert!(kept_in("ses_1").await);
    }
}
