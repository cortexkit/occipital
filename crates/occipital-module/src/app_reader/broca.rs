//! Owner-free Broca reads and one lingering feed shared by transcript/display watches.

mod metadata;
use crate::app_reader::Guard as _;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use async_trait::async_trait;
use cortexkit_role_llm_runner::{
    archive_prunes_reasoning::PrunedReasoning,
    capabilities,
    describe::{check_describe, RoleDescribe},
    display::DisplayPage,
    errors::{SEALED_PART_UNREADABLE, SESSION_LEFT},
    history::{HistoryForm, HistoryRequest},
    plan_view::{PlanView, PlanViewRequest},
    read::{MediaMode, ReadRequest, SenderGrant, ToolMedia},
};
use futures_util::future::{BoxFuture, FutureExt, Shared};
use occipital_app_reader::{
    broca_entries::{self, FROM, JOINED},
    display::DisplayPartType,
    display_events::{self, DisplayInput},
    source::{
        Anchor, Attachments, Head, HistoryPage, InputCapability, Positioned, ReadError, Row,
        SendGrant, TranscriptSource, SEALED_THROUGH,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subc_client_rs::consumer::{
    CallError, CallOptions, ConsumerOptions, SubcConsumer, SubscribeOptions, Subscription,
    SubscriptionEnd,
};
use subc_protocol::RouteTarget;
use tokio::sync::{broadcast, watch};

use crate::display::call_pins::CallPinSlot;
use crate::notices::NoticeSlot;

use super::{
    display_hub::DisplayHub,
    resolve::{
        served_harnesses, DaemonEntorhinal, Resolved, Resolver, SessionRef, BROCA_RUNNER_MODULE_ID,
        THALAMUS_RUNNER_MODULE_ID,
    },
    send::{RunnerError, SendTarget, SendTargets},
    SourceResolver, SourceWatch,
};

#[async_trait]
pub trait SourceConnector: Send + Sync {
    async fn connect(&self) -> Result<Arc<BrocaSources>, ReadError>;
}

type ConnectAttempt = Shared<BoxFuture<'static, Result<Arc<BrocaSources>, ReadError>>>;

#[derive(Default)]
struct LazyState {
    next: u64,
    attempt: Option<(u64, ConnectAttempt)>,
    ready: Option<Arc<BrocaSources>>,
}

/// Open daemon client connections only when an app read or watch needs them.
/// Concurrent requests share an attempt; later requests retry after failure
/// without a module restart.
pub struct LazyBrocaSources {
    connector: Arc<dyn SourceConnector>,
    state: Mutex<LazyState>,
}

impl LazyBrocaSources {
    pub fn new(connector: Arc<dyn SourceConnector>) -> Self {
        Self {
            connector,
            state: Mutex::new(LazyState::default()),
        }
    }

    /// Reach the runners and Entorhinal through the daemon at `connection`, as
    /// this module. Once each is set, pages report to `call_pins` the tool
    /// version (schema pin) the runner stored for each call, which joins a
    /// provider's records to the call, and to `notices` the notices that rode
    /// their calls.
    pub fn live(
        connection: std::path::PathBuf,
        call_pins: CallPinSlot,
        notices: NoticeSlot,
    ) -> Self {
        Self::new(Arc::new(LiveConnector {
            connection,
            call_pins,
            notices,
        }))
    }

    /// Refuse every read and send: a module started without a daemon connection,
    /// as in tests that serve only the tool provider.
    pub fn unavailable() -> Self {
        Self::new(Arc::new(Unavailable))
    }

    pub(crate) async fn connected(&self) -> Result<Arc<BrocaSources>, ReadError> {
        let (generation, attempt) = {
            let mut state = self.state.guard();
            if let Some(ready) = &state.ready {
                return Ok(ready.clone());
            }
            match &state.attempt {
                Some(attempt) => attempt.clone(),
                None => {
                    state.next = state.next.wrapping_add(1);
                    let connector = self.connector.clone();
                    let attempt = async move { connector.connect().await }.boxed().shared();
                    state.attempt = Some((state.next, attempt.clone()));
                    (state.next, attempt)
                }
            }
        };
        let result = attempt.await.map_err(|error| {
            ReadError::new(
                "provider_unavailable",
                format!("Broca reader connection unavailable: {}", error.message),
            )
        });
        let mut state = self.state.guard();
        if state
            .attempt
            .as_ref()
            .is_some_and(|(current, _)| *current == generation)
        {
            if let Ok(ready) = &result {
                state.ready = Some(ready.clone());
            }
            state.attempt = None;
        }
        result
    }
}

struct LiveConnector {
    connection: std::path::PathBuf,
    call_pins: CallPinSlot,
    notices: NoticeSlot,
}

#[async_trait]
impl SourceConnector for LiveConnector {
    async fn connect(&self) -> Result<Arc<BrocaSources>, ReadError> {
        BrocaSources::live(
            &self.connection,
            subc_protocol::BindIdentity::new(crate::MODULE_ID, "app-reader"),
        )
        .await
        .map(|sources| {
            Arc::new(
                sources
                    .with_call_pins(self.call_pins.clone())
                    .with_notices(self.notices.clone()),
            )
        })
    }
}

struct Unavailable;

#[async_trait]
impl SourceConnector for Unavailable {
    async fn connect(&self) -> Result<Arc<BrocaSources>, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "this module was started without a daemon connection for reads",
        ))
    }
}

#[async_trait]
impl SourceResolver for LazyBrocaSources {
    async fn display_runner(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<String, ReadError> {
        self.connected()
            .await?
            .display_runner(session, harness)
            .await
    }

    async fn validate_session(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<(), ReadError> {
        self.connected()
            .await?
            .validate_session(session, harness)
            .await
    }

    async fn resolve(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        SourceResolver::resolve(self.connected().await?.as_ref(), session, harness).await
    }

    async fn project_root(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Option<std::path::PathBuf>, ReadError> {
        self.connected().await?.project_root(session, harness).await
    }

    async fn chats_before(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Vec<String>, ReadError> {
        self.connected().await?.chats_before(session, harness).await
    }

    async fn prompt_answer(
        &self,
        session: &str,
        harness: Option<&str>,
        mime: &str,
    ) -> Result<super::PromptAnswer, ReadError> {
        self.connected()
            .await?
            .prompt_answer(session, harness, mime)
            .await
    }

    async fn media_read(
        &self,
        session: &str,
        harness: Option<&str>,
        sha256: &str,
        offset: u64,
        length: u64,
    ) -> Result<Value, ReadError> {
        self.connected()
            .await?
            .media_read(session, harness, sha256, offset, length)
            .await
    }

    async fn artifact_thumb(
        &self,
        session: &str,
        harness: Option<&str>,
        message_id: &str,
        artifact: &str,
        thumbs: &crate::media::Thumbs,
    ) -> Result<Value, ReadError> {
        self.connected()
            .await?
            .artifact_thumb(session, harness, message_id, artifact, thumbs)
            .await
    }

    async fn call_part(
        &self,
        session: &str,
        harness: Option<&str>,
        message_id: &str,
        call_key: &str,
    ) -> Result<Value, ReadError> {
        self.connected()
            .await?
            .call_part(session, harness, message_id, call_key)
            .await
    }

    async fn plan_view(&self, session: &str, harness: Option<&str>) -> Result<PlanView, ReadError> {
        self.connected().await?.plan_view(session, harness).await
    }

    async fn message_tool(&self, session: &str, harness: Option<&str>) -> Option<&'static str> {
        self.connected()
            .await
            .ok()?
            .message_tool(session, harness)
            .await
    }

    async fn watch(
        &self,
        session: &str,
        harness: Option<&str>,
        hub: Arc<DisplayHub>,
    ) -> Result<SourceWatch, ReadError> {
        self.connected().await?.watch(session, harness, hub).await
    }

    async fn list_source(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<BrocaSource>, ReadError> {
        let sources = self.connected().await?;
        SourceResolver::list_source(sources.as_ref(), session, harness).await
    }

    async fn name_calls(
        &self,
        chat: &Address,
        oldest: i64,
        named: &mut NamedCalls,
        store: &Arc<crate::display::store::DisplayStore>,
    ) -> Result<(), ReadError> {
        let sources = self.connected().await?;
        SourceResolver::name_calls(sources.as_ref(), chat, oldest, named, store).await
    }

    async fn reference(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<SessionRef, ReadError> {
        SourceResolver::reference(self.connected().await?.as_ref(), session, harness).await
    }
}

#[async_trait]
impl SendTargets for LazyBrocaSources {
    async fn validate(&self, session: &str, harness: Option<&str>) -> Result<(), ReadError> {
        self.connected()
            .await?
            .validate_session(session, harness)
            .await
    }

    async fn open(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<dyn SendTarget>, ReadError> {
        self.connected().await?.send_target(session, harness).await
    }
}

pub const SUBSCRIPTION_LINGER: Duration = Duration::from_secs(60);
const SOURCE_PAGE_LIMIT: u32 = 100;
/// The most messages asked of one `session.read`. Each runner read costs a
/// round trip of its own, so a window and its look-ahead, or a Simple scan's
/// window, are asked for in one read. A runner may serve fewer (Model Runner
/// serves at most 500), and the read then follows its cursor.
const READ_LIMIT: u64 = 500;
/// A runner numbers a session's entries from 1, and every entry stays readable.
const FIRST_ORDINAL: u64 = 1;
/// The log identity Broca gives a session it has never written, and no other.
const UNWRITTEN: &str = "unwritten";

/// Only observation operations can cross this adapter's route boundary. In
/// particular, attaching a reader never opens a session or acquires its owner.
#[derive(Debug, Clone, Copy)]
pub enum ReadOp {
    Head,
    Read,
    History,
    Status,
    /// Learn the runner's capability groups before interpreting optional metadata
    /// or asking for display history.
    Describe,
    /// Bytes of an image or file the session's history references.
    MediaRead,
    /// The system text and tools of the plan in force.
    PlanView,
}

impl ReadOp {
    pub(super) fn method(self) -> &'static str {
        match self {
            Self::Head => "session.head",
            Self::Read => "session.read",
            Self::History => "session.history",
            Self::Status => "run.status",
            Self::Describe => "role.describe",
            Self::MediaRead => "session.media_read",
            Self::PlanView => "session.plan_view",
        }
    }
}

/// The longest a page waits to learn the sizes of the images it shows. Images
/// still unknown then come without a size, and get one on a later read.
const SIZE_WAIT: Duration = Duration::from_secs(1);

/// How long a page or `session.details` waits for the session's plan, which
/// only decides closing lines and the message tool. A runner that holds the
/// plan read (while it takes a moved chat's history in, for example) then
/// costs the read this long, not the call's whole timeout; the answer last
/// kept stands in, or none.
const PLAN_WAIT: Duration = Duration::from_secs(3);

/// How often a session whose plan can't be read logs that its older answer
/// stands in ([`BrocaSource::stale_plan_facts`]).
const STALE_PLAN_LOG: Duration = Duration::from_secs(600);

#[async_trait]
pub trait EventStream: Send {
    async fn next(&mut self) -> Result<Option<Value>, ReadError>;
}

#[async_trait]
pub trait BrocaRoute: Send + Sync {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError>;
    /// Dropping the returned stream cancels only the subscription, never the run.
    /// Each opt-in is asked for only from a runner declaring it, since an older
    /// runner refuses the unknown member.
    async fn subscribe(&self, opt_ins: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError>;
    /// Which build of the runner serves this session, as the daemon's catalog
    /// names it, or `None` when that isn't known. A cached `role.describe`
    /// answer is kept only while this stays the same.
    async fn runner_build(&self) -> Option<String> {
        None
    }
    /// The modules the daemon's catalog lists as fronting voice calls (see
    /// [`VOICE_FRONT`]), whose messages to the agent are hand-offs from a
    /// call. None when that isn't known.
    async fn voice_fronts(&self) -> HashSet<String> {
        HashSet::new()
    }
    /// Prefrontal's `artifact.stat` answer for `artifact`, a file a `say`
    /// message in this chat names: `{size, sealed, mime, …}`. The caller checks
    /// that this chat names it; prefrontal lets this module read any sealed
    /// file.
    async fn artifact_stat(&self, _artifact: &str) -> Result<Value, ReadError> {
        Err(ReadError::new(
            "unsupported",
            "no connection to prefrontal's files",
        ))
    }
    /// `length` bytes, at most [`ARTIFACT_RANGE_MAX`], from `offset` of that
    /// file, from prefrontal's `artifact.read_range`.
    async fn artifact_range(
        &self,
        _artifact: &str,
        _offset: u64,
        _length: u64,
    ) -> Result<Vec<u8>, ReadError> {
        Err(ReadError::new(
            "unsupported",
            "no connection to prefrontal's files",
        ))
    }
}

/// The module that owns the agents' chats and quick sessions. It stores what an
/// agent sends with `say`, and serves its files' bytes.
pub(crate) const PREFRONTAL: &str = "prefrontal";

/// The apps' code for prefrontal's refusal of an artifact read: a file that
/// is gone or has no bytes (a link) is `unknown_media`, as a runner refuses a
/// digest it doesn't hold; anything else, such as a file not sealed yet, is
/// `provider_unavailable`, to be asked again.
fn artifact_refusal(code: &str) -> &'static str {
    match code {
        "artifact_unknown" | "artifact_not_byte_backed" => "unknown_media",
        _ => "provider_unavailable",
    }
}

/// The size and type of an artifact from prefrontal's `artifact.stat` answer.
/// One not sealed yet may still change, so its facts can't be kept.
fn artifact_size_of(stat: &Value) -> Result<(u64, String), ReadError> {
    if stat["sealed"] != true {
        return Err(ReadError::new(
            "provider_unavailable",
            "prefrontal's file isn't sealed yet",
        ));
    }
    match (stat["size"].as_u64(), stat["mime"].as_str()) {
        (Some(size), Some(mime)) => Ok((size, mime.to_owned())),
        _ => Err(invalid("artifact.stat names no size or type")),
    }
}

/// The most bytes one `artifact.read_range` call answers.
pub const ARTIFACT_RANGE_MAX: u64 = 1 << 20;

/// The capability a module provides when it runs voice calls with an agent
/// and hands what the person says on a call to the agent as a message. No
/// shared crate names it; prefrontal finds the module it lets read and message
/// a head during a call by the same name.
const VOICE_FRONT: &str = "head-session-voice-front/v1";

#[async_trait]
pub trait BrocaRoutes: Send + Sync {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError>;

    /// The session's send path, for the apps' send. Kept apart from [`BrocaRoute`],
    /// whose calls are observation only.
    fn sender(&self, _resolved: &Resolved) -> Option<Arc<dyn SendTarget>> {
        None
    }

    /// The folder of the quick session `reference` names, for the files the
    /// person adds there. Prefrontal keeps it, since no agent owns the
    /// session. `None` for any session that isn't an open quick session.
    async fn quick_folder(
        &self,
        _reference: &SessionRef,
        _harness: &str,
    ) -> Result<Option<std::path::PathBuf>, ReadError> {
        Ok(None)
    }

    /// Each time the agent changed its harness, oldest first, as prefrontal
    /// keeps it.
    async fn switches(&self, _agent: &str) -> Result<Vec<super::switches::Switch>, ReadError> {
        Ok(Vec::new())
    }
}

/// Prefrontal's answer to [`BrocaRoutes::quick_folder`]'s question: the folder,
/// or none when it knows no such quick session. A version that can't be asked
/// yet knows none either. Everything else may pass, so the app tries again.
fn quick_folder_of(
    answer: Result<Vec<u8>, CallError>,
) -> Result<Option<std::path::PathBuf>, ReadError> {
    let bytes = match answer {
        Ok(bytes) => bytes,
        Err(CallError::Module(body))
            if matches!(body.code.as_str(), "session_unknown" | "unknown_method") =>
        {
            return Ok(None);
        }
        Err(error) => {
            return Err(ReadError::new(
                "provider_unavailable",
                format!("{PREFRONTAL} {QUICK_FOLDER}: {error}"),
            ));
        }
    };
    let folder = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|answer| answer["result"]["folder"].as_str().map(Into::into))
        .filter(|folder: &std::path::PathBuf| folder.is_absolute());
    folder.map(Some).ok_or_else(|| {
        ReadError::new(
            "provider_unavailable",
            format!("{PREFRONTAL} {QUICK_FOLDER} names no folder"),
        )
    })
}

/// Prefrontal's read of a quick session's folder, by its runner, harness and
/// session.
const QUICK_FOLDER: &str = "quick_session.folder";

fn quick_folder_request(reference: &SessionRef, harness: &str) -> Value {
    json!({"method": QUICK_FOLDER, "params": {"runner": reference.runner, "harness": harness,
        "session": reference.session}})
}

/// Calls and streams to the runners. Every one is made as this module,
/// `reserved:occipital`: the daemon client proves it on each connection (by
/// the connection's registration claim, or else the launch nonce), so no call
/// names an identity of its own, and a claim-bound connection would refuse
/// one that did.
struct DaemonRoutes {
    calls: Arc<SubcConsumer>,
    streams: Arc<SubcConsumer>,
    builds: Arc<RunnerBuilds>,
}

#[async_trait]
impl BrocaRoutes for DaemonRoutes {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(Arc::new(DaemonRoute {
            calls: self.calls.clone(),
            streams: self.streams.clone(),
            resolved: resolved.clone(),
            builds: self.builds.clone(),
        }))
    }

    fn sender(&self, resolved: &Resolved) -> Option<Arc<dyn SendTarget>> {
        Some(Arc::new(DaemonSender {
            calls: self.calls.clone(),
            resolved: resolved.clone(),
        }))
    }

    async fn quick_folder(
        &self,
        reference: &SessionRef,
        harness: &str,
    ) -> Result<Option<std::path::PathBuf>, ReadError> {
        let answer = self
            .calls
            .call(
                RouteTarget::ManagementSurface {
                    module_id: PREFRONTAL.into(),
                },
                subc_protocol::BindIdentity::new(crate::MODULE_ID, "quick session files"),
                quick_folder_request(reference, harness)
                    .to_string()
                    .into_bytes(),
                CallOptions::default(),
            )
            .await;
        quick_folder_of(answer)
    }

    async fn switches(&self, agent: &str) -> Result<Vec<super::switches::Switch>, ReadError> {
        let answer = self
            .calls
            .call(
                RouteTarget::ManagementSurface {
                    module_id: PREFRONTAL.into(),
                },
                subc_protocol::BindIdentity::new(crate::MODULE_ID, "harness switches"),
                super::switches::request(agent).to_string().into_bytes(),
                CallOptions::default(),
            )
            .await;
        super::switches::of(answer)
    }
}

/// Calls into one runner session as this module, `reserved:occipital`. The runner
/// checks that attested route principal, never a request field, against the
/// senders the session's plan allows.
struct DaemonSender {
    calls: Arc<SubcConsumer>,
    resolved: Resolved,
}

impl DaemonSender {
    async fn ask_prefrontal(&self, request: &Value) -> Result<Vec<u8>, CallError> {
        self.calls
            .call(
                RouteTarget::ManagementSurface {
                    module_id: PREFRONTAL.into(),
                },
                subc_protocol::BindIdentity::new(crate::MODULE_ID, "agent sleep"),
                request.to_string().into_bytes(),
                CallOptions::default(),
            )
            .await
    }
}

#[async_trait]
impl SendTarget for DaemonSender {
    fn reference(&self) -> &SessionRef {
        &self.resolved.reference
    }

    async fn sleep(&self) -> Result<Option<super::sleep::Sleep>, ReadError> {
        let request = super::sleep::request(&self.resolved.reference, &self.resolved.harness);
        super::sleep::of(self.ask_prefrontal(&request).await)
    }

    async fn person_wrote(&self, written_at: i64) -> Result<(), ReadError> {
        let request = super::sleep::wrote_request(
            &self.resolved.reference,
            &self.resolved.harness,
            written_at,
        );
        super::sleep::was_told(self.ask_prefrontal(&request).await)
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value, RunnerError> {
        let bytes = self
            .calls
            .call(
                target(&self.resolved),
                self.resolved.identity(),
                json!({"method": method, "params": params})
                    .to_string()
                    .into_bytes(),
                CallOptions {
                    role_versions: versions(),
                    ..Default::default()
                },
            )
            .await
            .map_err(|error| match error {
                CallError::Module(body) => RunnerError::Refused {
                    code: body.code,
                    message: body.message,
                    detail: body.detail,
                },
                other => match other.route_open_refusal() {
                    // A runner that finds the session's name under more than
                    // one project refuses the route itself. Sending again
                    // never changes that, so it is the runner's answer, not a
                    // runner that's away.
                    Some(body) if body.code == SESSION_ADDRESS_AMBIGUOUS => RunnerError::Refused {
                        code: body.code.clone(),
                        message: body.message.clone(),
                        detail: body.detail.clone(),
                    },
                    _ => RunnerError::Unreachable(format!(
                        "{}: {other}",
                        self.resolved.reference.runner
                    )),
                },
            })?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|error| RunnerError::Refused {
                code: "invalid_provider_reply".into(),
                message: error.to_string(),
                detail: None,
            })?;
        runner_result(value)
    }
}

/// A runner reply is either a result or a refusal envelope `{code, message, detail?}`.
pub(crate) fn runner_result(value: Value) -> Result<Value, RunnerError> {
    if let Some(code) = value.get("code").and_then(Value::as_str) {
        return Err(RunnerError::Refused {
            code: code.into(),
            message: value["message"].as_str().unwrap_or_default().into(),
            detail: value
                .get("detail")
                .filter(|detail| !detail.is_null())
                .cloned(),
        });
    }
    Ok(value.get("result").cloned().unwrap_or(value))
}

struct DaemonRoute {
    calls: Arc<SubcConsumer>,
    streams: Arc<SubcConsumer>,
    resolved: Resolved,
    builds: Arc<RunnerBuilds>,
}

impl DaemonRoute {
    /// A call to [`PREFRONTAL`]'s management surface, its raw reply
    /// body: `artifact.read_range` answers bytes, not JSON. A refusal is
    /// mapped by [`artifact_refusal`], and the message keeps prefrontal's own
    /// code; any other failure is `provider_unavailable`.
    async fn artifact_call(&self, method: &str, params: Value) -> Result<Vec<u8>, ReadError> {
        self.calls
            .call(
                RouteTarget::ManagementSurface {
                    module_id: PREFRONTAL.into(),
                },
                subc_protocol::BindIdentity::new(crate::MODULE_ID, "say media"),
                json!({"method": method, "params": params})
                    .to_string()
                    .into_bytes(),
                CallOptions::default(),
            )
            .await
            .map_err(|error| match error {
                CallError::Module(body) => ReadError::new(
                    artifact_refusal(&body.code),
                    format!("{PREFRONTAL} {method} {}: {}", body.code, body.message),
                ),
                other => ReadError::new(
                    "provider_unavailable",
                    format!("{PREFRONTAL} {method}: {other}"),
                ),
            })
    }
}

/// Each runner module's build, as the daemon's catalog lists it: its
/// `module_version`, plus `+<commit>` when its provenance names one; and the
/// daemon-verified modules that provide [`VOICE_FRONT`]. Shared by every
/// session's route, and read again when the catalog's generation moves (see
/// [`crate::catalog_generation`]).
///
/// A runner can't change what it declares in `role.describe` without a
/// restart, and a new build is how it gains or loses an op or group. Nothing
/// else tells this reader that a runner restarted: the daemon client reopens
/// a call route silently, and a session nobody watches has no live stream to
/// lose. So the describe cache keys on this build instead.
#[derive(Default)]
struct RunnerBuilds {
    generation: crate::catalog_generation::CatalogGeneration,
    state: tokio::sync::Mutex<BuildsState>,
}

#[derive(Default)]
struct BuildsState {
    checked: Option<crate::catalog_generation::Checked>,
    builds: HashMap<String, String>,
    voice_fronts: HashSet<String>,
    /// Each module's last `running` entry, standing in while it drains, so a
    /// runner's build and the voice module's mark hold through its restart.
    drains: crate::catalog_drains::Drains,
}

impl RunnerBuilds {
    /// Builds read again when `calls`'s catalog generation moves.
    fn following(calls: Arc<SubcConsumer>) -> Self {
        use crate::catalog_generation::{CatalogGeneration, Held};
        Self {
            generation: CatalogGeneration::follow("runner builds", Arc::new(Held(calls))),
            state: Default::default(),
        }
    }

    /// `runner`'s build, reading the catalog first when the last read is no
    /// longer fresh.
    async fn of(&self, calls: &SubcConsumer, runner: &str) -> Option<String> {
        let state = self.read(calls).await;
        state.builds.get(runner).cloned()
    }

    /// The voice-front modules, reading the catalog first when the last read
    /// is no longer fresh.
    async fn voice_fronts(&self, calls: &SubcConsumer) -> HashSet<String> {
        self.read(calls).await.voice_fronts.clone()
    }

    /// The state, read again from the catalog when the last read is no longer
    /// fresh. A failed read keeps what was read before, so a daemon hiccup
    /// doesn't make every cache look stale.
    async fn read(&self, calls: &SubcConsumer) -> tokio::sync::MutexGuard<'_, BuildsState> {
        let mut state = self.state.lock().await;
        if !self.generation.fresh(state.checked.as_ref()) {
            state.checked = Some(self.generation.check());
            match calls.catalog_list().await {
                Ok(listed) => {
                    let modules = state.drains.standing(listed.modules);
                    state.voice_fronts = voice_fronts(&modules);
                    state.builds = modules
                        .into_iter()
                        .filter_map(|module| {
                            let version = module.module_version?;
                            let build = match module
                                .provenance
                                .and_then(|provenance| provenance.build_git_sha)
                            {
                                Some(commit) => format!("{version}+{commit}"),
                                None => version,
                            };
                            Some((module.module_id, build))
                        })
                        .collect();
                }
                Err(error) => {
                    tracing::debug!(%error, "catalog.list for runner builds failed");
                }
            }
        }
        state
    }
}

/// The modules among `modules` that provide [`VOICE_FRONT`] and that the daemon
/// verified by their launch nonce, since any module may claim a capability
/// and a hand-off is shown to the person as a line from their call.
fn voice_fronts(modules: &[subc_client_rs::CatalogEntry]) -> HashSet<String> {
    modules
        .iter()
        .filter(|module| {
            module.nonce_verified
                && module.capabilities.as_ref().is_some_and(|declared| {
                    declared.provides.iter().any(|name| name == VOICE_FRONT)
                })
        })
        .map(|module| module.module_id.clone())
        .collect()
}

fn target(resolved: &Resolved) -> RouteTarget {
    RouteTarget::ManagementSurface {
        module_id: resolved.reference.runner.clone(),
    }
}

fn versions() -> Option<BTreeMap<String, String>> {
    Some(BTreeMap::from([("llm-runner".into(), "v1".into())]))
}

fn body(op: ReadOp, params: Value) -> Vec<u8> {
    json!({"method":op.method(), "params":params})
        .to_string()
        .into_bytes()
}

/// A read of a session whose plan doesn't let Occipital read it: the session's
/// owner named readers without Occipital, or named none, which admits only the
/// owner (runner contract `app_readers`, `scope_owner_mismatch`, not retryable).
/// Only a plan the owner sends can change that, so the app stops reading the
/// chat and says it can't be shown, rather than retrying as it would for a
/// runner that's away. The refusal carries no detail.
pub(crate) const CHAT_NOT_READABLE: &str = "chat_not_readable";

/// A runner's refusal of a session's name that it finds under more than one
/// project, when the name alone (with its harness) can't say which chat is
/// meant. It comes on the route as it opens.
pub(crate) const SESSION_ADDRESS_AMBIGUOUS: &str = "session_address_ambiguous";

/// The app's code for a runner's refusal `code` of a read, when the refusal
/// keeps no code of its own ([`own_refusal`], [`held_elsewhere`]).
fn read_code(code: Option<&str>) -> &'static str {
    match code {
        Some("unknown_mid" | "unknown_ordinal" | "cursor_expired") => "cursor_expired",
        // A runner that finds the session's name under more than one project
        // can't tell which chat is meant; nothing the app retries changes it.
        // A session its chat left for another harness answers no read again;
        // the app finds the chat under its agent's current session.
        Some("session_unknown" | "unknown_session" | SESSION_LEFT | SESSION_ADDRESS_AMBIGUOUS) => {
            "session_unknown"
        }
        Some("scope_owner_mismatch") => CHAT_NOT_READABLE,
        Some(SESSION_NOT_BACKED_UP) => SESSION_NOT_BACKED_UP,
        _ => "provider_unavailable",
    }
}

/// A failed call to `runner`, as the app sees it; the message names the runner.
fn call_error(runner: &str, error: CallError) -> ReadError {
    let detail = match &error {
        CallError::Module(body) => body.detail.as_ref(),
        _ => None,
    };
    // A runner can refuse the route to a session as it binds, before any
    // request: its code is on the refusal, not the call.
    let code = error
        .code()
        .or_else(|| error.route_open_refusal().map(|body| body.code.as_str()));
    let refused = ReadError::new(read_code(code), format!("{runner}: {error}"));
    if error.route_open_refusal().is_some_and(is_away) {
        return away(runner, refused.message);
    }
    with_cause(refused, refusal_detail(code, detail))
}

/// A read refused because the runner itself isn't there: it is stopped, or it
/// starts at the moment. The runner's name stands beside the cause, so the app
/// can say which program is missing.
fn away(runner: &str, message: String) -> ReadError {
    ReadError::new("provider_unavailable", message)
        .with_detail(json!({ "cause": "runner_away", "runner": runner }))
}

/// Whether the daemon refused a route because the module isn't running, or
/// isn't ready yet. It uses `target_unavailable` for too many opens at once,
/// too, and then only the message says so.
fn is_away(refusal: &subc_protocol::ErrorBody) -> bool {
    let is_crowded = refusal.message.contains("in flight");
    match refusal.code.as_str() {
        "unknown_module" | "module_warming" | "module_reloading" => true,
        "target_unavailable" => !is_crowded,
        _ => false,
    }
}

/// The reason a runner gave for a refusal, its `detail.cause`, when it is a
/// short code (lowercase letters, digits and `_`): Broca's `key_unavailable`
/// while a started runner's storage key loads, the contract's
/// `credentials_unavailable` while the vault listing is down. Anything else
/// isn't a code an app can key on, so it is left out.
pub(super) fn refusal_cause(detail: Option<&Value>) -> Option<String> {
    let cause = detail?.get("cause")?.as_str()?;
    is_code(cause).then(|| cause.to_owned())
}

fn is_code(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 64
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The refusal of a chat whose data are missing on this computer and are brought
/// back from the backup, or wait for something first.
pub(super) const SESSION_RESTORING: &str = "session_restoring";

/// The refusal of a chat whose data are missing here and in the backup. Only the
/// person can change that, for example by putting back an older backup, so the
/// app stops asking until the chat is opened again.
pub(crate) const SESSION_NOT_BACKED_UP: &str = "session_not_backed_up";

/// What a chat waits for that is brought back from the backup: the runner's
/// reason (`restoring`, `needs_folder`, `still_used`, `failing`), and the folder
/// it had, which the person has to choose anew for `needs_folder`.
pub(super) fn restoring(detail: Option<&Value>) -> (Option<&str>, Option<&str>) {
    let folder = detail.and_then(|detail| detail["folder"].as_str());
    (refusal_reason(detail), folder)
}

/// A refusal's `detail.reason`, when it is a short code.
pub(super) fn refusal_reason(detail: Option<&Value>) -> Option<&str> {
    detail?["reason"].as_str().filter(|reason| is_code(reason))
}

/// Why the runner refused a read, as the app's `detail` says it: the runner's
/// own `detail.cause`, or for a chat that isn't back from the backup
/// [`SESSION_RESTORING`], with what it waits for as `reason` and its folder as
/// `path`.
fn refusal_detail(code: Option<&str>, detail: Option<&Value>) -> Option<Value> {
    if code != Some(SESSION_RESTORING) {
        return refusal_cause(detail).map(|cause| json!({ "cause": cause }));
    }
    let mut told = json!({ "cause": SESSION_RESTORING });
    let (reason, folder) = restoring(detail);
    for (name, value) in [("reason", reason), ("path", folder)] {
        if let Some(value) = value {
            told[name] = json!(value);
        }
    }
    Some(told)
}

/// A read the app retries because the runner is unavailable says the runner's
/// reason in its `detail`, so the app can say why it waits (chats unlocking
/// after a restart) rather than that the computer can't be reached. The app
/// keys on the codes it knows and treats any other as the runner being away.
/// Other refusals keep their own detail, or none.
fn with_cause(error: ReadError, detail: Option<Value>) -> ReadError {
    match detail {
        Some(detail) if error.code == "provider_unavailable" && error.detail.is_none() => {
            error.with_detail(detail)
        }
        _ => error,
    }
}

/// A read refused because a sealed part of the chat's history can't be read
/// (llm-runner §9.31.6), with the part's last message and the runner's reason.
/// The messages after that part can be read.
fn sealed_unreadable(code: &str, detail: Option<&Value>) -> Option<ReadError> {
    let detail = detail.filter(|_| code == SEALED_PART_UNREADABLE)?;
    let through = detail["through"]["ordinal"].as_u64()?;
    let reason = detail["reason"].as_str().unwrap_or("unknown");
    Some(
        ReadError::new(
            "provider_unavailable",
            format!("sealed history through message {through} can't be read: {reason}"),
        )
        .with_detail(json!({ "cause": reason, SEALED_THROUGH: through })),
    )
}

/// The runner refusals that reach the app under their own code, because each
/// is a definite answer the app must not ask again for. A media read's: a
/// digest the session's history doesn't reference (`unknown_media`), and an
/// offset or length out of range (`invalid_params`). A plan view's: the session
/// has no plan in force (`no_plan`), or the plan doesn't fit one reply
/// (`too_large`). Every other refusal of a read, and these on other reads,
/// reach it as [`read_code`] says ([`call_error`], [`result`]).
fn final_refusal(op: ReadOp, code: Option<&str>) -> Option<&'static str> {
    match (op, code?) {
        (ReadOp::MediaRead, "unknown_media") => Some("unknown_media"),
        (ReadOp::MediaRead, "invalid_params") => Some("invalid_params"),
        (ReadOp::PlanView, "no_plan") => Some("no_plan"),
        (ReadOp::PlanView, "too_large") => Some("too_large"),
        _ => None,
    }
}

/// A plan view the runner can't serve yet for this session, and will from the
/// session's next applied plan: runner contract §4.9's `transient` with
/// `detail.cause: "awaiting_plan_applied"`. The app gets `context_not_ready`, so it
/// says the view isn't available for this agent yet rather than that the runner
/// is away, and reads again the next time the person opens the app's view of
/// the session's model context, never on a timer. Every
/// other `transient` still reaches it as the runner being unavailable.
fn not_ready(op: ReadOp, code: Option<&str>, detail: Option<&Value>) -> Option<&'static str> {
    let awaiting =
        detail.and_then(|detail| detail["cause"].as_str()) == Some("awaiting_plan_applied");
    (matches!(op, ReadOp::PlanView) && code == Some("transient") && awaiting)
        .then_some("context_not_ready")
}

/// A `too_large` plan-view refusal does not say which tools the plan contains.
const NO_MESSAGE_TOOL: [&str; 1] = ["unsupported"];

/// The app code a runner's refusal of `op` keeps, if any: [`final_refusal`], or
/// [`not_ready`].
fn own_refusal(op: ReadOp, code: Option<&str>, detail: Option<&Value>) -> Option<&'static str> {
    final_refusal(op, code).or_else(|| not_ready(op, code, detail))
}

/// A failed call of `op` to `runner`, as the app sees it: under its own code
/// when [`own_refusal`] keeps one, or as a chat that moved away
/// ([`held_elsewhere`]), else as [`call_error`] says.
fn read_call_error(op: ReadOp, runner: &str, error: CallError) -> ReadError {
    let detail = match &error {
        CallError::Module(body) => body.detail.as_ref(),
        _ => None,
    };
    if let Some(moved) = held_elsewhere(error.code(), detail) {
        return moved;
    }
    match own_refusal(op, error.code(), detail) {
        Some(code) => ReadError::new(code, format!("{runner}: {error}")),
        None => call_error(runner, error),
    }
}

/// A read of a session whose agent moved to another computer, or was
/// archived, where the runner here no longer serves it. It's final on this
/// computer, so the app gets the same `session_held_elsewhere` a send to it
/// gets, naming the new computer or the archive when the runner does, instead
/// of retrying as it would for a runner that's away.
fn held_elsewhere(code: Option<&str>, detail: Option<&Value>) -> Option<ReadError> {
    if code != Some(crate::moves::SESSION_HELD_ELSEWHERE) {
        return None;
    }
    let held = crate::moves::runner_held(detail);
    let refused = ReadError::new(crate::moves::SESSION_HELD_ELSEWHERE, held.message());
    Some(match held.detail() {
        Some(detail) => refused.with_detail(detail),
        None => refused,
    })
}

/// A runner's reply: its result, or its refusal as the app sees it.
fn result(value: Value) -> Result<Value, ReadError> {
    if let Some(code) = value.get("code").and_then(Value::as_str) {
        if let Some(moved) = held_elsewhere(Some(code), value.get("detail")) {
            return Err(moved);
        }
        if let Some(unreadable) = sealed_unreadable(code, value.get("detail")) {
            return Err(unreadable);
        }
        return Err(with_cause(
            ReadError::new(
                read_code(Some(code)),
                format!("{code}: {}", value["message"]),
            ),
            refusal_detail(Some(code), value.get("detail")),
        ));
    }
    Ok(value.get("result").cloned().unwrap_or(value))
}

/// How long the first read of a chat waits for a runner that isn't there. A
/// restart takes a few seconds; after that the app is told that the runner is
/// off, and the chat's reader tries again by itself.
const HEAD_OPEN: std::time::Duration = std::time::Duration::from_secs(8);

#[async_trait]
impl BrocaRoute for DaemonRoute {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let bytes = self
            .calls
            .call(
                target(&self.resolved),
                self.resolved.identity(),
                body(op, params),
                CallOptions {
                    role_versions: versions(),
                    route_retry_deadline: match op {
                        ReadOp::Head => HEAD_OPEN,
                        _ => CallOptions::default().route_retry_deadline,
                    },
                    ..Default::default()
                },
            )
            .await
            .map_err(|error| {
                if matches!(op, ReadOp::History) {
                    tracing::debug!(code = error.code().unwrap_or("provider_unavailable"), %error,
                        "Broca display history call failed");
                }
                read_call_error(op, &self.resolved.reference.runner, error)
            })?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
        if matches!(op, ReadOp::History) {
            if let Some(code) = value.get("code").and_then(Value::as_str) {
                tracing::debug!(code, "Broca display history refused");
            }
        }
        if let Some(code) = own_refusal(
            op,
            value.get("code").and_then(Value::as_str),
            value.get("detail"),
        ) {
            let mut error = ReadError::new(
                code,
                format!(
                    "{} {code}: {}",
                    self.resolved.reference.runner, value["message"]
                ),
            );
            if let Some(detail) = value.get("detail").filter(|detail| !detail.is_null()) {
                error = error.with_detail(detail.clone());
            }
            return Err(error);
        }
        result(value).map_err(|mut error| {
            error.message = format!("{} {}", self.resolved.reference.runner, error.message);
            error
        })
    }

    async fn runner_build(&self) -> Option<String> {
        self.builds
            .of(&self.calls, &self.resolved.reference.runner)
            .await
    }

    async fn voice_fronts(&self) -> HashSet<String> {
        self.builds.voice_fronts(&self.calls).await
    }

    async fn artifact_stat(&self, artifact: &str) -> Result<Value, ReadError> {
        let bytes = self
            .artifact_call("artifact.stat", json!({"artifactId": artifact}))
            .await?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
        result(value)
    }

    async fn artifact_range(
        &self,
        artifact: &str,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, ReadError> {
        self.artifact_call(
            "artifact.read_range",
            json!({"artifactId": artifact, "offset": offset, "length": length}),
        )
        .await
    }

    async fn subscribe(&self, opt_ins: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        let subscription = self
            .streams
            .subscribe(
                target(&self.resolved),
                self.resolved.identity(),
                json!({"method":"session.subscribe", "params":subscribe_params(opt_ins)})
                    .to_string()
                    .into_bytes(),
                SubscribeOptions {
                    role_versions: versions(),
                    ..Default::default()
                },
            )
            .await
            .map_err(|error| call_error(&self.resolved.reference.runner, error))?;
        Ok(Box::new(DaemonEvents(
            subscription,
            self.resolved.reference.runner.clone(),
        )))
    }
}

/// What a subscription asks of its runner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveOptIns {
    /// A message its host names only when storing it streams under a
    /// `live_id` until then, rather than being held (`live_ids`).
    pub live_ids: bool,
    /// Each block of an ordered message is announced before it streams, and
    /// its content carries its order (`block_order`, runner contract 0.10.24),
    /// for the apps' ordered feed.
    pub block_order: bool,
}

/// `session.subscribe`'s params: from the live edge, and each opt-in only when asked.
fn subscribe_params(opt_ins: LiveOptIns) -> Value {
    let mut params = json!({"from": "live"});
    if opt_ins.live_ids {
        params["live_ids"] = json!(true);
    }
    if opt_ins.block_order {
        params["block_order"] = json!(true);
    }
    params
}

/// A runner's live event stream, and the runner's module id for its errors.
struct DaemonEvents(Subscription, String);

/// The code of a live feed's end that asks to be subscribed again, which
/// never leaves this module: the runner ended the subscription while the
/// chat goes on, with a transient error or a clean end. A Claude Code host
/// rewriting its newest message mid-turn ends one so ("subscription source
/// changed; reattach").
pub(super) const REATTACH: &str = "live_feed_reattach";

#[async_trait]
impl EventStream for DaemonEvents {
    async fn next(&mut self) -> Result<Option<Value>, ReadError> {
        match self.0.events().recv().await {
            Some(bytes) => decode_subscription_frame(&bytes).map(Some),
            None => {
                let end = self.0.ended().await;
                let code = match &end {
                    SubscriptionEnd::StreamEnd => REATTACH,
                    SubscriptionEnd::Error(body) if body.code == "transient" => REATTACH,
                    _ => "provider_unavailable",
                };
                Err(ReadError::new(
                    code,
                    format!("{} subscription ended: {end:?}", self.1),
                ))
            }
        }
    }
}

fn decode_subscription_frame(bytes: &[u8]) -> Result<Value, ReadError> {
    serde_json::from_slice(bytes).map_err(|error| invalid(error.to_string()))
}

/// The serving layer keeps this registry for its lifetime. Repeated resolutions
/// share a source (and hence a feed) only while the bind identity is unchanged.
pub struct BrocaSources {
    resolver: Arc<Resolver>,
    routes: Arc<dyn BrocaRoutes>,
    sources: tokio::sync::Mutex<HashMap<Address, SourceSlot>>,
    metadata: Arc<Mutex<metadata::Metadata>>,
    call_pins: CallPinSlot,
    notices: NoticeSlot,
    /// The image sizes every session's pages share.
    sizes: Arc<crate::media::Sizes>,
}

/// A session as an app names it. One runner hosts several harnesses, and only
/// Entorhinal says that a session's name stands for one chat among them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    pub reference: SessionRef,
    pub harness: String,
}

type SourceSlot = Arc<tokio::sync::Mutex<Weak<BrocaSource>>>;

/// A session's successfully checked `role.describe` answer, cached and shared by
/// every source built for the session until its route is lost or rebound, or
/// the runner's build changes. Two reads that miss the cache at once may each
/// ask; either answer is kept. A plain read builds a fresh source each time, so
/// the cache lives here rather than in the source.
type DescribeSlot = Arc<Mutex<Option<KeptDescribe>>>;

/// A cached `role.describe` answer and the runner build it came from
/// ([`BrocaRoute::runner_build`]).
#[derive(Clone)]
struct KeptDescribe {
    describe: Arc<RoleDescribe>,
    build: Option<String>,
}

impl BrocaSources {
    pub fn new(resolver: Arc<Resolver>, routes: Arc<dyn BrocaRoutes>) -> Self {
        Self {
            resolver,
            routes,
            sources: tokio::sync::Mutex::new(HashMap::new()),
            metadata: Arc::default(),
            call_pins: CallPinSlot::default(),
            notices: NoticeSlot::default(),
            sizes: Arc::default(),
        }
    }

    /// Report each built page's call pins to `call_pins` once it is set.
    pub fn with_call_pins(mut self, call_pins: CallPinSlot) -> Self {
        self.call_pins = call_pins;
        self
    }

    /// Report the notices that rode each page's calls, and those the live
    /// stream delivers, to `notices` once it is set.
    pub fn with_notices(mut self, notices: NoticeSlot) -> Self {
        self.notices = notices;
        self
    }

    pub async fn live(
        connection: &Path,
        lookup_identity: subc_protocol::BindIdentity,
    ) -> Result<Self, ReadError> {
        let consumer = Arc::new(
            SubcConsumer::connect(connection, ConsumerOptions::default())
                .await
                .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?,
        );
        let resolver = Arc::new(Resolver::new(Arc::new(DaemonEntorhinal {
            consumer,
            identity: lookup_identity,
        })));
        Self::connect(connection, resolver).await
    }
    pub async fn connect(connection: &Path, resolver: Arc<Resolver>) -> Result<Self, ReadError> {
        let connect = || SubcConsumer::connect(connection, ConsumerOptions::default());
        let calls = Arc::new(
            connect()
                .await
                .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?,
        );
        // A held request consumes a flow-control permit; keep ordinary reads on a separate connection.
        let streams = Arc::new(
            connect()
                .await
                .map_err(|error| ReadError::new("provider_unavailable", error.to_string()))?,
        );
        Ok(Self::new(
            resolver,
            Arc::new(DaemonRoutes {
                builds: Arc::new(RunnerBuilds::following(calls.clone())),
                calls,
                streams,
            }),
        ))
    }

    /// Resolve the app's session the way a read does, then open its send path.
    /// The send path into the session the app named, routed as reads are: to the
    /// runner that hosts it, and any other runner's session refused `session_unknown`
    /// naming that runner.
    pub async fn send_target(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<dyn SendTarget>, ReadError> {
        let address = self.address(session, harness).await?;
        let resolved = self.resolve_or_unrecorded(&address).await?;
        self.routes
            .sender(&resolved)
            .ok_or_else(|| ReadError::new("provider_unavailable", "no send path is connected"))
    }

    /// Admit the chat without serving it: a session Entorhinal records, or
    /// one it has no record of that its runner then answers a head read for,
    /// since only the runner decides whether such a session exists and this
    /// module may read it.
    async fn admit(&self, address: &Address) -> Result<(), ReadError> {
        if self.resolve_or_unrecorded(address).await?.is_unrecorded() {
            self.source_at(address).await?.head().await?;
        }
        Ok(())
    }

    /// The session at `address`, through Entorhinal, or, when Entorhinal
    /// answers that it has no record of it, as an unrecorded session
    /// ([`Resolved::unrecorded`]). A failed lookup is an error, never an
    /// unrecorded session, and a record of another harness is another chat.
    async fn resolve_or_unrecorded(&self, address: &Address) -> Result<Resolved, ReadError> {
        let Address { reference, harness } = address;
        match self.resolver.resolve(reference).await {
            Ok(resolved) if resolved.harness == *harness => Ok(resolved),
            Ok(_) => Err(super::resolve::unknown_by_harness(
                harness,
                &reference.session,
            )),
            Err(error) if super::resolve::unrecorded(reference, &error) => {
                Ok(Resolved::unrecorded(reference.clone(), harness))
            }
            Err(error) => Err(error),
        }
    }

    /// The session's source, whatever harness it is of. Only for a session that
    /// Entorhinal records, or one of Broca's.
    #[cfg(test)]
    pub async fn source(&self, reference: &SessionRef) -> Result<Arc<BrocaSource>, ReadError> {
        let harness = match reference.runner == BROCA_RUNNER_MODULE_ID {
            true => "broca".into(),
            false => self.resolver.resolve(reference).await?.harness,
        };
        let reference = reference.clone();
        self.source_at(&Address { reference, harness }).await
    }

    async fn source_at(&self, address: &Address) -> Result<Arc<BrocaSource>, ReadError> {
        let slot = {
            let mut sources = self.sources.lock().await;
            sources.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot
                        .try_lock()
                        .map_or(true, |source| source.strong_count() != 0)
            });
            sources
                .entry(address.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(Weak::new())))
                .clone()
        };
        // Only resolutions for this session wait for its network round trip.
        let mut slot = super::observe::step("source_slot", slot.lock()).await;
        if let Some(source) = slot.upgrade() {
            match source.refresh_binding().await {
                Ok(()) => {
                    self.metadata.guard().touch(address);
                    return Ok(source);
                }
                Err(error) if error.code == "session_binding_changed" => source.retire().await,
                Err(error) => return Err(error),
            }
        }
        // A session Entorhinal has no record of is opened straight on its
        // runner, which decides from the session's plan whether it exists and
        // what this module may do there.
        let resolved = self.resolve_or_unrecorded(address).await?;
        let recorded = !resolved.is_unrecorded();
        let route = self.routes.open(&resolved).await?;
        let sendable = self.routes.sender(&resolved).is_some();
        let (lease, kept) = metadata::Metadata::acquire(&self.metadata, address);
        let source = BrocaSource::with_send_path(resolved, route, sendable, kept);
        let _ = source.metadata.set(lease);
        source.recorded.store(recorded, Ordering::Release);
        *source.resolver.guard() = Some(self.resolver.clone());
        *source.call_pins.guard() = self.call_pins.clone();
        source.earlier.ask(self.routes.clone());
        *source.notices.guard() = self.notices.clone();
        *source.sizes.guard() = self.sizes.clone();
        *slot = Arc::downgrade(&source);
        Ok(source)
    }
}

impl BrocaSources {
    /// The session the phone named, under the runner that serves it. A session named
    /// without a harness, or as Broca's, is a Broca session. Any other harness is routed
    /// by the runner Entorhinal records for the session: Thalamus's two runners (one for
    /// OpenCode 2 and Claude Code, one for Pi) are read like Broca, and any other runner,
    /// or none, is refused
    /// `session_unknown` naming it (null for none), so the phone reads the runner again.
    /// A session Entorhinal has no record of at all, such as a quick session, is
    /// one Thalamus's main runner hosts: its runner is never taken from the app.
    async fn address(&self, session: &str, harness: Option<&str>) -> Result<Address, ReadError> {
        let at = |runner: &str, harness: &str| Address {
            reference: SessionRef {
                runner: runner.into(),
                session: session.into(),
            },
            harness: harness.into(),
        };
        let Some(harness) = harness.filter(|harness| *harness != "broca") else {
            return Ok(at(BROCA_RUNNER_MODULE_ID, "broca"));
        };
        let runner = match self.resolver.runner_by_harness(harness, session).await {
            Ok(runner) => runner,
            Err(error)
                if super::resolve::no_record(&error)
                    && served_harnesses(THALAMUS_RUNNER_MODULE_ID).contains(&harness) =>
            {
                return Ok(at(THALAMUS_RUNNER_MODULE_ID, harness));
            }
            Err(error) => return Err(error),
        };
        match runner {
            Some(runner)
                if runner != BROCA_RUNNER_MODULE_ID && !served_harnesses(&runner).is_empty() =>
            {
                Ok(at(&runner, harness))
            }
            runner => Err(ReadError::new(
                "session_unknown",
                format!(
                    "session {session} ({harness}) is not hosted by a runner this reader serves"
                ),
            )
            .with_detail(json!({"runner": runner}))),
        }
    }
}

#[async_trait]
impl SourceResolver for BrocaSources {
    async fn display_runner(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<String, ReadError> {
        let address = self.address(session, harness).await?;
        self.admit(&address).await?;
        Ok(address.reference.runner)
    }

    async fn validate_session(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<(), ReadError> {
        let address = self.address(session, harness).await?;
        self.admit(&address).await
    }

    async fn project_root(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Option<std::path::PathBuf>, ReadError> {
        let found = match harness.filter(|harness| *harness != "broca") {
            Some(harness) => {
                self.resolver
                    .project_root_by_harness(harness, session)
                    .await
            }
            None => self
                .resolver
                .resolve(&SessionRef {
                    runner: BROCA_RUNNER_MODULE_ID.into(),
                    session: session.into(),
                })
                .await
                .map(|resolved| resolved.project_root),
        };
        match found {
            Ok(root) => Ok(Some(root)),
            // No agent owns the chat. A quick session has a folder of its own;
            // anything else has none.
            Err(error) if super::resolve::no_record(&error) => {
                let address = self.address(session, harness).await?;
                self.routes
                    .quick_folder(&address.reference, &address.harness)
                    .await
            }
            Err(error) => Err(error),
        }
    }

    async fn resolve(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        let address = self.address(session, harness).await?;
        Ok(Some(self.source_at(&address).await?))
    }

    async fn chats_before(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Vec<String>, ReadError> {
        let harness = harness.unwrap_or("broca");
        old_calls::chats_before(&self.resolver, self.routes.as_ref(), harness, session).await
    }

    async fn prompt_answer(
        &self,
        session: &str,
        harness: Option<&str>,
        mime: &str,
    ) -> Result<super::PromptAnswer, ReadError> {
        let address = self.address(session, harness).await?;
        Ok(self.source_at(&address).await?.held_prompt_answer(mime))
    }

    async fn media_read(
        &self,
        session: &str,
        harness: Option<&str>,
        sha256: &str,
        offset: u64,
        length: u64,
    ) -> Result<Value, ReadError> {
        let address = self.address(session, harness).await?;
        self.source_at(&address)
            .await?
            .media_read(sha256, offset, length)
            .await
    }

    async fn artifact_thumb(
        &self,
        session: &str,
        harness: Option<&str>,
        message_id: &str,
        artifact: &str,
        thumbs: &crate::media::Thumbs,
    ) -> Result<Value, ReadError> {
        let address = self.address(session, harness).await?;
        self.source_at(&address)
            .await?
            .artifact_thumb(message_id, artifact, thumbs)
            .await
    }

    async fn call_part(
        &self,
        session: &str,
        harness: Option<&str>,
        message_id: &str,
        call_key: &str,
    ) -> Result<Value, ReadError> {
        let address = self.address(session, harness).await?;
        self.source_at(&address)
            .await?
            .call_part(message_id, call_key)
            .await
    }

    async fn plan_view(&self, session: &str, harness: Option<&str>) -> Result<PlanView, ReadError> {
        let address = self.address(session, harness).await?;
        self.source_at(&address).await?.plan_view().await
    }

    async fn message_tool(&self, session: &str, harness: Option<&str>) -> Option<&'static str> {
        let address = self.address(session, harness).await.ok()?;
        self.source_at(&address).await.ok()?.message_tool().await
    }

    async fn watch(
        &self,
        session: &str,
        harness: Option<&str>,
        hub: Arc<DisplayHub>,
    ) -> Result<SourceWatch, ReadError> {
        let address = self.address(session, harness).await?;
        let source = self.source_at(&address).await?;
        let lease = source.acquire_inner(Some((session, &hub))).await?;
        let live = Some(source.feed_state());
        Ok(SourceWatch {
            source: Some(source),
            display: Some(hub.runner(&address.reference.runner)),
            lease: Some(Box::new(lease)),
            live,
        })
    }

    async fn name_calls(
        &self,
        chat: &Address,
        oldest: i64,
        named: &mut NamedCalls,
        store: &Arc<crate::display::store::DisplayStore>,
    ) -> Result<(), ReadError> {
        // A quick session has no record in Entorhinal, so its harness can't be
        // looked up there.
        let source = self.source_at(chat).await?;
        source.name_calls(oldest, named, store).await
    }

    async fn list_source(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Arc<BrocaSource>, ReadError> {
        let address = self.address(session, harness).await?;
        self.source_at(&address).await
    }

    async fn reference(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<SessionRef, ReadError> {
        Ok(self.address(session, harness).await?.reference)
    }
}

struct Feed {
    users: watch::Sender<usize>,
    task: tokio::task::JoinHandle<()>,
}

pub struct BrocaSource {
    resolved: Mutex<Resolved>,
    resolver: Mutex<Option<Arc<Resolver>>>,
    binding_refresh: tokio::sync::Mutex<()>,
    retired: AtomicBool,
    route: Arc<dyn BrocaRoute>,
    changes: watch::Sender<u64>,
    display: broadcast::Sender<DisplayInput>,
    display_targets: Mutex<Vec<(String, Weak<super::display_hub::RunnerDisplay>)>>,
    live: watch::Sender<bool>,
    activity: Mutex<Option<(&'static str, i64)>>,
    /// The stamps of the run the last head read found still running: its rich
    /// UI stamp as the apps read it (`{dialect, catalogDigest}`, from
    /// `broca_entries::rich_ui`) and its reply method, with that run's id. The
    /// feed subscribes from the live tail, so a run already going when it
    /// attaches never replays its `run_started`; this seeds its stamps, and its
    /// id lets a late end of an earlier run pass it by.
    running_stamps: Mutex<Option<(occipital_app_reader::display::RunStamps, Option<String>)>>,
    /// The reply method of the run that goes on, from the last head or the
    /// live event after it.
    live_method: Mutex<Option<&'static str>>,
    mids: Mutex<HashSet<String>>,
    feed: tokio::sync::Mutex<Option<Feed>>,
    feed_live: AtomicBool,
    /// Whether the feed's subscription asked the runner to order its messages'
    /// blocks (`block_order`), which each chat view it feeds is told
    /// ([`DisplayHub`]'s `set_ordered`).
    feed_ordered: AtomicBool,
    /// Whether this module has a send path to this session. Without one, the apps'
    /// send refuses it, so replies say the app may not send whatever the runner grants.
    sendable: bool,
    /// Whether Entorhinal records this session. One it doesn't is read only
    /// (see [`Resolved::unrecorded`]), and is read again through
    /// Entorhinal once it is recorded.
    recorded: AtomicBool,
    describe: DescribeSlot,
    metadata: std::sync::OnceLock<metadata::Lease>,
    /// Where the pins of the calls this source's pages carry are kept.
    call_pins: Mutex<CallPinSlot>,
    earlier: old_calls::Earlier,
    /// Where the notices that rode this session's calls are reported.
    notices: Mutex<NoticeSlot>,
    /// The sizes of images this source's pages show.
    sizes: Mutex<Arc<crate::media::Sizes>>,
    /// Whether the plan gives the agent prefrontal's `say`, kept for the
    /// session: rows draw its calls as messages only then.
    message_tool: Mutex<super::message_tool::MessageToolSlot>,
    /// When the plan last didn't answer in time, and what was said of it.
    plan_missed: Mutex<Option<(tokio::time::Instant, String)>>,
    /// What the model takes, from the last head read, so an upload can choose
    /// its destination without asking the runner (see
    /// [`BrocaSource::held_prompt_answer`]).
    held_input: Mutex<Option<InputCapability>>,
    /// Which messages this source has read ended their run, for `turnEnds`.
    turn_ends: Mutex<turn_ends::TurnEnds>,
    /// Whether each turn read whole sent a `say` message (`turns`), kept for
    /// the chat.
    turns_said: Arc<Mutex<turns::TurnsSaid>>,
}

mod calls;
pub(crate) mod list;
mod old_calls;
pub use calls::NamedCalls;
mod turn_ends;
mod turns;
mod windows;

use windows::Start;

impl BrocaSource {
    /// The phone's rows for stored entries, by the session's message shape.
    fn rows(
        &self,
        entries: &[Value],
        full: bool,
        pruned_reasoning: &[PrunedReasoning],
    ) -> Result<Vec<Row>, ReadError> {
        self.rows_in_window(entries, entries.len(), full, pruned_reasoning)
            .map(|(rows, _)| rows)
    }

    fn rows_in_window(
        &self,
        entries: &[Value],
        served: usize,
        full: bool,
        pruned_reasoning: &[PrunedReasoning],
    ) -> Result<(Vec<Row>, Vec<occipital_app_reader::turns::Message>), ReadError> {
        let profile = match self.harness() {
            "opencode2" => Some(broca_entries::DisplayProfile::OpenCode2),
            "claude-code" => Some(broca_entries::DisplayProfile::ClaudeCode),
            "pi" => Some(broca_entries::DisplayProfile::Pi),
            "antigravity" => Some(broca_entries::DisplayProfile::Antigravity),
            _ => None,
        };
        // A window can join pages of closed rows and of the runner's own. A
        // call and its results are never on two sides of such a border, so
        // each stretch pairs its own.
        let mut rows = Vec::with_capacity(entries.len());
        for stretch in entries.chunk_by(|a, b| is_closed(a) == is_closed(b)) {
            rows.extend(match profile {
                _ if is_closed(&stretch[0]) => {
                    broca_entries::closed_rows(stretch, full, pruned_reasoning)
                }
                Some(profile) => {
                    broca_entries::display_rows(stretch, full, profile, pruned_reasoning)
                }
                None => broca_entries::rows_with_pruned_reasoning(stretch, full, pruned_reasoning),
            }?);
        }
        // Look-ahead supplies outcomes, and says whether a turn goes on after the
        // window. Its rows must not be decorated, recorded as seen, or included
        // in the reply or its cursors.
        let ahead = turns::messages(&entries[served..], &rows[served.min(rows.len())..]);
        rows.truncate(served);
        let entries = &entries[..served];
        self.turn_ends.guard().note(entries);
        let call_pins = self.call_pins.guard().clone();
        if let Some(call_pins) = call_pins.get() {
            let calls: Vec<_> = rows
                .iter()
                .flat_map(|row| occipital_app_reader::tool_times::call_identities(&row.display))
                .collect();
            if !calls.is_empty() {
                let reference = self.resolved.guard().reference.clone();
                call_pins.seen(&reference.runner, &reference.session, calls);
            }
        }
        // Each `say` call's message record, filed under the runner that minted
        // the call's key, so read while its carrier is still on the part.
        if let Some(call_pins) = call_pins.get() {
            let runner = self.resolved.guard().reference.runner.clone();
            for row in &mut rows {
                for (call_key, carrier) in occipital_app_reader::say::marked_calls(&row.display) {
                    let minted_by = carrier.as_deref().unwrap_or(&runner);
                    if let Some(record) = call_pins.message_record(minted_by, &call_key) {
                        occipital_app_reader::say::attach_record(
                            &mut row.display,
                            &call_key,
                            record,
                        );
                    }
                }
            }
        }
        // A moved call's minting runner is this module's to know, not the app's.
        for row in &mut rows {
            occipital_app_reader::tool_times::take_carriers(&mut row.display);
        }
        let notices = self.notices.guard().clone();
        if let Some(notices) = notices.get() {
            let reference = self.resolved.guard().reference.clone();
            notices.seen(crate::notices::from_entries(
                entries,
                &reference.runner,
                &reference.session,
            ));
            notices.sent(crate::notices::wakes::sends_of(
                entries,
                &reference.runner,
                &reference.session,
            ));
        }
        mark_module_messages(&mut rows, entries);
        Ok((rows, ahead))
    }

    /// Bytes of an image or file this session's history references, from its
    /// runner's `session.media_read`: `{data?, size, mime}`. A runner without the
    /// contract's `attachments` group serves no media, and the read is refused
    /// `unsupported` without asking it.
    pub async fn media_read(
        &self,
        sha256: &str,
        offset: u64,
        length: u64,
    ) -> Result<Value, ReadError> {
        let describe = self.describe().await.ok_or_else(|| {
            ReadError::new(
                "provider_unavailable",
                "this session's runner can't describe itself now",
            )
        })?;
        if !describe.declares("attachments") {
            return Err(ReadError::new(
                "unsupported",
                "this session's runner serves no media",
            ));
        }
        let request =
            cortexkit_role_llm_runner::attachments::MediaReadRequest::new(sha256, offset, length);
        self.remote_read(ReadOp::MediaRead, json_of(&request)?)
            .await
    }

    /// Draw the rows' `say` calls as the agent's messages where the plan gives
    /// the agent prefrontal's `say`, and as tool calls elsewhere
    /// (`occipital_app_reader::say`). The plan is read only for rows that have
    /// a `say` call, and its answer is kept for a minute.
    ///
    /// Rows whose `say` calls can't be settled yet are refused, retryably,
    /// rather than served either way: an app keeps a page until its version
    /// moves, and settling the calls doesn't move it, so a guess would stay on
    /// the app's screen after the plan can be read again.
    /// Mark `handOff: true` on each row a voice front sent (`sentBy` naming a
    /// module the daemon's catalog lists as providing [`VOICE_FRONT`]): what a
    /// voice call hands the agent. The apps draw such a row as a line from the
    /// call in either view, never as the person's words or as an ordinary
    /// module message, and the Simple view shows it
    /// (`occipital_app_reader::simple::admit`). The catalog is read only for
    /// rows some module sent. A module it listed so before counts for good, since
    /// an old call stays a call when its module is switched off.
    async fn mark_hand_offs(&self, rows: &mut [Row]) {
        let sent_by = |own: &Value| own["sentBy"]["module"].as_str().map(str::to_owned);
        // Each message a host stored in the row has a sender of its own.
        let any = |row: &Row| {
            let joined = row.display[JOINED].as_array().into_iter().flatten();
            std::iter::once(&row.display)
                .chain(joined)
                .any(|own| sent_by(own).is_some())
        };
        if !rows.iter().any(any) {
            return;
        }
        let mut fronts = self.route.voice_fronts().await;
        let notices = self.notices.guard().clone();
        if let Some(notices) = notices.get() {
            notices.keep_records_of(&fronts);
            // One that is off, or that hasn't run since this module started.
            fronts.extend(notices.voice_modules());
        }
        let mark = |own: &mut Value| {
            if sent_by(own).is_some_and(|module| fronts.contains(&module)) {
                own["handOff"] = Value::Bool(true);
            }
        };
        for row in rows {
            mark(&mut row.display);
            let joined = row.display.get_mut(JOINED).and_then(Value::as_array_mut);
            joined.into_iter().flatten().for_each(mark);
        }
    }

    /// Settle each row's `say` calls by what the row itself recorded: its reply
    /// method, or prefrontal's message record for the call
    /// (`occipital_app_reader::say::resolve`). The plan is read only for a call
    /// that still runs and has neither, or that came from another harness: a
    /// runner that records the method serves such a reply without it, and its
    /// `entries` name no run. While the plan can't be read, with no answer
    /// kept, such a call is a message: hardly another tool has that name, and
    /// a message drawn as a tool card would change under the person's eyes.
    async fn settle_say(&self, rows: &mut [Row], entries: &[Value]) {
        use occipital_app_reader::say;
        let has_no_run = |entry: &&Value| !entry["run"]["run_id"].is_string();
        let old = entries.iter().filter(has_no_run);
        let old: HashSet<&str> = old.filter_map(|entry| entry["mid"].as_str()).collect();
        let records_methods = !old.is_empty()
            && self
                .describe()
                .await
                .is_some_and(|describe| describe.declares(capabilities::REPLY_METHOD));
        if records_methods {
            for row in rows.iter_mut().filter(|row| old.contains(row.mid.as_str())) {
                say::brought_over(&mut row.display);
            }
        }
        let planned = rows.iter().any(|row| say::needs_plan(&row.display))
            && match self.read_plan_facts(Some(PLAN_WAIT)).await {
                Ok(facts) => facts.tool.is_some(),
                Err(_) => true,
            };
        for row in rows {
            say::resolve(&mut row.display, planned);
        }
    }

    /// Leave out each reply's closing line for the word the session's plan
    /// names (`occipital_app_reader::turn_end`). The plan is read only when a
    /// row could have one. A plan that can't be read now, with no answer kept,
    /// leaves the rows as they are: a closing line only hides a word, so a
    /// page is never refused for it.
    async fn close_turns(&self, rows: &mut [Row]) {
        use occipital_app_reader::turn_end;
        if !rows.iter().any(|row| turn_end::could_close(&row.display)) {
            return;
        }
        let Ok(facts) = self.read_plan_facts(Some(PLAN_WAIT)).await else {
            return;
        };
        let Some(word) = facts.turn_end_word else {
            return;
        };
        for row in rows {
            turn_end::remove(&mut row.display, &word);
        }
    }

    /// The tool the agent talks to the person through, as `session.details`
    /// names it: none while the session's plan can't be read and no earlier
    /// answer is kept (see [`Self::read_plan_facts`]).
    pub async fn message_tool(&self) -> Option<&'static str> {
        self.read_plan_facts(Some(PLAN_WAIT))
            .await
            .ok()
            .and_then(|facts| facts.tool)
    }

    /// The tool the agent talks to the person through and the word the agent
    /// ends a turn with, from the session's kept answer or its plan
    /// (`super::message_tool`). A runner that serves no plan view answers
    /// neither. A plan read that fails for now, or finds no plan in force yet,
    /// gives the answer last kept, however old, and isn't kept, so the next
    /// read asks again; with none kept, it's `Err`. A plan that doesn't answer
    /// within `wait` counts as one that can't be read now.
    async fn read_plan_facts(
        &self,
        wait: Option<Duration>,
    ) -> Result<super::message_tool::PlanFacts, ReadError> {
        let slot = self.message_tool.guard().clone();
        let kept = slot.guard().clone();
        if let Some((at, facts)) = &kept {
            if at.elapsed() < super::message_tool::FRESH {
                return Ok(facts.clone());
            }
        }
        // Reading a chat once asks several times. A plan that didn't come in
        // time a moment ago isn't waited for again.
        let missed = self.plan_missed.guard().clone();
        let missed = missed.filter(|(at, _)| wait.is_some() && at.elapsed() < PLAN_WAIT);
        let read = match wait {
            _ if missed.is_some() => Err(ReadError::new(
                "provider_unavailable",
                missed.map(|(_, why)| why).unwrap_or_default(),
            )),
            Some(wait) => tokio::time::timeout(wait, self.plan_view())
                .await
                .unwrap_or_else(|_| {
                    let why = format!("the session's plan didn't answer within {wait:?}");
                    *self.plan_missed.guard() = Some((tokio::time::Instant::now(), why.clone()));
                    Err(ReadError::new("provider_unavailable", why))
                }),
            None => self.plan_view().await,
        };
        let facts = match read {
            Ok(view) => super::message_tool::from_plan(&view),
            Err(error) if NO_MESSAGE_TOOL.contains(&error.code) => Default::default(),
            Err(error) => {
                if let Some((_, facts)) = kept {
                    self.stale_plan_facts(&error);
                    return Ok(facts);
                }
                // A chat can stand for long without a plan in force.
                if error.code != "no_plan" {
                    tracing::warn!(code = error.code, message = %error.message,
                        "say calls and turn ends wait on the session's plan, which can't be read now");
                }
                return Err(error);
            }
        };
        *self.plan_missed.guard() = None;
        *slot.guard() = Some((std::time::Instant::now(), facts.clone()));
        Ok(facts)
    }

    /// Log that a plan read failed and the session's older answer stands in,
    /// at most once every ten minutes for each session and code. Pages then
    /// draw by a plan the runner may have replaced, for example keeping a
    /// closing line a newer plan would leave out, and nothing else says so.
    fn stale_plan_facts(&self, error: &ReadError) {
        type Seen = std::collections::HashMap<String, std::time::Instant>;
        static LAST: std::sync::OnceLock<std::sync::Mutex<Seen>> = std::sync::OnceLock::new();
        let session = self.resolved.guard().reference.session.clone();
        let key = format!("{session}|{}", error.code);
        let now = std::time::Instant::now();
        {
            let mut last = LAST.get_or_init(Default::default).guard();
            if last
                .get(&key)
                .is_some_and(|at| now.duration_since(*at) < STALE_PLAN_LOG)
            {
                return;
            }
            last.retain(|_, at| now.duration_since(*at) < STALE_PLAN_LOG);
            last.insert(key, now);
        }
        tracing::warn!(session = %session, code = error.code, message = %error.message,
            "the session's plan can't be read now; pages draw by the answer last read");
    }

    /// The system text and tools of the plan in force, from the runner's
    /// `session.plan_view`. The reply is checked against the contract's closed
    /// type, which refuses item ranges outside the text, so a reply that fails is
    /// never passed on. A runner without the contract's `plan_view` group isn't
    /// asked, and the read is refused `unsupported`.
    pub async fn plan_view(&self) -> Result<PlanView, ReadError> {
        // A description that can't be read now says nothing about the
        // runner, so it's refused for now, not as unsupported, which is final.
        let Some(describe) = self.describe().await else {
            return Err(ReadError::new(
                "provider_unavailable",
                "this session's runner can't describe itself now",
            ));
        };
        if !describe.declares(capabilities::PLAN_VIEW) {
            return Err(ReadError::new(
                "unsupported",
                "this session's runner doesn't serve its plan's system text and tools",
            ));
        }
        let value = self
            .remote_read(ReadOp::PlanView, json_of(&PlanViewRequest::new())?)
            .await?;
        serde_json::from_value(value).map_err(|error| {
            ReadError::new(
                "invalid_provider_reply",
                format!("session.plan_view: {error}"),
            )
        })
    }

    /// Give each image on `rows` its drawn size, and each video its facts: from
    /// what was already learned, and, for files not yet read, from their first
    /// bytes or the start of their movie header, read one after another until
    /// [`SIZE_WAIT`] runs out (once for the images, once for the videos). A
    /// read that fails leaves the file unknown, to be read again on a later
    /// page; bytes that hold no size or facts this module reads are remembered
    /// as such.
    async fn size_images(&self, rows: &mut [Row]) {
        let sizes = self.sizes.guard().clone();
        let unknown: Vec<String> = rows
            .iter()
            .flat_map(|row| sizes.unknown(&row.display))
            .collect();
        if !unknown.is_empty() {
            let deadline = tokio::time::Instant::now() + SIZE_WAIT;
            for sha256 in unknown {
                if sizes.get(&sha256).is_some() {
                    continue;
                }
                let read = self.media_read(&sha256, 0, crate::media::HEADER_BYTES);
                match tokio::time::timeout_at(deadline, read).await {
                    Err(_) => break,
                    Ok(Err(error)) if error.code == "unsupported" => break,
                    Ok(Err(_)) => {}
                    Ok(Ok(reply)) => {
                        if let Ok(piece) = crate::media::media_piece(reply) {
                            sizes.put(&sha256, crate::media::header_size(&piece.bytes));
                        }
                    }
                }
            }
        }
        let videos: Vec<String> = rows
            .iter()
            .flat_map(|row| sizes.unknown_videos(&row.display))
            .collect();
        if !videos.is_empty() {
            let deadline = tokio::time::Instant::now() + SIZE_WAIT;
            for sha256 in videos {
                if sizes.video(&sha256).is_some() {
                    continue;
                }
                let read = |offset, length| self.media_read(&sha256, offset, length);
                match tokio::time::timeout_at(deadline, crate::media::page_facts(&read)).await {
                    Err(_) => break,
                    Ok(Err(error)) if error.code == "unsupported" => break,
                    Ok(Err(_)) => {}
                    Ok(Ok(facts)) => sizes.put_video(&sha256, facts),
                }
            }
        }
        for row in rows {
            sizes.apply(&mut row.display);
        }
    }

    /// Give each video file the rows' `say` messages send its facts, as
    /// [`Self::size_images`] does for the person's files: from what was already
    /// learned, and, for files not yet read, from the start of their movie
    /// header, read from prefrontal until [`SIZE_WAIT`] runs out. Prefrontal's
    /// record names the file by artifact id, and the facts are kept by it,
    /// since a sealed artifact's bytes never change.
    pub(super) async fn size_say_videos(&self, rows: &mut [Row]) {
        let sizes = self.sizes.guard().clone();
        let unknown: Vec<String> = rows
            .iter()
            .flat_map(|row| sizes.unknown_say_videos(&row.display))
            .collect();
        if !unknown.is_empty() {
            let deadline = tokio::time::Instant::now() + SIZE_WAIT;
            for artifact in unknown {
                if sizes.video(&artifact).is_some() {
                    continue;
                }
                let facts = async {
                    let size = self.artifact_size(&artifact).await?.0;
                    let bytes = |offset, length| self.artifact_bytes(&artifact, offset, length);
                    crate::media::facts_of(size, &bytes).await
                };
                match tokio::time::timeout_at(deadline, facts).await {
                    Err(_) => break,
                    Ok(Err(error)) if error.code == "unsupported" => break,
                    Ok(Err(error)) if error.code == "unknown_media" => {
                        sizes.put_video(&artifact, None);
                    }
                    Ok(Err(_)) => {}
                    Ok(Ok(facts)) => sizes.put_video(&artifact, facts),
                }
            }
        }
        for row in rows {
            sizes.apply_say(&mut row.display);
        }
    }

    /// The size and type of `artifact`, a file a `say` message sends, from
    /// prefrontal's `artifact.stat`.
    async fn artifact_size(&self, artifact: &str) -> Result<(u64, String), ReadError> {
        artifact_size_of(&self.route.artifact_stat(artifact).await?)
    }

    /// Exactly `length` bytes from `offset` of `artifact`, read from prefrontal
    /// in ranges of at most [`ARTIFACT_RANGE_MAX`].
    async fn artifact_bytes(
        &self,
        artifact: &str,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, ReadError> {
        let mut bytes = Vec::with_capacity(length.min(crate::media::MAX_SOURCE_BYTES) as usize);
        while (bytes.len() as u64) < length {
            let done = bytes.len() as u64;
            let asked = (length - done).min(ARTIFACT_RANGE_MAX);
            let piece = self
                .route
                .artifact_range(artifact, offset + done, asked)
                .await?;
            if piece.len() as u64 != asked {
                return Err(invalid(format!(
                    "artifact.read_range sent {} bytes for {asked}",
                    piece.len()
                )));
            }
            bytes.extend_from_slice(&piece);
        }
        Ok(bytes)
    }

    /// The thumbnail read for `artifact`, a picture or video a `say` message
    /// sends, as `session.media` answers it for the person's own. Message
    /// `message_id` of this chat must send it: it is read as an exact read
    /// reads it, with prefrontal's record joined, so an app can ask only for a
    /// file a chat it may read names, as a runner serves only a digest the
    /// chat's history references.
    pub async fn artifact_thumb(
        &self,
        message_id: &str,
        artifact: &str,
        thumbs: &crate::media::Thumbs,
    ) -> Result<Value, ReadError> {
        let row = self.exact(&Anchor::Mid(message_id.into())).await?;
        let named = row.as_ref().is_some_and(|row| {
            crate::media::say_media(&row.display).any(|item| {
                matches!(item["kind"].as_str(), Some("file" | "image"))
                    && item["artifact"] == artifact
            })
        });
        if !named {
            return Err(ReadError::new(
                "unknown_media",
                "no say message here sends that file",
            ));
        }
        let (size, mime) = self.artifact_size(artifact).await?;
        let bytes = |offset, length| self.artifact_bytes(artifact, offset, length);
        crate::media::artifact_thumb(artifact, size, &mime, &bytes, thumbs).await
    }

    /// The tool part of call `call_key` in message `message_id`, from an exact
    /// read of that message: the call's input as the runner stored it, never
    /// as an app sent it, for a declared read that takes its ids from there.
    pub async fn call_part(&self, message_id: &str, call_key: &str) -> Result<Value, ReadError> {
        let row = self.exact(&Anchor::Mid(message_id.into())).await?;
        row.as_ref()
            .and_then(|row| row.display["parts"].as_array())
            .and_then(|parts| {
                parts
                    .iter()
                    .find(|part| part["type"] == "tool" && part["callKey"] == call_key)
            })
            .cloned()
            .ok_or_else(|| ReadError::new("not_found", "that message holds no such call"))
    }

    /// Construct a session-bound source; route implementations must use this resolved
    /// identity rather than accepting a second session in request bodies.
    pub fn new(resolved: Resolved, route: Arc<dyn BrocaRoute>) -> Arc<Self> {
        Self::with_send_path(resolved, route, true, metadata::Kept::default())
    }

    /// [`BrocaSource::new`], stating whether this module can send to the session, and
    /// where what outlives the source is kept.
    fn with_send_path(
        resolved: Resolved,
        route: Arc<dyn BrocaRoute>,
        sendable: bool,
        kept: metadata::Kept,
    ) -> Arc<Self> {
        Arc::new(Self {
            resolved: Mutex::new(resolved),
            resolver: Mutex::new(None),
            binding_refresh: tokio::sync::Mutex::new(()),
            retired: AtomicBool::new(false),
            route,
            changes: watch::channel(0).0,
            display: broadcast::channel(256).0,
            display_targets: Mutex::new(Vec::new()),
            live: watch::channel(false).0,
            activity: Mutex::new(None),
            running_stamps: Mutex::new(None),
            live_method: Mutex::new(None),
            mids: Mutex::new(HashSet::new()),
            feed: tokio::sync::Mutex::new(None),
            feed_live: AtomicBool::new(false),
            feed_ordered: AtomicBool::new(false),
            sendable,
            recorded: AtomicBool::new(true),
            describe: kept.describe,
            metadata: Default::default(),
            call_pins: Mutex::new(CallPinSlot::default()),
            earlier: Default::default(),
            notices: Mutex::new(NoticeSlot::default()),
            sizes: Mutex::default(),
            message_tool: Mutex::new(kept.tool),
            plan_missed: Mutex::default(),
            held_input: Mutex::default(),
            turn_ends: Mutex::default(),
            turns_said: kept.turns,
        })
    }

    pub fn feed_state(&self) -> watch::Receiver<bool> {
        self.live.subscribe()
    }

    pub fn network(&self) -> super::resolve::Network {
        self.resolved.guard().network
    }

    fn attach_display(&self, session: &str, hub: &Arc<DisplayHub>) {
        let mut targets = self.display_targets.guard();
        let hub = hub.runner(&self.runner());
        let weak = Arc::downgrade(&hub);
        if !targets
            .iter()
            .any(|(name, target)| name == session && target.ptr_eq(&weak))
        {
            targets.push((session.into(), weak));
            // Before the view is made, by this call or by the feed's first event.
            hub.set_ordered(session, self.feed_ordered.load(Ordering::Acquire));
            if self.activity_feed_live() {
                hub.attach(session);
            }
        }
    }

    /// The newest call still running in this session's live view, for the
    /// session's `running` fact. `None` while no app watches the chat.
    fn running_call(&self) -> Option<Value> {
        self.display_targets
            .guard()
            .iter()
            .filter_map(|(session, target)| target.upgrade()?.projection(session))
            .find_map(|projection| projection.newest_running())
    }

    fn display_input(&self, input: DisplayInput) {
        let _ = self.display.send(input.clone());
        let mut targets = self.display_targets.guard();
        targets.retain(|(session, target)| {
            if let Some(hub) = target.upgrade() {
                hub.ingest(session, input.clone());
                true
            } else {
                false
            }
        });
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<SubscriptionLease, ReadError> {
        self.acquire_inner(None).await
    }

    async fn acquire_inner(
        self: &Arc<Self>,
        display: Option<(&str, &Arc<DisplayHub>)>,
    ) -> Result<SubscriptionLease, ReadError> {
        let mut feed = super::observe::step("feed_slot", self.feed.lock()).await;
        if self.retired.load(Ordering::Acquire) {
            return Err(ReadError::new(
                "session_binding_changed",
                format!(
                    "Broca session {} has been retired",
                    self.resolved.guard().reference.session
                ),
            ));
        }
        let events = self.display.subscribe();
        if let Some(current) = feed
            .as_ref()
            .filter(|current| !current.task.is_finished() && self.feed_live.load(Ordering::Acquire))
        {
            if let Some((session, hub)) = display {
                self.attach_display(session, hub);
            }
            current.users.send_modify(|users| *users += 1);
            return Ok(SubscriptionLease {
                source: self.clone(),
                users: current.users.clone(),
                events,
            });
        }
        if let Some(old) = feed.take() {
            old.task.abort();
        }
        let stream = self.open_stream().await?;
        if let Some((session, hub)) = display {
            self.attach_display(session, hub);
        }
        let (users, receiver) = watch::channel(1);
        self.feed_live.store(true, Ordering::Release);
        self.live.send_replace(true);
        self.bump();
        self.display_input(DisplayInput::Restart);
        // Live reply words are held back by the word the plan ends a turn
        // with, and can't wait for a plan read, so it's read now when no page
        // read has yet, such as on a chat with no replies.
        let kept = self.message_tool.guard().clone();
        if kept.guard().is_none() {
            let source = self.clone();
            tokio::spawn(async move {
                // Nothing waits on this read, so it may take as long as the
                // runner does.
                let _ = source.read_plan_facts(None).await;
            });
        }
        // Events queued since the subscribe come after this, so a run that started or
        // ended after the cold read still sets or clears the stamps in order.
        let running = self.running_stamps.guard().clone();
        if let Some((stamps, run_id)) = running {
            self.display_input(DisplayInput::RunStart { stamps, run_id });
        }
        let task = tokio::spawn(pump(self.clone(), stream, receiver));
        *feed = Some(Feed {
            users: users.clone(),
            task,
        });
        Ok(SubscriptionLease {
            source: self.clone(),
            users,
            events,
        })
    }

    /// Subscribe to the session's live events, then read its newest page.
    async fn open_stream(&self) -> Result<Box<dyn EventStream>, ReadError> {
        // A runner that names some messages only when storing them streams them
        // under a `live_id` to a subscriber that asks; one that isn't asked holds
        // their words until then. One declaring `block_order` announces each
        // block of an ordered message, which only the apps' ordered feed uses;
        // every other reader's frames stay as they were.
        let describe = self.describe().await;
        let declares = |group: &str| describe.as_ref().is_some_and(|d| d.declares(group));
        let opt_ins = LiveOptIns {
            live_ids: declares(cortexkit_role_llm_runner::capabilities::LIVE_IDS),
            block_order: declares(cortexkit_role_llm_runner::capabilities::BLOCK_ORDER),
        };
        // A runner declares ordering per harness (a host that can't order, such
        // as Antigravity, doesn't), and can change it only across its own
        // restart, which ends this subscription. The chat views this feed
        // serves take the new subscription's mode before any of its events, so
        // an ordered reader gets plain frames from one that doesn't order.
        self.feed_ordered
            .store(opt_ins.block_order, Ordering::Release);
        for (session, target) in self.display_targets.guard().iter() {
            if let Some(hub) = target.upgrade() {
                hub.set_ordered(session, opt_ins.block_order);
            }
        }
        let runner = self.runner();
        let stream =
            super::observe::remote(&runner, "session.subscribe", self.route.subscribe(opt_ins))
                .await?;
        // Attach before reading so control events committed during the cold read
        // stay queued, rather than disappearing between the snapshot and attach.
        self.newest(SOURCE_PAGE_LIMIT).await?;
        Ok(stream)
    }

    /// Open the live feed again after the runner ended it while the chat goes
    /// on ([`REATTACH`]), keeping the chat views it serves. Each takes a gap,
    /// where events may have been missed: a message still being written is
    /// withdrawn, one already answered stays until its stored message shows
    /// it, and the runner reports the calls still running again.
    async fn reopen_stream(&self) -> Result<Box<dyn EventStream>, ReadError> {
        // The runner may describe itself differently now.
        *self.describe.guard() = None;
        let stream = self.open_stream().await?;
        self.bump();
        self.display_input(DisplayInput::Restart);
        let running = self.running_stamps.guard().clone();
        if let Some((stamps, run_id)) = running {
            self.display_input(DisplayInput::RunStart { stamps, run_id });
        }
        Ok(stream)
    }

    fn bump(&self) {
        self.changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    async fn refresh_binding(&self) -> Result<(), ReadError> {
        // Serialize lookup and publication together; an older lookup completing late
        // must not overwrite a newer network policy.
        let _refresh = super::observe::step("binding_refresh", self.binding_refresh.lock()).await;
        let reference = self.resolved.guard().reference.clone();
        if self.retired.load(Ordering::Acquire) {
            return Err(ReadError::new(
                "session_binding_changed",
                format!("Broca session {} changed bind identity", reference.session),
            ));
        }
        let resolver = self.resolver.guard().clone();
        if let Some(resolver) = resolver {
            let current = match resolver.resolve(&reference).await {
                Ok(current) => current,
                // Still unrecorded: nothing to refresh.
                Err(error)
                    if !self.recorded.load(Ordering::Acquire)
                        && super::resolve::unrecorded(&reference, &error) =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            // Recorded since it was read without a record: open it again through
            // Entorhinal, so it gains its folder, network facts and send path.
            if !self.recorded.load(Ordering::Acquire) {
                self.retired.store(true, Ordering::Release);
                self.lost();
                return Err(ReadError::new(
                    "session_binding_changed",
                    format!("Broca session {} is now recorded", reference.session),
                ));
            }
            let mut old = self.resolved.guard();
            if old.project_root != current.project_root || old.harness != current.harness {
                drop(old);
                self.retired.store(true, Ordering::Release);
                self.lost();
                return Err(ReadError::new(
                    "session_binding_changed",
                    format!("Broca session {} changed bind identity", reference.session),
                ));
            }
            // A watch can outlive a network-plan change. Refresh its recorded policy
            // and invalidate cache tokens even when Broca's transcript did not change.
            if old.network != current.network || old.network_history != current.network_history {
                self.bump();
            }
            *old = current;
        }
        Ok(())
    }

    async fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        let feed = self.feed.lock().await.take();
        if let Some(feed) = feed {
            feed.task.abort();
            let _ = feed.task.await;
        }
        self.lost();
    }

    fn lost(&self) {
        // The route this answer came from is gone; its replacement may describe
        // itself differently.
        *self.describe.guard() = None;
        self.feed_live.store(false, Ordering::Release);
        self.live.send_replace(false);
        *self.activity.guard() = None;
        self.display_input(DisplayInput::Restart);
        for (session, target) in self.display_targets.guard().drain(..) {
            if let Some(hub) = target.upgrade() {
                hub.remove(&session);
            }
        }
        self.bump();
    }

    async fn remote_read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let runner = self.runner();
        super::observe::remote(&runner, op.method(), self.route.read(op, params)).await
    }

    /// The module id of the runner this session is on, which names its calls in
    /// the request log (`thalamus-harness.session.read`, `broca.session.head`).
    fn runner(&self) -> String {
        self.resolved.guard().reference.runner.clone()
    }

    async fn read_head(&self) -> Result<Head, ReadError> {
        let value = self.remote_read(ReadOp::Head, json!({})).await?;
        let meta = head_meta(&value)?;
        // Broca answers a session it never wrote as an empty one, with log
        // identity `unwritten`, so a head can be read before its first send. A
        // session Entorhinal records may be such a head; one it doesn't record
        // and Broca never wrote is no session at all, such as an id the app
        // named under the wrong harness, and is refused rather than drawn as an
        // empty chat.
        if meta.incarnation == UNWRITTEN && !self.recorded.load(Ordering::Acquire) {
            let session = self.resolved.guard().reference.session.clone();
            return Err(ReadError::new(
                "session_unknown",
                format!("no session {session} on runner broca"),
            )
            .with_detail(json!({"runner": null})));
        }
        // Only a written session has a durable transcript update time.
        let at = meta.updated_at.and_then(|at| i64::try_from(at).ok());
        *self.activity.guard() = at.and_then(|at| {
            meta.last_run_state
                .as_ref()
                .and_then(|run| activity_for(Some(&run.state)))
                .map(|activity| (activity, at))
        });
        let running = meta
            .last_run_state
            .as_ref()
            .filter(|run| activity_for(Some(&run.state)) == Some("busy"));
        let stamps = occipital_app_reader::display::RunStamps {
            rich_ui: meta
                .last_run_rich_ui
                .as_ref()
                .and_then(|stamp| serde_json::to_value(stamp).ok())
                .as_ref()
                .and_then(occipital_app_reader::broca_entries::rich_ui),
            // The method in force for the running run as of the head (llm-runner
            // §4.3), so live words after an apply carry the applied method.
            reply_method: meta.last_run_reply_method.and_then(reply_method_name),
        };
        if running.is_some() {
            *self.live_method.guard() = stamps.reply_method;
        }
        *self.running_stamps.guard() = running
            .filter(|_| stamps != Default::default())
            .map(|run| (stamps, Some(run.run_id.clone())));
        // The contract's head is a durable snapshot, including the last run and
        // transcript update time. Include rendering policy as well: changing it
        // changes served rows even when the transcript itself is untouched.
        let activity_token = {
            let resolved = self.resolved.guard();
            let policy: Vec<_> = resolved
                .network_history
                .iter()
                .map(|change| json!([change.since_ms, change.network]))
                .collect();
            let facts = json!([meta, resolved.reference.session, resolved.network, policy]);
            Some(format!(
                "broca-activity-{:x}",
                Sha256::digest(facts.to_string().as_bytes())
            ))
        };
        // A head without `sender` needs the capability declaration to tell no
        // grant from an older runner's silence, and a granted one to say whether
        // the runner takes "Send now". It's read once per session and cached;
        // display history consults the same declaration.
        let describe = if self.sendable {
            self.describe().await
        } else {
            None
        };
        let sender = send_grant(&meta, describe.as_deref(), !self.sendable);
        let input = InputCapability {
            attachments: match value["input"]["attachments"].as_str() {
                Some("yes") => Attachments::Yes,
                Some("no") => Attachments::No,
                _ => Attachments::Unknown,
            },
            mime_types: strings(&value["input"]["mime_types"]),
            modalities: strings(&value["input"]["modalities"]),
            max_image_bytes: value["input"]["max_image_bytes"].as_u64(),
            max_image_dimension: value["input"]["max_image_dimension"].as_u64(),
        };
        *self.held_input.guard() = Some(input.clone());
        // A rewrite can give an ordinal another message or none at all, so what
        // was noted under another history is dropped before this one's reads.
        self.turn_ends
            .guard()
            .history(meta.history_version, &meta.incarnation);
        Ok(Head {
            // Every entry stays readable from ordinal 1. The head's own
            // `first_ordinal` is where the newest compaction marker starts what the
            // model sees, and doesn't bound what the apps may read.
            first_ordinal: meta.last_ordinal.map(|_| FIRST_ORDINAL),
            last_ordinal: meta.last_ordinal,
            history_version: Some(meta.history_version),
            incarnation: Some(meta.incarnation.clone()),
            activity_token,
            input,
            model: meta.model.as_ref().map(app_model).transpose()?,
            fallback: meta.fallback.as_ref().map(fallback_value),
            // Passed on as the head states it. A runner declaring `head_selection`
            // leaves it out when it is standard; an app that offers the choice
            // knows the runner selects heads, so it reads a missing tier as
            // standard there. Reading the description to say so here would add a
            // runner call to every head read.
            service_tier: meta.service_tier.clone(),
            history_intake: meta.history_intake_running(),
            host: meta.host.clone().map(String::from),
            // Counts past 2^53 - 1 can't reach the phone exactly, so such a total is
            // left out as unknown rather than shown rounded.
            usage: meta
                .usage
                .as_ref()
                .filter(|usage| usage.consistent())
                .map(json_of)
                .transpose()?,
            sender,
            last_run_spend_limit: meta.last_run_spend_limit.as_ref().map(spend_limit_value),
            running: self.running_call(),
            last_run: meta.last_run_state,
            last_run_error: meta.last_run_error,
        })
    }

    /// Where an upload of type `mime` goes, from what this source already holds,
    /// with no runner call: the model's facts from the last head read, and the
    /// runner's description from an earlier read, whichever build it came from.
    /// Whether a runner takes files rarely changes with a build, and the send
    /// checks both again before it copies anything.
    fn held_prompt_answer(&self, mime: &str) -> super::PromptAnswer {
        let input = self.held_input.guard().clone();
        if input.as_ref().and_then(|input| input.accepts(mime)) == Some(false) {
            return super::PromptAnswer::Refused;
        }
        let Some(describe) = self.describe.guard().clone().map(|kept| kept.describe) else {
            return super::PromptAnswer::Unknown;
        };
        // A runner without the group would ignore the send's `content` and drop
        // the file silently, so its description must name the group.
        if !describe.declares("attachments") {
            return super::PromptAnswer::Refused;
        }
        super::PromptAnswer::Fits(super::PromptFit {
            media_only: describe.declares("media_only_send"),
            max_image_bytes: input.as_ref().and_then(|input| input.max_image_bytes),
            max_image_dimension: input.as_ref().and_then(|input| input.max_image_dimension),
        })
    }

    /// The runner's checked `role.describe`, cached while the runner's build
    /// stays the same: a runner placed on a new build is asked again, so an op
    /// or group it gains or loses counts from the next read. A failed or
    /// malformed answer isn't kept, so the next read asks again; until then it
    /// reads as `None`, even when an answer from an earlier build is held.
    async fn describe(&self) -> Option<Arc<RoleDescribe>> {
        let build = self.route.runner_build().await;
        if let Some(kept) = self.describe.guard().clone() {
            if kept.build == build {
                return Some(kept.describe);
            }
        }
        let value = self.remote_read(ReadOp::Describe, json!({})).await.ok()?;
        let describe = Arc::new(check_describe(&value).ok()?);
        *self.describe.guard() = Some(KeptDescribe {
            describe: describe.clone(),
            build,
        });
        Some(describe)
    }

    async fn echo_client_message_ids(&self, entries: &mut [Value]) {
        // Where each runner's stored message names a person's message: Broca's at
        // `role`, OpenCode 2's at `type`, and a Pi journal entry's inside its
        // wrapped `message`.
        let is_user = |entry: &Value| {
            let message = &entry["message"];
            message["role"] == "user"
                || message["type"] == "user"
                || message["message"]["role"] == "user"
        };
        if !entries.iter().any(is_user)
            // Broca refuses the entire display range if even one write time is missing.
            || !entries.iter().all(|entry| entry["written_at"].as_u64().is_some())
        {
            return;
        }
        if !self
            .describe()
            .await
            .is_some_and(|describe| describe.declares("history_display"))
        {
            return;
        }
        let Some(from) = entries.first().and_then(|entry| entry["ordinal"].as_u64()) else {
            tracing::debug!("Broca display history range has no first ordinal");
            return;
        };
        let request = HistoryRequest::from_ordinal(from)
            .with_limit(entries.len() as u64)
            .with_form(HistoryForm::Display);
        let Ok(request) = json_of(&request) else {
            return;
        };
        // Use the same route and call deadline as session.read, with no retry:
        // reconciliation metadata must never make the raw transcript unavailable.
        let page = match self
            .remote_read(ReadOp::History, request)
            .await
            .and_then(|value| {
                serde_json::from_value::<DisplayPage>(value)
                    .map_err(|error| invalid(error.to_string()))
            }) {
            Ok(page) => page,
            Err(error) => {
                tracing::debug!(code = error.code, message = %error.message,
                    "Broca display history unavailable; keeping raw page");
                return;
            }
        };
        for history_entry in page.messages {
            if history_entry.row.role != "user" {
                continue;
            }
            let entry = entries.iter_mut().find(|entry| {
                entry["ordinal"].as_u64() == Some(history_entry.ordinal)
                    && entry["mid"].as_str() == Some(history_entry.mid.as_str())
            });
            let Some(entry) = entry else {
                tracing::debug!(ordinal = ?history_entry.ordinal, mid = %history_entry.mid,
                    "Broca display history row does not match raw page");
                continue;
            };
            if is_user(entry) {
                if let Some(id) = history_entry.row.client_message_id {
                    // Reuse the raw projection's clientMessageId member without
                    // replacing any content, ordering or timestamps from session.read.
                    entry["client_message_id"] = json!(id);
                }
            }
        }
    }

    /// The runner's history for message `mid` alone, sealed or not.
    async fn one_message(&self, mid: &str) -> HistoryRequest {
        let sealed = self
            .describe()
            .await
            .is_some_and(|describe| describe.declares(capabilities::SEALED_HISTORY));
        HistoryRequest::from_mid(mid)
            .with_limit(1)
            .with_include_sealed(sealed)
    }

    async fn history_page(&self, request: HistoryRequest) -> Result<RawPage, ReadError> {
        let value = self
            .remote_read(
                ReadOp::History,
                json_of(&request.with_max_bytes(2_097_152))?,
            )
            .await?;
        RawPage::read(value)
    }

    async fn window_head(&self) -> Result<Head, ReadError> {
        self.refresh_binding().await?;
        self.read_head().await
    }

    /// A window with no entries, for a read that reaches before the first entry or
    /// into an empty transcript.
    fn empty_window(head: Head) -> Snapshot {
        Snapshot {
            rows: Vec::new(),
            head,
            head_after: None,
            entries: Vec::new(),
            pruned_reasoning: Vec::new(),
            begins: None,
            older: false,
            newer: false,
        }
    }

    async fn anchor_entry(&self, head: &Head, anchor: &Anchor) -> Result<Option<Value>, ReadError> {
        let mid = match anchor {
            Anchor::Mid(mid) => mid.clone(),
            Anchor::Cursor(cursor) => {
                let cursor: Cursor = serde_json::from_str(cursor).map_err(|_| expired())?;
                if Some(cursor.history_version) != head.history_version
                    || Some(&cursor.incarnation) != head.incarnation.as_ref()
                {
                    return Err(expired());
                }
                cursor.mid
            }
            _ => return Ok(None),
        };
        let page = self.history_page(self.one_message(&mid).await).await?;
        if !page.agrees_with(head) {
            return Err(unstable());
        }
        let older = page.older.is_some();
        let newer = page.newer.is_some();
        let snapshot = self
            .project_window(
                head.clone(),
                page.messages.len(),
                page.messages,
                page.pruned_reasoning,
                older,
                newer,
            )
            .await?;
        snapshot
            .entries
            .into_iter()
            .next()
            .filter(|entry| entry["mid"] == mid)
            .map(Some)
            .ok_or_else(expired)
    }

    fn observe(&self, envelope: Value) -> bool {
        if self.retired.load(Ordering::Acquire) {
            return false;
        }
        // A frame that carries no live event, such as the OpenCode runner's send status
        // (`runner_event: "send_accepted"`) or a run's held-call status (`unit: {type:
        // status}`), is skipped and keeps the feed; a control one still wakes the
        // transcript. A frame whose event is malformed still ends the feed.
        if envelope.is_object() && !carries_live_event(&envelope) {
            if envelope["kind"] == "control" {
                self.bump();
            }
            return true;
        }
        let Some(mut normalized) = normalize(envelope) else {
            return false;
        };
        // Off unless asked for (`CK_LOG=…,live=debug`): each live event as it
        // arrives, by shape only, never its words.
        if tracing::enabled!(target: "live", tracing::Level::DEBUG) {
            let event = &normalized["event"];
            let text = |member: &str| {
                event
                    .get(member)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            let words = ["delta", "text", "arguments_delta"]
                .iter()
                .map(|member| text(member).len())
                .sum::<usize>();
            let session = self.resolved.guard().reference.session.clone();
            tracing::debug!(target: "live", %session, kind = %normalized["kind"].as_str().unwrap_or_default(),
                event = %text("type"), mid = %text("mid"), live_id = %text("live_id"),
                order = ?event.get("order").and_then(serde_json::Value::as_u64), bytes = words,
                "live event received");
        }
        let event = &mut normalized["event"];
        let name = event["type"].as_str().unwrap_or_default().to_string();
        // A notice riding a tool result changes no message, so it neither wakes
        // the transcript watches nor goes to the display hub that streams live
        // text: it's kept for the notices read, and the notices watch says so.
        if name == cortexkit_role_llm_runner::live::event_types::NOTICE_DELIVERED {
            self.keep_notice(event);
            return true;
        }
        // A message its host names only when storing it streams under the runner's
        // `live_id` until then (`live_ids`), which `display_events::map` keys on.
        let unstored =
            event.get("mid").is_none() && event.get("live_id").is_some_and(Value::is_string);
        if matches!(name.as_str(), "text_delta" | "reasoning_delta") && !unstored {
            // An explicit runner mid can precede its durable message, including on
            // attach replay. Only legacy provider ids need the known-transcript check;
            // never infer their mapping from message order or a run id.
            let id = event
                .get("mid")
                .or_else(|| event.get("message_id"))
                .or_else(|| event.get("messageId"))
                .or_else(|| event.get("messageID"))
                .and_then(Value::as_str);
            let matches_mid = event.get("mid").and_then(Value::as_str).is_some()
                || id.is_some_and(|id| self.mids.guard().contains(id));
            if !matches_mid {
                return true;
            }
            event["mid"] = json!(id);
            if event.get("delta").is_none() {
                event["delta"] = event["text"].clone();
            }
        }
        // A display `run_status` says the live run's state changed, such as a
        // provider retry starting or ending (llm-runner 0.8.47). It carries no
        // record of its own, so the chat's watches re-read the head, which is.
        if normalized["kind"] == "display"
            && name == cortexkit_role_llm_runner::live::event_types::RUN_STATUS
        {
            self.bump();
        }
        if normalized["kind"] == "control" {
            if matches!(name.as_str(), "run_started" | "run_finished" | "run_paused") {
                // A control event wakes the reader; only the next durable head
                // can supply a timestamp, never the wall clock of this observer.
                *self.activity.guard() = None;
            }
            self.bump();
        }
        if let Some(mut input) = display_events::map(&normalized) {
            match &input {
                DisplayInput::RunStart { stamps, .. } => {
                    *self.live_method.guard() = stamps.reply_method;
                }
                DisplayInput::ReplyMethodChanged { reply_method } => {
                    *self.live_method.guard() = *reply_method;
                }
                _ => {}
            }
            if input.tool_name() == Some(super::message_tool::SAY) {
                input.mark_message_tool(self.live_message_tool());
            }
            if matches!(
                input,
                DisplayInput::Delta {
                    part_type: DisplayPartType::Text,
                    ..
                }
            ) {
                self.set_closing_word();
            }
            self.display_input(input);
        }
        true
    }

    /// Give every live view of this session the word its plan ends a turn
    /// with, as last read, before reply words that may be held back by it.
    fn set_closing_word(&self) {
        let slot = self.message_tool.guard().clone();
        let word = slot
            .guard()
            .as_ref()
            .and_then(|(_, facts)| facts.turn_end_word.clone());
        for (session, target) in self.display_targets.guard().iter() {
            if let Some(hub) = target.upgrade() {
                hub.set_closing_word(session, word.clone());
            }
        }
    }

    /// The tool the agent talks to the person through, for a call that starts
    /// now, which can't wait for a plan read. The run says it with its reply
    /// method. Where it doesn't, the plan does, as last read however long ago;
    /// and while no plan was read, the call counts as a message, as in
    /// [`Self::settle_say`].
    fn live_message_tool(&self) -> Option<&'static str> {
        use super::message_tool::SAY;
        if *self.live_method.guard() == Some(occipital_app_reader::reply_method::SAY) {
            return Some(SAY);
        }
        let slot = self.message_tool.guard().clone();
        let kept = slot.guard().as_ref().map(|(_, facts)| facts.tool);
        kept.unwrap_or(Some(SAY))
    }
}

impl Drop for BrocaSource {
    fn drop(&mut self) {
        if let Some(feed) = self.feed.get_mut().take() {
            feed.task.abort();
        }
    }
}

pub struct SubscriptionLease {
    source: Arc<BrocaSource>,
    users: watch::Sender<usize>,
    pub events: broadcast::Receiver<DisplayInput>,
}

impl SubscriptionLease {
    pub fn source(&self) -> &Arc<BrocaSource> {
        &self.source
    }
}

impl Drop for SubscriptionLease {
    fn drop(&mut self) {
        self.users.send_modify(|users| *users -= 1);
    }
}

/// How many times a minute a live feed the runner ended is opened again in
/// place ([`REATTACH`]); past that it ends for its watchers instead.
const REOPENS_PER_MINUTE: usize = 3;

async fn pump(
    source: Arc<BrocaSource>,
    mut stream: Box<dyn EventStream>,
    mut users: watch::Receiver<usize>,
) {
    let mut deadline = None;
    let mut reopened: std::collections::VecDeque<tokio::time::Instant> = Default::default();
    loop {
        let count = *users.borrow_and_update();
        if count == 0 {
            deadline.get_or_insert_with(|| tokio::time::Instant::now() + SUBSCRIPTION_LINGER);
        } else {
            deadline = None;
        }
        // Why the feed ends, for the log: a feed that ends while apps watch
        // leaves their live text without a source until one reopens it.
        let mut reattach = false;
        let mut ended: std::borrow::Cow<'static, str> = tokio::select! {
            biased;
            changed = users.changed() => { if changed.is_ok() { continue; } else { "no_watchers".into() } }
            _ = async { match deadline { Some(at) => tokio::time::sleep_until(at).await, None => std::future::pending().await } } => "linger_elapsed".into(),
            event = stream.next() => match event {
                Ok(Some(event)) => {
                    let kind = event_kind(&event);
                    if source.observe(event) { continue; }
                    format!("event_unreadable kind={kind}").into()
                }
                Ok(None) => "stream_ended".into(),
                Err(error) => {
                    reattach = error.code == REATTACH;
                    format!("stream_failed code={} {}", error.code, error.message).into()
                }
            }
        };
        // Serialize linger expiry with acquisition so a reconnect at the deadline
        // cannot receive a lease for a feed that is already being detached.
        // Held through a reopen too, so a watch opening meanwhile joins the
        // feed once it is live again rather than starting a second one.
        let _feed = source.feed.lock().await;
        if ended == "linger_elapsed" && *users.borrow() != 0 {
            continue;
        }
        let reference = source.resolved.guard().reference.clone();
        if reattach && *users.borrow() != 0 {
            let now = tokio::time::Instant::now();
            while reopened
                .front()
                .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(60))
            {
                reopened.pop_front();
            }
            if reopened.len() < REOPENS_PER_MINUTE {
                reopened.push_back(now);
                match source.reopen_stream().await {
                    Ok(next) => {
                        tracing::info!(target: "app_reader", runner = %reference.runner,
                            session = %reference.session, reason = %ended, "live subscription reopened");
                        stream = next;
                        continue;
                    }
                    Err(error) => {
                        ended = format!(
                            "{ended}; reopen failed code={} {}",
                            error.code, error.message
                        )
                        .into();
                    }
                }
            } else {
                ended = format!("{ended}; reopened {REOPENS_PER_MINUTE} times this minute").into();
            }
        }
        tracing::info!(target: "app_reader", runner = %reference.runner,
            session = %reference.session, reason = %ended, "live subscription ended");
        source.lost();
        break;
    }
}

/// A live frame's kind and event type, such as `display/text_delta`, naming
/// what it is without any of its text.
fn event_kind(envelope: &Value) -> String {
    let kind = envelope["kind"].as_str().unwrap_or("?");
    let event = envelope["event"]["type"]
        .as_str()
        .or_else(|| envelope["unit"]["type"].as_str())
        .unwrap_or("?");
    format!("{kind}/{event}")
}

#[derive(Deserialize)]
struct RawPage {
    messages: Vec<Value>,
    #[serde(default)]
    pruned_reasoning: Vec<PrunedReasoning>,
    #[serde(default, alias = "nextFromOrdinal")]
    next_from_ordinal: Option<u64>,
    #[serde(default)]
    older: Option<String>,
    #[serde(default)]
    newer: Option<String>,
    history_version: u64,
    incarnation: String,
    /// The shape of the page's messages when it isn't the runner's own
    /// (llm-runner §9.31.6): `broca` on a page of closed rows, older messages
    /// kept in Broca's format whichever harness wrote them.
    #[serde(default)]
    row_shape: Option<String>,
}

/// Set on each entry of a page of closed rows, since a window joins the pages
/// it read.
const CLOSED: &str = "occipital_closed";

fn is_closed(entry: &Value) -> bool {
    entry[CLOSED] == true
}

impl RawPage {
    /// The page in a runner's answer, its entries marked when it holds closed
    /// rows.
    fn read(value: Value) -> Result<Self, ReadError> {
        let mut page: Self =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        match page.row_shape.as_deref() {
            None => {}
            Some("broca") => {
                for entry in &mut page.messages {
                    if let Some(entry) = entry.as_object_mut() {
                        entry.insert(CLOSED.into(), json!(true));
                    }
                }
            }
            Some(shape) => {
                return Err(invalid(format!("the runner served row shape {shape}")));
            }
        }
        Ok(page)
    }

    /// Whether the page was read from the history `head` names: the same history
    /// counter and the same log.
    fn agrees_with(&self, head: &Head) -> bool {
        Some(self.history_version) == head.history_version
            && Some(&self.incarnation) == head.incarnation.as_ref()
    }
}

struct Snapshot {
    rows: Vec<Row>,
    head: Head,
    /// The head read after the window's entries, which showed `head`'s history
    /// unchanged; `None` for a window read with no entries.
    head_after: Option<Head>,
    entries: Vec<Value>,
    pruned_reasoning: Vec<PrunedReasoning>,
    /// The number of the first entry a numbered window covers.
    begins: Option<u64>,
    older: bool,
    newer: bool,
}

/// A cursor binds the history it was served from: the history counter, which a
/// rewrite raises, and the log's incarnation, which a compaction cut keeps and a
/// recreated log changes. A cursor that doesn't decode, such as one served before
/// runners numbered their entries from 1, reads as expired, and the app reloads.
#[derive(Deserialize, Serialize)]
struct Cursor {
    mid: String,
    after: bool,
    history_version: u64,
    incarnation: String,
}

impl Cursor {
    /// A cursor at `mid` in the history `head` names; `None` for a head without
    /// one, which no runner on this contract serves.
    fn at(mid: &str, after: bool, head: &Head) -> Option<String> {
        let cursor = Cursor {
            mid: mid.into(),
            after,
            history_version: head.history_version?,
            incarnation: head.incarnation.clone()?,
        };
        Some(encode_cursor(&cursor))
    }
}

/// A cursor as the phone holds it. Its plain fields always serialize; were that
/// ever to fail, the empty cursor reads back as expired and the phone reloads,
/// rather than the read panicking.
fn encode_cursor(cursor: &Cursor) -> String {
    serde_json::to_string(cursor).unwrap_or_default()
}

/// Mark each row a module other than this one sent, from the runner's display
/// facts on its entry (llm-runner's `message_senders` and `message_marks`), so
/// the apps never draw it as the person's own message:
///
/// - `speaksFor: {agentId}`: another agent's words the module carried, such as
///   a head's brief or steer to its worker, or a peer message to a head. The
///   apps draw it as that agent's.
/// - `notice: {sender, deliveredAs}`: the module's own message to the agent,
///   such as prefrontal's status line or Magic Context's reminders. The apps fold it.
///   `deliveredAs` is the runner's delivery mode, when it names one.
/// - `sentBy: {module}`: a module's message with neither mark. The apps show it
///   labelled with the module, so nothing is hidden on a sender's mistake.
///
/// The person's messages come through this module, so a row it sent, or one
/// whose entry names no sender, gets no mark. Neither does a relayed message:
/// its `origin` already says which module relayed the person's words. One
/// message of the person's prefrontal sends itself: the first of a quick
/// session, together with the plan that opens it. It has the app's
/// `client_message_id`, which nothing else prefrontal sends has.
fn mark_module_messages(rows: &mut [Row], entries: &[Value]) {
    let by_mid: HashMap<&str, &Value> = entries
        .iter()
        .filter_map(|entry| entry["mid"].as_str().map(|mid| (mid, entry)))
        .collect();
    for row in rows {
        let Some(entry) = by_mid.get(row.mid.as_str()) else {
            continue;
        };
        mark_sender(&mut row.display, entry);
        let changed_by = changed_by(entry).filter(|_| row.display["role"] == "user");
        if let Some(modules) = &changed_by {
            row.display["changedBy"] = modules.clone();
        }
        // Several messages a host stored in this one, each with its own sender.
        // Which of them was changed isn't said, so each names who changed one.
        let joined = row.display.get_mut(JOINED).and_then(Value::as_array_mut);
        for own in joined.into_iter().flatten() {
            let from = own[FROM].take();
            mark_sender(own, &from);
            if let Some(modules) = &changed_by {
                own["changedBy"] = modules.clone();
            }
        }
    }
}

/// The modules that changed the person's message before the model got it, in
/// their order (llm-runner §11.2, `changed_by`). The person had allowed each
/// of them to. The apps say so beside the message.
fn changed_by(entry: &Value) -> Option<Value> {
    let modules = entry["changed_by"].as_array()?;
    let named = !modules.is_empty() && modules.iter().all(|module| module.is_string());
    named.then(|| json!(modules))
}

/// Marks one row by the facts `from` of the send that made it.
fn mark_sender(display: &mut Value, from: &Value) {
    let Some(sender) = from["sender"].as_str().filter(|sender| !sender.is_empty()) else {
        return;
    };
    if sender == crate::MODULE_ID || display.get("origin").is_some() {
        return;
    }
    if let Some(agent) = from["speaks_for"]["agent_id"]
        .as_str()
        .filter(|agent| !agent.is_empty())
    {
        display["speaksFor"] = json!({ "agentId": agent });
    } else if from["notice"] == true {
        let mut notice = json!({ "sender": sender });
        if let Some(mode) = from["delivered_as"]["mode"].as_str() {
            notice["deliveredAs"] = json!(mode);
        }
        display["notice"] = notice;
    } else if sender == PREFRONTAL && from["client_message_id"].is_string() {
        // The person's own words.
    } else {
        display["sentBy"] = json!({ "module": sender });
    }
}

/// The `mid` of every entry a runner wrote for a send it delivered with a tool
/// result (`delivered_as.mode` is `tool_result`). Runners following llm-runner
/// 0.8's rule that every delivered send is an entry of its own wrote one for
/// each such send; those entries stay stored, so readers leave out the user
/// rows among them. Broca also marks the tool-result message that carried a
/// send this way. That row holds the tool's result, so it stays.
fn tool_result_rides(entries: &[Value]) -> HashSet<String> {
    entries
        .iter()
        .filter(|entry| {
            entry["delivered_as"]["mode"]
                == cortexkit_role_llm_runner::delivery_order::modes::TOOL_RESULT
        })
        .filter_map(|entry| entry["mid"].as_str().map(str::to_owned))
        .collect()
}

/// Whether a row is a system row with nothing to show: no text, and only text
/// parts that are empty. A system row with text, such as a Broca worker's
/// instructions, has something to show.
fn is_empty_system_row(display: &Value) -> bool {
    display["role"] == "system"
        && display["text"].as_str().unwrap_or_default().is_empty()
        && display["parts"].as_array().is_none_or(|parts| {
            parts.iter().all(|part| {
                part["type"] == "text" && part["text"].as_str().unwrap_or_default().is_empty()
            })
        })
}

impl Snapshot {
    fn page(&self, mut start: usize, end: usize) -> HistoryPage {
        if self.rows[start..end]
            .iter()
            .any(|row| row.ordinal.is_some())
        {
            // A history page must not mix unnumbered rows with numbered rows.
            start += self.rows[start..end]
                .iter()
                .position(|row| row.ordinal.is_some())
                .unwrap_or(0);
        }
        HistoryPage {
            rows: self.rows[start..end].to_vec(),
            empty_before: self
                .entries
                .first()
                .filter(|_| self.rows.is_empty() && self.older)
                .and_then(|entry| entry["ordinal"].as_u64()),
            begins: self.begins,
            older: ((start > 0 || self.older) && start < end).then(|| self.cursor(start, false)),
            newer: ((end < self.rows.len() || self.newer) && end > start)
                .then(|| self.cursor(end - 1, true)),
            history_version: self.head.history_version,
            incarnation: self.head.incarnation.clone(),
            head_after: self.head_after.clone(),
        }
    }

    fn cursor(&self, index: usize, after: bool) -> String {
        Cursor::at(&self.rows[index].mid, after, &self.head).unwrap_or_default()
    }
}

#[async_trait]
impl TranscriptSource for BrocaSource {
    fn recorded(&self) -> bool {
        self.recorded.load(Ordering::Acquire)
    }

    fn harness(&self) -> &'static str {
        match self.resolved.guard().harness.as_str() {
            "opencode2" => "opencode2",
            "claude-code" => "claude-code",
            "pi" => "pi",
            "antigravity" => "antigravity",
            _ => "broca",
        }
    }
    fn runner(&self) -> Option<String> {
        Some(self.resolved.guard().reference.runner.clone())
    }
    async fn head(&self) -> Result<Head, ReadError> {
        self.refresh_binding().await?;
        self.read_head().await
    }
    async fn newest(&self, limit: u32) -> Result<HistoryPage, ReadError> {
        let head = self.window_head().await?;
        self.newest_from(&head, limit).await
    }
    async fn older(&self, anchor: &Anchor, limit: u32) -> Result<HistoryPage, ReadError> {
        let head = self.window_head().await?;
        self.older_from(&head, anchor, limit).await
    }
    async fn newest_from(&self, head: &Head, limit: u32) -> Result<HistoryPage, ReadError> {
        let head = head.clone();
        let snapshot = if let Some(last) = head.last_ordinal {
            let end = last.saturating_add(1);
            let from = end.saturating_sub(u64::from(limit)).max(FIRST_ORDINAL);
            self.numbered_window(head, from, end, Start::Later).await?
        } else {
            Self::empty_window(head)
        };
        Ok(snapshot.page(0, snapshot.rows.len()))
    }
    async fn older_from(
        &self,
        head: &Head,
        anchor: &Anchor,
        limit: u32,
    ) -> Result<HistoryPage, ReadError> {
        if *anchor == Anchor::Newest {
            return self.newest_from(head, limit).await;
        }
        let head = head.clone();
        let after = match anchor {
            Anchor::Cursor(cursor) => {
                serde_json::from_str::<Cursor>(cursor)
                    .map_err(|_| expired())?
                    .after
            }
            _ => false,
        };
        let entry = self.anchor_entry(&head, anchor).await?;
        let ordinal = match anchor {
            Anchor::Ordinal(ordinal) => Some(*ordinal),
            _ => entry.as_ref().and_then(|entry| entry["ordinal"].as_u64()),
        };
        // Every entry is numbered, so an anchor without an ordinal names no entry
        // of this history.
        let ordinal = ordinal.ok_or_else(expired)?;
        let snapshot = if !after && ordinal <= FIRST_ORDINAL {
            // Nothing is older than the first entry.
            Self::empty_window(head)
        } else {
            let Some(last) = head.last_ordinal.filter(|last| ordinal <= *last) else {
                return Err(expired());
            };
            let (from, end) = if after {
                let from = ordinal.saturating_add(1);
                (
                    from,
                    from.saturating_add(u64::from(limit))
                        .min(last.saturating_add(1)),
                )
            } else {
                (
                    ordinal.saturating_sub(u64::from(limit)).max(FIRST_ORDINAL),
                    ordinal,
                )
            };
            // A page back may stop short of its start; one going on from a held
            // message may not leave a gap after it.
            let start = if after { Start::Exact } else { Start::Later };
            self.numbered_window(head, from, end, start).await?
        };
        let start = usize::from(
            after
                && entry
                    .as_ref()
                    // Skip the after cursor's anchor by mid, even if client_message_id was added to the fresh page.
                    .is_some_and(|entry| {
                        snapshot
                            .entries
                            .first()
                            .is_some_and(|first| first["mid"] == entry["mid"])
                    }),
        );
        Ok(snapshot.page(start, snapshot.rows.len()))
    }
    async fn newer(&self, from_mid: &str, limit: u32) -> Result<HistoryPage, ReadError> {
        let head = self.window_head().await?;
        let cursor = Cursor::at(from_mid, true, &head).ok_or_else(expired)?;
        self.older(&Anchor::Cursor(cursor), limit).await
    }
    async fn around(&self, mid: &str, limit: u32) -> Result<Option<Positioned>, ReadError> {
        // The message is found by its id through the runner's history, one row.
        if self.describe().await.is_some_and(|describe| {
            !describe.declares("host_history") && !describe.declares("history_display")
        }) {
            return Err(occipital_app_reader::source::unsupported("aroundMessageId"));
        }
        let head = self.window_head().await?;
        let entry = match self.anchor_entry(&head, &Anchor::Mid(mid.into())).await {
            Ok(entry) => entry,
            // The runner knows no such message, or the one it found isn't this one.
            Err(error) if matches!(error.code, "unknown_mid" | "cursor_expired") => None,
            Err(error) => return Err(error),
        };
        let (Some(ordinal), Some(last)) = (
            entry.and_then(|entry| entry["ordinal"].as_u64()),
            head.last_ordinal,
        ) else {
            return Ok(None);
        };
        // A message outside the numbered entries the head names is not in this
        // version of the transcript.
        if !(FIRST_ORDINAL..=last).contains(&ordinal) {
            return Ok(None);
        }
        let from = ordinal.saturating_sub(u64::from(limit)).max(FIRST_ORDINAL);
        let end = ordinal
            .saturating_add(u64::from(limit))
            .saturating_add(1)
            .min(last.saturating_add(1));
        let snapshot = self
            .numbered_window(head, from, end, Start::Before(ordinal))
            .await?;
        Ok(Some(Positioned {
            page: snapshot.page(0, snapshot.rows.len()),
            anchor: Some(ordinal),
            newest: Some(last),
        }))
    }
    async fn after(&self, ordinal: u64, limit: u32) -> Result<Positioned, ReadError> {
        let head = self.window_head().await?;
        let newest = head.last_ordinal;
        let from = ordinal.saturating_add(1).max(FIRST_ORDINAL);
        let Some(last) = newest.filter(|last| from <= *last && limit > 0) else {
            return Ok(Positioned {
                page: HistoryPage {
                    rows: Vec::new(),
                    older: None,
                    empty_before: None,
                    begins: None,
                    newer: None,
                    history_version: head.history_version,
                    incarnation: head.incarnation.clone(),
                    head_after: None,
                },
                anchor: None,
                newest,
            });
        };
        let end = from
            .saturating_add(u64::from(limit))
            .min(last.saturating_add(1));
        let snapshot = self.numbered_window(head, from, end, Start::Exact).await?;
        Ok(Positioned {
            page: snapshot.page(0, snapshot.rows.len()),
            anchor: None,
            newest,
        })
    }
    async fn exact(&self, anchor: &Anchor) -> Result<Option<Row>, ReadError> {
        let head = self.window_head().await?;
        let entry = self.anchor_entry(&head, anchor).await?;
        let ordinal = match anchor {
            Anchor::Ordinal(ordinal) => Some(*ordinal),
            _ => entry.as_ref().and_then(|entry| entry["ordinal"].as_u64()),
        };
        let Some(ordinal) = ordinal.filter(|ordinal| *ordinal >= FIRST_ORDINAL) else {
            return Ok(None);
        };
        let end = ordinal
            .saturating_add(u64::from(SOURCE_PAGE_LIMIT))
            .min(head.last_ordinal.unwrap_or(ordinal).saturating_add(1));
        let snapshot = self
            .numbered_window(head, ordinal, end, Start::Exact)
            .await?;
        // A number no message has, or whose message the runner doesn't list,
        // names none; the window then starts at a later one.
        if snapshot
            .entries
            .first()
            .is_none_or(|entry| entry["ordinal"].as_u64() != Some(ordinal))
        {
            return Ok(None);
        }
        // Start result pairing at the selected message, as the full-message read
        // does, so an older unanswered call cannot consume an id-less result.
        let mut rows = self.rows(&snapshot.entries, true, &snapshot.pruned_reasoning)?;
        self.settle_say(&mut rows, &snapshot.entries).await;
        self.mark_turns(
            &snapshot.head,
            &mut rows,
            &snapshot.entries,
            Vec::new(),
            ordinal <= FIRST_ORDINAL,
        )
        .await;
        self.close_turns(&mut rows).await;
        self.mark_hand_offs(&mut rows).await;
        let mut row = rows.remove(0);
        if let Some(reason) = row
            .display
            .get("fullContentUnavailable")
            .and_then(Value::as_str)
        {
            return Err(ReadError::new("full_content_unavailable", reason));
        }
        let resolved = self.resolved.guard();
        row.display["network"] = json!(resolved.network_at(row.written_at));
        Ok(Some(row))
    }
    async fn numbered_claim_anchor(&self, mid: &str) -> bool {
        let request = self.one_message(mid).await.with_form(HistoryForm::Raw);
        let Ok(request) = json_of(&request) else {
            return false;
        };
        let Ok(value) = self.remote_read(ReadOp::History, request).await else {
            return false;
        };
        let Ok(page) = serde_json::from_value::<RawPage>(value) else {
            return false;
        };
        page.messages
            .first()
            .is_some_and(|entry| entry["mid"] == mid && entry["ordinal"].as_u64().is_some())
    }

    /// The wake rows among `rows` whose record holds the person's answer to
    /// an ask, from the wake records prefrontal wrote before each wake. The
    /// rows were read from this session, which named each one's send then.
    /// Records that can't be read now answer none, so those rows stay out of
    /// this read only.
    async fn answered_asks(&self, rows: &[Row]) -> std::collections::HashSet<String> {
        let wakes: Vec<&str> = rows
            .iter()
            .filter(|row| row.display.get("notice").is_some())
            .map(|row| row.mid.as_str())
            .collect();
        let notices = self.notices.guard().clone();
        let Some(notices) = notices.get().filter(|_| !wakes.is_empty()) else {
            return std::collections::HashSet::new();
        };
        let reference = self.resolved.guard().reference.clone();
        let records = notices
            .wake_records(
                &reference.runner,
                &reference.session,
                &json!({ "messageIds": wakes }),
                None,
            )
            .await;
        let Ok(records) = records else {
            return std::collections::HashSet::new();
        };
        records["messages"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, record)| {
                record["items"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| item["kind"] == "ask_answer"))
            })
            .map(|(mid, _)| mid.clone())
            .collect()
    }
    fn turn_ends(&self, rows: &HashSet<&str>, from: Option<&str>) -> Option<Vec<String>> {
        self.turn_ends.guard().covering(rows, from)
    }
    /// The rows covered are the answer's own and, from `from` on, the run
    /// ends this source noted: a turn with no run ids is named only on a row
    /// the answer carries.
    fn turn_said(
        &self,
        rows: &HashSet<&str>,
        from: Option<&str>,
    ) -> serde_json::Map<String, Value> {
        let ends = self
            .turn_ends
            .guard()
            .covering(rows, from)
            .unwrap_or_default();
        let covered = rows.iter().copied().chain(ends.iter().map(String::as_str));
        self.turns_said.guard().named(covered)
    }
    fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
    fn activity(&self) -> Option<(&'static str, i64)> {
        *self.activity.guard()
    }
    fn activity_feed_live(&self) -> bool {
        self.feed_live.load(Ordering::Acquire)
    }
}

/// The unit names older Broca builds sent in place of a typed live event, with the
/// event type each stands for.
const LEGACY_UNIT_EVENTS: [(&str, &str); 7] = [
    ("TextDelta", "text_delta"),
    ("ReasoningDelta", "reasoning_delta"),
    ("DisplayGap", "display_gap"),
    ("DisplayReset", "display_reset"),
    ("RunStarted", "run_started"),
    ("RunFinished", "run_finished"),
    ("RunPaused", "run_paused"),
];

/// Whether a subscription frame carries a live event: a typed `event`, where `null`
/// is none, or, from an older Broca, a unit named for one. A unit of any other type
/// (a run's held-call `status`, say) is a durable record with no live event, so it
/// never reaches the display.
fn carries_live_event(envelope: &Value) -> bool {
    if envelope.get("event").is_some_and(|event| !event.is_null()) {
        return true;
    }
    let unit = &envelope["unit"];
    let name = unit
        .get("type")
        .or_else(|| unit.get("kind"))
        .and_then(Value::as_str);
    LEGACY_UNIT_EVENTS
        .iter()
        .any(|(legacy, _)| Some(*legacy) == name)
}

fn normalize(mut envelope: Value) -> Option<Value> {
    envelope.as_object()?;
    if !carries_live_event(&envelope) {
        return None;
    }
    if envelope.get("event").is_none() {
        envelope["event"] = envelope["unit"].clone();
    }
    let event = &mut envelope["event"];
    event.as_object()?;
    let name = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let typed = LEGACY_UNIT_EVENTS
        .iter()
        .find(|(legacy, _)| *legacy == name)
        .map_or(name, |(_, typed)| typed)
        .to_owned();
    event["type"] = json!(typed);
    Some(envelope)
}

/// The media forms a read asks for. A default read renders each stored photo or
/// file as a text marker (`[media not shown: … reason=not_requested]`). A runner
/// declaring `media_refs` serves a message's photo instead as a reference
/// (sha256, mime, size and pixel size), which rows show as a file part, keeping
/// every other payload as a default read serves it. One also declaring
/// `tool_media_refs` does the same for a picture or document in a tool's answer
/// when asked (`tool_media: "refs"`), so the call lists it rather than carrying a
/// marker the model never saw. Any other runner refuses either value, so it's
/// asked for neither and its pages keep the markers.
fn stored_media(describe: Option<&RoleDescribe>) -> (Option<MediaMode>, Option<ToolMedia>) {
    use cortexkit_role_llm_runner::capabilities::{MEDIA_REFS, TOOL_MEDIA_REFS};
    let declares = |capability| describe.is_some_and(|describe| describe.declares(capability));
    if !declares(MEDIA_REFS) {
        return (None, None);
    }
    (
        Some(MediaMode::MediaRefs),
        declares(TOOL_MEDIA_REFS).then_some(ToolMedia::Refs),
    )
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}

/// Decide what replies say about the app's send to this session. This is the one
/// place that decides it.
///
/// This module refusing sends to the session itself (`module_refuses`) wins: the
/// app may not send, whatever the runner grants. Otherwise the contract's
/// `HeadMeta::sender_grant` reads the head against the runner's `role.describe`.
/// This module reads the head as itself, and it's the sender the app's messages go
/// through, so the head's `sender` is the app's grant. A missing `sender` means no
/// grant only when the runner declares the `head_sender` group. Without the
/// group, an older runner's silence is unknown.
///
/// `describe` is `None` when the runner's `role.describe` couldn't be read. That
/// leaves no group to read, so a missing `sender` stays unknown, never "no grant".
///
/// A granted sender gains `promote: true` when the app may offer "Send now" for a
/// queued message (`session.promote_send`): the runner's description for this
/// session declares `send_promote`, and the grant includes `steer`, which
/// promotion needs. The contract's description check already refuses
/// `send_promote` without the `steer` group. Without the member the app offers
/// no such button, so a chat whose runner can't move a message never shows one.
pub(crate) fn send_grant(
    head: &cortexkit_role_llm_runner::read::HeadMeta,
    describe: Option<&RoleDescribe>,
    module_refuses: bool,
) -> SendGrant {
    if module_refuses {
        return SendGrant::MayNotSend;
    }
    let no_groups = RoleDescribe::default();
    match head.sender_grant(describe.unwrap_or(&no_groups)) {
        SenderGrant::Granted(sender) => match serde_json::to_value(sender) {
            Ok(Value::Object(mut sender)) => {
                let steers = sender
                    .get("modes")
                    .and_then(Value::as_array)
                    .is_some_and(|modes| modes.iter().any(|mode| mode == "steer"));
                let promotes = describe.is_some_and(|describe| {
                    describe.declares(cortexkit_role_llm_runner::capabilities::SEND_PROMOTE)
                });
                if steers && promotes {
                    sender.insert("promote".into(), Value::Bool(true));
                }
                SendGrant::Granted(sender)
            }
            _ => SendGrant::Unknown,
        },
        SenderGrant::NoGrant => SendGrant::MayNotSend,
        // `SenderGrant::Unknown`, and any outcome a later contract adds.
        _ => SendGrant::Unknown,
    }
}

/// A runner's `session.head`, decoded and checked. The contract rejects partial
/// snapshots, rather than filling in missing counters or times from a previous
/// read. That includes the log identity, which must fit its 1 to 128-byte bound.
/// The name the apps read a reply method by ([`occipital_app_reader::reply_method`]).
/// A method a later contract adds reads as unknown.
fn reply_method_name(
    method: cortexkit_role_llm_runner::reply_method::ReplyMethod,
) -> Option<&'static str> {
    use cortexkit_role_llm_runner::reply_method::ReplyMethod;
    use occipital_app_reader::reply_method::{SAY, TEXT};
    match method {
        ReplyMethod::Say => Some(SAY),
        ReplyMethod::Text => Some(TEXT),
        _ => None,
    }
}

fn head_meta(value: &Value) -> Result<cortexkit_role_llm_runner::read::HeadMeta, ReadError> {
    let meta: cortexkit_role_llm_runner::read::HeadMeta =
        serde_json::from_value(without_malformed_facts(value).into_owned())
            .map_err(|error| invalid(error.to_string()))?;
    if !meta.snapshot_consistent() {
        // The members the contract's check weighs against each other, so the log
        // says which of them the runner got wrong.
        return Err(invalid(format!(
            "session.head has an inconsistent snapshot: incarnation of {} bytes, updated_at {:?}, \
             first_ordinal {:?}, last_ordinal {:?}, cut {}, head {}, last_run_state {}, \
             reasoning_pruned {}, last_run_rich_ui {}, last_run_reply_method {}, \
             last_run_spend_limit {}",
            meta.incarnation.len(),
            meta.updated_at,
            meta.first_ordinal,
            meta.last_ordinal,
            meta.cut.is_some(),
            meta.head.is_some(),
            meta.last_run_state.is_some(),
            meta.reasoning_pruned.is_some(),
            meta.last_run_rich_ui.is_some(),
            meta.last_run_reply_method.is_some(),
            meta.last_run_spend_limit.is_some(),
        )));
    }
    Ok(meta)
}

/// `head` without the facts that can't be read: the last run's `awaits` when it
/// doesn't decode, such as an `attempt` of 0 or an overlong message, its spend
/// limit when it doesn't decode or names a scope or period the apps aren't
/// told of, and a fallback round the
/// contract's check refuses, such as an `idle` round without its deadline or
/// one naming the same model twice.
/// The contract reads an absent wait as no information, an absent spend limit
/// leaves a plain pause, and an absent round only hides the apps' fallback
/// indicator, so a malformed one costs only itself, never the whole head: the
/// chat still reads and still takes sends.
pub(crate) fn without_malformed_facts(head: &Value) -> std::borrow::Cow<'_, Value> {
    let wait = &head["last_run_state"]["awaits"];
    let wait_reads = wait.is_null()
        || serde_json::from_value::<cortexkit_role_llm_runner::awaits::RunAwaits>(wait.clone())
            .is_ok();
    let limit = &head["last_run_spend_limit"];
    let limit_reads = limit.is_null()
        || serde_json::from_value::<cortexkit_role_budget::SpendLimitReached>(limit.clone())
            .is_ok_and(|reached| {
                use cortexkit_role_budget::{Period, Scope};
                matches!(
                    reached.limit.scope,
                    Scope::Alfonso | Scope::Project | Scope::Overall | Scope::SignIn
                ) && matches!(reached.limit.period, Period::Day | Period::Month)
            });
    let fallback = &head["fallback"];
    let fallback_reads = fallback.is_null()
        || serde_json::from_value::<cortexkit_role_llm_runner::read::HeadFallback>(
            fallback.clone(),
        )
        .is_ok_and(|round| round.check().is_ok());
    if wait_reads && limit_reads && fallback_reads {
        return std::borrow::Cow::Borrowed(head);
    }
    let mut head = head.clone();
    if !wait_reads {
        tracing::debug!("a runner's last-run wait didn't decode; it is left out");
        if let Some(run) = head
            .get_mut("last_run_state")
            .and_then(Value::as_object_mut)
        {
            run.remove("awaits");
        }
    }
    if !limit_reads {
        tracing::debug!("a runner's last-run spend limit didn't decode; it is left out");
        if let Some(head) = head.as_object_mut() {
            head.remove("last_run_spend_limit");
        }
    }
    if !fallback_reads {
        tracing::debug!("a runner's fallback round failed the contract's check; it is left out");
        if let Some(head) = head.as_object_mut() {
            head.remove("fallback");
        }
    }
    std::borrow::Cow::Owned(head)
}

/// A paused run's spend limit as the apps read it: which limit (`scope`, and
/// `id`, the agent, project or sign-in it covers, absent for the overall
/// one), its `period`, the limit and what was spent in US nanodollars, when it
/// resets, and `cardId` while the person's approval card for it is open. Its
/// `reason` is there when the Spending Tracker gave one, unchanged: with
/// `totals_unsynced` the other computers' spending can't be read, so the limit
/// may not have been reached at all.
fn spend_limit_value(reached: &cortexkit_role_budget::SpendLimitReached) -> Value {
    let limit = &reached.limit;
    let mut value = json!({
        "scope": limit.scope.as_str(),
        "period": limit.period.as_str(),
        "limitNanos": limit.limit_nanos,
        "spentNanos": limit.spent_nanos,
        "resetsAtMs": limit.resets_at_ms,
    });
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

/// The fallback round in force as the apps read it: the plan's model
/// (`requested`) and the one answering now (`answered`), when the refusal that
/// started it was recorded (`sinceMs`), what ends it (`until`: `idle`, with its
/// deadline `untilMs`, or `probe`; a value this build doesn't know is passed
/// on as written), the replies left on the fallback model when the runner
/// knows (`remainingReplies`), and the provider's refusal `category`, as a
/// reply's `modelFallback` note carries it. The round has passed the
/// contract's check ([`without_malformed_facts`]).
fn fallback_value(round: &cortexkit_role_llm_runner::read::HeadFallback) -> Value {
    let mut value = json!({
        "requested": round.requested,
        "answered": round.answered,
        "sinceMs": round.since_ms,
        "until": round.until,
    });
    if let Some(at) = round.until_ms {
        value["untilMs"] = json!(at);
    }
    if let Some(category) = &round.category {
        value["category"] = json!(category);
    }
    if let Some(left) = round.remaining_replies {
        value["remainingReplies"] = json!(left);
    }
    value
}

fn activity_for(state: Option<&str>) -> Option<&'static str> {
    // The runner contract's own run states (`RunState` in the llm-runner role
    // crate): a running or paused run keeps the chat busy, and every state the
    // crate calls terminal leaves it idle, including a run that ended at its
    // step limit, its token budget or the context ceiling. A state the crate
    // doesn't know says nothing.
    match cortexkit_role_llm_runner::run::RunState::parse(state?) {
        cortexkit_role_llm_runner::run::RunState::Active
        | cortexkit_role_llm_runner::run::RunState::Paused => Some("busy"),
        state if state.is_terminal() => Some("idle"),
        _ => None,
    }
}
fn invalid(message: impl Into<String>) -> ReadError {
    ReadError::new("invalid_provider_reply", message)
}
/// A runner-contract value as JSON. These types always serialize; a failure is
/// answered as an error rather than a panic all the same.
fn json_of(value: &impl Serialize) -> Result<Value, ReadError> {
    serde_json::to_value(value).map_err(|error| {
        ReadError::new("internal", format!("cannot encode a runner value: {error}"))
    })
}
/// The head's next-send model in the apps' spelling: `{provider, model,
/// variant?, defaultVariant?}`. `defaultVariant` is the reasoning effort the
/// runner sends when no variant is chosen, for the apps to label ("xhigh
/// (default)"); it's kept apart from `variant` so an app that sends the
/// selection back never pins the vendor's default as a choice.
fn app_model(model: &cortexkit_role_llm_runner::read::HeadModel) -> Result<Value, ReadError> {
    let mut value = json_of(model)?;
    if let Some(fields) = value.as_object_mut() {
        if let Some(default) = fields.remove("default_variant") {
            fields.insert("defaultVariant".into(), default);
        }
    }
    Ok(value)
}
fn unstable() -> ReadError {
    ReadError::new(
        "observation_unstable",
        "Broca history changed during session.read",
    )
}
fn expired() -> ReadError {
    ReadError::new("cursor_expired", "Broca transcript anchor no longer exists")
}

#[cfg(test)]
pub(crate) mod tests;
