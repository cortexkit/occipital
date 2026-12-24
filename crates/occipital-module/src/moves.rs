//! Occipital's part in moving an agent to another computer: the agent-data
//! participant (`cortexkit-role-agent-data`, served on the `agent-data`
//! internal service to Entorhinal only).
//!
//! A moved agent's chats keep their tool records, details, call pins, riding
//! notices, wake records, message-to-send map and waiting messages on the new
//! computer. Occipital carries those rows for the sessions the move carries:
//!
//! - **prepare** (source): asks Entorhinal which sessions the cut moves, holds
//!   new sends to them (durably, before replying), writes their rows as one
//!   stream (`payload`) and admits it through Engram's session door.
//! - **export** (source): checks the door holds the whole stream.
//! - **import** (receiver): reads the stream back through the door with the
//!   cut's id, checks its digest, and keeps it, unapplied.
//! - **activate** (receiver): inserts missing rows and updates moved call associations,
//!   and lifts any hold an earlier move away left on those sessions.
//! - **release** (source, after activation): drops the stream's waiting
//!   sends, which the new computer follows now, and keeps holding sends to
//!   the sessions as living there. The display rows stay: a record a provider
//!   writes after the cut is kept for a move back.
//! - **abort**: lifts the source's hold, or drops the receiver's stream.
//!
//! Archiving an agent is a move whose release names an archive file instead
//! of a computer: sends are then refused as archived. Bringing it back is a
//! move back from that file: `import` reads the stream the archiving cut
//! wrote (its `sourceCutId`), and `activate` adds the rows this computer
//! doesn't hold and lifts the archived hold.
//!
//! The rows are display data only, so Occipital is never busy, and an agent
//! with no rows here carries no stream. Each step is recorded per cut
//! (`state`), so a repeated op gets its first answer.

pub(crate) mod payload;
pub(crate) mod remote;
pub(crate) mod rows;
pub mod state;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cortexkit_store::SqliteStore;
use occipital_app_reader::send::SendRefusal;
use occipital_app_reader::source::ReadError;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subc_client_rs::HandlerOutcome;
use subc_protocol::Principal;

use crate::app_reader::broca::NamedCalls;
use crate::display::daemon::CallFailure;
use crate::display::store::DisplayStore;
use crate::notices::NoticeStore;
use cortexkit_role_agent_data::request::{Carried, CarriedKind, CarriedStream};
use payload::{Session, FORMAT};
use remote::Remote;
use state::{Cut, Cuts, Hold, Item, Side, Step};

/// The internal service Entorhinal opens to reach a participant.
pub const SERVICE_ID: &str = "agent-data";

/// The one ref kind Occipital takes: the whole agent. It never names a
/// runner's session kind, since covering one makes a move admissible and
/// Occipital can't carry a conversation.
const REF_KIND: &str = "agent";

/// The only caller the contract admits.
const MOVER: &str = "entorhinal";

/// Engram admits at most this many raw bytes in one `session.admit`, and one
/// `session.read` returns at most as many.
const DOOR_CHUNK: u64 = 1_048_576;

/// A send to a session whose agent is moving to another computer now. The app
/// keeps the draft: once the move ends, the chat answers from where its agent
/// lives.
pub const SESSION_MOVING: &str = "session_moving";

/// A send or read for a session whose agent now lives on another computer,
/// which `holder` names when known. The app looks the agent up again and
/// reaches the chat there.
pub const SESSION_HELD_ELSEWHERE: &str = "session_held_elsewhere";

/// Where a chat's agent went, as a runner's `session_held_elsewhere` refusal
/// or a move this computer released says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunnerHeld {
    /// The agent moved to another computer: the new computer's box id, or
    /// empty when the runner names none.
    Moved(String),
    /// The agent was archived, into the archive this id names.
    Archived(String),
}

impl RunnerHeld {
    /// What the refusal tells the app.
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Moved(_) => "this chat's agent lives on another computer now",
            Self::Archived(_) => "this chat's agent is archived",
        }
    }

    /// The refusal's `detail` for the app: the new computer as `holder`, or
    /// the archive as `archive`, or none when the runner named neither.
    pub(crate) fn detail(&self) -> Option<Value> {
        match self {
            Self::Moved(holder) if holder.is_empty() => None,
            Self::Moved(holder) => Some(json!({ "holder": holder })),
            Self::Archived(archive) => Some(json!({ "archive": archive })),
        }
    }
}

/// What a runner's `session_held_elsewhere` refusal names in its `detail`:
/// the new computer (`holder`) or, from llm-runner 0.10.6, the archive the
/// agent went into (`archive`). Both are 32 lowercase hex digits; one that
/// isn't is left out, so the app never looks up something that can't be a
/// computer or an archive. The contract never sends both; if a runner did,
/// the archive wins, since an archived agent lives on no computer.
pub(crate) fn runner_held(detail: Option<&Value>) -> RunnerHeld {
    let detail = detail
        .and_then(|detail| {
            serde_json::from_value::<
                cortexkit_role_llm_runner::session_retention::SessionHeldElsewhereDetail,
            >(detail.clone())
            .ok()
        })
        .unwrap_or_default();
    let id = |value: Option<String>| value.filter(|id| is_hex_id(id));
    match (id(detail.archive), id(detail.holder)) {
        (Some(archive), _) => RunnerHeld::Archived(archive),
        (None, holder) => RunnerHeld::Moved(holder.unwrap_or_default()),
    }
}

/// Learn the calls of one chat. Another run that is still reading it is waited
/// for, and leaves only what came since.
async fn name_calls_of(
    chats: Arc<dyn Chats>,
    naming: Arc<Namings>,
    session: Session,
    oldest: i64,
) -> Result<(), Refusal> {
    let naming = {
        let mut naming = naming.lock().unwrap_or_else(|held| held.into_inner());
        naming.entry(session.clone()).or_default().clone()
    };
    let mut naming = naming.lock().await;
    let Err(error) = chats.name_calls(&session, oldest, &mut naming.named).await else {
        naming.failed = 0;
        return Ok(());
    };
    // A chat that isn't there, or isn't this module's to read, was never
    // drawn by it either.
    let gone = ["session_unknown", "chat_not_readable", "unsupported"].contains(&error.code);
    naming.failed += 1;
    if !gone && naming.failed < READ_TRIES {
        return Err(unavailable(format!(
            "a chat's tool calls can't be read now: {}",
            error.message
        )));
    }
    tracing::warn!(session = %session.session, code = error.code, message = %error.message,
        "a chat's tool calls can't be read, so only the records known to be its own move");
    Ok(())
}

/// Whether `id` is 32 lowercase hex digits, the shape of a box or archive id.
fn is_hex_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The refusal for a send a move holds. A released chat is refused the way a
/// runner refuses one it let go, so the app reads both alike.
pub(crate) fn refusal(hold: &Hold) -> SendRefusal {
    let held =
        match hold {
            Hold::Moving => return SendRefusal::new(
                SESSION_MOVING,
                "this chat's agent is moving to another computer; send again once the move ends",
            ),
            Hold::Elsewhere { holder } => RunnerHeld::Moved(holder.clone()),
            Hold::Archived { archive } => RunnerHeld::Archived(archive.clone()),
        };
    SendRefusal {
        detail: held.detail(),
        ..SendRefusal::new(SESSION_HELD_ELSEWHERE, held.message())
    }
}

/// Where a `release` sends the agent's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Destination<'a> {
    /// Another computer: `holder` is its pseudonym, kept only to tell repeats
    /// apart, and `holder_box` its box id when the driver names it.
    Computer {
        holder: &'a str,
        holder_box: Option<&'a str>,
    },
    /// An archive file, by its archive id.
    Archive(&'a str),
}

/// The files a move reads and writes, and a project removal
/// (`crate::removal`) counts and deletes from.
pub(crate) struct Stores {
    pub display: Arc<DisplayStore>,
    pub notices: Arc<NoticeStore>,
    pub store: Arc<SqliteStore>,
}

impl Stores {
    pub(crate) fn files(&self) -> rows::Files<'_> {
        let (records, details) = self.display.files();
        rows::Files {
            records,
            details,
            notices: self.notices.file(),
            store: &self.store,
        }
    }
}

/// Learns which tool calls belong to a chat, by reading it.
#[async_trait::async_trait]
pub(crate) trait Chats: Send + Sync {
    /// File every call of `session` under it in the display store, back to the
    /// messages from when the oldest record was stored (`oldest`, in ms).
    /// `named` keeps how far that got.
    async fn name_calls(
        &self,
        session: &Session,
        oldest: i64,
        named: &mut NamedCalls,
    ) -> Result<(), ReadError>;
}

/// Reads chats as the apps do, through the runner that hosts each.
pub(crate) struct AppChats {
    pub app: Arc<crate::app_reader::AppReader>,
    pub display: Arc<DisplayStore>,
}

#[async_trait::async_trait]
impl Chats for AppChats {
    async fn name_calls(
        &self,
        session: &Session,
        oldest: i64,
        named: &mut NamedCalls,
    ) -> Result<(), ReadError> {
        let reference = crate::app_reader::resolve::SessionRef {
            runner: session.runner.clone(),
            session: session.session.clone(),
        };
        self.app
            .resolver()
            .name_calls(&reference, oldest, named, &self.display)
            .await
    }
}

/// How far one chat's calls were named, and how often reading it failed.
#[derive(Default)]
struct Naming {
    named: NamedCalls,
    failed: u32,
}

type Namings = std::sync::Mutex<BTreeMap<Session, Arc<tokio::sync::Mutex<Naming>>>>;

/// How long one `prepare` waits for the moving chats to be read before it
/// answers that they still are. Entorhinal gives a call 30 seconds and then
/// asks again, after a pause that doubles each time; reading goes on meanwhile.
const READ_FOR: std::time::Duration = std::time::Duration::from_secs(15);

/// How often a chat that can't be read holds a move up. After that the agent
/// moves with the records that are known to be its own. The others are only how
/// its chat shows those calls; the chat itself is the runner's to move.
const READ_TRIES: u32 = 5;

/// How many chats are read at once.
const READ_AT_ONCE: usize = 4;

pub struct Moves {
    cuts: Arc<Cuts>,
    remote: Arc<dyn Remote>,
    chats: Arc<dyn Chats>,
    naming: Arc<Namings>,
    stores: Arc<Stores>,
    clock: fn() -> i64,
    cut_locks: crate::key_locks::KeyLocks,
    agent_locks: crate::key_locks::KeyLocks,
}

/// A refusal, as the daemon's error frame carries it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Refusal {
    pub code: &'static str,
    pub message: String,
    pub detail: Option<Value>,
}

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
        detail: None,
    }
}

fn unavailable(error: impl std::fmt::Display) -> Refusal {
    refuse("unavailable", error.to_string())
}

impl Moves {
    pub(crate) fn new(
        cuts: Arc<Cuts>,
        remote: Arc<dyn Remote>,
        chats: Arc<dyn Chats>,
        stores: Arc<Stores>,
        clock: fn() -> i64,
    ) -> Self {
        Self {
            cuts,
            remote,
            chats,
            naming: Default::default(),
            stores,
            clock,
            cut_locks: Default::default(),
            agent_locks: Default::default(),
        }
    }

    /// Serve one request on the `agent-data` route. `caller` is the route's
    /// attested opener: only Entorhinal is answered, before anything in the
    /// request is read.
    pub async fn serve(&self, caller: Option<&Principal>, body: &[u8]) -> HandlerOutcome {
        let answer = match caller {
            Some(Principal::Reserved { module_id }) if module_id == MOVER => {
                self.answer(body).await
            }
            _ => Err(refuse("caller_forbidden", "only Entorhinal moves agents")),
        };
        match answer {
            Ok(result) => HandlerOutcome::Response(
                serde_json::to_vec(&json!({ "result": result })).unwrap_or_default(),
            ),
            Err(refusal) => match refusal.detail {
                Some(detail) => HandlerOutcome::ErrorWithDetail {
                    code: refusal.code.into(),
                    message: refusal.message,
                    detail,
                },
                None => HandlerOutcome::Error {
                    code: refusal.code.into(),
                    message: refusal.message,
                },
            },
        }
    }

    async fn answer(&self, body: &[u8]) -> Result<Value, Refusal> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Envelope {
            method: String,
            params: Value,
        }
        let envelope: Envelope = serde_json::from_slice(body)
            .map_err(|error| refuse("invalid_request", error.to_string()))?;
        let op = cortexkit_role_agent_data::Op::ALL
            .into_iter()
            .find(|op| op.method() == envelope.method)
            .ok_or_else(|| refuse("invalid_request", "unknown agent-data operation"))?;
        let answered = self.op(&envelope.method, envelope.params).await;
        let outcome = answered
            .as_ref()
            .map_or_else(|refusal| refusal.code, |_| "ok");
        // Entorhinal reads `describe` on a timer (every 15 s), and may read
        // `busy` and `status` as often, so an answered read goes to debug.
        // Every step that changes a move, and every refusal, stays at INFO.
        let read = matches!(
            op,
            cortexkit_role_agent_data::Op::Describe
                | cortexkit_role_agent_data::Op::Busy
                | cortexkit_role_agent_data::Op::Status
        );
        if read && answered.is_ok() {
            tracing::debug!(method = %envelope.method, outcome, "agent move op answered");
        } else {
            tracing::info!(method = %envelope.method, outcome, "agent move op answered");
        }
        // A code outside the op's row is this module's bug; the driver retries
        // `unavailable` rather than stopping on a code it can't place.
        answered.map_err(|mut refusal| {
            let code = cortexkit_role_agent_data::errors::RefusalCode::from_code(refusal.code);
            if !cortexkit_role_agent_data::errors::allowed_refusals(op).contains(&code) {
                refusal.code = "unavailable";
            }
            refusal
        })
    }

    async fn op(&self, method: &str, params: Value) -> Result<Value, Refusal> {
        use contract::request::Request;
        use cortexkit_role_agent_data as contract;
        // The contract's decoder also refuses `sourceCutId` on every op but
        // import, activate and abort.
        let request = Request::decode(method, &params)
            .map_err(|error| refuse("invalid_request", error.message))?;
        match request {
            Request::Describe(_) => {
                // Optional: chat display data never blocks a move. A computer
                // that doesn't run Occipital takes the agent anyway; its rows
                // travel and wait there until Occipital is installed, which
                // then imports them late (`carried_import`). `archive`: a
                // release may save the agent to an archive file. `formats`:
                // this build writes and reads the one stream format, so a
                // later format shows which computers can't take it back.
                let reply = contract::describe::DescribeReply::new(
                    vec![REF_KIND.into()],
                    vec![contract::describe::Store::new(FORMAT, "agent")],
                    false,
                )
                .with_optional(true)
                .with_archive(true)
                .with_formats(contract::describe::Formats::new(
                    [(REF_KIND.to_owned(), FORMAT.to_owned())].into(),
                    vec![FORMAT.into()],
                ))
                .with_features(vec![contract::describe::CARRIED_IMPORT.into()])
                .map_err(unavailable)?;
                Ok(json!(reply))
            }
            Request::Busy(request) => {
                for r in request.refs.as_slice() {
                    agent_of(r)?;
                }
                let idle: Vec<Value> = request
                    .refs
                    .as_slice()
                    .iter()
                    .map(|_| json!({"state": "idle"}))
                    .collect();
                Ok(json!({ "refs": idle }))
            }
            Request::Release(request) => {
                let agent = one_agent(request.refs.as_slice())?;
                let destination = match &request.target {
                    contract::release::ReleaseTarget::Holder { holder, holder_box } => {
                        Destination::Computer {
                            holder,
                            holder_box: holder_box.as_deref(),
                        }
                    }
                    contract::release::ReleaseTarget::Archive { archive } => {
                        Destination::Archive(archive.as_str())
                    }
                    _ => return Err(refuse("invalid_request", "unknown release target")),
                };
                let _cut = self.cut_locks.lock(request.cut_id.as_str()).await;
                let _agent = self.agent_locks.lock(agent).await;
                self.release(request.cut_id.as_str(), agent, destination)
                    .await
            }
            Request::Status(request)
            | Request::Prepare(request)
            | Request::Export(request)
            | Request::Diverged(request)
            | Request::Import(request)
            | Request::Activate(request)
            | Request::Abort(request) => {
                let cut_id = request.cut_id.as_str();
                let refs = request.refs.as_slice();
                // Status reads one atomically replaced file. Mutations take
                // the cut first, then the agent so competing cuts are ordered.
                let (_cut, _agent) = match method {
                    "agent_data.status" | "agent_data.diverged" => (None, None),
                    _ => {
                        let cut = self.cut_locks.lock(cut_id).await;
                        let agent = match refs.first() {
                            Some(r) => Some(self.agent_locks.lock(r.r#ref.as_str()).await),
                            None => None,
                        };
                        (Some(cut), agent)
                    }
                };
                match method {
                    "agent_data.status" => {
                        // A status read never refuses for its refs: it can reach a
                        // receiver whose import never ran.
                        let step = self.load(cut_id)?.map_or("none", |cut| cut.step.name());
                        Ok(json!({ "step": step }))
                    }
                    "agent_data.diverged" => {
                        for r in refs {
                            agent_of(r)?;
                        }
                        if let Some(carried) = &request.carried {
                            carried_agent(carried, one_agent(refs)?)?;
                        }
                        // Import keeps existing payloads; only call-to-session
                        // associations follow the incoming history. So this
                        // never reads the cut, nor a carried stream, whatever
                        // its floor.
                        let at_cut: Vec<Value> =
                            refs.iter().map(|_| json!({"state": "at_cut"})).collect();
                        Ok(json!({ "refs": at_cut }))
                    }
                    "agent_data.prepare" => self.prepare(cut_id, one_agent(refs)?).await,
                    "agent_data.export" => self.export(cut_id, one_agent(refs)?).await,
                    "agent_data.import" => {
                        let source = request.source_cut_id.as_ref().map(|cut| cut.as_str());
                        let agent = one_agent(refs)?;
                        match &request.carried {
                            Some(carried) => self.import_carried(cut_id, carried, agent).await,
                            None => self.import(cut_id, source, agent).await,
                        }
                    }
                    "agent_data.activate" => {
                        self.activate(cut_id, request.carried.as_ref(), one_agent(refs)?)
                            .await
                    }
                    "agent_data.abort" => self.abort(cut_id, refs).await,
                    _ => Err(refuse("invalid_request", "unknown agent-data operation")),
                }
            }
        }
    }

    fn load(&self, cut_id: &str) -> Result<Option<Cut>, Refusal> {
        self.cuts.load(cut_id).map_err(unavailable)
    }

    fn save(&self, cut_id: &str, cut: &Cut) -> Result<(), Refusal> {
        self.cuts.save(cut_id, cut).map_err(unavailable)
    }

    /// The cut's saved state, checked against this request: it must be the
    /// agent the cut started with, else `invalid_state` naming that ref.
    fn existing(&self, cut_id: &str, agent: &str) -> Result<Option<Cut>, Refusal> {
        let cut = self.load(cut_id)?;
        if let Some(cut) = &cut {
            if cut.agent != agent && cut.side.is_some() {
                return Err(Refusal {
                    code: "invalid_state",
                    message: "the cut started with another agent".into(),
                    detail: Some(json!({
                        "step": cut.step.name(),
                        "refs": [{"ref_kind": REF_KIND, "ref": cut.agent}],
                    })),
                });
            }
        }
        Ok(cut)
    }

    async fn prepare(&self, cut_id: &str, agent: &str) -> Result<Value, Refusal> {
        let mut cut = match self.existing(cut_id, agent)? {
            Some(cut) => match (cut.side, cut.step) {
                (Some(Side::Source), Step::Prepared) if cut.pending => cut,
                (Some(Side::Source), Step::Prepared | Step::Exported | Step::Released) => {
                    return Ok(prepare_reply(agent, &cut))
                }
                (_, step) => return Err(invalid_state(step)),
            },
            None => {
                // Rows still waiting here for a late import aren't this
                // computer's to export: the driver names them as carried
                // instead (agent-data §7.11). Only a clear answer from
                // Entorhinal's `agent.waiting_for` that they wait stops the
                // prepare. When it can't answer, the prepare goes on, since
                // an Entorhinal too old to answer never keeps waiting data.
                if let Ok(waiting) = self.remote.waiting_for(agent).await {
                    if waiting.waiting {
                        return Err(refuse(
                            "agent_data_waiting",
                            "Occipital's data for this agent still waits here for its import",
                        ));
                    }
                }
                let sessions = self.moved_sessions(cut_id, agent).await?;
                // The long part of the reading, while the chats still go on.
                self.name_calls(&sessions).await?;
                // Hold new sends first, durably, so none lands after the rows
                // are read.
                let cut = Cut {
                    agent: agent.into(),
                    side: Some(Side::Source),
                    step: Step::Prepared,
                    item: None,
                    sessions,
                    holder: None,
                    holder_box: None,
                    archive: None,
                    pending: true,
                    at_ms: (self.clock)(),
                };
                self.save(cut_id, &cut)?;
                cut
            }
        };
        // The stream is written once; a repeat after a failed admission
        // carries on admitting the same bytes.
        if cut.item.is_none() {
            if !self.cuts.drain(&cut.sessions).await {
                return Err(Refusal {
                    code: "unavailable",
                    message: "waiting for admitted sends to finish".into(),
                    detail: Some(json!({"retryable":true})),
                });
            }
            // What came since the chats were read above.
            self.name_calls(&cut.sessions).await?;
            let path = self.cuts.stream_path(cut_id);
            let (stores, agent_id, moved) =
                (self.stores.clone(), agent.to_owned(), cut.sessions.clone());
            let written = tokio::task::spawn_blocking(move || {
                write_stream(&stores, &path, &agent_id, &moved)
            })
            .await
            .map_err(unavailable)?
            .map_err(|error| refuse("participant_failed", error))?;
            cut.item = written.map(|(end_offset, digest)| Item {
                session_ref: session_ref(agent, cut_id),
                end_offset,
                digest,
            });
            self.save(cut_id, &cut)?;
        }
        if let Some(item) = &cut.item {
            self.admit(cut_id, item).await?;
        }
        cut.pending = false;
        self.save(cut_id, &cut)?;
        Ok(prepare_reply(agent, &cut))
    }

    async fn export(&self, cut_id: &str, agent: &str) -> Result<Value, Refusal> {
        let mut cut = self
            .existing(cut_id, agent)?
            .ok_or_else(|| refuse("cut_unknown", "prepare this cut first"))?;
        match (cut.side, cut.step) {
            (Some(Side::Source), Step::Prepared) if cut.pending => {
                return Err(unavailable(
                    "this cut's prepare didn't finish; prepare it again",
                ))
            }
            (Some(Side::Source), Step::Prepared) => {
                if let Some(item) = &cut.item {
                    self.held(item).await?;
                }
                cut.step = Step::Exported;
                cut.at_ms = (self.clock)();
                self.save(cut_id, &cut)?;
            }
            (Some(Side::Source), Step::Exported | Step::Released) => {}
            (_, step) => return Err(invalid_state(step)),
        }
        let items: Vec<Value> = cut
            .item
            .iter()
            .map(|item| json!({"sessionRef": item.session_ref, "endOffset": item.end_offset}))
            .collect();
        Ok(json!({ "items": items }))
    }

    /// The source lets the sessions go, to another computer or to an archive
    /// file. A refused send then names the new computer's box id (never the
    /// `holder` pseudonym) or the archive. A repeat naming another destination
    /// is another request.
    async fn release(
        &self,
        cut_id: &str,
        agent: &str,
        destination: Destination<'_>,
    ) -> Result<Value, Refusal> {
        let (holder, holder_box, archive) = match destination {
            Destination::Computer { holder, holder_box } => (Some(holder), holder_box, None),
            Destination::Archive(archive) => (None, None, Some(archive)),
        };
        let mut cut = self
            .existing(cut_id, agent)?
            .ok_or_else(|| refuse("cut_unknown", "prepare this cut first"))?;
        match (cut.side, cut.step) {
            (Some(Side::Source), Step::Exported) => {
                if let Some(item) = cut.item.clone() {
                    let (stores, path) = (self.stores.clone(), self.cuts.stream_path(cut_id));
                    tokio::task::spawn_blocking(move || {
                        apply_stream(&path, &item, |batch| {
                            stores.files().delete_waiting_sends(batch)
                        })
                    })
                    .await
                    .map_err(unavailable)??;
                }
                cut.step = Step::Released;
                cut.holder = holder.map(str::to_owned);
                cut.holder_box = holder_box.map(str::to_owned);
                cut.archive = archive.map(str::to_owned);
                cut.at_ms = (self.clock)();
                self.save(cut_id, &cut)?;
                let _ = std::fs::remove_file(self.cuts.stream_path(cut_id));
            }
            (Some(Side::Source), Step::Released)
                if cut.holder.as_deref() == holder
                    && cut.holder_box.as_deref() == holder_box
                    && cut.archive.as_deref() == archive => {}
            (Some(Side::Source), Step::Released) => {
                return Err(refuse(
                    "id_reused",
                    "this cut was released to another destination",
                ))
            }
            (_, step) => return Err(invalid_state(step)),
        }
        Ok(json!({ "enforced": true }))
    }

    /// The receiver reads the cut's stream into its folder, unapplied.
    /// `source_cut` is set on a restore from an archive file: the stream is the
    /// one that cut wrote, read under this restore's `cut_id`. Nothing here
    /// touches the stores, so an abort before activation leaves every row this
    /// computer already held as it was.
    async fn import(
        &self,
        cut_id: &str,
        source_cut: Option<&str>,
        agent: &str,
    ) -> Result<Value, Refusal> {
        if let Some(cut) = self.existing(cut_id, agent)? {
            return self.imported_again(cut_id, &cut, None);
        }
        let session_ref = session_ref(agent, source_cut.unwrap_or(cut_id));
        let path = self.cuts.stream_path(cut_id);
        let item = match self.download(cut_id, &session_ref, &path).await? {
            Some(item) => item,
            None => {
                let cut = Cut {
                    agent: agent.into(),
                    side: Some(Side::Receiver),
                    step: Step::Imported,
                    item: None,
                    sessions: Vec::new(),
                    holder: None,
                    holder_box: None,
                    archive: None,
                    pending: false,
                    at_ms: (self.clock)(),
                };
                self.save(cut_id, &cut)?;
                return Ok(import_reply(&cut));
            }
        };
        let read_path = path.clone();
        let read = tokio::task::spawn_blocking(move || read_stream(&read_path))
            .await
            .map_err(unavailable)?;
        let read = match read {
            Ok(read) => read,
            Err(refusal) => {
                let _ = std::fs::remove_file(&path);
                return Err(refusal);
            }
        };
        if read.agent != agent {
            let _ = std::fs::remove_file(&path);
            return Err(refuse(
                "participant_failed",
                "the stream is another agent's",
            ));
        }
        let cut = Cut {
            agent: agent.into(),
            side: Some(Side::Receiver),
            step: Step::Imported,
            item: Some(item),
            sessions: read.sessions,
            holder: None,
            holder_box: None,
            archive: None,
            pending: false,
            at_ms: (self.clock)(),
        };
        self.save(cut_id, &cut)?;
        Ok(import_reply(&cut))
    }

    /// A repeated `import` of a cut this receiver already took: its first
    /// answer, when it names the same `carried` (or none, as the first did).
    fn imported_again(
        &self,
        cut_id: &str,
        cut: &Cut,
        carried: Option<&Carried>,
    ) -> Result<Value, Refusal> {
        match (cut.side, cut.step) {
            (Some(Side::Receiver), Step::Imported | Step::Activating | Step::Activated) => {
                if self.cuts.carried(cut_id).map_err(unavailable)?.as_ref() != carried {
                    return Err(refuse(
                        "id_reused",
                        "this cut was imported with another carried value",
                    ));
                }
                Ok(import_reply(cut))
            }
            (_, step) => Err(invalid_state(step)),
        }
    }

    /// Import a stream this computer's Occipital didn't export in this move,
    /// named exactly by `carried` (agent-data §7.11): the agent came here
    /// while Occipital wasn't installed, and Occipital now takes its rows late
    /// (`late`), or the agent moved on before that, carrying them (`move`).
    /// The stream is read by its own name, checked against the descriptor's
    /// digest, and kept unapplied like any import's.
    async fn import_carried(
        &self,
        cut_id: &str,
        carried: &Carried,
        agent: &str,
    ) -> Result<Value, Refusal> {
        carried_agent(carried, agent)?;
        if let Some(cut) = self.existing(cut_id, agent)? {
            return self.imported_again(cut_id, &cut, Some(carried));
        }
        if carried.kind == CarriedKind::Late {
            self.still_waiting(cut_id, agent).await?;
        }
        let path = self.cuts.stream_path(cut_id);
        let (item, sessions) = match carried.streams.as_slice() {
            // The source held no rows for the agent, so it wrote no stream.
            [] => (None, Vec::new()),
            [stream] => {
                // The stream is one JSON-lines file whose first line names its
                // agent and format, so it can't be applied from the middle.
                // Occipital never trims its streams, so the door keeps them
                // whole.
                if stream.floor > 0 {
                    return Err(refuse(
                        "floor_unsupported",
                        "Occipital's stream must be read from its start",
                    ));
                }
                let item = self.download_carried(stream, &path).await?;
                let read_path = path.clone();
                let read = tokio::task::spawn_blocking(move || read_stream(&read_path))
                    .await
                    .map_err(unavailable)?;
                let read = match read {
                    Ok(read) if read.agent == agent => read,
                    other => {
                        let _ = std::fs::remove_file(&path);
                        return Err(match other {
                            Err(refusal) => refusal,
                            Ok(_) => carried_invalid(&stream.session_ref, "wrong_agent"),
                        });
                    }
                };
                (Some(item), read.sessions)
            }
            _ => {
                return Err(refuse(
                    "invalid_request",
                    "Occipital writes one stream per agent and cut",
                ))
            }
        };
        self.cuts
            .save_carried(cut_id, carried)
            .map_err(unavailable)?;
        let cut = Cut {
            agent: agent.into(),
            side: Some(Side::Receiver),
            step: Step::Imported,
            item,
            sessions,
            holder: None,
            holder_box: None,
            archive: None,
            pending: false,
            at_ms: (self.clock)(),
        };
        self.save(cut_id, &cut)?;
        Ok(import_reply(&cut))
    }

    /// A late import goes on only while Entorhinal (`agent.waiting_for`) says
    /// this module's data for `agent` waits here under `cut_id`. Its answer is the
    /// guard that keeps an old move from reopening a chat that has since
    /// moved away. A read that fails, or an answer that doesn't decode, is no
    /// answer, so the driver retries.
    async fn still_waiting(&self, cut_id: &str, agent: &str) -> Result<(), Refusal> {
        let waiting = self
            .remote
            .waiting_for(agent)
            .await
            .map_err(|error| remote_refusal("entorhinal", error))?;
        match waiting.cut_id {
            Some(waiting_cut) if waiting.waiting && waiting_cut.as_str() == cut_id => Ok(()),
            _ => Err(refuse(
                "not_waiting",
                "Occipital's data for this agent doesn't wait here under this cut",
            )),
        }
    }

    async fn activate(
        &self,
        cut_id: &str,
        carried: Option<&Carried>,
        agent: &str,
    ) -> Result<Value, Refusal> {
        let mut cut = self
            .existing(cut_id, agent)?
            .ok_or_else(|| refuse("cut_unknown", "import this cut first"))?;
        if let Some(carried) = carried {
            carried_agent(carried, agent)?;
        }
        if cut.side == Some(Side::Receiver)
            && self.cuts.carried(cut_id).map_err(unavailable)?.as_ref() != carried
        {
            return Err(refuse(
                "carried_changed",
                "activate must name the carried value its import named",
            ));
        }
        match (cut.side, cut.step) {
            (Some(Side::Receiver), Step::Imported | Step::Activating) => {
                if carried.is_some_and(|carried| carried.kind == CarriedKind::Late) {
                    self.still_waiting(cut_id, agent).await?;
                }
                if cut.step == Step::Imported {
                    cut.step = Step::Activating;
                    self.save(cut_id, &cut)?;
                }
                if let Some(item) = cut.item.clone() {
                    let (stores, path) = (self.stores.clone(), self.cuts.stream_path(cut_id));
                    tokio::task::spawn_blocking(move || {
                        apply_stream(&path, &item, |batch| stores.files().import(batch))
                    })
                    .await
                    .map_err(unavailable)??;
                }
                cut.step = Step::Activated;
                cut.at_ms = (self.clock)();
                self.save(cut_id, &cut)?;
                let _ = std::fs::remove_file(self.cuts.stream_path(cut_id));
            }
            (Some(Side::Receiver), Step::Activated) => {}
            (_, step) => return Err(invalid_state(step)),
        }
        Ok(json!({}))
    }

    async fn abort(
        &self,
        cut_id: &str,
        refs: &[cortexkit_role_agent_data::refs::Ref],
    ) -> Result<Value, Refusal> {
        let cut = self.load(cut_id)?;
        let mut cut = match cut {
            Some(cut) => {
                // A cut seen here keeps the agent it started with.
                if cut.side.is_some() {
                    self.existing(cut_id, one_agent(refs)?)?;
                }
                cut
            }
            // An abort of a cut never seen touches nothing, and records the abort
            // so a late prepare or import is refused.
            None => Cut {
                agent: refs
                    .first()
                    .map(|r| r.r#ref.to_string())
                    .unwrap_or_default(),
                side: None,
                step: Step::Aborted,
                item: None,
                sessions: Vec::new(),
                holder: None,
                holder_box: None,
                archive: None,
                pending: false,
                at_ms: (self.clock)(),
            },
        };
        match cut.step {
            Step::Activating | Step::Activated | Step::Released => {
                return Err(invalid_state(cut.step))
            }
            Step::Aborted if cut.side.is_none() => {}
            _ => {
                cut.step = Step::Aborted;
                cut.at_ms = (self.clock)();
            }
        }
        self.save(cut_id, &cut)?;
        let _ = std::fs::remove_file(self.cuts.stream_path(cut_id));
        self.cuts.forget_carried(cut_id);
        Ok(json!({}))
    }

    /// The sessions the cut moves, from the move's plan: each ref Entorhinal
    /// lists, mapped to its session. A ref bound to no whole session yet holds
    /// nothing here.
    async fn moved_sessions(&self, cut_id: &str, agent: &str) -> Result<Vec<Session>, Refusal> {
        let refs = self
            .remote
            .move_refs(cut_id, agent)
            .await
            .map_err(|error| remote_refusal("entorhinal", error))?;
        let mut sessions = BTreeSet::new();
        for (kind, reference) in refs {
            if let Some(session) = self
                .remote
                .session_for_ref(&kind, &reference)
                .await
                .map_err(|error| remote_refusal("entorhinal", error))?
            {
                sessions.insert(session);
            }
        }
        Ok(sessions.into_iter().collect())
    }

    /// Learn every tool call of the moving chats. A tool's record names its
    /// call and not the chat, and otherwise only a page an app read says whose
    /// it is, so the records of calls no app looked at would stay behind.
    async fn name_calls(&self, sessions: &[Session]) -> Result<(), Refusal> {
        use futures_util::StreamExt;
        let display = self.stores.display.clone();
        let oldest = tokio::task::spawn_blocking(move || display.oldest_record_ms())
            .await
            .map_err(unavailable)?
            .map_err(unavailable)?;
        let Some(oldest) = oldest else {
            return Ok(());
        };
        let (chats, naming) = (self.chats.clone(), self.naming.clone());
        let reads = futures_util::stream::iter(sessions.to_vec())
            .map(move |session| name_calls_of(chats.clone(), naming.clone(), session, oldest))
            .buffer_unordered(READ_AT_ONCE)
            .collect::<Vec<_>>();
        // A task of its own, so that it goes on after this call has answered.
        // The next call's waits for each chat until this one is done with it.
        match tokio::time::timeout(READ_FOR, tokio::spawn(reads)).await {
            Ok(read) => read.map_err(unavailable)?.into_iter().collect(),
            Err(_) => Err(Refusal {
                code: "unavailable",
                message: "still reading which tool calls belong to the agent's chats".into(),
                detail: Some(json!({"retryable": true})),
            }),
        }
    }

    /// Admit the stream through the door, resuming where it already ends. The
    /// door's `durableOffset` says it is safe on this computer, which is all a
    /// source needs: the stream leaves for the hub or the cloud only once the
    /// cut is sealed, after every participant's `prepare`. Waiting for
    /// `cloudOffset` here would hold a move for ever on a computer without
    /// cloud backup.
    async fn admit(&self, cut_id: &str, item: &Item) -> Result<(), Refusal> {
        let path = self.cuts.stream_path(cut_id);
        let mut offset = self.door_end(item).await?;
        while offset < item.end_offset {
            let length = (item.end_offset - offset).min(DOOR_CHUNK);
            let bytes = read_range(&path, offset, length).map_err(unavailable)?;
            let reply = self
                .remote
                .door(
                    "session.admit",
                    json!({
                        "sessionRef": item.session_ref,
                        "fromOffset": offset,
                        "bytes": payload::hex(&bytes),
                    }),
                )
                .await;
            match reply {
                Ok(reply) if reply["durableOffset"].as_u64() == Some(offset + length) => {
                    offset += length;
                }
                // Another attempt admitted part of it already: carry on from the
                // door's end, which `door_end` checks against this stream.
                Err(error) if error.code.as_deref() == Some("offset_mismatch") => {
                    offset = self.door_end(item).await?;
                }
                Ok(other) => {
                    return Err(unavailable(format!("the door admitted to {other}")));
                }
                Err(error) => return Err(write_refused(error)),
            }
        }
        Ok(())
    }

    /// Where the door's copy of the stream ends now. A copy longer than the
    /// stream, or one that differs from it, is never this cut's.
    async fn door_end(&self, item: &Item) -> Result<u64, Refusal> {
        let offsets = self
            .remote
            .door("session.offsets", json!({"sessionRef": item.session_ref}))
            .await;
        let end = match offsets {
            Ok(reply) => reply["durableOffset"].as_u64().unwrap_or(0),
            Err(error) if error.code.as_deref() == Some("not_found") => 0,
            Err(error) => return Err(write_refused(error)),
        };
        if end > item.end_offset {
            return Err(refuse(
                "participant_failed",
                "the door holds more of this stream than this cut wrote",
            ));
        }
        Ok(end)
    }

    /// Check the door still holds the whole stream.
    async fn held(&self, item: &Item) -> Result<(), Refusal> {
        if self.door_end(item).await? < item.end_offset {
            return Err(unavailable("the door doesn't hold the whole stream"));
        }
        Ok(())
    }

    /// Read the cut's stream through the door into `path`, checking its
    /// digest. `None` when the cut carries no stream of Occipital's: the
    /// source held no rows for the agent.
    async fn download(
        &self,
        cut_id: &str,
        session_ref: &str,
        path: &std::path::Path,
    ) -> Result<Option<Item>, Refusal> {
        use std::io::Write;
        let mut file = std::fs::File::create(path).map_err(unavailable)?;
        let mut hash = Sha256::new();
        let mut offset = 0u64;
        let mut sealed: Option<(u64, String)> = None;
        loop {
            if let Some((end, _)) = &sealed {
                if offset >= *end {
                    break;
                }
            }
            let reply = self
                .remote
                .door(
                    "session.read",
                    json!({
                        "sessionRef": session_ref,
                        "cutId": cut_id,
                        "fromOffset": offset,
                        "limit": DOOR_CHUNK,
                    }),
                )
                .await;
            let reply = match reply {
                Ok(reply) => reply,
                Err(error) if error.code.as_deref() == Some("cut_item_missing") => {
                    drop(file);
                    let _ = std::fs::remove_file(path);
                    return Ok(None);
                }
                Err(error) => return Err(read_refused(error)),
            };
            let (Some(stream_end), Some(digest)) =
                (reply["streamEnd"].as_u64(), reply["digest"].as_str())
            else {
                return Err(digest_mismatch("the door's read names no end or digest"));
            };
            match &sealed {
                None => sealed = Some((stream_end, digest.to_owned())),
                Some((end, sum)) if *end != stream_end || sum != digest => {
                    return Err(digest_mismatch("the cut's end changed between reads"));
                }
                Some(_) => {}
            }
            let bytes = reply["bytes"]
                .as_str()
                .and_then(payload::unhex)
                .ok_or_else(|| digest_mismatch("the door's read holds no bytes"))?;
            if reply["fromOffset"].as_u64() != Some(offset)
                || bytes.is_empty() && offset < stream_end
            {
                return Err(digest_mismatch("the door read from another offset"));
            }
            hash.update(&bytes);
            file.write_all(&bytes).map_err(unavailable)?;
            offset += bytes.len() as u64;
            if offset > stream_end {
                return Err(digest_mismatch("the door read past the cut"));
            }
        }
        file.sync_all().map_err(unavailable)?;
        let Some((end_offset, digest)) = sealed else {
            return Err(digest_mismatch("the door read nothing"));
        };
        if payload::hex(&hash.finalize()) != digest {
            let _ = std::fs::remove_file(path);
            return Err(digest_mismatch(
                "the stream doesn't hash to the cut's digest",
            ));
        }
        Ok(Some(Item {
            session_ref: session_ref.into(),
            end_offset,
            digest,
        }))
    }

    /// Read a carried stream through the door by its own name (an unbound
    /// `session.read`, no `cutId`) into `path`, from its start to the
    /// descriptor's `end`, and check the bytes hash to its `digest`.
    async fn download_carried(
        &self,
        stream: &CarriedStream,
        path: &std::path::Path,
    ) -> Result<Item, Refusal> {
        use std::io::Write;
        let mut file = std::fs::File::create(path).map_err(unavailable)?;
        let mut hash = Sha256::new();
        let mut offset = 0u64;
        while offset < stream.end {
            let reply = self
                .remote
                .door(
                    "session.read",
                    json!({
                        "sessionRef": stream.session_ref,
                        "fromOffset": offset,
                        "limit": (stream.end - offset).min(DOOR_CHUNK),
                    }),
                )
                .await;
            let reply = match reply {
                Ok(reply) => reply,
                Err(error) => {
                    drop(file);
                    let _ = std::fs::remove_file(path);
                    return Err(match error.code.as_deref() {
                        Some(
                            code @ ("digest_unindexed" | "below_floor" | "offset_out_of_range"),
                        ) => carried_invalid(&stream.session_ref, code),
                        _ => read_refused(error),
                    });
                }
            };
            // The door holds less of the stream than the move recorded.
            if reply["streamEnd"]
                .as_u64()
                .is_some_and(|end| end < stream.end)
            {
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err(carried_invalid(&stream.session_ref, "offset_out_of_range"));
            }
            // A page that skips ahead, comes back empty or names an end that
            // doesn't match its bytes is a broken reply, not a bad stream.
            let bytes = reply["bytes"].as_str().and_then(payload::unhex);
            let page = match bytes {
                Some(bytes)
                    if !bytes.is_empty()
                        && reply["fromOffset"].as_u64() == Some(offset)
                        && reply["endOffset"].as_u64() == Some(offset + bytes.len() as u64)
                        && offset + bytes.len() as u64 <= stream.end =>
                {
                    bytes
                }
                _ => {
                    drop(file);
                    let _ = std::fs::remove_file(path);
                    return Err(unavailable(
                        "the door's read of the carried stream is broken",
                    ));
                }
            };
            hash.update(&page);
            file.write_all(&page).map_err(unavailable)?;
            offset += page.len() as u64;
        }
        file.sync_all().map_err(unavailable)?;
        if payload::hex(&hash.finalize()) != stream.digest {
            let _ = std::fs::remove_file(path);
            return Err(carried_invalid(&stream.session_ref, "digest_mismatch"));
        }
        Ok(Item {
            session_ref: stream.session_ref.clone(),
            end_offset: stream.end,
            digest: stream.digest.clone(),
        })
    }
}

/// A `carried` value must be for the agent the request's ref names.
fn carried_agent(carried: &Carried, agent: &str) -> Result<(), Refusal> {
    if carried.agent_id != agent {
        return Err(refuse(
            "invalid_request",
            "carried names another agent than the ref",
        ));
    }
    Ok(())
}

/// `carried_stream_invalid`, naming the stream and why it failed its check.
fn carried_invalid(session_ref: &str, reason: &str) -> Refusal {
    Refusal {
        code: "carried_stream_invalid",
        message: format!("the carried stream failed its check: {reason}"),
        detail: Some(json!({ "sessionRef": session_ref, "reason": reason })),
    }
}

/// The agent a request's one ref names.
fn one_agent(refs: &[cortexkit_role_agent_data::refs::Ref]) -> Result<&str, Refusal> {
    match refs {
        [only] => agent_of(only),
        _ => Err(refuse(
            "invalid_request",
            "Occipital takes exactly one agent ref",
        )),
    }
}

fn agent_of(r: &cortexkit_role_agent_data::refs::Ref) -> Result<&str, Refusal> {
    if r.ref_kind.as_str() != REF_KIND {
        return Err(refuse(
            "invalid_request",
            format!("Occipital holds no {} refs", r.ref_kind),
        ));
    }
    Ok(r.r#ref.as_str())
}

/// The stream's door handle, fresh for each cut: a stream is written once, so
/// no move ever appends to another's.
fn session_ref(agent: &str, cut_id: &str) -> String {
    payload::hex(&Sha256::digest(format!("{FORMAT}:{agent}:{cut_id}")))[..32].to_owned()
}

fn session_names(sessions: &[Session]) -> BTreeSet<String> {
    sessions.iter().map(|s| s.session.clone()).collect()
}

fn invalid_state(step: Step) -> Refusal {
    Refusal {
        code: "invalid_state",
        message: format!("the cut is {} here", step.name()),
        detail: Some(json!({ "step": step.name() })),
    }
}

/// What a refused door read makes of this import (Engram's session writer
/// contract, `session.read`). A cut the door can't serve yet is retried within
/// the step, which bounds the retries: the door is down (`unavailable`), the
/// cut isn't known or sealed there yet (`cut_not_published`), or on a move
/// through the hub this computer hasn't imported the stream yet
/// (`cut_import_pending`). A refusal with no code is a call that failed on the
/// way, retried as unavailable. Any other code is final, among them a cut that
/// was aborted or released (`cut_takeover_closed`) and a range this computer no
/// longer holds; its `detail.reason` names the door's code for the move's log.
fn read_refused(error: CallFailure) -> Refusal {
    match error.code.as_deref() {
        Some("unavailable" | "cut_not_published" | "cut_import_pending") => {
            refuse("cut_not_ready", error.message)
        }
        // The door is busy recovering a restore and answers again shortly.
        None | Some("busy") => unavailable(error),
        Some(code) => Refusal {
            code: "participant_failed",
            detail: Some(json!({ "reason": code })),
            message: format!("the door refused the cut: {error}"),
        },
    }
}

/// What a refused door write or offset check makes of this cut (Engram's
/// session writer contract). The contract's stop codes end the move: a write the
/// door can never take (`record_too_large`, `invalid_request`), and a door that
/// holds off until someone repairs a restore it was recovering
/// (`restore_recovery_pending`). Their `detail.reason` names the door's code
/// for the move's log. Every other refusal, the door's retry codes
/// (`lease_acquiring`, `busy`) among them, is retried as `unavailable`.
fn write_refused(error: CallFailure) -> Refusal {
    match error.code.as_deref() {
        Some(code @ ("record_too_large" | "invalid_request" | "restore_recovery_pending")) => {
            Refusal {
                code: "participant_failed",
                detail: Some(json!({ "reason": code })),
                message: format!("the door refused the stream: {error}"),
            }
        }
        _ => remote_refusal("engram", error),
    }
}

fn digest_mismatch(message: &str) -> Refusal {
    Refusal {
        code: "digest_mismatch",
        message: message.into(),
        detail: Some(json!({ "reason": "staging_digest_mismatch" })),
    }
}

/// A failed call to another module: its refusal is that module's, so a move
/// retries it as `unavailable`.
fn remote_refusal(module: &str, error: CallFailure) -> Refusal {
    unavailable(format!("{module}: {error}"))
}

fn prepare_reply(agent: &str, cut: &Cut) -> Value {
    let items: Vec<Value> = cut
        .item
        .iter()
        .map(|item| {
            json!({
                "ref_kind": REF_KIND,
                "ref": agent,
                "sessionRef": item.session_ref,
                "stream": format!("reserved:{}", crate::MODULE_ID),
                "endOffset": item.end_offset,
                "digest": item.digest,
                "format": FORMAT,
                // Sends are held, but a provider may still write a record for
                // a moved call after the cut. That row stays here, kept for a
                // move back.
                "frozen": false,
            })
        })
        .collect();
    json!({ "items": items, "external": [] })
}

fn import_reply(cut: &Cut) -> Value {
    let items: Vec<Value> = cut
        .item
        .iter()
        .map(|item| {
            json!({
                "sessionRef": item.session_ref,
                "endOffset": item.end_offset,
                "digest": item.digest,
            })
        })
        .collect();
    json!({ "items": items })
}

/// Write the rows of `sessions` to `path` as the stream. `None` when there are
/// none: no stream is written, and the cut carries nothing of Occipital's.
fn write_stream(
    stores: &Stores,
    path: &std::path::Path,
    agent: &str,
    sessions: &[Session],
) -> Result<Option<(u64, String)>, String> {
    let names = session_names(sessions);
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut writer =
        payload::Writer::start(std::io::BufWriter::new(file), agent).map_err(|e| e.to_string())?;
    let mut held = BTreeSet::new();
    let counts = stores.files().export(&names, |row| {
        if let Some(session) = row_session(&row).filter(|name| names.contains(name)) {
            held.insert(session);
        }
        writer.row(&row).map_err(|e| e.to_string())
    })?;
    let total: u64 = counts.values().sum();
    if total == 0 {
        drop(writer);
        let _ = std::fs::remove_file(path);
        return Ok(None);
    }
    // The stream names the moved sessions it holds rows for.
    let carried: Vec<Session> = sessions
        .iter()
        .filter(|s| held.contains(&s.session))
        .cloned()
        .collect();
    let written = writer.finish(carried).map_err(|e| e.to_string())?;
    crate::durable::sync_file(path).map_err(|e| e.to_string())?;
    tracing::info!(?counts, "agent move stream written");
    Ok(Some(written))
}

/// The session a row's `session` column names, if its table has one.
fn row_session((table, values): &rows::Row) -> Option<String> {
    let at = table.session_column()?;
    match values.get(at) {
        Some(rusqlite::types::Value::Text(session)) => Some(session.clone()),
        _ => None,
    }
}

fn read_stream(path: &std::path::Path) -> Result<payload::Read, Refusal> {
    let file = std::fs::File::open(path).map_err(unavailable)?;
    visit_stream(file, |_| Ok(()))
}

fn apply_stream(
    path: &std::path::Path,
    item: &Item,
    mut apply: impl FnMut(&[rows::Row]) -> Result<u64, String>,
) -> Result<(), Refusal> {
    use std::io::Seek;
    // Check the staged bytes before deleting any queued send or inserting a row.
    let mut file = std::fs::File::open(path).map_err(unavailable)?;
    let mut hash = Sha256::new();
    let length = std::io::copy(&mut file, &mut hash).map_err(unavailable)?;
    if length != item.end_offset || payload::hex(&hash.finalize()) != item.digest {
        return Err(digest_mismatch("the staged stream changed"));
    }
    file.rewind().map_err(unavailable)?;
    let mut batch = Vec::new();
    let mut bytes = 0;
    visit_stream(file, |row| {
        use rusqlite::types::Value as Sql;
        let size = row
            .1
            .iter()
            .map(|v| match v {
                Sql::Blob(b) => b.len(),
                Sql::Text(t) => t.len(),
                _ => 8,
            })
            .sum::<usize>();
        if !batch.is_empty() && (batch.len() == 128 || bytes + size > 1 << 20) {
            apply(&batch)?;
            batch.clear();
            bytes = 0;
        }
        batch.push(row);
        bytes += size;
        Ok(())
    })?;
    if !batch.is_empty() {
        apply(&batch).map_err(unavailable)?;
    }
    Ok(())
}

fn visit_stream(
    file: std::fs::File,
    each: impl FnMut(rows::Row) -> Result<(), String>,
) -> Result<payload::Read, Refusal> {
    payload::read(std::io::BufReader::new(file), each).map_err(|unreadable| match unreadable {
        payload::Unreadable::Apply(why) => unavailable(why),
        payload::Unreadable::Format(found) => Refusal {
            code: "incompatible_version",
            message: format!("this build reads {FORMAT}, not {found}"),
            detail: Some(json!({ "found": found, "required": FORMAT })),
        },
        payload::Unreadable::Broken(why) => refuse(
            "participant_failed",
            format!("the stream is not one this build wrote: {why}"),
        ),
    })
}

fn read_range(path: &std::path::Path, offset: u64, length: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek};
    let mut file = std::fs::File::open(path)?;
    file.seek(std::io::SeekFrom::Start(offset))?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
pub(crate) mod tests;
