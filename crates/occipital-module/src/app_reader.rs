//! App-facing reads share the page logic, but authorize from daemon route stamps.

pub mod broca;
pub mod chat_list;
pub mod display_hub;
mod message_tool;
mod observe;
pub mod resolve;
mod route;
pub mod send;
pub mod send_queue;
pub mod send_retry;
pub mod send_store;
pub mod send_words;
pub mod switches;
pub mod uploads;

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use occipital_app_reader::{
    display::DisplayReadRequest,
    page::PageRequest,
    source::{ReadError, TranscriptReader, TranscriptSource},
    watches::{OpenRefusal, WatchRegistry, WatchRoute},
};
use serde_json::Value;
use subc_client_rs::{HandlerOutcome, RequestCtx};
use subc_protocol::{manifest::*, Principal, RouteTarget};

/// Taking a lock a panicked holder left behind. These mutexes guard caches and
/// bookkeeping that later requests read again, so one request that panicked
/// must not turn every later request on the same session into a panic too.
pub(crate) trait Guard<T> {
    fn guard(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> Guard<T> for std::sync::Mutex<T> {
    fn guard(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub const TRANSCRIPT_PAGE: &str = "session.transcript_page";
pub const TRANSCRIPT_WATCH: &str = "session.transcript_watch";
pub const DISPLAY_READ: &str = "session.display_read";
pub const DISPLAY_WATCH: &str = "session.display_watch";
pub const DETAILS: &str = occipital_app_reader::details::OPERATION;
/// An image in the chat: its thumbnail or its original bytes (`crate::media`).
pub const MEDIA: &str = crate::media::OPERATION;
/// The system text and tools the session's model is given (`crate::request_context`).
pub const REQUEST_CONTEXT: &str = crate::request_context::OPERATION;
pub const METHODS: [&str; 7] = [
    TRANSCRIPT_PAGE,
    TRANSCRIPT_WATCH,
    DISPLAY_READ,
    DISPLAY_WATCH,
    DETAILS,
    MEDIA,
    REQUEST_CONTEXT,
];
/// The apps' send keeps prefrontal's operation name, so the apps change only the module
/// they address.
pub const SEND: &str = occipital_app_reader::send::OPERATION;
/// The apps' Stop for the session's running turn (`send::stop`).
pub const STOP: &str = send::stop::OPERATION;
/// The apps' Stop everything: the turn, and what the session's tools run (`send::stop_all`).
pub const STOP_ALL: &str = send::stop_all::OPERATION;
/// The apps' "Send now": a waiting message into the running turn (`send::promote`).
pub const PROMOTE: &str = send::promote::OPERATION;
/// The person takes messages back that wait or weren't delivered (`send::take_back`).
pub const TAKE_BACK: &str = send::take_back::OPERATION;

/// The tool display reads (`crate::display::app`): views by pin, templates by
/// digest, a session's records, a call's detail and its declared reads, and
/// the watch saying when to read records again; and the names models are
/// shown by (`crate::display::model_names`). They are reads like the
/// transcript's, admitted the same way.
pub const DISPLAY_METHODS: [&str; 7] = [
    crate::display::app::VIEWS,
    crate::display::app::TEMPLATE,
    crate::display::app::RECORDS,
    crate::display::app::DETAIL,
    crate::display::app::view_read::OPERATION,
    crate::display::app::RECORDS_WATCH,
    crate::display::model_names::OPERATION,
];

/// The notices that rode a session's tool calls (`crate::notices`), the
/// watch saying when one arrives, and the wake records of a session's
/// messages (`crate::notices::wakes`). They are reads, so [`admit`] lets in
/// the same callers as the transcript reads, the desktop app included.
pub const NOTICE_METHODS: [&str; 3] = [
    crate::notices::READ,
    crate::notices::WATCH,
    crate::notices::wakes::READ,
];

pub fn operations() -> Vec<ManagementOperation> {
    METHODS
        .into_iter()
        .chain(DISPLAY_METHODS)
        .chain(NOTICE_METHODS)
        .chain(chat_list::METHODS)
        .chain([crate::commands::LIST, crate::commands::PREVIEW])
        .chain(crate::removal::METHODS)
        .map(|name| ManagementOperation {
            name: name.into(),
            kind: ManagementOperationKind::Query,
            description: None,
        })
        .chain(
            [
                SEND,
                STOP,
                STOP_ALL,
                PROMOTE,
                TAKE_BACK,
                crate::commands::RUN,
            ]
            .map(|name| ManagementOperation {
                name: name.into(),
                kind: ManagementOperationKind::Mutate,
                description: None,
            }),
        )
        .chain(uploads::operations())
        .map(|operation| ManagementOperation {
            description: described(&operation.name),
            ..operation
        })
        .collect()
}

/// The operations other modules call, which no app may: each names its caller in
/// [`admit`].
pub fn module_operations() -> Vec<ManagementOperation> {
    vec![ManagementOperation {
        name: crate::removal::FORGET.into(),
        kind: ManagementOperationKind::Mutate,
        description: Some("Deletes what is kept here of chats that are deleted.".into()),
    }]
}

/// What the operation does for the person, from [`crate::operation_words`].
fn described(name: &str) -> Option<String> {
    crate::operation_words::GROUPS
        .iter()
        .flat_map(|group| group.operations)
        .find(|(operation, ..)| *operation == name)
        .map(|(_, _, description)| (*description).to_owned())
}

pub fn operation_delivery() -> BTreeMap<String, OperationDelivery> {
    [
        TRANSCRIPT_WATCH,
        DISPLAY_WATCH,
        crate::display::app::RECORDS_WATCH,
        crate::notices::WATCH,
        chat_list::WATCH,
    ]
    .into_iter()
    .map(|name| (name.into(), OperationDelivery::WATCH))
    .collect()
}

/// Where `upload.begin` sends a file the app wants in the prompt, from what
/// this module already holds about the session. It never asks the runner: a
/// busy runner would hold up the begin, and an answer it can't give in time
/// isn't a no. The send checks again before it copies the file (see
/// `send::prompt_content`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptAnswer {
    /// The runner takes files, and its model isn't known to refuse this type.
    Fits(PromptFit),
    /// The runner takes no files, or its model refuses this type: the folder.
    Refused,
    /// Nothing is held for the session yet. The file stays headed for the
    /// prompt, and the send decides.
    Unknown,
}

/// What a session's prompt takes, for a file going into it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptFit {
    /// The runner stores a message of files with no text (the runner contract's
    /// `media_only_send` group).
    pub media_only: bool,
    /// The largest image file the model takes, in bytes as uploaded, and the
    /// longest side of one image in pixels, when the runner reports them.
    pub max_image_bytes: Option<u64>,
    pub max_image_dimension: Option<u64>,
}

pub type RouteBinding = (
    Option<Principal>,
    RouteTarget,
    Option<subc_protocol::scope::ScopeStamp>,
    Option<subc_protocol::BindIdentity>,
    Option<subc_protocol::peer::OperatorApp>,
);

/// Caller identity comes from daemon route metadata, never request parameters.
#[derive(Debug, PartialEq, Eq)]
pub enum Caller {
    /// An admitted local operator, not a paired device with an upload fingerprint.
    Operator,
    Device {
        class: String,
        fingerprint: String,
    },
}

/// The key the desktop's sends and uploads are bound to when the daemon stamps
/// it as the operator app. There is one desktop app per computer, and its
/// uploads must survive the app restarting, so the key is fixed rather than
/// taken from the running process.
pub(crate) const DESKTOP_FINGERPRINT: &str = "de5c0000000000000000000000000001";

pub fn admit(binding: Option<&RouteBinding>, method: &str) -> Result<Caller, ReadError> {
    if method == crate::removal::FORGET {
        return match binding {
            Some((
                Some(Principal::Reserved { module_id: caller }),
                RouteTarget::ManagementSurface { module_id },
                None,
                ..,
            )) if caller == broca::PREFRONTAL && module_id == crate::MODULE_ID => {
                Ok(Caller::Operator)
            }
            _ => Err(admission_refusal(binding, method)),
        };
    }
    if let Some(caller) = admit_principal(binding) {
        return Ok(caller);
    }
    // The daemon's operator-app stamp admits the verified desktop app to what a
    // paired phone may do: the reads, sends, Stop, Stop everything, Send now,
    // uploads and commands. A plain local caller without it gets nothing: the
    // daemon can't tell it from any other program on this computer.
    let desktop_app = binding.is_some_and(|(_, target, _, _, operator_app)| {
        matches!(target, RouteTarget::ManagementSurface { module_id } if module_id == crate::MODULE_ID)
            && operator_app.as_ref().is_some_and(|app| app.app == "alfonso-desktop")
    });
    // Commands, the run included, are the person's own actions from the app,
    // which the signed desktop may take; their module confirms what needs it.
    // A project removal's preview and status are the desktop's too: the
    // removal itself is confirmed on the person's device by Agents and
    // Projects, and Chat Views acts only on its receipt.
    if desktop_app
        && (METHODS.contains(&method)
            || DISPLAY_METHODS.contains(&method)
            || NOTICE_METHODS.contains(&method)
            || chat_list::METHODS.contains(&method)
            || crate::commands::METHODS.contains(&method)
            || crate::removal::METHODS.contains(&method))
    {
        return Ok(Caller::Operator);
    }
    if desktop_app
        && ([SEND, STOP, STOP_ALL, PROMOTE, TAKE_BACK].contains(&method)
            || uploads::METHODS.contains(&method))
    {
        return Ok(Caller::Device {
            class: "desktop".into(),
            fingerprint: DESKTOP_FINGERPRINT.into(),
        });
    }
    Err(admission_refusal(binding, method))
}

/// What a command's module is told about the app that asked, from the route's
/// daemon facts alone: the desktop the daemon stamps as the operator app, or a
/// paired device through Callosum, with its fingerprint. Any other route,
/// including Callosum's without a device, gets no commands.
pub(crate) fn command_caller(
    binding: Option<&RouteBinding>,
) -> Option<cortexkit_role_user_commands::Caller> {
    use cortexkit_role_user_commands::Caller as Facts;
    let (principal, target, scope, identity, operator_app) = binding?;
    let own_surface = matches!(target, RouteTarget::ManagementSurface { module_id } if module_id == crate::MODULE_ID);
    if !own_surface || scope.is_some() {
        return None;
    }
    if operator_app
        .as_ref()
        .is_some_and(|app| app.app == "alfonso-desktop")
    {
        return Some(Facts::new("desktop", "operator_app"));
    }
    match principal {
        Some(Principal::Reserved { module_id }) if module_id == "callosum" => {
            let (class, fingerprint) = identity
                .as_ref()?
                .harness
                .strip_prefix("fed-")?
                .split_once(':')?;
            if !APP_DEVICE_CLASSES.contains(&class)
                || fingerprint.is_empty()
                || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            // A paired app (the desktop on another computer) is admitted as
            // the phone is, but through its own pairing.
            let admission = if class == "app" {
                "paired_app"
            } else {
                "phone"
            };
            let mut facts = Facts::new(class, admission);
            facts.device = Some(fingerprint.to_owned());
            Some(facts)
        }
        _ => None,
    }
}

/// The device classes Callosum stamps for a person's own app: the phone, the
/// phone simulator (whose grants Callosum keeps to reads), and `app`, a client
/// that only calls, such as the desktop reaching this computer from another
/// one.
const APP_DEVICE_CLASSES: [&str; 3] = ["phone", "sim", "app"];

/// Who a route's watch serves, as its log lines name it: `desktop` for the
/// signed desktop, the device class and the first 8 digits of its pairing
/// fingerprint for an app Callosum relays (`phone:baa6a4f7`, `sim:…`,
/// `app:…`), and `unknown` for anything else.
/// The app owners read a watch's end line to tell which device it served.
pub(crate) fn watch_caller(binding: Option<&RouteBinding>) -> String {
    if binding.is_some_and(|(_, _, _, _, app)| {
        app.as_ref().is_some_and(|app| app.app == "alfonso-desktop")
    }) {
        return "desktop".into();
    }
    match admit_principal(binding) {
        Some(Caller::Device { class, fingerprint }) => {
            let short: String = fingerprint.chars().take(8).collect();
            format!("{class}:{short}")
        }
        Some(Caller::Operator) | None => "unknown".into(),
    }
}

/// The admission a route's principal earns on its own, whichever method it calls.
fn admit_principal(binding: Option<&RouteBinding>) -> Option<Caller> {
    if let Some((Some(Principal::Reserved { module_id }), target, None, identity, _)) = binding {
        if module_id == "callosum"
            && matches!(target, RouteTarget::ManagementSurface { module_id } if module_id == crate::MODULE_ID)
        {
            if let Some((class, fingerprint)) = identity
                .as_ref()
                .and_then(|identity| identity.harness.strip_prefix("fed-"))
                .and_then(|label| label.split_once(':'))
                .filter(|(class, fingerprint)| !class.is_empty() && !fingerprint.is_empty())
            {
                // Only a device that is the person's own app may read and send
                // in their name. A paired computer relays its agents and modules,
                // not the person, so it is refused even where Callosum's profile
                // exposes these operations to it; so is a class Callosum couldn't
                // name.
                if !APP_DEVICE_CLASSES.contains(&class) {
                    return None;
                }
                return Some(Caller::Device {
                    class: class.into(),
                    fingerprint: fingerprint.into(),
                });
            }
            return None;
        }
    }
    None
}

/// The refusal of a route admission turned away. A plain local caller on this
/// module's own surface without the desktop's stamp (no stamp, or another
/// app's) is told so by its own code,
/// the one prefrontal uses for the same case: it is most likely a desktop build
/// the person hasn't trusted yet (`ck app trust`), which the desktop shows as
/// such. Every other route keeps `carrier_op_not_permitted`.
fn admission_refusal(binding: Option<&RouteBinding>, method: &str) -> ReadError {
    let untrusted_local = binding.is_some_and(|(principal, target, scope, _, operator_app)| {
        matches!(principal, Some(Principal::Direct))
            && matches!(target, RouteTarget::ManagementSurface { module_id } if module_id == crate::MODULE_ID)
            && scope.is_none()
            && !operator_app
                .as_ref()
                .is_some_and(|app| app.app == "alfonso-desktop")
    });
    if untrusted_local {
        return ReadError::new(
            "operator_carrier_required",
            format!(
                "{method} is admitted only for the desktop app the daemon trusts; trust this build with `ck app trust`"
            ),
        );
    }
    ReadError::new(
        "carrier_op_not_permitted",
        format!(
            "principal {:?} is not permitted to call {method}",
            binding.and_then(|b| b.0.as_ref())
        ),
    )
}

/// Resolution is deliberately separate from authorization: refused callers never reach a source.
#[async_trait]
pub trait SourceResolver: Send + Sync {
    /// Check the session's placement, found as [`SourceResolver::resolve`] finds it
    /// (`harness` names a session of that harness, whatever runner hosts it; without
    /// it the session is a Broca one), without opening a transcript route: for a
    /// read served from what Occipital already holds, and before replaying a kept
    /// send receipt.
    async fn validate_session(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<(), ReadError> {
        Ok(())
    }

    /// Validate placement before reading buffered live text, and select the runner that published it.
    async fn display_runner(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<String, ReadError> {
        self.validate_session(session, harness).await?;
        Ok("broca".into())
    }

    async fn resolve(
        &self,
        session: &str,
        harness: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError>;

    /// The session's project root, from its Entorhinal binding and never from the
    /// caller, for placing uploads. `harness` names a session of that harness, whatever
    /// runner hosts it; without it the session is a Broca one. A session held on another
    /// machine is refused `session_on_other_machine`. A quick session, which no
    /// agent owns, has a folder of its own, which prefrontal names. `None` for any
    /// other session Entorhinal has no record of: its files go only into the prompt.
    async fn project_root(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<Option<PathBuf>, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no session resolver is configured for uploads",
        ))
    }

    /// The sessions this chat went on from when its agent changed its harness.
    /// None for a chat no agent owns.
    async fn chats_before(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<Vec<String>, ReadError> {
        Ok(Vec::new())
    }

    /// The runner's `session.media_read` answer for an image or file `sha256`
    /// that the session's history references, as the runner contract serves it:
    /// `{data?, size, mime}`, with up to `length` bytes from `offset` in base64.
    async fn media_read(
        &self,
        _session: &str,
        _harness: Option<&str>,
        _sha256: &str,
        _offset: u64,
        _length: u64,
    ) -> Result<Value, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for media reads",
        ))
    }

    /// The thumbnail read for `artifact`, a picture or video that message
    /// `message_id` of the session sends with `say`, from prefrontal's copy
    /// ([`crate::media::artifact_thumb`]).
    async fn artifact_thumb(
        &self,
        _session: &str,
        _harness: Option<&str>,
        _message_id: &str,
        _artifact: &str,
        _thumbs: &crate::media::Thumbs,
    ) -> Result<Value, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for media reads",
        ))
    }

    /// The tool part of call `call_key` in message `message_id` of the
    /// session, from an exact read of that message, which the runner admits
    /// only for a reader of the chat. `not_found` when the message holds no
    /// such call.
    async fn call_part(
        &self,
        _session: &str,
        _harness: Option<&str>,
        _message_id: &str,
        _call_key: &str,
    ) -> Result<Value, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for reading a call",
        ))
    }

    /// The system text and tools of the plan in force on the session, from its
    /// runner's `session.plan_view`, checked against the contract's closed type.
    async fn plan_view(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<cortexkit_role_llm_runner::plan_view::PlanView, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for plan views",
        ))
    }

    /// The tool the session's agent talks to the person through, when its plan
    /// gives it one (`message_tool`). A plan the runner can't serve gives none.
    async fn message_tool(&self, session: &str, harness: Option<&str>) -> Option<&'static str> {
        let view = self.plan_view(session, harness).await.ok()?;
        message_tool::from_plan(&view).tool
    }

    /// Whether a file of type `mime` can go into the session's prompt, from what
    /// is already held about its runner (the runner contract's `attachments`
    /// group) and its model, never from a runner call (see [`PromptAnswer`]).
    /// Without a resolver that can tell, the file goes to the project folder.
    async fn prompt_answer(
        &self,
        _session: &str,
        _harness: Option<&str>,
        _mime: &str,
    ) -> Result<PromptAnswer, ReadError> {
        Ok(PromptAnswer::Refused)
    }

    async fn watch(
        &self,
        session: &str,
        harness: Option<&str>,
        _: Arc<display_hub::DisplayHub>,
    ) -> Result<SourceWatch, ReadError> {
        Ok(SourceWatch {
            source: self.resolve(session, harness).await?,
            display: None,
            lease: None,
            live: None,
        })
    }

    /// The session's source for the chat list, which follows its live events by
    /// itself (`chat_list`).
    async fn list_source(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<Arc<broca::BrocaSource>, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for chat lists",
        ))
    }

    /// File every call of the session `chat` names under it in `store`,
    /// so that its records are known to be that chat's, for the move of its
    /// agent. `named` keeps how far that got.
    async fn name_calls(
        &self,
        _chat: &broca::Address,
        _oldest: i64,
        _named: &mut broca::NamedCalls,
        _store: &Arc<crate::display::store::DisplayStore>,
    ) -> Result<(), ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for reading a chat's calls",
        ))
    }

    /// The runner hosting the app's session, and the session as that runner
    /// keys it, resolved as a read resolves it. Tool display reads key calls
    /// this way.
    async fn reference(
        &self,
        _session: &str,
        _harness: Option<&str>,
    ) -> Result<resolve::SessionRef, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no session resolver is configured for tool display reads",
        ))
    }
}

/// The lease keeps the source subscription active until the device watch ends.
#[derive(Default)]
pub struct SourceWatch {
    pub display: Option<Arc<display_hub::RunnerDisplay>>,
    pub source: Option<Arc<dyn TranscriptSource>>,
    pub lease: Option<Box<dyn Send>>,
    /// Feed loss ends the device watch so its next subscription can attach afresh.
    pub live: Option<tokio::sync::watch::Receiver<bool>>,
}

struct UnwiredResolver;

#[async_trait]
impl SourceResolver for UnwiredResolver {
    async fn resolve(
        &self,
        _: &str,
        _: Option<&str>,
    ) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        Ok(None)
    }
}

struct UnwiredTargets;

#[async_trait]
impl send::SendTargets for UnwiredTargets {
    async fn open(&self, _: &str, _: Option<&str>) -> Result<Arc<dyn send::SendTarget>, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no runner connection is configured for app sends",
        ))
    }
}

pub struct AppReader {
    resolver: Arc<dyn SourceResolver>,
    reader: TranscriptReader,
    pub display: Arc<display_hub::DisplayHub>,
    chats: chat_list::Chats,
    pub watches: Arc<WatchRegistry>,
    pub sends: Arc<send::Sender>,
    /// Absent when the module's store could not be opened: uploads are then refused.
    pub uploads: Option<Arc<uploads::Uploads>>,
    /// The thumbnails `session.media` has made.
    thumbs: crate::media::Thumbs,
    /// The tool display reads, once the display store is open; refused until then.
    tool_display: std::sync::OnceLock<Arc<crate::display::app::ToolDisplay>>,
    /// The model names, once the module can call other modules; refused until
    /// then.
    model_names: std::sync::OnceLock<Arc<crate::display::model_names::ModelNames>>,
    commands: std::sync::OnceLock<Arc<crate::commands::Commands>>,
    /// The notices that rode sessions' calls, once their file is open;
    /// refused until then.
    notices: std::sync::OnceLock<Arc<crate::notices::Notices>>,
    /// A project removal's part here, once its files and the daemon are
    /// reachable; refused until then.
    removal: std::sync::OnceLock<Arc<crate::removal::Removal>>,
}

/// What a message to the session `head` describes may carry, as its details
/// report it (`crate::display::model_names::attachment_limits`).
async fn attachment_limits(
    names: Option<&Arc<crate::display::model_names::ModelNames>>,
    head: &occipital_app_reader::source::Head,
) -> crate::display::model_names::AttachmentLimits {
    crate::display::model_names::attachment_limits(
        names,
        head.model.as_ref(),
        head.input.max_image_bytes,
        head.input.max_image_dimension,
    )
    .await
}

impl Default for AppReader {
    fn default() -> Self {
        Self::new(Arc::new(UnwiredResolver))
    }
}

impl AppReader {
    pub(crate) fn resolver(&self) -> &Arc<dyn SourceResolver> {
        &self.resolver
    }

    pub fn new(resolver: Arc<dyn SourceResolver>) -> Self {
        Self::with_sender(
            resolver,
            Arc::new(send::Sender::new(Arc::new(UnwiredTargets), None)),
        )
    }

    pub fn with_sender(resolver: Arc<dyn SourceResolver>, sends: Arc<send::Sender>) -> Self {
        Self {
            resolver,
            reader: TranscriptReader::default(),
            display: Arc::default(),
            chats: chat_list::Chats::default(),
            watches: Arc::default(),
            sends,
            uploads: None,
            thumbs: crate::media::Thumbs::default(),
            tool_display: std::sync::OnceLock::new(),
            model_names: std::sync::OnceLock::new(),
            commands: std::sync::OnceLock::new(),
            notices: std::sync::OnceLock::new(),
            removal: std::sync::OnceLock::new(),
        }
    }

    /// Serve a project removal's preview and status from `removal`, once its
    /// files are open.
    pub fn set_removal(&self, removal: Arc<crate::removal::Removal>) {
        if self.removal.set(removal).is_err() {
            tracing::warn!("project removal was set twice; the first stays");
        }
    }

    /// Serve `session.notices` and its watch from `notices`. The notices file
    /// opens after the reader is built, so this is set later, once.
    pub fn set_notices(&self, notices: Arc<crate::notices::Notices>) {
        let _ = self.notices.set(notices);
    }

    /// Whether a module serves a notice view, and its data schema when it
    /// does, from the views kept beside the tool views: what a notice record
    /// joins on. None before the display files are open, so no notice record
    /// joins until then and its row draws the folded notice.
    fn notice_views(&self) -> Option<crate::notices::notice_records::ServesView> {
        let display = self.tool_display.get()?.clone();
        Some(Arc::new(move |writer: &str, key: &str| {
            display.serves_notice_view(writer, key)
        }))
    }

    pub(crate) fn notices(&self) -> Result<&Arc<crate::notices::Notices>, ReadError> {
        self.notices.get().ok_or_else(|| {
            ReadError::new(
                "provider_unavailable",
                "notices are unavailable: the notices file isn't open",
            )
            .with_detail(serde_json::json!({"retryable": true}))
        })
    }

    /// Serve `display.model_names` from `names`, once, and hold sends to the
    /// attachment limits it reads.
    pub fn set_model_names(&self, names: Arc<crate::display::model_names::ModelNames>) {
        self.sends.set_model_names(names.clone());
        let _ = self.model_names.set(names);
    }

    /// Serve the tool display reads from `tool`. The display store opens
    /// after the reader is built, so this is set later, once.
    pub fn set_tool_display(&self, tool: Arc<crate::display::app::ToolDisplay>) {
        self.forget_simple_rows_on_writes(&tool);
        let _ = self.tool_display.set(tool);
    }

    /// A record written for a call drops the kept Simple rows that draw it,
    /// so a `say` whose record arrived after its row was kept is read again
    /// with its reply, quote and media. Missed news drops every chat's rows.
    fn forget_simple_rows_on_writes(&self, tool: &crate::display::app::ToolDisplay) {
        use tokio::sync::broadcast::error::RecvError;
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut hints = tool.hints().subscribe();
        let tails = self.reader.simple_tails();
        runtime.spawn(async move {
            loop {
                match hints.recv().await {
                    Ok(crate::display::app::Hint::Write { call_key, .. }) => {
                        tails.forget_call(&call_key);
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => tails.forget_all(),
                    Err(RecvError::Closed) => return,
                }
            }
        });
    }

    fn tool_display(&self) -> Result<&Arc<crate::display::app::ToolDisplay>, ReadError> {
        self.tool_display.get().ok_or_else(|| {
            ReadError::new(
                "provider_unavailable",
                "tool display data is unavailable: the display store isn't open",
            )
            .with_detail(serde_json::json!({"retryable": true}))
        })
    }

    /// A tool display read: views and templates need no session; records and
    /// a detail are read for the session the app names, resolved as a
    /// transcript read resolves it.
    async fn tool_display_read(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        // Model names need no display store.
        if method == crate::display::model_names::OPERATION {
            let names = self.model_names.get().ok_or_else(|| {
                ReadError::new(
                    "provider_unavailable",
                    "model names are unavailable: this module can't reach the daemon",
                )
            })?;
            return names.answer(&params).await;
        }
        let tool = self.tool_display()?;
        match method {
            crate::display::app::VIEWS => tool.views(&params).await,
            crate::display::app::TEMPLATE => tool.template(&params).await,
            crate::display::app::view_read::OPERATION => {
                let reference = self.session_reference(&params).await?;
                let text = |field: &'static str| {
                    params[field]
                        .as_str()
                        .filter(|text| !text.is_empty() && text.len() <= 256)
                        .ok_or_else(|| {
                            ReadError::new(
                                "invalid_params",
                                format!("{field} is missing or malformed"),
                            )
                            .with_detail(serde_json::json!({ "field": field }))
                        })
                };
                let (call_key, read, message_id) =
                    (text("callKey")?, text("read")?, text("messageId")?);
                let session = text("session")?;
                let harness = occipital_app_reader::page::optional_transcript_harness(&params)
                    .map_err(|error| ReadError::new(error.code, error.message))?;
                // A runner serves a message whole only once each of its calls
                // has answered; until then the read is retried, as one whose
                // provider didn't answer is.
                let part = observe::step(
                    "exact read",
                    self.resolver
                        .call_part(session, harness, message_id, call_key),
                )
                .await
                .map_err(|error| match error.code {
                    "full_content_unavailable" => ReadError::new(
                        "read_unavailable",
                        "the call hasn't answered yet, so its message can't be read whole",
                    )
                    .with_detail(serde_json::json!({ "retryable": true })),
                    _ => error,
                })?;
                observe::step(
                    "provider read",
                    tool.view_read(&reference.runner, &reference.session, call_key, read, part),
                )
                .await
            }
            _ => {
                let reference = self.session_reference(&params).await?;
                if method == crate::display::app::RECORDS {
                    tool.records(&reference.runner, &reference.session, &params)
                        .await
                } else {
                    tool.detail(&reference.runner, &reference.session, &params)
                        .await
                }
            }
        }
    }

    /// The runner and runner-side session for a request's `session` and
    /// optional `harness`.
    async fn session_reference(&self, params: &Value) -> Result<resolve::SessionRef, ReadError> {
        let session = params["session"]
            .as_str()
            .filter(|session| !session.is_empty())
            .ok_or_else(|| {
                ReadError::new("invalid_params", "session is missing or malformed")
                    .with_detail(serde_json::json!({"field": "session"}))
            })?;
        let harness = occipital_app_reader::page::optional_transcript_harness(params)
            .map_err(|error| ReadError::new(error.code, error.message))?;
        observe::step("resolution", self.resolver.reference(session, harness)).await
    }

    pub fn set_commands(&self, commands: Arc<crate::commands::Commands>) {
        if self.commands.set(commands).is_err() {
            tracing::warn!("commands were set twice; the first stays");
        }
    }

    /// One of the person's commands (`crate::commands`), for the app on
    /// `binding`, whose verified facts its module is told.
    async fn command(
        &self,
        binding: Option<&RouteBinding>,
        method: &str,
        params: Value,
    ) -> Result<Value, ReadError> {
        let commands = self.commands.get().ok_or_else(|| {
            ReadError::new(
                "command_unavailable",
                "commands are unavailable: this module can't reach the daemon",
            )
        })?;
        if method == crate::commands::LIST {
            return commands.list(params).await;
        }
        let caller = command_caller(binding).ok_or_else(|| {
            ReadError::new(
                "carrier_op_not_permitted",
                format!("{method} needs the desktop app or a paired device"),
            )
        })?;
        if method == crate::commands::PREVIEW {
            observe::step("preview", commands.preview(caller, params)).await
        } else {
            observe::step("run", commands.run(caller, params)).await
        }
    }

    /// Make thumbnails with `thumbs`: for a test that decides where video
    /// frames are decoded.
    #[cfg(test)]
    pub(crate) fn with_thumbs(mut self, thumbs: crate::media::Thumbs) -> Self {
        self.thumbs = thumbs;
        self
    }

    pub fn with_uploads(mut self, uploads: Option<Arc<uploads::Uploads>>) -> Self {
        self.uploads = uploads;
        self
    }

    async fn upload(
        &self,
        caller: &Caller,
        method: &str,
        params: Value,
        payload: Option<Vec<u8>>,
    ) -> Result<Value, ReadError> {
        let Some(uploads) = &self.uploads else {
            return Err(ReadError::new(
                "provider_unavailable",
                "upload storage is unavailable",
            ));
        };
        uploads
            .serve(caller, method, params, payload, self.resolver.clone())
            .await
    }

    async fn source(&self, params: &Value) -> Result<Option<Arc<dyn TranscriptSource>>, ReadError> {
        let request = PageRequest::parse(params).map_err(ReadError::from)?;
        observe::step(
            "resolution",
            self.resolver
                .resolve(&request.session_id, request.requested_harness.as_deref()),
        )
        .await
    }

    /// A request from no particular caller, as tests send them.
    #[cfg(test)]
    async fn read(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        self.read_as(None, method, params).await
    }

    /// Answer one request from `caller`, the route's admitted caller. Only a send
    /// reads it: the files a send names must be uploads the same device opened.
    async fn read_as(
        &self,
        caller: Option<&Caller>,
        method: &str,
        params: Value,
    ) -> Result<Value, ReadError> {
        if DISPLAY_METHODS.contains(&method) {
            return self.tool_display_read(method, params).await;
        }
        if crate::removal::METHODS.contains(&method) || method == crate::removal::FORGET {
            let removal = self.removal.get().ok_or_else(|| {
                ReadError::new(
                    "provider_unavailable",
                    "project removal is unavailable until the display files are open",
                )
            })?;
            return removal.serve(method, params).await;
        }
        if method == crate::notices::READ {
            let notices = self.notices()?;
            let reference = self.session_reference(&params).await?;
            return notices
                .read(
                    &reference.runner,
                    &reference.session,
                    &params,
                    self.notice_views(),
                )
                .await;
        }
        if method == crate::notices::wakes::READ {
            let notices = self.notices()?;
            let reference = self.session_reference(&params).await?;
            return notices
                .wake_records(
                    &reference.runner,
                    &reference.session,
                    &params,
                    self.notice_views(),
                )
                .await;
        }
        if method == STOP {
            return self.sends.stop(params).await.map_err(|refusal| ReadError {
                code: refusal.code,
                message: refusal.message,
                detail: refusal.detail,
            });
        }
        if method == STOP_ALL {
            return self
                .sends
                .stop_all(params)
                .await
                .map_err(|refusal| ReadError {
                    code: refusal.code,
                    message: refusal.message,
                    detail: refusal.detail,
                });
        }
        if method == TAKE_BACK {
            return self.sends.take_back(params).await;
        }
        if method == PROMOTE {
            return self
                .sends
                .promote(params)
                .await
                .map_err(|refusal| ReadError {
                    code: refusal.code,
                    message: refusal.message,
                    detail: refusal.detail,
                });
        }
        if method == SEND {
            let device = match caller {
                Some(Caller::Device { fingerprint, .. }) => Some(fingerprint.as_str()),
                _ => None,
            };
            return self
                .sends
                .send_from(device, params)
                .await
                .map_err(|refusal| ReadError {
                    code: refusal.code,
                    message: refusal.message,
                    detail: refusal.detail,
                });
        }
        if method == DISPLAY_READ {
            let request = DisplayReadRequest::parse(&params)
                .map_err(|e| ReadError::new(e.code, e.message))?;
            let harness = occipital_app_reader::page::optional_transcript_harness(&params)
                .map_err(|e| ReadError::new(e.code, e.message))?;
            let runner = observe::step(
                "resolution",
                self.resolver.display_runner(request.session, harness),
            )
            .await?;
            let projection = self.display.runner(&runner).projection(request.session);
            let mut reply =
                serde_json::to_value(request.read(projection.as_deref())).map_err(|error| {
                    ReadError::new(
                        "internal",
                        format!("cannot encode the display read: {error}"),
                    )
                })?;
            // An ordered reader sends the ring back with its cursor, and draws
            // the frames by the ring's mode.
            if let (true, Some(projection), Some(object)) = (
                request.accept_ordered_frames,
                projection.as_deref(),
                reply.as_object_mut(),
            ) {
                object.insert("ring".into(), serde_json::json!(projection.ring()));
                object.insert("mode".into(), serde_json::json!(projection.mode()));
            }
            return Ok(reply);
        }
        if method == MEDIA {
            return observe::step(
                "media",
                crate::media::answer(&params, self.resolver.as_ref(), &self.thumbs),
            )
            .await;
        }
        if method == REQUEST_CONTEXT {
            return observe::step(
                "request_context",
                crate::request_context::answer(&params, self.resolver.as_ref()),
            )
            .await;
        }
        if method == DETAILS {
            let request = occipital_app_reader::details::DetailsRequest::parse(&params)?;
            // The same resolver as the transcript reads, so a session they refuse
            // is refused here too.
            let source = observe::step(
                "resolution",
                self.resolver
                    .resolve(&request.session, request.harness.as_deref()),
            )
            .await?;
            let found = source.is_some();
            // A session read without a directory record takes no commands.
            let recorded = source.as_deref().is_none_or(|source| source.recorded());
            let (mut reply, head) =
                occipital_app_reader::details::read_with_head(source.as_deref(), &request).await?;
            // The session as its runner and the modules serving it key it, for
            // the apps to name it by in a command's subject. It comes from the
            // runner Occipital reads, never from a runner name an app holds:
            // Entorhinal may record a Pi chat under `thalamus-pi`, while the
            // module hosting it is `thalamus-harness`. Only for an app that
            // asks, like `attachmentLimits`, so other details keep their bytes.
            if found && recorded && params["commandSubject"] == true {
                if let Ok(reference) = self
                    .resolver
                    .reference(&request.session, request.harness.as_deref())
                    .await
                {
                    reply["subject"] = serde_json::json!({
                        "runner": reference.runner,
                        "harness": request.harness.as_deref().unwrap_or("broca"),
                        "session": reference.session,
                    });
                }
            }
            // Only for an app that asks, so the details every other app reads
            // keep their bytes.
            if params["attachmentLimits"] == true {
                let limits = observe::step(
                    "attachment_limits",
                    attachment_limits(self.model_names.get(), &head),
                )
                .await;
                reply["attachments"] = limits.to_json();
            }
            // The tool the agent talks to the person through, when it has
            // one: the apps offer their Simple view only then. Only for an
            // app that asks, since it costs a plan read once a minute per chat.
            if found && params["messageTool"] == true {
                if let Some(tool) = observe::step(
                    "message_tool",
                    self.resolver
                        .message_tool(&request.session, request.harness.as_deref()),
                )
                .await
                {
                    reply["messageTool"] = serde_json::json!(tool);
                }
            }
            self.sends.attach_queued(&mut reply, &request.session).await;
            return Ok(reply);
        }
        // The reader owns typed claim refusals as well as malformed request errors.
        let Ok(request) = PageRequest::parse(&params) else {
            return self.reader.read(None, params).await;
        };
        let session = request.session_id.clone();
        // The claim a reply for `turnEnds` or `turnSaid` answers, if any.
        let turn_ends = (params[TURN_ENDS_OPT_IN] == true).then(|| params["claim"].clone());
        let turn_said = (params[TURN_SAID_OPT_IN] == true).then(|| params["claim"].clone());
        let source = self.source(&params).await?;
        let mut reply = self.reader.read(source.as_deref(), params).await?;
        // Every page reply carries the session's queued and unsent sends, whatever its
        // verdict: a queued send changes nothing stored, so an `unchanged` claim is the
        // only reply a polling phone gets while one waits.
        self.sends.attach_queued(&mut reply, &session).await;
        self.attach_live_ids(&mut reply, source.as_deref(), &session);
        if let Some(claim) = turn_ends {
            attach_turn_ends(&mut reply, source.as_deref(), &claim);
        }
        if let Some(claim) = turn_said {
            attach_turn_said(&mut reply, source.as_deref(), &claim);
        }
        Ok(reply)
    }

    /// Add `liveIDs` to a transcript reply: for each row in the reply that the
    /// chat showed live under a `live_id`, that `live_id` with the row's `mid`,
    /// so the app puts the stored row in place of the live one. On the ordered
    /// feed a `rekey` frame says the same, and whichever reaches the app first
    /// joins them; on the other feeds nothing else does. It sits outside the rows, so the
    /// page's version and the rows a claim compares don't change, and it is
    /// absent when empty.
    fn attach_live_ids(
        &self,
        reply: &mut Value,
        source: Option<&dyn TranscriptSource>,
        session: &str,
    ) {
        let rows = [
            &reply["messages"],
            &reply["newTurns"],
            &reply["resync"]["messages"],
            &reply["resync"]["newTurns"],
        ];
        let mids: std::collections::HashSet<&str> = rows
            .iter()
            .filter_map(|rows| rows.as_array())
            .flatten()
            .filter_map(|row| row["messageId"].as_str())
            .collect();
        let renames = source
            .filter(|_| !mids.is_empty())
            .and_then(TranscriptSource::runner)
            .and_then(|runner| self.display.runner(&runner).projection(session))
            .map(|projection| projection.live_ids(&mids))
            .unwrap_or_default();
        let Some(object) = reply.as_object_mut() else {
            return;
        };
        object.remove(LIVE_IDS);
        if !renames.is_empty() {
            let renames = renames
                .into_iter()
                .map(|(live_id, mid)| serde_json::json!({"liveID": live_id, "messageID": mid}))
                .collect();
            object.insert(LIVE_IDS.into(), Value::Array(renames));
        }
    }
}

/// The opt-in an app sends on its transcript reads for `turnEnds`.
const TURN_ENDS_OPT_IN: &str = "acceptTurnEnds";
/// A transcript reply's list of the messages it covers that ended their run.
const TURN_ENDS: &str = "turnEnds";
/// The opt-in an app sends on its transcript reads for `turnSaid`.
const TURN_SAID_OPT_IN: &str = "acceptTurnSaid";

/// Add `turnEnds` to a transcript reply: the ids of the messages it covers
/// that ended their run, oldest first, as the runner attributes them. A page
/// covers its rows. A claim answer also covers every message it compared:
/// from `vouchedFromMessageId` on, or for a `diverged` answer without one from
/// `claim`'s held floor on. So an answer with no new rows still names a held
/// message whose run has just ended. It sits outside the rows, so the page's
/// version, what a claim compares and `heldCopy` don't change. It is absent
/// when no covered message is attributed to a run: unknown, never none.
fn attach_turn_ends(reply: &mut Value, source: Option<&dyn TranscriptSource>, claim: &Value) {
    let ends = source.and_then(|source| covered_turn_ends(reply, source, claim));
    let Some(object) = reply.as_object_mut() else {
        return;
    };
    object.remove(TURN_ENDS);
    if let Some(ends) = ends {
        object.insert(TURN_ENDS.into(), serde_json::json!(ends));
    }
}

/// The ends [`attach_turn_ends`] names for `reply`.
fn covered_turn_ends(
    reply: &Value,
    source: &dyn TranscriptSource,
    claim: &Value,
) -> Option<Vec<String>> {
    let (rows, from) = covered(reply, claim);
    if rows.is_empty() && from.is_none() {
        return None;
    }
    source.turn_ends(&rows, from)
}

/// The rows a transcript reply covers, and the message its claim answer
/// compared from on: from `vouchedFromMessageId`, or for a `diverged` answer
/// without one from `claim`'s held floor.
fn covered<'a>(
    reply: &'a Value,
    claim: &'a Value,
) -> (std::collections::HashSet<&'a str>, Option<&'a str>) {
    let rows = [
        &reply["messages"],
        &reply["newTurns"],
        &reply["resync"]["messages"],
        &reply["resync"]["newTurns"],
    ]
    .into_iter()
    .filter_map(|rows| rows.as_array())
    .flatten()
    .filter_map(|row| row["messageId"].as_str())
    .collect();
    let from = reply["vouchedFromMessageId"].as_str().or_else(|| {
        (reply["claim"] == "diverged")
            .then(|| claim["heldFloorMessageId"].as_str())
            .flatten()
    });
    (rows, from)
}

/// Add `turnSaid` to a transcript reply (`occipital_app_reader::turns`): for
/// each row it covers, as [`attach_turn_ends`] covers them, that ends a turn
/// whose reply method is unknown and that Chat Views read whole, whether the
/// turn sent a `say` message. It sits outside the rows, since a row becomes a
/// turn's end in place when its run ends, so the page's version, what a
/// claim compares and `heldCopy` don't change. It is absent when it names no
/// row, and a row it doesn't name is undecided, never `false`.
fn attach_turn_said(reply: &mut Value, source: Option<&dyn TranscriptSource>, claim: &Value) {
    let said = source
        .map(|source| {
            let (rows, from) = covered(reply, claim);
            source.turn_said(&rows, from)
        })
        .unwrap_or_default();
    let Some(object) = reply.as_object_mut() else {
        return;
    };
    object.remove(occipital_app_reader::turns::TURN_SAID);
    if !said.is_empty() {
        object.insert(
            occipital_app_reader::turns::TURN_SAID.into(),
            Value::Object(said),
        );
    }
}
/// A transcript reply's list of messages streamed under a `live_id`, for an app
/// on the ordered feed.
const LIVE_IDS: &str = "liveIDs";

fn served(method: &str) -> bool {
    METHODS.contains(&method)
        || DISPLAY_METHODS.contains(&method)
        || NOTICE_METHODS.contains(&method)
        || chat_list::METHODS.contains(&method)
        || method == SEND
        || method == STOP
        || method == STOP_ALL
        || method == PROMOTE
        || method == TAKE_BACK
        || uploads::METHODS.contains(&method)
        || crate::commands::METHODS.contains(&method)
        || crate::removal::METHODS.contains(&method)
        || method == crate::removal::FORGET
}

/// The route facts admission reads, captured from the daemon's `route.bind`.
///
/// The operator-app stamp arrives because the manifest declares
/// `operator-app/v1`: the daemon gives it to the signed desktop app, and to a
/// development build the person trusted with `ck app trust`.
pub fn binding(request: &subc_client_rs::RouteBindRequest) -> RouteBinding {
    (
        request.principal.clone(),
        request.target.clone(),
        request.scope.clone(),
        Some(request.identity.clone()),
        request.peer.operator_app.clone(),
    )
}

/// Whether a request body names one of the app's watches, peeked without
/// parsing its params. The SDK classifies every request before it takes a handler slot,
/// so this must stay a cheap scan.
pub fn is_watch(body: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Method<'a> {
        #[serde(borrow)]
        method: Option<std::borrow::Cow<'a, str>>,
    }
    serde_json::from_slice::<Method<'_>>(body)
        .ok()
        .and_then(|head| head.method)
        .is_some_and(|method| {
            matches!(
                method.as_ref(),
                TRANSCRIPT_WATCH
                    | DISPLAY_WATCH
                    | crate::display::app::RECORDS_WATCH
                    | crate::notices::WATCH
                    | chat_list::WATCH
            )
        })
}

/// An app operation a request carries: its method, its params, and for a framed
/// request (`FLAG_BINARY`) the raw payload after the JSON head.
pub(crate) struct AppRequest {
    pub method: String,
    pub params: Value,
    pub payload: Option<Vec<u8>>,
    /// The whole request body's length, payload included.
    pub body_len: usize,
}

/// Recognize the method name before inspecting params, so a caller admission refuses
/// cannot learn from the refusal whether a session exists.
///
/// A framed body (`binary`, the request's `FLAG_BINARY`) is `u32 big-endian head
/// length | JSON head | payload`; the head is the same `{method, params}` object an
/// unframed request carries. The payload is moved out of `body` rather than copied.
/// Anything else is refused `invalid_request`, naming a framing error when there is one.
pub(crate) fn request(mut body: Vec<u8>, binary: bool) -> Result<AppRequest, HandlerOutcome> {
    let body_len = body.len();
    let unknown = || {
        refusal(
            "invalid_request",
            if body_len > MAX_REQUEST_BYTES {
                "request exceeds 64 KiB"
            } else {
                "unknown management method"
            },
        )
    };
    let (mut head, payload_len) = if binary {
        match subc_protocol::framed_body::decode(&body) {
            Ok((head, payload)) => (head, Some(payload.len())),
            Err(error) => {
                return Err(refusal(
                    "invalid_request",
                    format!("malformed framed body: {error}"),
                ))
            }
        }
    } else {
        (
            serde_json::from_slice::<Value>(&body).map_err(|_| unknown())?,
            None,
        )
    };
    let method = match head.get("method").and_then(Value::as_str) {
        Some(method) if served(method) => method.to_owned(),
        _ => return Err(unknown()),
    };
    let params = head
        .get_mut("params")
        .map(Value::take)
        .unwrap_or(Value::Null);
    let payload = payload_len.map(|len| body.split_off(body_len - len));
    Ok(AppRequest {
        method,
        params,
        payload,
        body_len,
    })
}

/// The largest app request apart from a send, the preview of a project's removal
/// and an upload chunk's payload.
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// The refusal of a request that is larger than its operation takes. `reason` and
/// the numbers let an app say that a message is too long, and how much too long.
fn too_large(bytes: usize, most: usize) -> HandlerOutcome {
    HandlerOutcome::ErrorWithDetail {
        code: "invalid_request".into(),
        message: format!("request exceeds {} KiB", most / 1024),
        detail: serde_json::json!({"reason": "request_too_large", "bytes": bytes, "maxBytes": most}),
    }
}

fn refusal(code: &str, message: impl Into<String>) -> HandlerOutcome {
    HandlerOutcome::Error {
        code: code.into(),
        message: message.into(),
    }
}

impl AppReader {
    /// Serve one app request on a management-surface route. `binding` is what the
    /// route was bound with; `None` for a route this module never bound.
    pub async fn serve(
        self: &Arc<Self>,
        binding: Option<RouteBinding>,
        ctx: RequestCtx,
        body: Vec<u8>,
    ) -> HandlerOutcome {
        // The SDK decodes a framed body only when the request carried FLAG_BINARY;
        // a malformed one is still framed, and refused below.
        let binary = !matches!(ctx.request_payload(), Ok(None));
        self.serve_body(binding, body, binary, Box::new(route::Sdk(ctx)))
            .await
    }

    /// Serve a request's body as it arrived, `binary` when it carried FLAG_BINARY.
    pub(crate) async fn serve_body(
        self: &Arc<Self>,
        binding: Option<RouteBinding>,
        body: Vec<u8>,
        binary: bool,
        exchange: Box<dyn route::Exchange>,
    ) -> HandlerOutcome {
        match request(body, binary) {
            Ok(request) => self.serve_request(binding, request, exchange).await,
            Err(refused) => refused,
        }
    }

    /// Serve a request already taken apart, answering through `exchange`.
    ///
    /// Each kind of request is served by its own boxed future. Without the boxes
    /// this future, and every one that awaits it up to the SDK's handler, would be
    /// as large as the largest operation's state, and in a debug build each of
    /// those levels reserves that much stack again while it polls: six levels of
    /// about 250 KiB overflowed a test thread's 2 MiB stack once the runner
    /// contract's types grew.
    pub(crate) async fn serve_request(
        self: &Arc<Self>,
        binding: Option<RouteBinding>,
        request: AppRequest,
        exchange: Box<dyn route::Exchange>,
    ) -> HandlerOutcome {
        let AppRequest {
            method,
            params,
            payload,
            body_len,
        } = request;
        let caller = match admit(binding.as_ref(), &method) {
            Ok(caller) => caller,
            Err(error) => {
                observe::admission_refused(binding.as_ref(), &method, error.code);
                return route::error_outcome(&error);
            }
        };
        let (channel, epoch, corr) = exchange.key();
        let correlation = format!("{channel}:{epoch}:{corr}");
        if uploads::METHODS.contains(&method.as_str()) {
            // The JSON head is held to the same 64 KiB as any app request; the
            // payload is bounded by the operation's declaration instead.
            let head_len = body_len - payload.as_ref().map_or(0, Vec::len);
            if head_len > 4 + subc_protocol::framed_body::MAX_FRAMED_HEAD_BYTES {
                return refusal("invalid_request", "request exceeds 64 KiB");
            }
            // Logged like every other app request, so each upload call leaves
            // its line: `upload.finish`, `upload.abort` and `upload.place` at
            // INFO even when fast. Only `upload.begin` names the session; the
            // later calls name their upload instead.
            let subject = params["session"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    params["upload_id"]
                        .as_str()
                        .map(|id| format!("upload:{id}"))
                })
                .unwrap_or_default();
            return Box::pin(observe::request(&method, &subject, correlation, async {
                match self.upload(&caller, &method, params, payload).await {
                    Ok(value) => route::result_outcome(value),
                    Err(error) => {
                        observe::outcome(error.code);
                        route::error_outcome(&error)
                    }
                }
            }))
            .await;
        }
        if payload.is_some() {
            return refusal("invalid_request", format!("{method} takes no payload"));
        }
        let most = match method.as_str() {
            occipital_app_reader::send::OPERATION => occipital_app_reader::send::MAX_BYTES,
            crate::removal::PREVIEW => crate::removal::MAX_BYTES,
            _ => MAX_REQUEST_BYTES,
        };
        if body_len > most {
            return too_large(body_len, most);
        }
        if crate::commands::METHODS.contains(&method.as_str()) {
            return Box::pin(observe::request(&method, "", correlation, async {
                match self.command(binding.as_ref(), &method, params).await {
                    Ok(value) => {
                        if let Some(outcome) = value["outcome"].as_str() {
                            observe::answer(format!("outcome={outcome}"));
                        }
                        route::result_outcome(value)
                    }
                    Err(error) => {
                        observe::refused(error.code, &error.message);
                        route::error_outcome(&error)
                    }
                }
            }))
            .await;
        }
        let records_watch = method == crate::display::app::RECORDS_WATCH;
        let notices_watch = method == crate::notices::WATCH;
        if !records_watch
            && !notices_watch
            && !matches!(
                method.as_str(),
                TRANSCRIPT_WATCH | DISPLAY_WATCH | chat_list::WATCH
            )
        {
            return Box::pin(route::serve_read(
                self.clone(),
                caller,
                method,
                params,
                correlation,
            ))
            .await;
        }
        let slot = match self.watches.open(WatchRoute {
            channel: channel.into(),
            epoch: epoch.into(),
        }) {
            Ok(slot) => slot,
            Err(error) => {
                // Both limits answer `watch_capacity`, which an app retries once
                // it has closed a watch.
                let (code, message) = match error {
                    OpenRefusal::Capacity => ("watch_capacity", "app watch cannot be opened"),
                    OpenRefusal::RouteCapacity => (
                        "watch_capacity",
                        "this connection already holds 24 watches; close one before opening another",
                    ),
                    OpenRefusal::Stopping => ("module_stopping", "app watch cannot be opened"),
                };
                return refusal(code, message);
            }
        };
        if method == chat_list::WATCH {
            return Box::pin(chat_list::serve_watch(
                self.clone(),
                watch_caller(binding.as_ref()),
                params,
                exchange,
                correlation,
                slot,
            ))
            .await;
        }
        if records_watch {
            return Box::pin(route::serve_records_watch(
                self.clone(),
                params,
                exchange,
                slot,
            ))
            .await;
        }
        if notices_watch {
            return Box::pin(route::serve_notices_watch(
                self.clone(),
                params,
                exchange,
                slot,
            ))
            .await;
        }
        Box::pin(route::serve(
            self.clone(),
            binding,
            method,
            params,
            exchange,
            correlation,
            slot,
        ))
        .await
    }

    /// End the watches open on a route that has gone.
    pub fn end_route(&self, channel: u16, epoch: u32) {
        self.watches.end_route(WatchRoute {
            channel: channel.into(),
            epoch: epoch.into(),
        });
    }

    /// End every open watch and refuse new ones: the module is stopping.
    pub fn shutdown(&self) {
        self.watches.end_all();
    }

    /// End every open watch and keep taking new ones: the connection they
    /// stream on is ending, and the module carries on.
    pub fn end_watches(&self) {
        self.watches.end_open();
    }
}

#[cfg(test)]
mod tests;
