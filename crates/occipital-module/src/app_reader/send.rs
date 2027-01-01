//! The apps' send: `session.enqueue_user_message`, from an app through this module to
//! the session's runner.
//!
//! The request, its refusals and its duplicate handling are prefrontal's (see
//! `occipital_app_reader::send` and `send_store`). What changes is the path: prefrontal put
//! the message on its own delivery outbox, while this module hands it to the runner
//! that hosts the session, through the runner contract's `session.send`, as a sender
//! the session's plan names. The runner's reply is final for the app, except for a
//! worker steer, which this module follows until it lands or expires.
//!
//! Receipts are decoded by code (`occipital_app_reader::send::codes`):
//! - `{ok: true, effectId, clientMessageId, duplicate}`: the runner holds the message;
//! - `{ok: false, code: "not_sent", terminal: false}`: nothing reached the runner, or a
//!   resend is harmless because the runner key is derived from the app's id;
//! - an error with `enqueue_not_authorized`: the session's plan does not let this
//!   path send what was asked;
//! - any other code, as an error or as `{ok: false, terminal: true}`, is final.

use crate::app_reader::Guard as _;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use async_trait::async_trait;
use cortexkit_role_llm_runner::{
    attachments::{ContentPart, CHUNK_MAX},
    delivery_order::{DeliveryOrder, Mode as Order},
    describe::RoleDescribe,
    ops::SESSION_SEND_STATUS,
    read::HeadMeta,
    send::{states, Delivery, SendReply, SendRequest as RunnerSend},
};
use futures_util::FutureExt as _;
use occipital_app_reader::{
    send::{codes, Mode, SendRefusal, SendRequest},
    source::{Attachments, InputCapability, ReadError, SendGrant},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;

use super::{
    resolve::SessionRef,
    send_store::Receipts,
    uploads::{RunnerUpload, Uploads},
};

/// Only a backstop if the runner cannot retract: the follower normally withdraws
/// a worker steer when its target run ends, not while a long tool call is running.
pub const WORKER_STEER_EXPIRY: Duration = Duration::from_secs(30 * 60);

/// The runner takes nothing for this session while its agent moves. A message
/// that was accepted and kept waits for it as for a restart.
const MOVING: &str = "session_moving";

/// How often a held send is checked until it lands or ends, while the runners'
/// state notices don't reach this module.
pub const FOLLOW_INTERVAL: Duration = Duration::from_secs(5);

/// The longest the app's own send waits on the runner: for its `session.head`
/// and its `session.send` together. A runner that hasn't answered by then is
/// treated as one that can't be reached: the send is kept and answered `held`,
/// and the resender delivers it under the same send id, so the app gets a
/// receipt rather than giving up on a slow runner (the phone's share sheet
/// waits 20 seconds). Resends wait as long as their calls take: a file copied
/// to the runner may need longer, and the resender is the one that waits.
pub const SEND_ANSWER_WAIT: Duration = Duration::from_secs(10);

/// How often a held send is checked while the message bus reader is attached:
/// the runner's state notice then makes its follower ask at once, so the timed
/// check is only a backstop for a notice lost or never sent. The first check
/// still comes after [`FOLLOW_INTERVAL`]: a notice that arrives before the
/// follower is registered (between the runner's answer and this module recording
/// the send) finds nothing to wake.
pub const BACKSTOP_INTERVAL: Duration = Duration::from_secs(30);

/// A steer still undelivered at its expiry can never be delivered: the runner drops
/// it at its next boundary. Past the expiry and this margin for clock reads, an
/// answer of `pending` therefore settles it as expired.
pub const SETTLE_GRACE: Duration = Duration::from_secs(5);

/// How often stored worker steers that no task follows are picked up again.
pub const RECOVERY_INTERVAL: Duration = Duration::from_secs(30);

/// How long [`Sender::tell_person_wrote`] waits before it repeats, at first and at most.
const TELL_FIRST_WAIT: Duration = Duration::from_secs(1);
const TELL_LAST_WAIT: Duration = Duration::from_secs(60);

/// The longest a head send is followed. The runner's own hold on a queued prompt is
/// 7 days; a day more covers a restart near its end. A send the runner still reports
/// as waiting after this is listed as unsent with [`HOLD_EXPIRED`]; one the runner
/// doesn't answer for stays queued, and the next recovery sweep asks again.
pub const HEAD_HOLD: Duration = Duration::from_secs(8 * 24 * 60 * 60);

/// Why a head send the runner still held after [`HEAD_HOLD`] is listed as unsent.
pub const HOLD_EXPIRED: &str = "hold_expired";
/// A head send whose session the runner no longer has.
pub const SESSION_ENDED: &str = "session_ended";
/// A head send that ended undelivered for a reason the runner didn't name.
pub const NOT_SENT_REASON: &str = "not_sent";
/// A worker steer withdrawn because the run it was sent into is no longer active.
pub const RUN_ENDED: &str = "run_ended";
/// A head send the session's owner withdrew (`session.retract`) before it ran,
/// which `session.send_status` answers by refusing `send_retracted`.
pub const WITHDRAWN: &str = "withdrawn";

/// A file the send names can't go into this model's prompt: its runner takes no
/// files, or its model refuses the type. Nothing was sent; the app can place the
/// file in the project (`upload.place`) and send its path instead.
pub const MEDIA_UNSUPPORTED: &str = "media_unsupported";
/// An image the send names is above the model's limit (`detail` names it). Nothing
/// was sent.
pub const MEDIA_TOO_LARGE: &str = "media_too_large";
/// The send names more images, or more other files, than a message to this
/// session may carry (`detail`: `maxImages`, `maxFiles`, and the send's `images`
/// and `files`). Nothing was sent. The limits are the ones `session.details`
/// reports as `attachments`.
pub const TOO_MANY_FILES: &str = "too_many_files";
/// The send's other files (those `maxFiles` counts) take more bytes together
/// than the model's budget for one message, the `filesBytes` that
/// `session.details` reports (`detail`: `filesBytes`, and the send's `bytes`).
/// Nothing was sent; the files can go in separate messages.
pub const FILES_TOO_LARGE: &str = "files_too_large";
/// The send names files but has no text, and the session's runner stores no
/// message of files alone (it doesn't declare `media_only_send`). Nothing was
/// sent; the app adds words, or sends the files' paths as text. Its own code, so
/// an app tells it from a request it built wrong (`invalid_request`).
pub const FILES_NEED_TEXT: &str = "files_need_text";
/// The runner lost a file this module copied to it before the send named it.
/// Nothing was sent; a resend copies the file again.
pub const UPLOAD_GONE: &str = "upload_gone";
/// The chat's owner released it, and the runner deletes it soon (`detail`:
/// `deleteAfterMs`, the earliest deletion time, when the runner names it).
/// Nothing was sent, and sending again can't reach this chat.
pub const SESSION_RELEASED: &str = "session_released";

/// Rows resumed per recovery sweep, oldest deadline first.
pub const RECOVERY_BATCH: usize = 64;

/// How often expired receipts are removed. Repeats never read an expired row, so
/// this bounds the table's size, not correctness.
pub const PRUNE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Chunks removed per prune pass, each [`super::send_store::PRUNE_CHUNK`] rows.
const PRUNE_CHUNKS_PER_PASS: usize = 8;

/// Whether the session is a lead agent's (a head) or a worker's. Prefrontal's plans grant
/// them different deliveries: a head lets this module queue, steer and interrupt; a
/// worker lets it only steer the run in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Head,
    Worker,
}

/// What the runner answered a call with, when it did not answer a result.
#[derive(Debug, Clone, PartialEq)]
pub enum RunnerError {
    /// A named refusal: the runner wrote nothing.
    Refused {
        code: String,
        message: String,
        detail: Option<Value>,
    },
    /// The call never reached the runner, or its outcome is unknown. A resend
    /// under the same derived `send_id` cannot deliver twice.
    Unreachable(String),
}

/// One resolved runner session, ready to take calls as this module.
#[async_trait]
pub trait SendTarget: Send + Sync {
    fn reference(&self) -> &SessionRef;
    /// When the head grants permission to send text, only account waits need
    /// the runner's description. Reuse the open chat's answer when possible.
    async fn account_wait(&self) -> bool {
        false
    }
    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError>;

    /// Whether the person put the session's agent to sleep, or `None` where nobody
    /// keeps that. `Err` while it can't be asked.
    async fn sleep(
        &self,
    ) -> Result<Option<super::sleep::Sleep>, occipital_app_reader::source::ReadError> {
        Ok(None)
    }

    /// Tell who keeps the agents' Sleep that the person wrote to this chat at
    /// `written_at`, which ends a Sleep that began before. `Err` while nobody could
    /// be told.
    async fn person_wrote(
        &self,
        _written_at: i64,
    ) -> Result<(), occipital_app_reader::source::ReadError> {
        Ok(())
    }
}

/// Resolution of the app's `session` to the runner session that hosts it.
#[async_trait]
pub trait SendTargets: Send + Sync {
    /// Recheck placement before replaying a receipt without opening the runner.
    async fn validate(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<(), occipital_app_reader::source::ReadError> {
        Ok(())
    }

    /// The runner session hosting the app's `session`, named with its `harness` when it
    /// isn't a Broca session. `Err` with `session_unknown` for a session no runner this
    /// module sends to is registered for; any other error means the lookup itself failed.
    async fn open(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<dyn SendTarget>, occipital_app_reader::source::ReadError>;
}

/// The send path's targets, each runner call counted and timed in the request log
/// (`remote_calls`, `steps`) as a read's runner calls are, so the log shows what a
/// send, Stop or upload asked the runner and how long it took.
struct Observed(Arc<dyn SendTargets>);

#[async_trait]
impl SendTargets for Observed {
    async fn validate(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<(), occipital_app_reader::source::ReadError> {
        self.0.validate(session, harness).await
    }

    async fn open(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<dyn SendTarget>, occipital_app_reader::source::ReadError> {
        let target = self.0.open(session, harness).await?;
        Ok(Arc::new(ObservedTarget(target)))
    }
}

struct ObservedTarget(Arc<dyn SendTarget>);

#[async_trait]
impl SendTarget for ObservedTarget {
    async fn account_wait(&self) -> bool {
        self.0.account_wait().await
    }

    fn reference(&self) -> &SessionRef {
        self.0.reference()
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError> {
        let runner = self.0.reference().runner.clone();
        super::observe::remote(&runner, method, self.0.call(method, params)).await
    }

    async fn sleep(
        &self,
    ) -> Result<Option<super::sleep::Sleep>, occipital_app_reader::source::ReadError> {
        self.0.sleep().await
    }

    async fn person_wrote(
        &self,
        written_at: i64,
    ) -> Result<(), occipital_app_reader::source::ReadError> {
        self.0.person_wrote(written_at).await
    }
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
/// One lock per session and `clientMessageId`, dropped when no attempt holds it.
type MessageLocks = HashMap<(String, String), Weak<tokio::sync::Mutex<()>>>;

/// The sends a task follows, by session and runner `send_id`, with each one's
/// nudge signal.
type Following = HashMap<(String, String), Arc<tokio::sync::Notify>>;

pub struct Sender {
    targets: Arc<dyn SendTargets>,
    receipts: Option<Arc<Receipts>>,
    /// The apps' uploads, whose prompt files a send copies to the runner. Without
    /// them, a send naming a file is refused.
    uploads: Option<Arc<Uploads>>,
    clock: Clock,
    locks: Mutex<MessageLocks>,
    /// The session whose queued or unsent list just changed.
    queue_changed: broadcast::Sender<String>,
    /// Sends a task here follows, by session and runner `send_id`, each with the
    /// signal that makes its task ask the runner now rather than at its next
    /// [`FOLLOW_INTERVAL`] (see [`Sender::nudge`]).
    following: Arc<Mutex<Following>>,
    receipt_cursor: Mutex<(String, String)>,
    queue_cursor: Mutex<(String, String)>,
    /// The follow tasks; dropping the sender stops them.
    tasks: Mutex<tokio::task::JoinSet<()>>,
    /// Stop answers by session and `clientRequestId`, so a repeat gets the first answer.
    stops: Mutex<HashMap<(String, String), Value>>,
    /// The model catalog that bounds how many files a message carries. Until
    /// `set_model_names` supplies it, the fallback limits apply.
    model_names: std::sync::OnceLock<Arc<crate::display::model_names::ModelNames>>,
    /// The agent moves this computer takes part in, which hold sends to the
    /// sessions they carry. Until `set_moves` supplies them, nothing is held.
    moves: std::sync::OnceLock<Arc<crate::moves::state::Cuts>>,
    /// Whether runners' state notices reach this module (the message bus
    /// reader is attached), which stretches the followers' timed checks to
    /// [`BACKSTOP_INTERVAL`].
    notices_live: Arc<std::sync::atomic::AtomicBool>,
    /// This sender, once [`Sender::start`] has it, so a send kept for its
    /// runner can start that session's resender (`resend`).
    me: std::sync::OnceLock<Weak<Sender>>,
    /// The sessions whose kept sends a resender is working through.
    resending: Mutex<HashSet<String>>,
    /// The sends a runner didn't answer, and since when this process sends.
    unanswered: Mutex<take_back::Unanswered>,
    /// The kept sends whose limit passed while the computer slept, with when
    /// this was seen first.
    woken: Mutex<HashMap<(String, String), tokio::time::Instant>>,
    /// Why each kept send wasn't taken when it was last tried, unless its runner
    /// just wasn't there. It is what the app hears when its time is up.
    held_up: Mutex<HashMap<(String, String), resend::HeldUp>>,
    /// Since when nobody can say whether a session's agent sleeps.
    sleep_unknown: Mutex<HashMap<String, tokio::time::Instant>>,
    /// The chats whose newest message prefrontal is being told of, with when the
    /// person wrote it.
    announcing: Arc<Mutex<HashMap<String, i64>>>,
    began: i64,
}

/// A place in the line for a lock, taken before its holder waits for anything else.
struct Place {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    waiting: std::pin::Pin<Box<dyn Future<Output = tokio::sync::OwnedMutexGuard<()>> + Send>>,
}

impl Place {
    /// Never waits: the lock is free, or this one is next in line.
    fn take(lock: Arc<tokio::sync::Mutex<()>>) -> Self {
        let mut waiting: std::pin::Pin<Box<dyn Future<Output = _> + Send>> =
            Box::pin(lock.lock_owned());
        let guard = waiting.as_mut().now_or_never();
        Self { guard, waiting }
    }

    async fn reached(self) -> tokio::sync::OwnedMutexGuard<()> {
        match self.guard {
            Some(guard) => guard,
            None => self.waiting.await,
        }
    }
}

/// How [`Sender::deliver`] ended.
enum Delivered {
    /// The runner answered, and the receipt is the app's answer.
    Answered(Value),
    /// A call to the runner failed before the send went out, or the send's own
    /// call got no answer. The move admission comes back with it, so the send
    /// can be kept under it.
    Unreachable {
        message: String,
        admitted: Option<crate::moves::state::Admitted>,
        /// The runner is there, but the chat moves and takes no sends.
        is_moving: bool,
    },
}

fn wall_clock() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The list of waiting messages couldn't be read.
#[derive(Debug)]
pub struct Unreadable;

impl Sender {
    pub fn new(targets: Arc<dyn SendTargets>, receipts: Option<Arc<Receipts>>) -> Self {
        Self::with_clock(targets, receipts, Arc::new(wall_clock))
    }

    pub fn with_clock(
        targets: Arc<dyn SendTargets>,
        receipts: Option<Arc<Receipts>>,
        clock: Clock,
    ) -> Self {
        let began = clock();
        Self {
            targets: Arc::new(Observed(targets)),
            receipts,
            uploads: None,
            clock,
            locks: Mutex::new(HashMap::new()),
            queue_changed: broadcast::channel(64).0,
            following: Arc::default(),
            receipt_cursor: Mutex::default(),
            queue_cursor: Mutex::default(),
            tasks: Mutex::default(),
            stops: Mutex::default(),
            model_names: std::sync::OnceLock::new(),
            moves: std::sync::OnceLock::new(),
            notices_live: Arc::default(),
            me: std::sync::OnceLock::new(),
            resending: Mutex::default(),
            unanswered: Mutex::default(),
            held_up: Mutex::default(),
            sleep_unknown: Mutex::default(),
            announcing: Arc::default(),
            woken: Mutex::default(),
            began,
        }
    }

    /// Whether runners' send-state notices now reach this module: the message bus
    /// reader says so when it attaches and when it is lost.
    pub fn set_state_notices(&self, live: bool) {
        self.notices_live
            .store(live, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn with_uploads(mut self, uploads: Option<Arc<Uploads>>) -> Self {
        self.uploads = uploads;
        self
    }

    /// Hold sends to the attachment limits `names` reads, once.
    pub fn set_model_names(&self, names: Arc<crate::display::model_names::ModelNames>) {
        let _ = self.model_names.set(names);
    }

    /// Hold sends to the sessions `cuts` say are moving or moved, once.
    pub fn set_moves(&self, cuts: Arc<crate::moves::state::Cuts>) {
        let _ = self.moves.set(cuts);
    }

    /// Each session whose queued or unsent list changed.
    pub fn queue_changes(&self) -> broadcast::Receiver<String> {
        self.queue_changed.subscribe()
    }

    /// The session's sends not yet delivered, and those that ended unsent.
    pub async fn queued(&self, session: &str) -> Option<(Value, bool)> {
        let read = self.read_queue(session, |queue, session| queue.list(session));
        read.await.ok().flatten().flatten()
    }

    /// All of them, for the chat list. `Err` when they couldn't be read, which
    /// doesn't say that nothing waits.
    pub async fn listed(&self, session: &str) -> Result<Vec<Value>, Unreadable> {
        let read = self.read_queue(session, |queue, session| queue.all(session));
        Ok(read.await?.unwrap_or_default())
    }

    /// `None` without a store.
    async fn read_queue<T: Send + 'static>(
        &self,
        session: &str,
        read: fn(&super::send_queue::SendQueue, &str) -> Result<T, crate::Error>,
    ) -> Result<Option<T>, Unreadable> {
        let Some(receipts) = self.receipts.clone() else {
            return Ok(None);
        };
        let session = session.to_owned();
        match tokio::task::spawn_blocking(move || read(receipts.queue(), &session)).await {
            Ok(Ok(read)) => Ok(Some(read)),
            _ => {
                tracing::warn!(target: "app_send", reason = "queued_sends_unreadable", "queued app sends could not be read");
                Err(Unreadable)
            }
        }
    }

    /// Which of these messages the person took back.
    pub async fn taken_back(&self, session: &str, mut ids: Vec<String>) -> Vec<String> {
        let Some(receipts) = self.receipts.clone().filter(|_| !ids.is_empty()) else {
            return Vec::new();
        };
        let (session, now) = (session.to_owned(), (self.clock)());
        let read = tokio::task::spawn_blocking(move || {
            ids.retain(|id| {
                let stored = receipts.get(&session, id, now).ok().flatten();
                stored.is_some_and(|stored| stored.receipt["code"] == super::send_store::TAKEN_BACK)
            });
            ids
        });
        read.await.unwrap_or_default()
    }

    /// The session's messages that the person took back, as long as that is
    /// remembered.
    pub async fn all_taken_back(&self, session: &str) -> Vec<String> {
        let Some(receipts) = self.receipts.clone() else {
            return Vec::new();
        };
        let (session, now) = (session.to_owned(), (self.clock)());
        let read = tokio::task::spawn_blocking(move || receipts.all_taken_back(&session, now));
        match read.await {
            Ok(Ok(ids)) => ids,
            _ => Vec::new(),
        }
    }

    /// Whether this computer took the app's message `id` for the session. It
    /// also says so when it can't tell, so nobody sends a message twice for it.
    pub async fn accepted(&self, session: &str, id: &str) -> bool {
        let Some(receipts) = self.receipts.clone() else {
            return true;
        };
        let (session, id, now) = (session.to_owned(), id.to_owned(), (self.clock)());
        let read = tokio::task::spawn_blocking(move || receipts.get(&session, &id, now));
        !matches!(read.await, Ok(Ok(None)))
    }

    /// What the person wrote in the session's listed messages, by their ids:
    /// `{text, parts}`.
    pub async fn words(&self, session: &str) -> serde_json::Map<String, Value> {
        let Some(receipts) = self.receipts.clone() else {
            return Default::default();
        };
        let session = session.to_owned();
        let read = tokio::task::spawn_blocking(move || receipts.words(&session));
        match read.await {
            Ok(Ok(words)) => words,
            _ => Default::default(),
        }
    }

    /// Put the session's queued and unsent sends on an app reply
    /// (`queuedSends`).
    pub async fn attach_queued(&self, reply: &mut Value, session: &str) {
        super::send_queue::attach(reply, self.queued(session).await);
    }

    /// Whether any other chat has a message that `session` could inherit, when
    /// its agent changed its harness.
    pub async fn others_wait(&self, session: &str) -> bool {
        let Some(receipts) = self.receipts.clone() else {
            return false;
        };
        let session = session.to_owned();
        let asked = tokio::task::spawn_blocking(move || receipts.queue().others(&session));
        matches!(asked.await, Ok(Ok(true)))
    }

    /// Puts what was never delivered in the chats `from` onto the list of
    /// `session`, in which their history goes on. Nothing is sent: that is for
    /// the person to say.
    pub async fn bring(&self, from: Vec<String>, session: &str, harness: Option<&str>) {
        let Some(receipts) = self.receipts.clone().filter(|_| !from.is_empty()) else {
            return;
        };
        let (to, of) = (session.to_owned(), harness.map(str::to_owned));
        let old = from.clone();
        let brought =
            tokio::task::spawn_blocking(move || receipts.queue().bring(&from, &to, of.as_deref()));
        match brought.await {
            Ok(Ok(0)) => {}
            Ok(Ok(messages)) => {
                tracing::info!(target: "app_send", %session, messages,
                    "undelivered messages brought along from before a harness switch");
                for chat in old.into_iter().chain([session.to_owned()]) {
                    let _ = self.queue_changed.send(chat);
                }
            }
            _ => {
                tracing::warn!(target: "app_send", %session,
                    "undelivered messages couldn't be brought along")
            }
        }
    }

    /// These messages can be read in the chat, so they were delivered, whatever
    /// the runner says of their sends. Not for one that is kept for a runner
    /// that was away: its resender ends that.
    pub async fn can_be_read(&self, session: &str, ids: Vec<String>) {
        let Some(receipts) = self.receipts.clone().filter(|_| !ids.is_empty()) else {
            return;
        };
        for id in ids {
            let (receipts, of, asked) = (receipts.clone(), session.to_owned(), id.clone());
            let listed =
                tokio::task::spawn_blocking(move || receipts.queue().listed(&of, &asked)).await;
            let settled = dequeue(
                &self.receipts,
                session,
                Some(&id),
                End::Delivered,
                None,
                None,
                (self.clock)(),
            );
            if settled.await != Some(true) {
                continue;
            }
            if let Ok(Ok(Some(listed))) = listed {
                let key = (session.to_owned(), listed.send_id);
                self.following.guard().remove(&key);
            }
            let _ = self.queue_changed.send(session.to_owned());
        }
    }

    /// Remove expired receipts in bounded chunks, every [`PRUNE_INTERVAL`].
    fn spawn_pruning(&self) -> Option<tokio::task::JoinHandle<()>> {
        let receipts = self.receipts.clone()?;
        let clock = self.clock.clone();
        Some(tokio::spawn(async move {
            let mut tick = tokio::time::interval(PRUNE_INTERVAL);
            loop {
                tick.tick().await;
                let receipts = receipts.clone();
                let now = clock();
                let _ = tokio::task::spawn_blocking(move || {
                    for _ in 0..PRUNE_CHUNKS_PER_PASS {
                        match receipts.prune(now) {
                            Ok(removed) if removed == super::send_store::PRUNE_CHUNK => {}
                            Ok(_) => break,
                            Err(error) => {
                                tracing::warn!(target: "app_send", reason = "receipt_prune_failed", %error, "app send receipt pruning failed");
                                break;
                            }
                        }
                    }
                    for _ in 0..PRUNE_CHUNKS_PER_PASS {
                        match receipts.prune_words(now) {
                            Ok(removed) if removed == super::send_store::PRUNE_CHUNK => {}
                            Ok(_) => break,
                            Err(error) => {
                                tracing::warn!(target: "app_send", reason = "words_prune_failed", %error, "pruning the words of sent messages failed");
                                break;
                            }
                        }
                    }
                    if let Err(error) = receipts.queue().prune_waits() {
                        tracing::warn!(target: "app_send", reason = "queue_prune_failed", %error, "unsent app send pruning failed");
                    }
                })
                .await;
            }
        }))
    }

    /// The lock of one message, or with an empty `id`, which no message has, that
    /// of the chat. A send holds the chat's until it is answered, and may wait for
    /// its message's meanwhile, so nobody waits for the chat's with a message's.
    fn lock(&self, session: &str, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.guard();
        locks.retain(|_, lock| lock.strong_count() > 0);
        let slot = locks.entry((session.into(), id.into())).or_default();
        match slot.upgrade() {
            Some(lock) => lock,
            None => {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                *slot = Arc::downgrade(&lock);
                lock
            }
        }
    }

    /// Answer one admitted send that names no device; it can name no file either.
    pub async fn send(&self, params: Value) -> Result<Value, SendRefusal> {
        self.send_from(None, params).await
    }

    /// Answer one admitted send from `device`, the fingerprint the route admitted
    /// the caller with: the files a send names must be uploads that device opened.
    /// `Err` is a refusal the route sends as an error; `Ok` is a receipt, delivered
    /// or not.
    pub async fn send_from(
        &self,
        device: Option<&str>,
        params: Value,
    ) -> Result<Value, SendRefusal> {
        if let Some(cuts) = self.moves.get() {
            cuts.check_readable()?;
        }
        let request = SendRequest::parse(&params)?;
        let key = send_key(&request)?;
        let requested = request.mode.unwrap_or(Mode::Queue);
        // One message of a chat after the other, in the order they came: the
        // first may take seconds to hand its files over. The place in the line is
        // taken now, before anything here waits. A runner that takes too long has
        // the message kept, so no one waits here for long.
        // Concurrent attempts for one message are answered one after the other,
        // so the second sees the first one's receipt instead of racing it. They
        // take their places in both lines in the same order, or each could hold
        // what the other waits for.
        let id = request.client_message_id.as_deref();
        let same = id.map(|id| Place::take(self.lock(&request.session, id)));
        let turn = Place::take(self.lock(&request.session, ""));
        let files = self.files(device, &request).await?;
        let digest = content_digest(&request, &files);
        let _guard = match same {
            Some(same) => Some(same.reached().await),
            None => None,
        };
        if let Some(id) = request.client_message_id.as_deref() {
            if let Some(stored) = self.stored(&request.session, id)? {
                self.targets
                    .validate(&request.session, request.harness.as_deref())
                    .await
                    .map_err(|error| SendRefusal {
                        code: error.code,
                        message: error.message,
                        detail: error.detail,
                    })?;
                let taken_back = stored.receipt["code"] == super::send_store::TAKEN_BACK;
                if !taken_back && (stored.digest != digest || stored.mode != requested.as_str()) {
                    return Err(conflict());
                }
                crate::app_reader::observe::answer(format!(
                    "mode={} duplicate",
                    requested.as_str()
                ));
                let mut receipt = stored.receipt;
                receipt["duplicate"] = json!(true);
                return Ok(receipt);
            }
        }
        if let (Some(id), Some(receipts)) = (&request.client_message_id, &self.receipts) {
            let (receipts, now) = (receipts.clone(), (self.clock)());
            let (session, id, content) = (
                request.session.clone(),
                id.clone(),
                request.content_to_show(&files),
            );
            // Only for showing: a send goes on without it.
            let kept = tokio::task::spawn_blocking(move || {
                receipts.keep_words(&session, &id, &content, now)
            });
            if !matches!(kept.await, Ok(Ok(()))) {
                tracing::warn!(target: "app_send", "the words of a waiting message couldn't be kept");
            }
        }
        // A send whose chat is moving to another computer, or has moved, never
        // reaches the runner here: one that landed after the move's cut would be
        // left behind. A send already answered keeps its receipt (above).
        let admitted = self
            .moves
            .get()
            .map(|cuts| cuts.admit(&request.session))
            .transpose()?;

        let target = match self
            .targets
            .open(&request.session, request.harness.as_deref())
            .await
        {
            Ok(target) => target,
            Err(error) if error.code == "session_on_other_machine" => {
                return Err(SendRefusal {
                    code: error.code,
                    message: error.message,
                    detail: error.detail,
                });
            }
            Err(error) if error.code == "session_unknown" => {
                // Keep `detail.runner`, the runner Entorhinal records (null when none),
                // as reads do, so the app can route the session to whoever serves it.
                return Err(SendRefusal {
                    code: codes::NOT_FOUND,
                    message: format!(
                        "no runner this module sends to hosts session {}",
                        request.session
                    ),
                    detail: error.detail,
                });
            }
            Err(error) if error.code == "invalid_provider_reply" => {
                if error
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["field"] == "heldOn")
                {
                    return Err(SendRefusal {
                        code: error.code,
                        message: error.message,
                        detail: error.detail,
                    });
                }
                return Err(SendRefusal::new("provider_unavailable", error.message));
            }
            Err(error) => return Ok(not_sent(None, &request, &error.message)),
        };

        let head_id = runner_send_id(target.reference(), key, Role::Head);
        let _turn = turn.reached().await;
        let written_at = (self.clock)().saturating_sub(request.age_ms.unwrap_or(0));
        // A chat with sends kept for its runner waits behind them, so nothing
        // overtakes a message the person sent before it.
        let kept_for = if self.keeps(&request.session).await {
            Some("kept behind earlier sends")
        } else if self
            .was_put_to_sleep_since(target.as_ref(), &request, written_at)
            .await
        {
            Some("the agent was put to sleep after this was written")
        } else {
            None
        };
        let receipt = match kept_for {
            Some(why) => {
                self.keep(&request, device, &params, &digest, &head_id, admitted, why)
                    .await?
            }
            None => match self
                .deliver(
                    target.clone(),
                    &request,
                    device,
                    &digest,
                    requested,
                    head_id.clone(),
                    admitted,
                    false,
                    None,
                )
                .await?
            {
                Delivered::Answered(receipt) => receipt,
                Delivered::Unreachable {
                    message, admitted, ..
                } => {
                    self.keep(
                        &request, device, &params, &digest, &head_id, admitted, &message,
                    )
                    .await?
                }
            },
        };
        if receipt["ok"] == true {
            self.tell_person_wrote(target, request.session.clone(), written_at);
        }
        Ok(receipt)
    }

    /// Whether the person put the chat's agent to sleep after they wrote `request`,
    /// which an app sent only now, as from its outbox. Such a message waits until the
    /// agent wakes, as one that this module kept does. While nobody can say, it is
    /// kept too, and the resender asks again.
    async fn was_put_to_sleep_since(
        &self,
        target: &dyn SendTarget,
        request: &SendRequest,
        written_at: i64,
    ) -> bool {
        // Only a message with an id can be kept.
        if request.age_ms.unwrap_or(0) == 0 || request.client_message_id.is_none() {
            return false;
        }
        match tokio::time::timeout(SEND_ANSWER_WAIT, target.sleep()).await {
            Ok(Ok(sleep)) => sleep.is_some_and(|sleep| {
                sleep.asleep && sleep.since_ms.is_none_or(|since| since >= written_at)
            }),
            Ok(Err(_)) | Err(_) => true,
        }
    }

    /// Tell prefrontal in the background that the person wrote to `session` at
    /// `written_at`, again and again until it answers: a sleeping agent wakes from
    /// it. Repeating is harmless, because only a Sleep from before that time ends.
    /// The newest message of a chat says all that earlier ones would.
    fn tell_person_wrote(&self, target: Arc<dyn SendTarget>, session: String, written_at: i64) {
        use std::collections::hash_map::Entry;
        match self.announcing.guard().entry(session.clone()) {
            Entry::Occupied(mut going) => {
                let newest = (*going.get()).max(written_at);
                going.insert(newest);
                return;
            }
            Entry::Vacant(free) => free.insert(written_at),
        };
        let announcing = self.announcing.clone();
        let mut tasks = self.tasks.guard();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let began = tokio::time::Instant::now();
            let mut wait = TELL_FIRST_WAIT;
            let mut newest = written_at;
            loop {
                let told = target.person_wrote(newest).await;
                {
                    let mut going = announcing.guard();
                    let now = going.get(&session).copied().unwrap_or(newest);
                    let is_told = told.is_ok() && now == newest;
                    if is_told || began.elapsed() > HEAD_HOLD {
                        going.remove(&session);
                        return;
                    }
                    newest = now;
                }
                let Err(error) = told else {
                    continue;
                };
                if wait == TELL_FIRST_WAIT {
                    tracing::warn!(target: "app_send", session = %session,
                        reason = %error.message, "a message couldn't be announced yet");
                }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(TELL_LAST_WAIT);
            }
        });
    }

    /// The digest and size of each file the send names, in order: the files are
    /// uploads `device` opened.
    async fn files(
        &self,
        device: Option<&str>,
        request: &SendRequest,
    ) -> Result<Vec<(String, u64)>, SendRefusal> {
        if request.attachments().is_empty() {
            return Ok(Vec::new());
        }
        let Some(uploads) = self.uploads.clone() else {
            return Err(SendRefusal::new(
                "provider_unavailable",
                "upload storage is unavailable",
            ));
        };
        let Some(device) = device else {
            return Err(SendRefusal::new(
                super::uploads::codes::UPLOAD_NOT_YOURS,
                "only the device that uploaded a file may send it",
            ));
        };
        let (device, session, ids) = (
            device.to_owned(),
            request.session.clone(),
            request.attachments().to_vec(),
        );
        tokio::task::spawn_blocking(move || uploads.digests(&device, &session, &ids))
            .await
            .map_err(|error| store_error(error.to_string()))?
            .map_err(|error| SendRefusal {
                code: error.code,
                message: error.message,
                detail: error.detail,
            })
    }

    /// Send `request` to the runner session `target`, under `head_id` for a
    /// head, and record the receipt and queue row its answer gives. A call to
    /// the runner that fails before the send goes out, or whose outcome is
    /// unknown, comes back as [`Delivered::Unreachable`] with the move admission,
    /// so the caller can keep the send; a worker steer that fails so is answered
    /// `not_sent`, as it always was. `resend` names a kept send the resender
    /// sends again: its receipt and queue row exist, and are rewritten.
    #[allow(clippy::too_many_arguments)]
    async fn deliver(
        &self,
        target: Arc<dyn SendTarget>,
        request: &SendRequest,
        device: Option<&str>,
        digest: &str,
        requested: Mode,
        head_id: String,
        admitted: Option<crate::moves::state::Admitted>,
        resend: bool,
        selected: Option<&retry_unsent::Selected>,
    ) -> Result<Delivered, SendRefusal> {
        let deadline = (!resend).then(|| tokio::time::Instant::now() + SEND_ANSWER_WAIT);
        let head = match within(deadline, target.call("session.head", json!({}))).await {
            Ok(head) => head,
            Err(RunnerError::Unreachable(message)) => {
                return Ok(Delivered::Unreachable {
                    message,
                    admitted,
                    is_moving: false,
                })
            }
            Err(RunnerError::Refused { code, message, .. }) if resend && code == MOVING => {
                return Ok(Delivered::Unreachable {
                    message,
                    admitted,
                    is_moving: true,
                })
            }
            Err(RunnerError::Refused {
                code,
                message,
                detail,
            }) => return Err(refused(&code, &message, detail.as_ref())),
        };
        let meta: HeadMeta =
            serde_json::from_value(super::broca::without_malformed_facts(&head).into_owned())
                .map_err(|error| {
                    SendRefusal::new(
                        "invalid_provider_reply",
                        format!("runner head reply: {error}"),
                    )
                })?;
        // Files need the description too: only a runner declaring `attachments`
        // takes them. A runner that can't answer for files now is kept and asked
        // again, like one that can't answer the head: not knowing whether it takes
        // them is not a refusal.
        let describe: Option<RoleDescribe> =
            if selected.is_some() || meta.sender.is_none() || !request.attachments().is_empty() {
                match within(deadline, target.call("role.describe", json!({}))).await {
                    Ok(value) => serde_json::from_value(value).ok(),
                    Err(RunnerError::Unreachable(message)) if !request.attachments().is_empty() => {
                        return Ok(Delivered::Unreachable {
                            message,
                            admitted,
                            is_moving: false,
                        })
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
        if !request.attachments().is_empty() && describe.is_none() {
            return Err(SendRefusal::new(
                "provider_unavailable",
                "this session's runner can't describe itself now",
            ));
        }
        let grant = super::broca::send_grant(&meta, describe.as_ref(), false);
        if selected.is_some() {
            retry_unsent::check_grant(describe.as_ref(), &grant)?;
        }
        let trial = matches!(&grant, SendGrant::Unknown);
        // A worker's grant lacks idle_start. Choose its steer before sending:
        // runners may reject a missing model before checking a forbidden delivery.
        let worker = match grant {
            SendGrant::Granted(sender) => {
                let modes = sender.get("modes").and_then(Value::as_array);
                let has = |mode: &str| modes.is_some_and(|modes| modes.iter().any(|m| m == mode));
                let worker = !has("idle_start") && has("steer");
                if (!has("idle_start") && !worker)
                    || (requested == Mode::Interrupt
                        && (worker || sender.get("interrupt") != Some(&Value::Bool(true))))
                {
                    return Err(SendRefusal::new(
                        "enqueue_not_authorized",
                        "the session's sender grant does not authorize this delivery",
                    ));
                }
                worker
            }
            SendGrant::MayNotSend => {
                return Err(SendRefusal::new(
                    "enqueue_not_authorized",
                    "the session does not grant this sender permission to send",
                ));
            }
            SendGrant::Unknown => false,
        };
        // A steer may only join the run it was written into, which may have ended
        // while the send was kept, before anybody could say that this is a worker.
        let too_late = || {
            SendRefusal::new(
                NOT_SENT_REASON,
                "the worker's run that this message was for may have ended",
            )
        };
        if resend && worker {
            return Err(too_late());
        }
        let content = self.prompt_content(
            target.as_ref(),
            request,
            &meta,
            describe.as_ref(),
            device,
            selected,
        );
        // Copying a file counts too; the resender goes on with it.
        let content = match deadline.filter(|_| !worker) {
            None => content.await?,
            Some(deadline) => match tokio::time::timeout_at(deadline, content).await {
                Ok(content) => content?,
                Err(_) => Err(format!(
                    "the files weren't copied to the runner within {} s",
                    SEND_ANSWER_WAIT.as_secs()
                )),
            },
        };
        let content = match content {
            Ok(content) => content,
            Err(message) if worker => {
                return Ok(Delivered::Answered(not_sent(
                    Some(&head_id),
                    request,
                    &message,
                )))
            }
            Err(message) => {
                return Ok(Delivered::Unreachable {
                    message,
                    admitted,
                    is_moving: false,
                })
            }
        };
        let (send_id, reply, follow_until) = if worker {
            match self
                .worker_steer(target.as_ref(), request, &head, &content)
                .await?
            {
                Ok(sent) => sent,
                Err(message) => return Ok(Delivered::Answered(not_sent(None, request, &message))),
            }
        } else {
            let delivery = match requested {
                Mode::Queue => Planned::Order(DeliveryOrder::new(vec![Order::IdleStart])),
                Mode::Steer => {
                    Planned::Order(DeliveryOrder::new(vec![Order::Steer, Order::IdleStart]))
                }
                Mode::Interrupt => Planned::String(Delivery::Interrupt),
            };
            let wait = if let Some(description) = &describe {
                description.declares(cortexkit_role_llm_runner::capabilities::WAIT_FOR_ACCOUNT)
            } else if meta.sender.is_some() && request.attachments().is_empty() {
                match deadline {
                    Some(end) => tokio::time::timeout_at(end, target.account_wait())
                        .await
                        .unwrap_or(false),
                    None => target.account_wait().await,
                }
            } else {
                false
            };
            let mut body = runner_body(request, &head_id, &delivery, &content, wait)?;
            if let Some(selected) = selected {
                selected.apply(&mut body);
            }
            let outcome = within(deadline, target.call("session.send", body)).await;
            let worker = trial
                && matches!(&outcome, Err(RunnerError::Refused { code, detail, .. })
            if code == "invalid_params" && names_delivery(detail.as_ref()));
            // A worker takes steers only, and a mode the app did not name is a queue:
            // both become the worker steer. An interrupt is never turned into a steer:
            // the runner's refusal of it is the answer, since only the process that
            // owns the worker may interrupt it.
            if worker && requested != Mode::Interrupt {
                if resend {
                    return Err(too_late());
                }
                match self
                    .worker_steer(target.as_ref(), request, &head, &content)
                    .await?
                {
                    Ok(sent) => sent,
                    Err(message) => {
                        return Ok(Delivered::Answered(not_sent(None, request, &message)))
                    }
                }
            } else {
                match outcome {
                    Ok(reply) => (head_id, reply, None),
                    Err(RunnerError::Refused { code, .. })
                        if selected.is_some() && code == "selection_changed" =>
                    {
                        return Err(SendRefusal::new(
                            "selection_changed",
                            "the chosen model changed before the retry",
                        ));
                    }
                    Err(RunnerError::Refused { code, .. })
                        if selected.is_some()
                            && matches!(
                                code.as_str(),
                                "replaced_send_unproven" | "send_id_reuse"
                            ) =>
                    {
                        return Err(SendRefusal::new(
                            "retry_unproven",
                            "delivery of the previous message cannot be ruled out",
                        ));
                    }
                    // Never sent, or no answer: the caller keeps it and resends it
                    // under the same send id, which the runner answers with the
                    // send it already has if this one did reach it.
                    Err(RunnerError::Unreachable(message)) => {
                        self.note_unanswered(request);
                        return Ok(Delivered::Unreachable {
                            message,
                            admitted,
                            is_moving: false,
                        });
                    }
                    Err(RunnerError::Refused { code, message, .. }) if resend && code == MOVING => {
                        return Ok(Delivered::Unreachable {
                            message,
                            admitted,
                            is_moving: true,
                        });
                    }
                    Err(RunnerError::Refused {
                        code,
                        message,
                        detail,
                    }) => return Err(refused(&code, &message, detail.as_ref())),
                }
            }
        };
        let answer = reply;
        let reply: SendReply = serde_json::from_value(answer.clone()).map_err(|error| {
            SendRefusal::new(
                "invalid_provider_reply",
                format!("runner send reply: {error}"),
            )
        })?;
        let mut receipt = match reply.state.as_str() {
            states::EXPIRED => steer_expired_for(&send_id, request.client_message_id.as_deref()),
            states::SUPERSEDED | states::TEMPLATE_PART_GONE => json!({
                "ok": false, "effectId": send_id, "code": reply.state, "terminal": true,
            }),
            // A runner answers this first only to a repeat of a send that already
            // ended undelivered; the same id stays refused, so the app sends the
            // words again as a new message.
            states::FINISHED if !settled(&reply) && !unconfirmed(&reply) => json!({
                "ok": false, "effectId": send_id, "code": states::NOT_DELIVERED,
                "reason": not_delivered_reason(&reply), "terminal": true,
            }),
            states::NOT_DELIVERED => json!({
                "ok": false, "effectId": send_id, "code": reply.state,
                "reason": reply.reason, "terminal": true,
            }),
            _ => accepted(&send_id, request),
        };
        // It ended undelivered at once. Its run says why, as for one that waited.
        let run_end = match receipt["ok"] != true && follow_until.is_none() {
            true => ended_run(target.as_ref(), Some(&answer), (self.clock)()).await,
            false => None,
        };
        if let Some(run) = &run_end {
            receipt["runnerCode"] = json!(run.runner_code);
            for (name, value) in [
                ("retryAfterMs", run.retry_after_ms.map(|wait| json!(wait))),
                ("poolReset", run.pool_reset.clone()),
                ("cause", run.cause.as_ref().map(|cause| json!(cause))),
                ("path", run.path.as_ref().map(|path| json!(path))),
            ] {
                if let Some(value) = value {
                    receipt[name] = value;
                }
            }
        }
        // The log line names the mode the app asked for, how it went out (to a
        // head, or as a worker's steer) and the runner's state, so a trace of
        // "did this steer reach a running turn" doesn't need the runner's store.
        crate::app_reader::observe::answer(format!(
            "mode={} as={} state={}",
            requested.as_str(),
            if follow_until.is_some() {
                "worker_steer"
            } else {
                "head"
            },
            reply.state
        ));
        // A steer the runner holds for its next boundary answers `pending`; one it
        // already rendered answers the run's state with `delivered`.
        let held = follow_until
            .as_ref()
            .filter(|_| reply.state == states::PENDING && !settled(&reply))
            .map(|(until, _)| *until);
        // What the follower watches until the message is stored: a held worker steer
        // until its run ends, and a head send for as long as the runner holds it.
        let follow = match follow_until {
            Some((_, run_id)) => held.map(|until| Follow::Steer {
                until,
                run_id: Some(run_id),
            }),
            None => (head_reply_fate(&reply) == Fate::Waiting).then(|| Follow::Head {
                give_up_at: (self.clock)().saturating_add(HEAD_HOLD.as_millis() as i64),
            }),
        };
        // Accepted, but the runner already can't confirm it ran: nothing to follow,
        // and it is listed `unknown` at once rather than taken for delivered.
        let unconfirmed_now = receipt["ok"] == true && unconfirmed(&reply);
        let digest = digest.to_owned();
        let mut is_noted = true;
        if let (true, Some(id), Some(receipts)) =
            (resend, &request.client_message_id, &self.receipts)
        {
            // A kept send's receipt and queue row exist: the runner's answer
            // replaces the receipt, and the row ends at once unless the runner
            // holds the send, when its follower watches it as any other.
            let end = if receipt["ok"] != true {
                Some(End::Unsent(
                    receipt["reason"]
                        .as_str()
                        .or_else(|| receipt["code"].as_str())
                        .unwrap_or(NOT_SENT_REASON)
                        .to_owned(),
                ))
            } else if unconfirmed_now {
                Some(End::Unconfirmed)
            } else if follow.is_some() {
                None
            } else {
                Some(End::Delivered)
            };
            let (session, id, row) = (request.session.clone(), id.clone(), receipt.clone());
            let receipts = receipts.clone();
            let now = (self.clock)();
            let sid = send_id.clone();
            let run_id = match &follow {
                Some(Follow::Steer { run_id, .. }) => run_id.clone(),
                _ => None,
            };
            let ended = end.is_some();
            tokio::task::spawn_blocking(move || {
                let _admitted = admitted;
                receipts.taken(
                    &session,
                    &id,
                    &sid,
                    &row,
                    held.zip(run_id.as_deref()),
                    end.as_ref(),
                    run_end.as_ref(),
                    now,
                )
            })
            .await
            .map_err(|error| store_error(error.to_string()))?
            .map_err(|error| store_error(error.to_string()))?;
            tracing::info!(target: "app_send", session = %request.session,
                client_message_id = request.client_message_id.as_deref().unwrap_or_default(),
                state = %reply.state, ended, "kept send taken by the runner");
            if let (false, Some(id)) = (ended, request.client_message_id.as_deref()) {
                note_awaits(
                    &self.receipts,
                    &self.queue_changed,
                    &request.session,
                    id,
                    reply.send_awaits.as_ref(),
                );
            }
            let _ = self.queue_changed.send(request.session.clone());
        } else if let (Some(id), Some(receipts)) = (&request.client_message_id, &self.receipts) {
            let (session, id, row) = (request.session.clone(), id.clone(), receipt.clone());
            let receipts = receipts.clone();
            let mode = requested.as_str();
            let now = (self.clock)();
            let sid = send_id.clone();
            let run_id = match &follow {
                Some(Follow::Steer { run_id, .. }) => run_id.clone(),
                _ => None,
            };
            let listed = follow.is_some() || unconfirmed_now;
            let queued = listed.then(|| super::send_queue::Queued {
                session: session.clone(),
                client_message_id: id.clone(),
                harness: request.harness.clone(),
                send_id: sid.clone(),
                accepted_at: now,
                steer_until: match &follow {
                    Some(Follow::Steer { until, .. }) => Some(*until),
                    _ => None,
                },
            });
            let recorded = tokio::task::spawn_blocking(move || {
                // A cancelled handler doesn't cancel this write. Hold the move
                // admission guard until the receipt and queue rows are written,
                // so a move that starts meanwhile waits for them and carries them.
                let _admitted = admitted;
                receipts.record_send(
                    &session,
                    &id,
                    &digest,
                    mode,
                    &sid,
                    &row,
                    held.zip(run_id.as_deref()),
                    now,
                    queued.as_ref().map(|entry| (entry, unconfirmed_now)),
                )
            })
            .await
            .map_err(|error| error.to_string())
            .and_then(|recorded| recorded.map_err(|error| error.to_string()));
            let sent_again = recorded.as_ref().is_ok_and(|sent_again| *sent_again);
            if let Err(error) = recorded {
                // The runner answered, so the app hears its answer. A repeat goes
                // out under the same send id and gets the same one.
                tracing::warn!(target: "app_send", session = %request.session, %error,
                    client_message_id = request.client_message_id.as_deref().unwrap_or_default(),
                    "a send's receipt can't be stored");
                is_noted = false;
                self.note_unanswered(request);
            }
            if listed {
                if let (true, Some(id)) = (follow.is_some(), request.client_message_id.as_deref()) {
                    note_awaits(
                        &self.receipts,
                        &self.queue_changed,
                        &request.session,
                        id,
                        reply.send_awaits.as_ref(),
                    );
                }
                // The apps' list of waiting messages changed. Logged, as is each
                // send's later settling, so a message the apps showed wrongly can
                // be traced; the client id names the app's message, never its words.
                tracing::info!(target: "app_send", session = %request.session,
                    client_message_id = request.client_message_id.as_deref().unwrap_or_default(),
                    unconfirmed = unconfirmed_now,
                    "queued send listed");
            }
            if listed || sent_again {
                let _ = self.queue_changed.send(request.session.clone());
            }
        }
        // A repeat of a send that isn't noted has to find its files.
        if receipt["ok"] == true && is_noted && selected.is_none() {
            self.mark_sent(request.attachments()).await;
        }
        if let Some(follow) = follow {
            self.follow(
                target,
                request.session.clone(),
                request.client_message_id.clone(),
                send_id,
                follow,
            );
        }
        Ok(Delivered::Answered(receipt))
    }

    fn stored(
        &self,
        session: &str,
        id: &str,
    ) -> Result<Option<super::send_store::Stored>, SendRefusal> {
        let Some(receipts) = &self.receipts else {
            return Ok(None);
        };
        let stored = receipts
            .get(session, id, (self.clock)())
            .map_err(|error| store_error(error.to_string()))?;
        // The waiting list outlives both our receipt and the runner's history
        // of replaced sends. A missing receipt is not proof of non-delivery.
        if stored.is_none()
            && receipts
                .queue()
                .delivery_unknown(session, id)
                .map_err(|error| store_error(error.to_string()))?
        {
            return Err(SendRefusal {
                code: "runner_refused",
                message: "This message may already have arrived.".into(),
                detail: Some(json!({"class":"final","runnerCode":"outcome_unknown"})),
            });
        }
        Ok(stored)
    }

    async fn validate_prompt_files(
        &self,
        meta: &HeadMeta,
        files: &[super::uploads::PromptFile],
    ) -> Result<(), SendRefusal> {
        let input = meta.input.as_ref().map(|input| InputCapability {
            attachments: match input.carries_attachments() {
                Some(true) => Attachments::Yes,
                Some(false) => Attachments::No,
                None => Attachments::Unknown,
            },
            mime_types: input.mime_types.clone(),
            modalities: input.modalities.clone(),
            ..InputCapability::default()
        });
        for file in files {
            if input.as_ref().and_then(|input| input.accepts(&file.mime)) == Some(false) {
                return Err(SendRefusal {
                    detail: Some(json!({"attachment_id": file.upload_id, "mime": file.mime})),
                    ..SendRefusal::new(
                        MEDIA_UNSUPPORTED,
                        format!("this session's model can't take {} files", file.mime),
                    )
                });
            }
        }
        // Counted over the files this send names, all of them already uploaded,
        // before anything is copied to the runner.
        let model = meta
            .model
            .as_ref()
            .and_then(|model| serde_json::to_value(model).ok());
        let limits = crate::display::model_names::attachment_limits(
            self.model_names.get(),
            model.as_ref(),
            meta.input.as_ref().and_then(|input| input.max_image_bytes),
            meta.input
                .as_ref()
                .and_then(|input| input.max_image_dimension)
                .map(u64::from),
        )
        .await;
        let images = files
            .iter()
            .filter(|file| file.mime.starts_with("image/"))
            .count() as u64;
        let others = files.len() as u64 - images;
        if images > limits.max_images || others > limits.max_files {
            return Err(SendRefusal {
                detail: Some(json!({"maxImages": limits.max_images,
                    "maxFiles": limits.max_files, "images": images, "files": others})),
                ..SendRefusal::new(
                    TOO_MANY_FILES,
                    format!(
                        "a message to this session may carry {} images and {} other files",
                        limits.max_images, limits.max_files
                    ),
                )
            });
        }
        let bytes: u64 = files
            .iter()
            .filter(|file| !file.mime.starts_with("image/"))
            .map(|file| file.size)
            .sum();
        if let Some(budget) = limits.files_bytes.filter(|budget| bytes > *budget) {
            return Err(SendRefusal {
                detail: Some(json!({"filesBytes": budget, "bytes": bytes})),
                ..SendRefusal::new(
                    FILES_TOO_LARGE,
                    format!(
                        "the files in a message to this session may take {budget} bytes together"
                    ),
                )
            });
        }
        Ok(())
    }

    /// The send's `content`: each file the message names, copied into the runner
    /// session in the message's order. A file already copied for this runner
    /// session is reused while the runner still holds it committed, so a resent
    /// message never uploads twice. Every refusal comes before the send writes
    /// anything. The inner `Err` is a call that did not reach the runner.
    async fn prompt_content(
        &self,
        target: &dyn SendTarget,
        request: &SendRequest,
        meta: &HeadMeta,
        describe: Option<&RoleDescribe>,
        device: Option<&str>,
        selected: Option<&retry_unsent::Selected>,
    ) -> Result<Result<Vec<ContentPart>, String>, SendRefusal> {
        if let Some(selected) = selected {
            if selected.uploads.len() != request.attachments().len() {
                return Err(retry_unsent::incomplete());
            }
            if !selected.uploads.is_empty()
                && !describe.is_some_and(|d| {
                    d.declares("attachments")
                        && (!request.text.trim().is_empty() || d.declares("media_only_send"))
                })
            {
                return Err(retry_unsent::incomplete());
            }
            // Idempotent receipt lookup compares upload IDs, even if the files
            // have expired since dispatch. Never allocate new IDs on a replay.
            return Ok(Ok(selected
                .uploads
                .iter()
                .cloned()
                .map(ContentPart::upload)
                .collect()));
        }
        if request.attachments().is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let Some(uploads) = self.uploads.clone() else {
            return Err(SendRefusal::new(
                "provider_unavailable",
                "upload storage is unavailable",
            ));
        };
        // A runner without the group ignores `content` and would drop the files.
        let Some(describe) = describe.filter(|describe| describe.declares("attachments")) else {
            return Err(SendRefusal::new(
                MEDIA_UNSUPPORTED,
                "this session's runner takes no files in the prompt; place them in the project",
            ));
        };
        // Only a runner declaring `media_only_send` stores a message of files
        // alone. Elsewhere the app's own words are needed, and none are made up.
        if request.text.trim().is_empty() && !describe.declares("media_only_send") {
            return Err(SendRefusal::new(
                FILES_NEED_TEXT,
                "a message with files needs text too",
            ));
        }
        let Some(device) = device else {
            return Err(SendRefusal::new(
                super::uploads::codes::UPLOAD_NOT_YOURS,
                "only the device that uploaded a file may send it",
            ));
        };
        let mut files = Vec::with_capacity(request.attachments().len());
        for id in request.attachments() {
            let (uploads, device, session, id) = (
                uploads.clone(),
                device.to_owned(),
                request.session.clone(),
                id.clone(),
            );
            let file =
                tokio::task::spawn_blocking(move || uploads.prompt_file(&device, &session, &id))
                    .await
                    .map_err(|error| store_error(error.to_string()))?
                    .map_err(|error| SendRefusal {
                        code: error.code,
                        message: error.message,
                        detail: error.detail,
                    })?;
            files.push(file);
        }
        self.validate_prompt_files(meta, &files).await?;
        let reference = target.reference();
        let runner = format!("{}/{}", reference.runner, reference.session);
        let mut content = Vec::with_capacity(files.len());
        for file in files {
            // The copy this upload already has in the runner session, or else one
            // an earlier attempt made of the same bytes under another upload id.
            let mut kept = file
                .runner_upload
                .as_ref()
                .filter(|kept| kept.runner == runner)
                .map(|kept| kept.upload_id.clone());
            if kept.is_none() {
                let (uploads, device, session, file, runner) = (
                    uploads.clone(),
                    device.to_owned(),
                    request.session.clone(),
                    file.clone(),
                    runner.clone(),
                );
                kept = tokio::task::spawn_blocking(move || {
                    uploads.runner_copy(&device, &session, &file, &runner)
                })
                .await
                .map_err(|error| store_error(error.to_string()))?
                .map_err(|error| store_error(error.to_string()))?;
            }
            let mut copied = None;
            if let Some(kept) = kept {
                match target
                    .call("session.upload_status", json!({"upload_id": kept}))
                    .await
                {
                    Ok(status) if status["state"] == "committed" => copied = Some(kept),
                    Ok(_) | Err(RunnerError::Refused { .. }) => {}
                    Err(RunnerError::Unreachable(message)) => return Ok(Err(message)),
                }
            }
            let upload_id = match copied {
                Some(upload_id) => upload_id,
                None => match self.copy_to_runner(target, &file).await? {
                    Ok(upload_id) => upload_id,
                    Err(message) => return Ok(Err(message)),
                },
            };
            let recorded = RunnerUpload {
                runner: runner.clone(),
                upload_id: upload_id.clone(),
            };
            let (uploads, id) = (uploads.clone(), file.upload_id.clone());
            tokio::task::spawn_blocking(move || uploads.record_runner_upload(&id, Some(&recorded)))
                .await
                .map_err(|error| store_error(error.to_string()))?
                .map_err(|error| store_error(error.to_string()))?;
            content.push(ContentPart::upload(upload_id));
        }
        Ok(Ok(content))
    }

    /// Upload one prompt file to the runner session: begin, append in pieces of
    /// the contract's largest chunk, commit. Answers the runner's upload id. The
    /// inner `Err` is a call that did not reach the runner; an upload left open
    /// that way is dropped by the runner after its hour.
    async fn copy_to_runner(
        &self,
        target: &dyn SendTarget,
        file: &super::uploads::PromptFile,
    ) -> Result<Result<String, String>, SendRefusal> {
        let bytes = tokio::fs::read(&file.blob)
            .await
            .map_err(|error| store_error(format!("upload {}: {error}", file.upload_id)))?;
        if bytes.len() as u64 != file.size {
            return Err(store_error(format!(
                "upload {} holds {} of its {} bytes",
                file.upload_id,
                bytes.len(),
                file.size
            )));
        }
        let call = |method: &'static str, params: Value| async move {
            match target.call(method, params).await {
                Ok(reply) => Ok(Ok(reply)),
                Err(RunnerError::Unreachable(message)) => Ok(Err(message)),
                Err(RunnerError::Refused {
                    code,
                    message,
                    detail,
                }) => Err(refused(&code, &message, detail.as_ref())),
            }
        };
        let begun = match call(
            "session.upload_begin",
            json!({"mime": file.mime, "bytes": file.size, "sha256": file.sha256}),
        )
        .await?
        {
            Ok(reply) => reply,
            Err(message) => return Ok(Err(message)),
        };
        let Some(upload_id) = begun["upload_id"].as_str().filter(|id| !id.is_empty()) else {
            return Err(SendRefusal::new(
                "invalid_provider_reply",
                "the runner's upload_begin reply names no upload_id",
            ));
        };
        let upload_id = upload_id.to_owned();
        for (index, piece) in bytes.chunks(CHUNK_MAX).enumerate() {
            let offset = (index * CHUNK_MAX) as u64;
            let appended = json!({"upload_id": upload_id, "offset": offset, "data": crate::base64::encode(piece)});
            if let Err(message) = call("session.upload_append", appended).await? {
                return Ok(Err(message));
            }
        }
        match call("session.upload_commit", json!({"upload_id": upload_id})).await? {
            Ok(committed) if committed["sha256"] == file.sha256.as_str() => Ok(Ok(upload_id)),
            Ok(_) => Err(SendRefusal::new(
                "invalid_provider_reply",
                "the runner committed an upload with a different sha256",
            )),
            Err(message) => Ok(Err(message)),
        }
    }

    /// Mark each file of an accepted send as sent: the runner holds its bytes now.
    /// A failure leaves the blob to expire with the upload; it is never resent.
    async fn mark_sent(&self, attachments: &[String]) {
        let Some(uploads) = self.uploads.clone() else {
            return;
        };
        if attachments.is_empty() {
            return;
        }
        let ids = attachments.to_vec();
        let outcome = tokio::task::spawn_blocking(move || {
            ids.iter().try_for_each(|id| uploads.mark_sent(id))
        })
        .await;
        if !matches!(outcome, Ok(Ok(()))) {
            tracing::warn!(target: "app_send", reason = "upload_sent_unrecorded", "a sent upload could not be recorded as sent");
        }
    }

    /// A worker message joins the run in progress or is refused at once: the
    /// session head names the active run. Its lifetime bounds the steer; expiry
    /// after [`WORKER_STEER_EXPIRY`] is only a backstop. The inner `Err` is a call
    /// that did not reach the runner.
    #[allow(clippy::type_complexity)]
    async fn worker_steer(
        &self,
        target: &dyn SendTarget,
        request: &SendRequest,
        head: &Value,
        content: &[ContentPart],
    ) -> Result<Result<(String, Value, Option<(i64, String)>), String>, SendRefusal> {
        // A held worker steer is followed across restarts from its stored row, which
        // names the session but not its harness, so recovery could only reopen a Broca
        // worker. Until the row carries the harness, other harnesses' workers refuse.
        if request
            .harness
            .as_deref()
            .is_some_and(|harness| harness != "broca")
        {
            return Err(SendRefusal::new(
                "unsupported",
                "steering a worker on this harness from the app is not served yet",
            ));
        }
        if head["last_run_state"]["state"].as_str()
            != Some(cortexkit_role_llm_runner::run::states::ACTIVE)
        {
            return Err(SendRefusal::new(
                codes::TASK_PAUSED,
                "the worker has no run in progress; a message to a worker can only join a running turn",
            ));
        }
        let run_id = head["last_run_state"]["run_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                SendRefusal::new("invalid_provider_reply", "active worker head has no run_id")
            })?
            .to_owned();
        let send_id = runner_send_id(target.reference(), send_key(request)?, Role::Worker);
        let expires = (self.clock)().saturating_add(WORKER_STEER_EXPIRY.as_millis() as i64);
        let steer = Planned::Order(
            DeliveryOrder::new(vec![Order::Steer]).with_expires_at_ms(expires.max(0) as u64),
        );
        let body = runner_body(request, &send_id, &steer, content, false)?;
        match target.call("session.send", body).await {
            Ok(reply) => Ok(Ok((send_id, reply, Some((expires, run_id))))),
            Err(RunnerError::Unreachable(message)) => {
                self.note_unanswered(request);
                Ok(Err(message))
            }
            Err(RunnerError::Refused {
                code,
                message,
                detail,
            }) => Err(refused(&code, &message, detail.as_ref())),
        }
    }

    /// The runner may have this message though nothing here records it, so
    /// taking it back can't promise that it's gone.
    fn note_unanswered(&self, request: &SendRequest) {
        if let Some(id) = &request.client_message_id {
            self.unanswered.guard().note(&request.session, id);
        }
    }

    /// Follow a held worker steer until it lands or its target run ends. A pending
    /// steer is retracted when that run ends, so it cannot join a later turn.
    ///
    /// Before the deadline an unanswered check just waits for the next one. After
    /// it, the send is settled from one answer: delivered keeps the first receipt,
    /// expired or never landed (still pending, or unknown to the runner) becomes
    /// `steer_expired`. A runner that cannot be asked leaves the row followed, and
    /// the recovery sweep tries again; no outcome is ever assumed.
    ///
    /// A head send is followed the same way for as long as the runner holds it:
    /// delivered removes it from the session's queued list, and any undelivered end
    /// lists it as unsent with the runner's reason. Its receipt is left as accepted.
    fn follow(
        &self,
        target: Arc<dyn SendTarget>,
        session: String,
        client_message_id: Option<String>,
        send_id: String,
        follow: Follow,
    ) {
        let key = (session.clone(), send_id.clone());
        let nudged = Arc::new(tokio::sync::Notify::new());
        {
            let mut following = self.following.guard();
            if following.contains_key(&key) {
                return;
            }
            following.insert(key.clone(), nudged.clone());
        }
        let following = self.following.clone();
        let receipts = self.receipts.clone();
        let changed = self.queue_changed.clone();
        let clock = self.clock.clone();
        let notices_live = self.notices_live.clone();
        let mut tasks = self.tasks.guard();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let settle_after = match &follow {
                Follow::Steer { until, .. } => {
                    until.saturating_add(SETTLE_GRACE.as_millis() as i64)
                }
                Follow::Head { give_up_at } => *give_up_at,
            };
            let mut retractable = None;
            let mut told = None;
            // A row recovered after its deadline is settled at once.
            let mut wait = clock() <= settle_after;
            let mut first = true;
            loop {
                if wait {
                    let interval =
                        if !first && notices_live.load(std::sync::atomic::Ordering::Relaxed) {
                            BACKSTOP_INTERVAL
                        } else {
                            FOLLOW_INTERVAL
                        };
                    tokio::select! {
                        () = tokio::time::sleep(interval) => {}
                        () = nudged.notified() => {}
                    }
                    first = false;
                }
                wait = true;
                // Its message was read in the chat meanwhile.
                if !following.guard().contains_key(&key) {
                    return;
                }
                let past = clock() > settle_after;
                let answer = target
                    .call(SESSION_SEND_STATUS, json!({"send_id": send_id}))
                    .await;
                if let (Ok(reply), Some(id)) = (answer.as_ref(), client_message_id.as_deref()) {
                    let awaits = send_awaits(reply);
                    note_awaits(&receipts, &changed, &session, id, awaits.as_ref());
                }
                // What the runner says decides what the person sees of their
                // message, so the log has each answer, once while it stays.
                let now_told = told_of(&answer);
                if told.as_ref() != Some(&now_told) {
                    let (is_read, state) = &now_told;
                    if *is_read {
                        tracing::info!(target: "app_send", session = %session, %send_id,
                            %state, "a queued send's state");
                    } else {
                        tracing::warn!(target: "app_send", session = %session, %send_id,
                            reason = %state, "a queued send's state can't be read");
                    }
                }
                told = Some(now_told);
                // A head send's answer, kept to ask why its run ended without it.
                let head_answer = match &follow {
                    Follow::Head { .. } => answer.as_ref().ok().cloned(),
                    Follow::Steer { .. } => None,
                };
                let fate = match &follow {
                    Follow::Steer { run_id, .. } => {
                        let submission = answer
                            .as_ref()
                            .ok()
                            .and_then(|reply| reply["submission_id"].as_str())
                            .map(str::to_owned);
                        match steer_fate(answer, past) {
                            Fate::Waiting => {
                                pending_steer_fate(
                                    target.as_ref(),
                                    &send_id,
                                    run_id.as_deref(),
                                    submission.as_deref(),
                                    &mut retractable,
                                    past,
                                )
                                .await
                            }
                            fate => fate,
                        }
                    }
                    Follow::Head { .. } => match head_fate(answer.as_ref()) {
                        Fate::Waiting if past => Fate::Unsent(HOLD_EXPIRED.into()),
                        fate => fate,
                    },
                };
                let expired = (fate == Fate::Expired)
                    .then(|| steer_expired_for(&send_id, client_message_id.as_deref()));
                let ended = match fate {
                    Fate::Expired => Some(End::Unsent(codes::STEER_EXPIRED.into())),
                    Fate::Delivered => Some(End::Delivered),
                    Fate::Unsent(reason) => Some(End::Unsent(reason)),
                    Fate::Unconfirmed => Some(End::Unconfirmed),
                    Fate::Unanswered if past => break,
                    Fate::Waiting | Fate::Unanswered => None,
                };
                if let Some(end) = ended {
                    let now = clock();
                    let run_end = match end {
                        End::Unsent(_) => {
                            ended_run(target.as_ref(), head_answer.as_ref(), now).await
                        }
                        End::Delivered | End::Unconfirmed => None,
                    };
                    // A settled send waits on nothing.
                    if let Some(id) = client_message_id.as_deref() {
                        note_awaits(&receipts, &changed, &session, id, None);
                    }
                    if let Some(updated) = dequeue(
                        &receipts,
                        &session,
                        client_message_id.as_deref(),
                        end,
                        expired,
                        run_end,
                        now,
                    )
                    .await
                    {
                        if updated {
                            let _ = changed.send(session.clone());
                        }
                    }
                    break;
                }
            }
            following.guard().remove(&key);
        });
    }

    /// The runner says the send `send_id` changed state: its follower asks
    /// `session.send_status` now instead of at its next [`FOLLOW_INTERVAL`]. A
    /// runner publishes this on the message bus (`send_state.v1`), and the
    /// notice carries no state worth trusting, so the follower's own read
    /// decides what happened, exactly as on a timed check. Answers whether a
    /// task here follows the send; a send it doesn't is not this module's, or
    /// has already been settled.
    pub fn nudge(&self, send_id: &str) -> bool {
        let following = self.following.guard();
        let mut found = false;
        for ((_, followed), nudged) in following.iter() {
            if followed == send_id {
                nudged.notify_one();
                found = true;
            }
        }
        found
    }

    /// Resume following every stored worker steer no task here follows yet: those
    /// held when the module last stopped, and those a sweep could not settle
    /// because the runner did not answer. Bounded by [`RECOVERY_BATCH`] per sweep.
    async fn recover(&self) {
        let Some(receipts) = self.receipts.clone() else {
            return;
        };
        let after = self.receipt_cursor.guard().clone();
        let rows = match tokio::task::spawn_blocking(move || {
            receipts.followed_after(RECOVERY_BATCH, &after)
        })
        .await
        {
            Ok(Ok(rows)) => rows,
            _ => {
                tracing::warn!(target: "app_send", reason = "followed_sends_unreadable", "held app sends could not be read");
                return;
            }
        };
        *self.receipt_cursor.guard() = rows
            .last()
            .filter(|_| rows.len() == RECOVERY_BATCH)
            .map(|row| (row.session.clone(), row.client_message_id.clone()))
            .unwrap_or_default();
        for row in rows {
            let key = (row.session.clone(), row.send_id.clone());
            if self.following.guard().contains_key(&key) {
                continue;
            }
            // An unreachable lookup leaves the row for the next sweep. Only Broca workers
            // are followed (`worker_steer`), so the row's session is a Broca one.
            let Ok(target) = self.targets.open(&row.session, None).await else {
                continue;
            };
            self.follow(
                target,
                row.session,
                Some(row.client_message_id),
                row.send_id,
                Follow::Steer {
                    until: row.follow_until,
                    run_id: row.run_id,
                },
            );
        }
        // A queue row can outlive its receipt, and one that came with an agent
        // moving here from another computer has none, since a move carries no
        // receipts.
        let Some(receipts) = self.receipts.clone() else {
            return;
        };
        let after = self.queue_cursor.guard().clone();
        let queued = match tokio::task::spawn_blocking(move || {
            receipts.queue().queued_after(RECOVERY_BATCH, &after)
        })
        .await
        {
            Ok(Ok(rows)) => rows,
            _ => {
                tracing::warn!(target: "app_send", reason = "queued_sends_unreadable", "queued app sends could not be read");
                return;
            }
        };
        *self.queue_cursor.guard() = queued
            .last()
            .filter(|_| queued.len() == RECOVERY_BATCH)
            .map(|row| (row.session.clone(), row.client_message_id.clone()))
            .unwrap_or_default();
        for row in queued {
            let key = (row.session.clone(), row.send_id.clone());
            if self.following.guard().contains_key(&key) {
                continue;
            }
            let Ok(target) = self
                .targets
                .open(&row.session, row.harness.as_deref())
                .await
            else {
                continue;
            };
            // An earlier process may have stopped before anybody heard of it.
            self.tell_person_wrote(target.clone(), row.session.clone(), row.accepted_at);
            self.follow(
                target,
                row.session,
                Some(row.client_message_id),
                row.send_id,
                match row.steer_until {
                    Some(until) => Follow::Steer {
                        until,
                        run_id: None,
                    },
                    None => Follow::Head {
                        give_up_at: row.accepted_at.saturating_add(HEAD_HOLD.as_millis() as i64),
                    },
                },
            );
        }
    }

    /// Start the background work a serving module runs: receipt pruning, and the
    /// recovery sweep that resumes held worker steers, first at once and then every
    /// [`RECOVERY_INTERVAL`]. Neither blocks the caller. The sweep holds the sender
    /// weakly, so it ends with it. Each task comes with a name for health reports.
    pub fn start(self: &Arc<Self>) -> Vec<(&'static str, tokio::task::JoinHandle<()>)> {
        let mut started = Vec::new();
        let _ = self.me.set(Arc::downgrade(self));
        if let Some(pruning) = self.spawn_pruning() {
            started.push(("send receipt pruning", pruning));
        }
        let sender = Arc::downgrade(self);
        let follow_up = tokio::spawn(async move {
            loop {
                match sender.upgrade() {
                    Some(sender) => {
                        sender.resume_kept();
                        sender.recover().await;
                    }
                    None => return,
                }
                tokio::time::sleep(RECOVERY_INTERVAL).await;
            }
        });
        started.push(("held send follow-up", follow_up));
        started
    }
}

/// What a follower watches a send for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Follow {
    /// A held worker steer, bound to its run (absent only for legacy receipts).
    Steer { until: i64, run_id: Option<String> },
    /// A head send, for as long as the runner holds it, and at most until
    /// `give_up_at`, after which a send still waiting is listed as unsent.
    Head { give_up_at: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fate {
    Delivered,
    /// A worker steer that expired before a run took it.
    Expired,
    /// A head send that ended undelivered, with the reason the phone shows.
    Unsent(String),
    /// The runner handed the send on but can't confirm it ran (`delivered.as:
    /// unknown`), and never sends it again.
    Unconfirmed,
    Waiting,
    Unanswered,
}

use super::send_queue::End;

// After restoring a runner's store, only its record of acceptance may remain.
// Unlike an unreachable runner, it has answered for good.
const OUTCOME_UNKNOWN: &str = "outcome_unknown";

/// What an answer of `session.send_status` says, for the log: the send's state,
/// with where it was delivered, or why there is none. `false` when the answer
/// leaves open what became of a send the runner took.
fn told_of(answer: &Result<Value, RunnerError>) -> (bool, String) {
    match answer {
        Ok(reply) => match serde_json::from_value::<SendReply>(reply.clone()) {
            Ok(read) => match reply["delivered"]["as"].as_str() {
                Some(place) => (true, format!("{}:{place}", read.state)),
                None => (true, read.state),
            },
            Err(_) => (false, "undecodable".into()),
        },
        Err(RunnerError::Refused { code, .. }) => {
            let fate = head_fate(answer.as_ref());
            let is_open = matches!(fate, Fate::Unanswered | Fate::Unconfirmed);
            (!is_open, code.clone())
        }
        // It may only be restarting, and is asked again.
        Err(RunnerError::Unreachable(_)) => (true, "unreachable".into()),
    }
}

/// A held worker steer's fate from one `session.send_status` answer. Past its deadline, an
/// answer of `pending` or an unknown send settles it as expired.
fn steer_fate(answer: Result<Value, RunnerError>, past: bool) -> Fate {
    match answer {
        Err(RunnerError::Refused { code, .. }) if code == OUTCOME_UNKNOWN => Fate::Unconfirmed,
        Ok(reply) => match serde_json::from_value::<SendReply>(reply) {
            Ok(reply) if reply.state == states::EXPIRED => Fate::Expired,
            Ok(reply)
                if matches!(
                    reply.state.as_str(),
                    states::SUPERSEDED | states::TEMPLATE_PART_GONE
                ) =>
            {
                Fate::Unsent(reply.state)
            }
            Ok(reply) if reply.state == states::NOT_DELIVERED => {
                Fate::Unsent(not_delivered_reason(&reply))
            }
            Ok(reply) if unconfirmed(&reply) => Fate::Unconfirmed,
            Ok(reply) if reply.state != states::PENDING || settled(&reply) => Fate::Delivered,
            Ok(_) if past => Fate::Expired,
            Ok(_) => Fate::Waiting,
            Err(_) => Fate::Unanswered,
        },
        // The runner keeps no record of a send it never wrote.
        Err(RunnerError::Refused { code, .. })
            if code == cortexkit_role_llm_runner::errors::UNKNOWN_SEND && past =>
        {
            Fate::Expired
        }
        // Withdrawn before it joined a step: the run it was sent into is over,
        // and `session.send_status` answers as a re-send would, by refusing.
        Err(RunnerError::Refused { code, .. })
            if code == cortexkit_role_llm_runner::errors::SEND_RETRACTED =>
        {
            Fate::Unsent(RUN_ENDED.into())
        }
        Err(_) => Fate::Unanswered,
    }
}

/// A pending steer may only join the run observed at send time. Retract serializes
/// with delivery; if delivery won, its durable status, not the retract reply,
/// decides whether the phone may show it as delivered.
async fn pending_steer_fate(
    target: &dyn SendTarget,
    send_id: &str,
    run_id: Option<&str>,
    submission_id: Option<&str>,
    retractable: &mut Option<bool>,
    past: bool,
) -> Fate {
    let Some(run_id) = run_id else {
        // Older receipts do not identify a run, so only their expiry is safe.
        return Fate::Waiting;
    };
    let Ok(head) = target.call("session.head", json!({})).await else {
        return Fate::Unanswered;
    };
    if serde_json::from_value::<HeadMeta>(super::broca::without_malformed_facts(&head).into_owned())
        .is_err()
    {
        return Fate::Unanswered;
    }
    if head["last_run_state"]["run_id"] == run_id
        && head["last_run_state"]["state"] == cortexkit_role_llm_runner::run::states::ACTIVE
    {
        return Fate::Waiting;
    }
    if retractable.is_none() {
        let Ok(describe) = target.call("role.describe", json!({})).await else {
            return Fate::Unanswered;
        };
        let Some(groups) = describe["capabilities"].as_array() else {
            return Fate::Unanswered;
        };
        let supported = groups
            .iter()
            .any(|group| group == cortexkit_role_llm_runner::capabilities::RETRACT);
        *retractable = Some(supported);
        if !supported {
            tracing::warn!(target: "app_send", reason = "retract_unsupported", %send_id, %run_id,
                "worker steer cannot be withdrawn at run end; waiting for backstop expiry");
        }
    }
    if *retractable == Some(false) {
        return Fate::Waiting;
    }
    let Some(submission_id) = submission_id else {
        return Fate::Unanswered;
    };
    match target
        .call("session.retract", json!({"submission_id": submission_id}))
        .await
    {
        Ok(reply) if reply == "retracted" => Fate::Unsent(RUN_ENDED.into()),
        // Retract is owner-only, and a phone send reaches a worker as a plan-named
        // sender, so a runner that grants it only to the owner refuses it every
        // time. Stop asking, and let the steer settle at its deadline: the runner
        // never delivers it after `expires_at_ms`.
        Err(RunnerError::Refused { code, .. }) if code == "scope_owner_mismatch" => {
            *retractable = Some(false);
            tracing::warn!(target: "app_send", reason = "retract_refused", %code, %send_id, %run_id,
                "worker steer cannot be withdrawn at run end; waiting for its deadline");
            steer_fate(
                target
                    .call(SESSION_SEND_STATUS, json!({"send_id": send_id}))
                    .await,
                past,
            )
        }
        Ok(_) | Err(RunnerError::Refused { .. }) => steer_fate(
            target
                .call(SESSION_SEND_STATUS, json!({"send_id": send_id}))
                .await,
            past,
        ),
        Err(_) => Fate::Unanswered,
    }
}

/// A head send's fate from one `session.send_status` answer (or the send's own reply).
/// Delivered once its message is in a step or a turn; unconfirmed when it was handed
/// to a run that can't confirm it; unsent when the runner ended it undelivered,
/// naming why; waiting while it is queued or handed to the host without a confirmed
/// landing.
fn head_fate(answer: Result<&Value, &RunnerError>) -> Fate {
    match answer {
        Ok(reply) => match serde_json::from_value::<SendReply>(reply.clone()) {
            Ok(reply) => head_reply_fate(&reply),
            Err(_) => Fate::Unanswered,
        },
        // A session the runner no longer has can't take the send.
        Err(RunnerError::Refused { code, .. })
            if matches!(
                code.as_str(),
                "session_unknown" | "not_found" | "session_ended"
            ) =>
        {
            Fate::Unsent(SESSION_ENDED.into())
        }
        // The runner took the send and says now that it has no record of it. So
        // nobody knows, and offering to send the words again could run them
        // twice.
        Err(RunnerError::Refused { code, .. })
            if matches!(
                code.as_str(),
                cortexkit_role_llm_runner::errors::UNKNOWN_SEND | OUTCOME_UNKNOWN
            ) =>
        {
            Fate::Unconfirmed
        }
        // Withdrawn before it ran, so the words never reached the agent.
        Err(RunnerError::Refused { code, .. })
            if code == cortexkit_role_llm_runner::errors::SEND_RETRACTED =>
        {
            Fate::Unsent(WITHDRAWN.into())
        }
        Err(_) => Fate::Unanswered,
    }
}

fn head_reply_fate(reply: &SendReply) -> Fate {
    if unconfirmed(reply) {
        return Fate::Unconfirmed;
    }
    if settled(reply) {
        return Fate::Delivered;
    }
    match reply.state.as_str() {
        states::EXPIRED | states::SUPERSEDED | states::TEMPLATE_PART_GONE => {
            Fate::Unsent(reply.state.clone())
        }
        // The run that would have carried it ended without it.
        states::FINISHED => Fate::Unsent(
            reply
                .reason
                .clone()
                .unwrap_or_else(|| NOT_SENT_REASON.into()),
        ),
        // The runner held the send but never got it to the host or past routing:
        // final for this send id, so the app sends the words again as a new one.
        states::NOT_DELIVERED => Fate::Unsent(not_delivered_reason(reply)),
        _ => Fate::Waiting,
    }
}

/// Why a `not_delivered` send wasn't delivered, as the runner names it
/// (`handover_failed`, `routing_refused`, or a reason a later contract adds).
/// The contract requires one, so a reply that decoded always has it.
fn not_delivered_reason(reply: &SendReply) -> String {
    reply
        .reason
        .clone()
        .unwrap_or_else(|| NOT_SENT_REASON.into())
}

/// What a runner's `session.send_status` answer says the send waits on. An
/// answer whose `send_awaits` doesn't decode names nothing.
fn send_awaits(reply: &Value) -> Option<cortexkit_role_llm_runner::awaits::RunAwaits> {
    serde_json::from_value(reply.get("send_awaits")?.clone()).ok()
}

/// Note what a queued send waits on, and wake the chat's watches when that
/// changes the apps' list.
fn note_awaits(
    receipts: &Option<Arc<Receipts>>,
    changed: &broadcast::Sender<String>,
    session: &str,
    id: &str,
    awaits: Option<&cortexkit_role_llm_runner::awaits::RunAwaits>,
) {
    if let Some(receipts) = receipts {
        if receipts.queue().note_awaits(session, id, awaits) {
            let _ = changed.send(session.to_owned());
        }
    }
}

/// Take a followed send off the queued list: delivered removes it, an undelivered
/// end keeps it as unsent, with the code its run ended with when there is one, and
/// an unconfirmed one keeps it as unknown. Whether the list changed.
async fn dequeue(
    receipts: &Option<Arc<Receipts>>,
    session: &str,
    id: Option<&str>,
    end: End,
    receipt: Option<Value>,
    run_end: Option<super::send_queue::EndedRun>,
    now: i64,
) -> Option<bool> {
    let (Some(receipts), Some(id)) = (receipts.clone(), id) else {
        return Some(false);
    };
    let outcome = match &end {
        End::Delivered => "delivered".to_owned(),
        End::Unsent(reason) => format!("unsent:{reason}"),
        End::Unconfirmed => "unknown".to_owned(),
    };
    let (session, id) = (session.to_owned(), id.to_owned());
    let (logged_session, logged_id) = (session.clone(), id.clone());
    let result = tokio::task::spawn_blocking(move || {
        receipts.settle(&session, &id, receipt.as_ref(), &end, run_end.as_ref(), now)
    })
    .await;
    match result {
        Ok(Ok(changed)) => {
            if changed {
                tracing::info!(target: "app_send", session = %logged_session,
                    client_message_id = %logged_id, outcome = %outcome,
                    "queued send settled");
            }
            Some(changed)
        }
        _ => {
            tracing::warn!(target: "app_send", reason = "queue_settle_failed", "an app send's queued entry was not updated");
            None
        }
    }
}

enum Planned {
    String(Delivery),
    Order(DeliveryOrder),
}

fn send_key(request: &SendRequest) -> Result<(&'static str, &str), SendRefusal> {
    match (
        request.client_message_id.as_deref(),
        request.send_id.as_deref(),
    ) {
        (Some(id), _) => Ok(("client_message_id", id)),
        (None, Some(id)) => Ok(("send_id", id)),
        _ => Err(SendRefusal::new(
            "invalid_request",
            "a send needs a clientMessageId or send_id so a retry can be identified",
        )),
    }
}

/// The runner key: derived from what is delivered, never from the attempt, so every
/// retry of one app message names the same send, and two sessions' messages never
/// share one.
///
/// Every mode to a head shares one key, so a later repeat in another mode is
/// refused by the runner instead of delivered again. A worker steer has its own
/// key: the head delivery tried first on a worker is refused without being
/// recorded, but keeping the two apart means a retry of that probe can never be
/// mistaken for a reuse of the steer's key.
fn runner_send_id(reference: &SessionRef, (kind, id): (&str, &str), role: Role) -> String {
    let role = match role {
        Role::Head => "head",
        Role::Worker => "worker-steer",
    };
    // The namespace keeps Thalamus's name, which sent these messages before this
    // module: a message retried after the move derives the key it was first sent
    // under, so the runner recognizes the repeat. A JSON value's text is its
    // compact serialization, the bytes this digest has always covered.
    let digest = Sha256::digest(
        json!([
            "thalamus-app-send",
            reference.runner,
            reference.session,
            kind,
            id,
            role
        ])
        .to_string(),
    );
    format!("app-{:x}", digest)
}

/// The runner's `session.send` request. Its plain fields always serialize; were
/// that ever to fail, the send is refused before anything reaches the runner.
fn runner_body(
    request: &SendRequest,
    send_id: &str,
    delivery: &Planned,
    content: &[ContentPart],
    wait_for_account: bool,
) -> Result<Value, SendRefusal> {
    let mut body = RunnerSend::new(request.text.clone(), send_id);
    if wait_for_account {
        body = body.with_wait_for_account(true);
    }
    body = match delivery {
        Planned::String(mode) => body.with_delivery(*mode),
        Planned::Order(order) => body.with_delivery_order(order),
    };
    if let Some(id) = &request.client_message_id {
        body = body.with_client_message_id(id.clone());
    }
    // A message without files keeps its bytes: the member is left out, not empty.
    if !content.is_empty() {
        body = body.with_content(content.to_vec());
    }
    serde_json::to_value(&body)
        .map_err(|error| SendRefusal::new("internal", format!("cannot encode the send: {error}")))
}

/// Whether a refusal names `delivery` (`detail.field == "delivery"`).
///
/// The send reads an `invalid_params` refusal naming `delivery`, answered to the
/// head delivery it tries first, as "this session is a worker". That rests on one
/// assumption: prefrontal's plans grant a head's entry for this module `idle_start` and
/// `interrupt`, and a worker's entry neither, so only a worker's
/// plan refuses the head delivery this way. The refusal writes nothing, so the
/// probe is safe. No direct signal for the session's kind exists yet: Entorhinal's
/// session replies and the runner's reads carry none. If one is added, it should
/// replace this probe.
fn names_delivery(detail: Option<&Value>) -> bool {
    detail.and_then(|detail| detail["field"].as_str()) == Some("delivery")
}

/// The runner handed the send on but can't confirm it ran (`delivered.as:
/// unknown`): it records the outcome as unknown and never sends it again.
fn unconfirmed(reply: &SendReply) -> bool {
    reply.delivered.as_ref().is_some_and(|delivered| {
        delivered.r#as() == cortexkit_role_llm_runner::send::DeliveredAs::Unknown
    })
}

/// Whether a reply says the send left the queue: rendered into a step or a turn,
/// or handed to a run that cannot confirm it (`unknown`, which is never re-sent).
fn settled(reply: &SendReply) -> bool {
    reply.delivered.as_ref().is_some_and(|delivered| {
        delivered.is_delivered()
            || delivered.r#as() == cortexkit_role_llm_runner::send::DeliveredAs::Unknown
    })
}

fn accepted(send_id: &str, request: &SendRequest) -> Value {
    let mut receipt = accepted_for(send_id, request.client_message_id.as_deref());
    if let Some(id) = &request.send_id {
        receipt["sendId"] = json!(id);
    }
    receipt
}

fn accepted_for(send_id: &str, client_message_id: Option<&str>) -> Value {
    let mut receipt = json!({"ok": true, "effectId": send_id});
    if let Some(id) = client_message_id {
        receipt["clientMessageId"] = json!(id);
        receipt["duplicate"] = json!(false);
    }
    receipt
}

fn steer_expired_for(send_id: &str, client_message_id: Option<&str>) -> Value {
    let mut receipt = json!({
        "ok": false, "effectId": send_id, "code": codes::STEER_EXPIRED, "terminal": true,
    });
    if let Some(id) = client_message_id {
        receipt["clientMessageId"] = json!(id);
        receipt["duplicate"] = json!(false);
    }
    receipt
}

fn not_sent(send_id: Option<&str>, request: &SendRequest, message: &str) -> Value {
    let mut receipt = json!({
        "ok": false, "code": codes::NOT_SENT, "terminal": false, "message": message,
    });
    if let Some(send_id) = send_id {
        receipt["effectId"] = json!(send_id);
    }
    if let Some(id) = &request.client_message_id {
        receipt["clientMessageId"] = json!(id);
    }
    receipt
}

fn conflict() -> SendRefusal {
    SendRefusal::new(
        codes::CONFLICT,
        "clientMessageId was already used for different text or attachments",
    )
}

/// `call`'s answer, or, past `deadline`, an unreachable runner. A call cut off
/// so may still reach the runner; the send that follows goes under the same
/// send id, which the runner answers with the send it already has.
async fn within(
    deadline: Option<tokio::time::Instant>,
    call: impl std::future::Future<Output = Result<Value, RunnerError>>,
) -> Result<Value, RunnerError> {
    let Some(deadline) = deadline else {
        return call.await;
    };
    tokio::time::timeout_at(deadline, call)
        .await
        .unwrap_or_else(|_| {
            Err(RunnerError::Unreachable(format!(
                "the runner didn't answer within {} s",
                SEND_ANSWER_WAIT.as_secs()
            )))
        })
}

/// The send's content digest, over its text and each named file's bytes, which a
/// repeat must match.
fn content_digest(request: &SendRequest, files: &[(String, u64)]) -> String {
    let content = match files {
        [] => request.content(),
        files => {
            let digests: Vec<String> = files.iter().map(|(sha256, _)| sha256.clone()).collect();
            request.content_by_bytes(&digests)
        }
    };
    format!("{:x}", Sha256::digest(content.to_string()))
}

fn store_error(message: String) -> SendRefusal {
    SendRefusal::new("store_error", message)
}

/// Map the runner's refusal onto the app's codes. Every refusal wrote nothing.
pub(super) fn refused(code: &str, message: &str, detail: Option<&Value>) -> SendRefusal {
    let field = detail.and_then(|detail| detail["field"].as_str());
    let said = format!("the runner answered {code}: {message}");
    match code {
        // The session's plan does not name this module as a sender, or does not
        // grant it the delivery asked for.
        "scope_owner_mismatch" => SendRefusal::new(codes::NOT_AUTHORIZED, said),
        "invalid_params" if field == Some("delivery") => {
            SendRefusal::new(codes::NOT_AUTHORIZED, said)
        }
        "send_id_reuse" => conflict(),
        "session_unknown" | "unknown_session" => SendRefusal::new(codes::NOT_FOUND, said),
        // The runner finds the session's name under more than one project and
        // can't tell which chat is meant, as a read of it is told.
        super::broca::SESSION_ADDRESS_AMBIGUOUS => SendRefusal::new(codes::NOT_FOUND, said),
        "delivery_unsupported" => SendRefusal::new(codes::UNSUPPORTED, said),
        "context_ceiling" => SendRefusal::new("context_ceiling", said),
        // The session takes no sends for now: its agent is moving to another
        // computer, or to another harness. The app gets the code Occipital
        // gives for a send its own move holds (`crate::moves`), keeps the
        // words and sends them again once the move is done, to the agent's new
        // chat if there is one. The runner's `detail` names its move, which
        // the app doesn't need. A session its chat has left for another harness
        // (`session_left`) gets the same code though the switch is over: the
        // runner took nothing, and the words belong in the agent's new chat.
        MOVING | cortexkit_role_llm_runner::errors::SESSION_LEFT => {
            SendRefusal::new(crate::moves::SESSION_MOVING, said)
        }
        // The chat's agent moved to another computer and the runner here let
        // the session go. It's the same answer Occipital gives for a session a
        // move released (`crate::moves`), with the new computer as `holder`
        // when the runner names it, so the app looks the agent up again
        // either way. An archived agent's chat gets the same code with the
        // archive as `archive`, so the app says so instead of looking.
        "session_held_elsewhere" => {
            let held = crate::moves::runner_held(detail);
            SendRefusal {
                detail: held.detail(),
                ..SendRefusal::new(crate::moves::SESSION_HELD_ELSEWHERE, held.message())
            }
        }
        // The chat's owner released it, and the runner deletes it at
        // `delete_after_ms` at the earliest. The contract counts the code as
        // retryable because a send after the deletion starts the session
        // afresh, which is the owner's to do on purpose. For a person's send
        // it's final: the app keeps the words as a draft and says the chat is
        // ending, with the deletion time when the runner names it, and never
        // resends into an empty new chat under the old name.
        "session_released" => SendRefusal {
            detail: detail
                .and_then(|detail| detail["delete_after_ms"].as_u64())
                .map(|at| json!({"deleteAfterMs": at})),
            ..SendRefusal::new(SESSION_RELEASED, said)
        },
        // The model can't take a file's type. The app places the file in the
        // project instead (`upload.place`) and sends its path.
        "media_unsupported" => SendRefusal {
            detail: detail.cloned(),
            ..SendRefusal::new(MEDIA_UNSUPPORTED, said)
        },
        // An image above the model's limit, named in `detail`. The app places it
        // in the project, or encodes it smaller, and sends again.
        "media_too_large" => SendRefusal {
            detail: detail.cloned(),
            ..SendRefusal::new(MEDIA_TOO_LARGE, said)
        },
        // The runner lost a file this module copied to it. A resend under the same
        // `clientMessageId` copies it again.
        "upload_gone" | "unknown_upload" | "upload_not_committed" => {
            SendRefusal::new(UPLOAD_GONE, said)
        }
        _ => {
            let mut refusal = SendRefusal::new("runner_refused", said);
            refusal.detail = Some(runner_refused_detail(code, detail, crate::now_ms()));
            refusal
        }
    }
}

/// The `cause` of a send refused because the chat's folder is gone.
use cortexkit_role_llm_runner::errors::WorkdirMissingDetail;

/// The `cause` of a send refused because a chat that came back from the backup
/// belongs to no module on this computer, so its turn would get no account.
const NEEDS_OWNER: &str = "needs_owner";

/// What the app needs to decide whether to resend a `runner_refused` send under the
/// same `clientMessageId`: `class`, `runnerCode` (the runner's own code),
/// `retryAfterMs`, the wait before resending, when the runner named one, and
/// `cause`, the runner's `detail.cause` when it is a short code, such as
/// `upload_session_full` on a `transient` refusal while the chat has no room
/// for another file, so the app can say why the send waits. A refusal because
/// the chat's harness has no program that runs on this computer
/// (`harness_not_installed`, `harness_broken`) names it as `harness`, so the
/// app can offer to install it. One because the chat's folder is gone has the
/// `cause` `workdir_missing` and names the folder as `path`. One because the
/// chat isn't back from the backup (`session_restoring`) has what it waits for
/// as `cause`, and with `needs_folder` the folder it had as `path`. One behind a
/// paused turn (`run_paused`) has the pause's reason as `cause`. The app may
/// send again under the same `clientMessageId` once the program, the folder or
/// the chat is there, since the runner recorded nothing.
///
/// `class` is `transient` when the runner contract says the same request may
/// succeed later, or for `run_paused` and `session_restoring`, which end by
/// themselves or once the person did something, and `final` otherwise. The
/// contract has two kinds. A plain retry (`errors::is_retryable`). And a wait (`errors::is_wait`): the account that
/// would serve the send is at its usage limit, routing can't choose an account
/// yet, or routing has no free capacity (`concurrency_full`), so the send must
/// wait for the named time and must never be shown as failed. An app holds any
/// transient refusal at least `retryAfterMs` before sending it again, so a wait
/// needs no class of its own; its `runnerCode` lets the app say why it waits.
///
/// The wait is the runner's relative hint when it gives one (`retry_after_ms`,
/// `retry_after_s`, `retry_after_secs`), else the time until `resets_at_ms`, as
/// the contract orders them; `now_ms` is when the refusal arrived.
fn runner_refused_detail(code: &str, detail: Option<&Value>, now_ms: i64) -> Value {
    use cortexkit_role_llm_runner::errors::{
        is_retryable, is_wait, MODEL_UNKNOWN, PROVIDER_NOT_SIGNED_IN, RUN_PAUSED,
    };
    let (missing, folder) = match code {
        super::broca::SESSION_RESTORING => super::broca::restoring(detail),
        RUN_PAUSED => (super::broca::refusal_reason(detail), None),
        _ => (None, None),
    };
    // The runner contract doesn't name `session_restoring` yet, so its own list of
    // retryable codes can't say it. With `needs_owner` the chat is back, but nobody
    // on this computer answers for its account. It lists `run_paused` as final for
    // the call, but the pause ends: the person signs in, or the account is free.
    let passes = match code {
        super::broca::SESSION_RESTORING => missing != Some(NEEDS_OWNER),
        // No provider was asked yet. The app can repeat Stop everything with
        // the same request id, unless a newer turn has superseded it.
        "stop_all_turn_not_ended" => true,
        RUN_PAUSED => true,
        _ => is_retryable(code) || is_wait(code),
    };
    let class = if passes { "transient" } else { "final" };
    let mut out = json!({"class": class, "runnerCode": code});
    if is_declined(code, detail) {
        out["limit"] = json!({"reason": DECLINED});
    }
    if matches!(
        code,
        "account_limit_exhausted" | "account_selection_refused"
    ) {
        if let Some(reset) = detail.and_then(occipital_app_reader::source::pool_reset) {
            out["poolReset"] = reset;
        }
    }
    if let Some(cause) = super::broca::refusal_cause(detail) {
        out["cause"] = json!(cause);
    }
    if let Some(missing) = missing {
        out["cause"] = json!(missing);
    }
    if let Some(folder) = folder {
        out["path"] = json!(folder);
    }
    // The contract names this one by a field and a problem instead of a cause.
    if let Some(detail) = detail
        .filter(|_| code == "invalid_params")
        .and_then(WorkdirMissingDetail::read)
    {
        out["cause"] = json!(WorkdirMissingDetail::PROBLEM);
        if let Some(path) = detail.path {
            out["path"] = json!(path);
        }
    }
    if matches!(code, "harness_not_installed" | "harness_broken") {
        let harness = detail.and_then(|detail| detail["subject"]["harness"].as_str());
        if let Some(harness) = harness {
            out["harness"] = json!(harness);
        }
    }
    // Who has no sign-in left, or which model isn't there, as the runner names them.
    if matches!(code, PROVIDER_NOT_SIGNED_IN | MODEL_UNKNOWN) {
        for name in ["provider", "model"] {
            if let Some(value) = detail.and_then(|detail| detail[name].as_str()) {
                out[name] = json!(value);
            }
        }
    }
    // A final refusal names no wait, even when its detail carries a hint: only
    // the outer code decides, and waiting can't cure it.
    if let Some(wait_ms) = detail
        .filter(|_| class == "transient")
        .and_then(|detail| named_wait_ms(detail, now_ms))
    {
        out["retryAfterMs"] = json!(wait_ms);
    }
    out
}

/// Why a spending limit refused a request, when the person answered its card
/// with "Don't allow" (`limit.reason`, budget contract). Nothing sends such a
/// message again by itself. An unsent message keeps it as its `cause`.
pub(super) const DECLINED: &str = "declined";

/// Whether the runner's `code` and `detail` say that the person declined the cost.
fn is_declined(code: &str, detail: Option<&Value>) -> bool {
    use cortexkit_role_llm_runner::errors::provider_codes::SPEND_LIMIT_REACHED;
    code == SPEND_LIMIT_REACHED
        && detail.is_some_and(|detail| detail["limit"]["reason"] == DECLINED)
}

/// The wait a refusal's detail or a run's error names, in milliseconds from
/// `now_ms`: the runner's relative hint when it gives one (`retry_after_ms`,
/// `retry_after_s`, `retry_after_secs`), else the time until `resets_at_ms`, as
/// the contract orders them.
fn named_wait_ms(detail: &Value, now_ms: i64) -> Option<u64> {
    detail["retry_after_ms"]
        .as_u64()
        .or_else(|| {
            detail["retry_after_s"]
                .as_u64()
                .map(|secs| secs.saturating_mul(1000))
        })
        .or_else(|| {
            detail["retry_after_secs"]
                .as_f64()
                .filter(|secs| secs.is_finite() && *secs >= 0.0)
                .map(|secs| (secs * 1000.0).ceil() as u64)
        })
        .or_else(|| {
            let resets_at = detail["resets_at_ms"].as_i64()?;
            u64::try_from(resets_at.saturating_sub(now_ms).max(0)).ok()
        })
}

/// Why the run that would have carried a queued head send ended without it, when
/// the runner says it ended in an error (`finished`, reason `error`) or never got
/// the send delivered (`not_delivered`, whose allocated run ends in an error with
/// no model step): the code of that run's error from `run.status`, if the runner
/// contract names it, and for a wait (`errors::is_wait`) the wait it names, from
/// `now_ms`. Asked once; `None` when the runner names no run or no contract code,
/// or doesn't answer, and the entry is then listed unsent with its reason alone.
async fn ended_run(
    target: &dyn SendTarget,
    answer: Option<&Value>,
    now_ms: i64,
) -> Option<super::send_queue::EndedRun> {
    use cortexkit_role_llm_runner::errors::{is_wait, provider_codes};
    let reply: SendReply = serde_json::from_value(answer?.clone()).ok()?;
    let ended_in_error =
        reply.state == states::FINISHED && reply.reason.as_deref() == Some("error");
    if !ended_in_error && reply.state != states::NOT_DELIVERED {
        return None;
    }
    let declined = |code: &str| super::send_queue::EndedRun {
        runner_code: code.to_owned(),
        retry_after_ms: None,
        cause: Some(DECLINED.to_owned()),
        path: None,
        pool_reset: None,
    };
    let reason = reply.reason.as_deref().unwrap_or_default();
    if is_declined(reason, reply.detail.as_ref()) {
        return Some(declined(reason));
    }
    let status = target
        .call(
            cortexkit_role_llm_runner::ops::RUN_STATUS,
            json!({"run_id": reply.run_id?}),
        )
        .await
        .ok()?;
    let error = &status["error"];
    let code = error["provider_code"]
        .as_str()
        .filter(|code| provider_codes::CODES.contains(code))?;
    if is_declined(code, error.get("detail")) {
        return Some(declined(code));
    }
    let retry_after_ms = if is_wait(code) {
        named_wait_ms(error, now_ms).and_then(|wait| i64::try_from(wait).ok())
    } else {
        None
    };
    let missing = (code == "invalid_params"
        && reply.state == states::NOT_DELIVERED
        && reply.reason.as_deref() == Some("start_refused"))
    .then(|| WorkdirMissingDetail::read(&error["detail"]))
    .flatten();
    Some(super::send_queue::EndedRun {
        pool_reset: occipital_app_reader::source::pool_reset(error),
        runner_code: code.to_owned(),
        retry_after_ms,
        cause: missing
            .as_ref()
            .map(|d| d.problem.clone())
            .or_else(|| refusal_cause(error)),
        path: missing.and_then(|d| d.path),
    })
}

/// Why a queued send's run ended without it, when the run's error names one of
/// the contract's causes and the app words them: a host's final refusal
/// (`host_refused`), a chat program the person switched off, a spending
/// approval that no longer covers the request, or a
/// model list the runner can't trust. Causes are open strings, so one this
/// module doesn't know is left out, as an unnamed code is, rather than shown
/// to the person as text it can't word.
fn refusal_cause(error: &Value) -> Option<String> {
    use cortexkit_role_llm_runner::errors::{causes, run_error_classes};
    let cause = error["cause"].as_str()?;
    let named = if error["class"] == "host_unavailable" {
        cause == "switched_off"
    } else if error["class"] == run_error_classes::HOST_REFUSED {
        [
            causes::ATTACHMENT_UNREADABLE,
            causes::HOST_CONFIGURATION_INVALID,
            causes::HOST_VERSION_UNSUPPORTED,
            causes::HOST_POLICY_REFUSED,
        ]
        .contains(&cause)
    } else {
        occipital_app_reader::source::run_cause(error["provider_code"].as_str(), cause)
    };
    named.then(|| cause.to_owned())
}

pub mod promote;
mod resend;
pub(super) mod retry_unsent;
pub mod stop;
pub mod stop_all;
pub mod take_back;
#[cfg(test)]
pub(crate) mod tests;
