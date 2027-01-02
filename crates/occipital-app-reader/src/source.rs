//! What a chat's source answers: its head, and its stored messages as rows.
//!
//! Adapters supply rows and the head, not transport or authorization. The
//! caller resolves the session and admits the request first.

use async_trait::async_trait;
use cortexkit_role_llm_runner::errors;
use cortexkit_role_llm_runner::read::{LastRunError, LastRunState};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub code: &'static str,
    pub message: String,
    pub detail: Option<Value>,
    /// The runner gave no reason and may answer in a moment, such as when it was
    /// asked too much at once. For this module alone; an app isn't told.
    pub is_busy: bool,
}

/// In a refusal's detail: the number of the last message of the sealed part of
/// the chat's history that couldn't be read. Every message after it can.
pub const SEALED_THROUGH: &str = "sealedThrough";

impl ReadError {
    /// The last message a sealed part that couldn't be read holds, when that is
    /// why the read failed.
    pub fn sealed_through(&self) -> Option<u64> {
        self.detail.as_ref()?.get(SEALED_THROUGH)?.as_u64()
    }

    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
            is_busy: false,
        }
    }

    pub fn with_detail(mut self, detail: Value) -> Self {
        self.detail = Some(detail);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Attachments {
    Yes,
    No,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default)]
pub struct InputCapability {
    pub attachments: Attachments,
    pub mime_types: Option<Vec<String>>,
    pub modalities: Option<Vec<String>>,
    /// The largest image file the model takes, in bytes as uploaded, and the
    /// longest side of one image in a request, in pixels, when the runner
    /// reports them (runner contract 0.8.4).
    pub max_image_bytes: Option<u64>,
    pub max_image_dimension: Option<u64>,
}

impl InputCapability {
    /// Whether a send can carry a file of type `mime`: `Some(false)` when that is
    /// known not to be so, `Some(true)` when it is known to be, `None` when nothing
    /// says. The runner's exact types decide when it names them; otherwise the
    /// model's modalities do, by the type's kind (`image/png` is an `image`,
    /// `application/pdf` a `pdf`). An unknown fact is never a known refusal, as the
    /// runner contract says.
    pub fn accepts(&self, mime: &str) -> Option<bool> {
        let mime = mime.trim().to_ascii_lowercase();
        if self.attachments == Attachments::No {
            return Some(false);
        }
        if let Some(types) = &self.mime_types {
            return Some(types.iter().any(|known| known.eq_ignore_ascii_case(&mime)));
        }
        let kind = match mime.split_once('/') {
            Some(("application", "pdf")) => "pdf",
            Some((kind @ ("image" | "audio" | "video" | "text"), _)) => kind,
            _ => return None,
        };
        self.modalities
            .as_ref()
            .map(|modalities| modalities.iter().any(|known| known == kind))
    }
}

/// The reply member that says the runner's silence about a sender grant can't be
/// read as "no grant". Every reply names it through this constant, so a change to
/// the wire name the apps agree on is made here alone.
pub const SENDER_UNKNOWN: &str = "senderUnknown";

/// Whether the app may send to this session, as replies tell the phone. A reply
/// carries exactly one of three forms, and never both members: `sender` (an
/// object, never null), `senderUnknown: true`, or neither.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum SendGrant {
    /// The runner reports this grant (`{modes, interrupt, owner?}`) for the module
    /// the app's messages go through, so the app may send. Holding a JSON object
    /// rather than any value makes a `null` sender unrepresentable.
    Granted(serde_json::Map<String, Value>),
    /// The app may not send: the runner declares that it reports grants and
    /// reports none for that module, or the module itself won't deliver the app's
    /// messages to this session. It's the default, so a source with no send path
    /// never claims one.
    #[default]
    MayNotSend,
    /// Whether the app may send is unknown: for example, the head has no `sender`
    /// and the runner doesn't declare `head_sender` (an older runner leaves the
    /// member out because it doesn't know it), or its `role.describe` couldn't be read.
    Unknown,
}

impl SendGrant {
    fn write(&self, reply: &mut Value) {
        match self {
            Self::Granted(sender) => reply["sender"] = Value::Object(sender.clone()),
            Self::MayNotSend => {}
            Self::Unknown => reply[SENDER_UNKNOWN] = json!(true),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Head {
    /// The oldest readable ordinal, if numbered history exists.
    pub first_ordinal: Option<u64>,
    /// The newest assigned ordinal, for bounded source reads; not a phone field.
    pub last_ordinal: Option<u64>,
    /// The last message that the runner serves from the sealed history, or
    /// `None` where it doesn't say. Zero means that nothing is sealed yet.
    pub sealed_through: Option<u64>,
    /// Rises when already-served history is rewritten (an edit, a revert or a
    /// renumbering), never on an append, and never at a compaction cut, which
    /// leaves every stored message in place.
    pub history_version: Option<u64>,
    /// An opaque identity of the session's log: unchanged across cuts, reverts,
    /// restarts, restores and moves, and new only when the log is created again.
    /// A read binds it with `history_version`: the counter alone can't tell a
    /// rewrite from a recreated log that restarted at the same count.
    pub incarnation: Option<String>,
    pub input: InputCapability,
    /// What a send naming no model would use next, `{provider, model, variant?}`.
    /// `None` means unknown.
    pub model: Option<Value>,
    /// What the active turn still uses while the selected model waits.
    pub model_change: Option<Value>,
    /// While another model answers in place of the one `model` names, that
    /// round as the apps read it (`fallback`): `{requested, answered, sinceMs,
    /// until, untilMs?, category?, remainingReplies?}`. The runner computes it
    /// when the head is read, so a round that has ended is never in it. `None`
    /// means no round, or a runner that doesn't say.
    pub fallback: Option<Value>,
    /// The service tier a send naming none would use next, such as `standard` or
    /// `fast`, as the runner's head states it. `None` means the head named none:
    /// standard on a runner that selects heads, unknown on any other.
    pub service_tier: Option<String>,
    /// The runner is still taking in history the host already held, as when a
    /// head has just moved onto it (`session.head.history_intake`). It takes the
    /// history in oldest first, so until it's done the newest page is the newest
    /// message taken in so far, not the chat's latest. Any value the head gives
    /// counts, since the contract reads an unknown one as still running.
    pub history_intake: bool,
    /// The state of the session's host program when the runner can't show it is
    /// alive (`session.head.host`), as the runner spells it: `unknown` while it
    /// can't tell after a restart. The run stays active, but nothing more arrives
    /// until the host is found, and Stop ends the run at once. The contract's
    /// later spellings mean the same: never that the host is alive. `None` when
    /// the head names none.
    pub host: Option<String>,
    /// That this computer doesn't back the chat's new messages up, since when and
    /// why, as the apps read it (`{state, sinceMs, causes?}`). `None` means
    /// nothing to say, or a runner that doesn't say.
    pub backup: Option<Value>,
    /// How many earlier parts of the chat the computer keeps aside, because
    /// messages between them and the chat are missing. 0 also while nobody knows.
    pub kept_parts: u64,
    /// The session's durable spend in the runner's own shape. `None` means unknown.
    pub usage: Option<Value>,
    pub sender: SendGrant,
    pub last_run: Option<LastRunState>,
    /// Absent means the runner did not report an error classification.
    pub last_run_error: Option<LastRunError>,
    /// Only the four confirmed selection IDs, never the provider's diagnostic.
    pub rejected_effort: Option<Value>,
    /// While the last run is paused at a spend limit, that limit as the apps
    /// read it (`lastRun.spendLimit`).
    pub last_run_spend_limit: Option<Value>,
}

/// Only runner codes reach the phone, never provider messages or diagnostic bodies.
fn last_run_value(run: &LastRunState, error: Option<&LastRunError>) -> Value {
    let mut value = json!({"runId": run.run_id, "state": run.state});
    if let Some(reason) = &run.reason {
        value["reason"] = json!(reason);
    }
    // While a run is paused because its account is at its limit
    // (`reason: "account_limit"`), the earliest time the runner resumes it
    // itself, so the app can say how long it waits.
    if let Some(at) = run.resume_not_before_ms {
        value["resumeNotBeforeMs"] = json!(at);
    }
    if let Some(wait) = &run.awaits {
        value["awaits"] = awaits_value(wait);
    }
    if let Some(error) = error {
        let mut error_value = json!({"class": error.class});
        if let Some(retry) = error.retry_after_secs {
            error_value["retryAfterSecs"] = json!(retry);
        }
        if let Some(resets) = error.resets_at_ms {
            error_value["resetsAtMs"] = json!(resets);
        }
        // The runner contract's code for the run's error, such as
        // `account_limit_exhausted`, which an app reads as an account wait.
        // Only codes the contract names pass: a provider may put its own text
        // there, and that never reaches the apps.
        if let Some(code) = error
            .provider_code
            .as_deref()
            .filter(|code| errors::provider_codes::CODES.contains(code))
        {
            error_value["providerCode"] = json!(code);
        }
        // Which usage limit stopped the run, when the runner knows it, so the
        // apps can name it beside the time left.
        if let Some(window) = error.limit_window().filter(|window| limit_window(window)) {
            error_value["limitWindow"] = json!(window);
        }
        if let Some(cause) = error
            .cause
            .as_deref()
            .filter(|cause| run_cause(error.provider_code.as_deref(), cause))
        {
            error_value["cause"] = json!(cause);
        }
        // Which limit ended the run and why, so the apps can tell a cost that the
        // person didn't allow (`reason: "declined"`) from a full limit.
        if let Some(reached) = &error.spend_limit {
            error_value["detail"] = json!({"limit": spend_limit_value(reached)});
        }
        // Only the runner can say this. Missing means that it isn't known, and
        // nothing here works it out.
        if error.nothing_ran {
            error_value["nothingRan"] = json!(true);
        }
        if let Some(snapshot) = &error.pool_reset {
            error_value["poolReset"] = reset_value(snapshot);
        }
        value["error"] = error_value;
    }
    value
}

/// A paused run's spend limit as the apps read it: which limit (`scope`, and
/// `id`, the agent, project or sign-in it covers, absent for the overall
/// one), its `period`, the limit and what was spent in US nanodollars, when it
/// resets, and `cardId` while the person's approval card for it is open. Its
/// `reason` is there when the Spending Tracker gave one, unchanged: with
/// `totals_unsynced` the other computers' spending can't be read, so the limit
/// may not have been reached at all.
pub fn spend_limit_value(reached: &cortexkit_role_budget::SpendLimitReached) -> Value {
    let limit = &reached.limit;
    let mut value = json!({
        "scope": limit.scope.as_str(),
        "period": limit.period.as_str(),
        "limitNanos": limit.limit_nanos,
        "spentNanos": limit.spent_nanos,
        "resetsAtMs": limit.resets_at_ms,
    });
    // The total includes reservations. Absent means the split is unknown, not zero.
    if let Some(held) = limit.held_nanos {
        value["heldNanos"] = json!(held);
    }
    if let Some(id) = &limit.id {
        value["id"] = json!(id);
    }
    if let Some(card) = &reached.card_id {
        value["cardId"] = json!(card);
    }
    if let Some(reason) = &limit.reason {
        value["reason"] = json!(reason.as_str());
    }
    value
}

/// A date needs both a reset time and its window. It is never a retry deadline.
pub fn pool_reset(answer: &Value) -> Option<Value> {
    cortexkit_role_llm_runner::pool_reset::PoolReset::from_answer(answer)
        .as_ref()
        .map(reset_value)
}

fn reset_value(snapshot: &cortexkit_role_llm_runner::pool_reset::PoolReset) -> Value {
    let mut out = json!({"accounts":snapshot.accounts()});
    if let (Some(at), Some(window)) = (
        snapshot.resets_at_ms(),
        snapshot.limit_window().filter(|w| limit_window(w)),
    ) {
        out["resetsAtMs"] = json!(at);
        out["limitWindow"] = json!(window);
    }
    out
}

/// A stopped run and its undelivered message need the same explanation.
/// Only pass known pairs: a changed spending approval isn't a missing account.
pub fn run_cause(code: Option<&str>, cause: &str) -> bool {
    match code {
        Some("account_selection_final") => cause == "spending_placement_changed",
        Some(errors::CATALOG_WITHDRAWN) => [
            errors::causes::MODEL_LIST_REPLACED,
            errors::causes::MODEL_LIST_REFRESH_FAILED,
            errors::causes::TRUST_RECORD_UNREADABLE,
        ]
        .contains(&cause),
        _ => false,
    }
}

/// Whether `window` passes to the apps as a run's `limitWindow`. The runner
/// contract names the usage limit that stopped a run with an open string
/// (`five_hour`, `seven_day`, `monthly`, `credit` today; `run::limit_windows`),
/// and an app words one it doesn't know as a plain usage limit, so any value
/// passes. But only a short identifier: it's a code an app looks up, never
/// text, and a runner copying a provider's own words there must not reach the
/// person's screen.
pub fn limit_window(window: &str) -> bool {
    (1..=64).contains(&window.len())
        && window
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// What the run waits on, in the apps' spelling: who ends the wait (`party`),
/// why, since when, when it moves by itself or gives up, which attempt, and
/// what the person must do. A `party` or `person.action` this crate doesn't
/// know passes as written, for the app to word from the other members.
///
/// `message` is quoted words about the wait, labelled by whose words they are
/// (`from`). The apps never draw it as the wait's own line; they open it on
/// tap, quoted under that label. So it passes for every source the contract
/// names, the provider's and the host's words included, and is
/// left out when `from` is one this crate doesn't know, since the apps would
/// have no true label for it.
pub fn awaits_value(wait: &cortexkit_role_llm_runner::awaits::RunAwaits) -> Value {
    use cortexkit_role_llm_runner::awaits::{AwaitAction, AwaitCause, AwaitMessageFrom};
    let mut value = json!({"party": String::from(wait.party.clone()), "sinceMs": wait.since_ms});
    if let Some(snapshot) = &wait.pool_reset {
        value["poolReset"] = reset_value(snapshot);
    }
    if let Some(reason) = &wait.reason {
        value["reason"] = json!(reason);
    }
    if let Some(next) = wait.next_ms {
        value["nextMs"] = json!(next);
    }
    if let Some(deadline) = wait.deadline_ms {
        value["deadlineMs"] = json!(deadline);
    }
    if let Some(attempt) = wait.attempt {
        value["attempt"] = json!(attempt);
    }
    if let Some(person) = &wait.person {
        value["person"] = json!({"action": String::from(person.action.clone())});
        if let Some(on) = &person.on {
            value["person"]["on"] = json!(on);
        }
        if person.action == AwaitAction::SignIn && person.cause == Some(AwaitCause::KeyRefused) {
            value["person"]["cause"] = json!("key_refused");
        }
    }
    if let Some(message) = wait
        .message
        .as_ref()
        .filter(|message| !matches!(message.from, AwaitMessageFrom::Unknown(_)))
    {
        value["message"] =
            json!({"text": message.text, "from": String::from(message.from.clone())});
    }
    value
}

impl Head {
    /// The session facts a reply repeats from the head read with it: the next
    /// send's model, the fallback model answering for it now, the service tier,
    /// whether the app may send, the most recent run's outcome,
    /// `historyIntake: "running"` while the runner is still taking in history,
    /// `host` while the runner can't show the session's host program is alive,
    /// `backup` while new messages aren't backed up from this computer, and
    /// `keptParts` when earlier messages are kept aside.
    pub(crate) fn describe_session(&self, reply: &mut Value) {
        if self.history_intake {
            reply["historyIntake"] = json!("running");
        }
        if let Some(host) = &self.host {
            reply["host"] = json!(host);
        }
        if let Some(backup) = &self.backup {
            reply["backup"] = backup.clone();
        }
        if self.kept_parts > 0 {
            reply["keptParts"] = json!(self.kept_parts);
        }
        if let Some(model) = &self.model {
            reply["model"] = model.clone();
        }
        if let Some(change) = &self.model_change {
            reply["modelChange"] = change.clone();
        }
        if let Some(fallback) = &self.fallback {
            reply["fallback"] = fallback.clone();
        }
        if let Some(tier) = &self.service_tier {
            reply["serviceTier"] = json!(tier);
        }
        self.sender.write(reply);
        if let Some(run) = &self.last_run {
            reply["lastRun"] = last_run_value(run, self.last_run_error.as_ref());
            if let Some(detail) = &self.rejected_effort {
                reply["lastRun"]["error"]["cause"] = json!("effort_unavailable");
                reply["lastRun"]["error"]["detail"] = detail.clone();
            }
            if let Some(limit) = &self.last_run_spend_limit {
                reply["lastRun"]["spendLimit"] = limit.clone();
            }
        }
    }
}

/// How a read names a message: by its id or its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    Mid(String),
    Ordinal(u64),
}

#[derive(Debug, Clone)]
pub struct Row {
    pub mid: String,
    pub ordinal: Option<u64>,
    pub written_at: Option<i64>,
    /// The app's display form, including optional clientMessageId and file references.
    pub display: Value,
    /// The stored message that holds a call's result, where it is another one
    /// than this: `(callId, mid)`. Only the chat list serves it.
    pub results: Vec<(String, String)>,
    /// The run the runner attributes the message to. Only the chat list serves
    /// it, as the entry's turn.
    pub run: Option<String>,
}

impl Row {
    /// The row as the apps read a whole message.
    pub fn value(&self) -> Result<Value, ReadError> {
        if self.mid.is_empty()
            || self
                .ordinal
                .is_some_and(|ordinal| ordinal > i64::MAX as u64)
        {
            return Err(ReadError::new(
                "identity_unsupported",
                "invalid transcript row identity",
            ));
        }
        let mut value = self.display.clone();
        crate::simple::clear_ask_marks(&mut value);
        let Some(object) = value.as_object_mut() else {
            return Err(ReadError::new(
                "identity_unsupported",
                "transcript row is not an object",
            ));
        };
        object.insert("messageId".into(), json!(self.mid));
        object.remove("ordinal");
        if let Some(ordinal) = self.ordinal {
            object.insert("ordinal".into(), json!(ordinal));
        }
        if let Some(written_at) = self.written_at {
            object.insert("createdAtMs".into(), json!(written_at));
        }
        Ok(value)
    }
}

/// Rows are oldest first, with unnumbered history before numbered history.
#[derive(Debug, Clone, Default)]
pub struct HistoryPage {
    /// Why the first readable message came later than requested.
    pub older_unavailable: Option<Value>,
    pub rows: Vec<Row>,
    /// Whether older messages stand before this page.
    pub older: bool,
    /// The number of the first runner entry this read covered, shown or not. A
    /// page can begin later than asked while older messages can't be read.
    pub begins: Option<u64>,
    /// The name of the log it was read from, and the version it had.
    pub incarnation: Option<String>,
    pub history_version: Option<u64>,
}

#[async_trait]
pub trait TranscriptSource: Send + Sync {
    fn harness(&self) -> &'static str;
    async fn head(&self) -> Result<Head, ReadError>;
    /// Up to `limit` numbered messages after `ordinal`, oldest first.
    async fn after(&self, ordinal: u64, limit: u32) -> Result<Positioned, ReadError>;
    /// Exact reads use full content, with none of the display summary budgets.
    async fn exact(&self, anchor: &Anchor) -> Result<Option<Row>, ReadError>;
    /// Whether the agent works, and since when, as the last head read says.
    fn activity(&self) -> Option<(&'static str, i64)> {
        None
    }
    /// Whether the fleet's session directory records this session. One read
    /// without a record serves reads only, so it is named in no command
    /// subject.
    fn recorded(&self) -> bool {
        true
    }
}

/// A page read from a position: around a message, or after an ordinal.
#[derive(Debug, Clone)]
pub struct Positioned {
    pub page: HistoryPage,
    /// The ordinal of the message a page around a message was read around.
    pub anchor: Option<u64>,
    /// The ordinal of the history line's newest numbered message when the page was read;
    /// `None` when it has none.
    pub newest: Option<u64>,
}

/// Which files the next message may carry, as far as the runner says.
pub fn accepts(reply: &mut Value, head: &Head) {
    match head.input.attachments {
        Attachments::Yes => {
            reply["acceptsAttachments"] = json!(true);
            if let Some(modalities) = &head.input.modalities {
                reply["acceptedModalities"] = json!(modalities);
            }
        }
        Attachments::No => reply["acceptsAttachments"] = json!(false),
        Attachments::Unknown => {}
    }
    if let Some(types) = &head.input.mime_types {
        reply["acceptedMimeTypes"] = json!(types);
    }
}

#[cfg(test)]
#[test]
fn a_run_error_only_shows_a_cause_that_belongs_to_its_code() {
    let run: LastRunState =
        serde_json::from_value(json!({"run_id": "run_a", "state": "error"})).unwrap();
    let shown = |code: &str, cause: &str| {
        let error: LastRunError = serde_json::from_value(
            json!({"class": "transient", "provider_code": code, "cause": cause}),
        )
        .unwrap();
        last_run_value(&run, Some(&error))["error"]["cause"].clone()
    };
    assert_eq!(
        shown("catalog_withdrawn", "model_list_replaced"),
        "model_list_replaced"
    );
    assert_eq!(
        shown("catalog_withdrawn", "a_cause_named_later"),
        Value::Null
    );
    assert_eq!(shown("provider_error", "model_list_replaced"), Value::Null);
    let changed = "spending_placement_changed";
    assert_eq!(shown("account_selection_final", changed), changed);
    assert_eq!(shown("account_selection_final", "other"), Value::Null);
    assert_eq!(shown("provider_error", changed), Value::Null);
}
