//! App-facing reads share the page logic, but authorize from daemon route stamps.

pub mod broca;
pub mod chat_list;
mod message_tool;
mod observe;
pub(crate) mod ready;
pub mod resolve;
pub(crate) mod restore_preview;
mod route;
pub mod send;
pub mod send_queue;
pub mod send_retry;
pub mod send_store;
pub mod send_words;
pub mod sleep;
pub mod switches;
pub mod uploads;

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use occipital_app_reader::{
    page,
    source::{ReadError, TranscriptSource},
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

/// One message read whole (`occipital_app_reader::page`).
pub const TRANSCRIPT_PAGE: &str = "session.transcript_page";
pub const DETAILS: &str = occipital_app_reader::details::OPERATION;
/// An image in the chat: its thumbnail or its original bytes (`crate::media`).
pub const MEDIA: &str = crate::media::OPERATION;
/// The system text and tools the session's model is given (`crate::request_context`).
pub const REQUEST_CONTEXT: &str = crate::request_context::OPERATION;
/// Earlier messages of a chat that are kept aside (`broca::kept_parts`).
pub const KEPT_PARTS: &str = "session.kept_parts";
pub const KEPT_PART_FILE: &str = "session.kept_part_file";
pub const KEPT_PART_READ: &str = "session.kept_part_read";
pub const KEPT_PART_DROP: &str = "session.kept_part_drop";
pub const METHODS: [&str; 7] = [
    TRANSCRIPT_PAGE,
    DETAILS,
    MEDIA,
    REQUEST_CONTEXT,
    KEPT_PARTS,
    KEPT_PART_FILE,
    KEPT_PART_READ,
];

/// What an app asks about the earlier messages of a chat that are kept aside.
pub enum Kept {
    List,
    File,
    Read,
    /// Delete one for good, for the person in the app this describes.
    Drop(Value),
}
/// The apps' send keeps prefrontal's operation name, so the apps change only the module
/// they address.
pub const SEND: &str = occipital_app_reader::send::OPERATION;
pub const RETRY_UNSENT: &str = "session.retry_unsent";
/// The apps' Stop for the session's running turn (`send::stop`).
pub const STOP: &str = send::stop::OPERATION;
/// The apps' Stop everything: the turn, and what the session's tools run (`send::stop_all`).
pub const STOP_ALL: &str = send::stop_all::OPERATION;
/// The apps' "Send now": a waiting message into the running turn (`send::promote`).
pub const PROMOTE: &str = send::promote::OPERATION;
/// The person takes messages back that wait or weren't delivered (`send::take_back`).
pub const TAKE_BACK: &str = send::take_back::OPERATION;

/// The tool display reads (`crate::display::app`): views by pin, templates by
/// digest, a call's detail and its declared reads; and the names models are
/// shown by (`crate::display::model_names`). They are reads like the
/// transcript's, admitted the same way.
pub const DISPLAY_METHODS: [&str; 5] = [
    crate::display::app::VIEWS,
    crate::display::app::TEMPLATE,
    crate::display::app::DETAIL,
    crate::display::app::view_read::OPERATION,
    crate::display::model_names::OPERATION,
];

pub fn operations() -> Vec<ManagementOperation> {
    METHODS
        .into_iter()
        .chain(DISPLAY_METHODS)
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
                RETRY_UNSENT,
                STOP,
                STOP_ALL,
                PROMOTE,
                TAKE_BACK,
                KEPT_PART_DROP,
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

/// Local maintenance operations, never advertised to paired devices.
pub fn module_operations() -> Vec<ManagementOperation> {
    vec![
        ManagementOperation {
            name: crate::removal::FORGET.into(),
            kind: ManagementOperationKind::Mutate,
            description: described(crate::removal::FORGET),
        },
        ManagementOperation {
            name: restore_preview::METHOD.into(),
            kind: ManagementOperationKind::Query,
            description: described(restore_preview::METHOD),
        },
    ]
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
    [(chat_list::WATCH.into(), OperationDelivery::WATCH)].into()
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
            || chat_list::METHODS.contains(&method)
            || method == KEPT_PART_DROP
            || crate::commands::METHODS.contains(&method)
            || crate::removal::METHODS.contains(&method))
    {
        return Ok(Caller::Operator);
    }
    if desktop_app
        && ([SEND, RETRY_UNSENT, STOP, STOP_ALL, PROMOTE, TAKE_BACK].contains(&method)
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
    /// Where an agent's chat lives may have changed. `is_told` says whether the next
    /// change is told as well, so that what is asked until then can be remembered.
    fn agents_changed(&self, _is_told: bool) {}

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

    /// How many kept parts the sessions hold that this chat went on from.
    async fn kept_before(&self, _session: &str, _harness: Option<&str>) -> Result<u64, ReadError> {
        Ok(0)
    }

    async fn kept_parts(
        &self,
        _ask: Kept,
        _session: &str,
        _harness: Option<&str>,
        _params: &Value,
    ) -> Result<Value, ReadError> {
        Err(ReadError::new(
            "provider_unavailable",
            "no session resolver is configured",
        ))
    }

    /// Waits until the calls of the pages read so far can be looked up by key. A
    /// page doesn't wait for that itself, and an app can open a call right away.
    async fn calls_kept(&self) {}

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
    restore_preview: restore_preview::Preview,
    pub(crate) quick_restore: Arc<crate::backup::restore::retained::Gate>,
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
            restore_preview: restore_preview::Preview::default(),
            quick_restore: Arc::default(),
        }
    }

    pub(crate) fn set_preview_stores(&self, stores: Arc<crate::moves::Stores>) {
        self.restore_preview.open(stores);
    }

    /// Serve a project removal's preview and status once its files are open.
    pub fn set_removal(&self, removal: Arc<crate::removal::Removal>) {
        if self.removal.set(removal).is_err() {
            tracing::warn!("project removal was set twice; the first stays");
        }
    }

    /// Show the notices kept in `notices`. The notices file opens after the
    /// reader is built, so this is set later, once.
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

    /// Serve `display.model_names` from `names`, once, and hold sends to the
    /// attachment limits it reads.
    pub fn set_model_names(&self, names: Arc<crate::display::model_names::ModelNames>) {
        self.sends.set_model_names(names.clone());
        let _ = self.model_names.set(names);
    }

    /// Serve the tool display reads from `tool`. The display store opens
    /// after the reader is built, so this is set later, once.
    pub fn set_tool_display(&self, tool: Arc<crate::display::app::ToolDisplay>) {
        let _ = self.tool_display.set(tool);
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
                self.resolver.calls_kept().await;
                observe::step(
                    "provider read",
                    tool.view_read(&reference.runner, &reference.session, call_key, read, part),
                )
                .await
            }
            _ => {
                let reference = self.session_reference(&params).await?;
                self.resolver.calls_kept().await;
                tool.detail(&reference.runner, &reference.session, &params)
                    .await
            }
        }
    }

    /// The runner and runner-side session for a request's `session` and
    /// optional `harness`.
    async fn session_reference(&self, params: &Value) -> Result<resolve::SessionRef, ReadError> {
        let (session, harness) = named_session(params)?;
        observe::step("resolution", self.resolver.reference(session, harness)).await
    }

    pub fn set_commands(&self, commands: Arc<crate::commands::Commands>) {
        if self.commands.set(commands).is_err() {
            tracing::warn!("commands were set twice; the first stays");
        }
    }

    /// Deletes earlier messages that are kept aside, for the person in the app on
    /// `binding`. Prefrontal logs who asked.
    async fn drop_kept_part(
        &self,
        binding: Option<&RouteBinding>,
        params: Value,
    ) -> Result<Value, ReadError> {
        let (session, harness) = named_session(&params)?;
        let caller = serde_json::to_value(person(binding, KEPT_PART_DROP)?)
            .map_err(|error| ReadError::new("invalid_params", error.to_string()))?;
        let dropped = self
            .resolver
            .kept_parts(Kept::Drop(caller), session, harness, &params);
        observe::step("kept_parts", dropped).await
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
        let caller = person(binding, method)?;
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
        if method == STOP {
            return self.sends.stop(params).await.map_err(|refusal| ReadError {
                is_busy: false,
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
                    is_busy: false,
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
                    is_busy: false,
                    code: refusal.code,
                    message: refusal.message,
                    detail: refusal.detail,
                });
        }
        if matches!(method, SEND | RETRY_UNSENT) {
            let device = match caller {
                Some(Caller::Device { fingerprint, .. }) => Some(fingerprint.as_str()),
                _ => None,
            };
            return if method == RETRY_UNSENT {
                self.sends.retry_unsent(device, params).await
            } else {
                self.sends.send_from(device, params).await
            }
            .map_err(|refusal| ReadError {
                is_busy: false,
                code: refusal.code,
                message: refusal.message,
                detail: refusal.detail,
            });
        }
        if method == MEDIA {
            return observe::step(
                "media",
                crate::media::answer(&params, self.resolver.as_ref(), &self.thumbs),
            )
            .await;
        }
        let kept = match method {
            KEPT_PARTS => Some(Kept::List),
            KEPT_PART_FILE => Some(Kept::File),
            KEPT_PART_READ => Some(Kept::Read),
            _ => None,
        };
        if let Some(ask) = kept {
            let (session, harness) = named_session(&params)?;
            let answer = self.resolver.kept_parts(ask, session, harness, &params);
            return observe::step("kept_parts", answer).await;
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
        let request = page::MessageRequest::parse(&params)?;
        let source = observe::step(
            "resolution",
            self.resolver
                .resolve(&request.session, request.harness.as_deref()),
        )
        .await?
        .ok_or_else(|| {
            ReadError::new(
                "session_unknown",
                format!("no session '{}' is known to this daemon", request.session),
            )
        })?;
        page::read(source.as_ref(), &request).await
    }
}

/// The session an app names, and its harness.
fn named_session(params: &Value) -> Result<(&str, Option<&str>), ReadError> {
    let session = params["session"]
        .as_str()
        .filter(|session| !session.is_empty())
        .ok_or_else(|| {
            ReadError::new("invalid_params", "session is missing or malformed")
                .with_detail(serde_json::json!({"field": "session"}))
        })?;
    let harness = occipital_app_reader::page::optional_transcript_harness(params)
        .map_err(|error| ReadError::new(error.code, error.message))?;
    Ok((session, harness))
}

/// The app on `binding`, for what only a person may ask for.
fn person(
    binding: Option<&RouteBinding>,
    method: &str,
) -> Result<cortexkit_role_user_commands::Caller, ReadError> {
    command_caller(binding).ok_or_else(|| {
        ReadError::new(
            "carrier_op_not_permitted",
            format!("{method} needs the desktop app or a paired device"),
        )
    })
}

fn served(method: &str) -> bool {
    METHODS.contains(&method)
        || DISPLAY_METHODS.contains(&method)
        || chat_list::METHODS.contains(&method)
        || method == SEND
        || method == RETRY_UNSENT
        || method == STOP
        || method == STOP_ALL
        || method == PROMOTE
        || method == TAKE_BACK
        || method == KEPT_PART_DROP
        || uploads::METHODS.contains(&method)
        || crate::commands::METHODS.contains(&method)
        || crate::removal::METHODS.contains(&method)
        || method == crate::removal::FORGET
        || method == restore_preview::METHOD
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
        .is_some_and(|method| method == chat_list::WATCH)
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
        if method == restore_preview::METHOD {
            if !restore_preview::local(binding.as_ref()) {
                return refusal(
                    "not_admitted",
                    "only a local restore can ask for this preview",
                );
            }
            if payload.is_some() || body_len > MAX_REQUEST_BYTES {
                return refusal("invalid_request", "expected a small JSON request");
            }
            return self.restore_preview.answer(params).await;
        }
        let caller = match admit(binding.as_ref(), &method) {
            Ok(caller) => caller,
            Err(error) => {
                observe::admission_refused(binding.as_ref(), &method, error.code);
                return route::error_outcome(&error);
            }
        };
        let (channel, epoch, corr) = exchange.key();
        let correlation = format!("{channel}:{epoch}:{corr}");
        // The backup may contain a different copy of this quick chat. Deletion
        // requests are retried by Agent Coordination until we confirm them.
        if self.quick_restore.hold(&params) {
            return refusal("provider_unavailable", "quick sessions are being restored");
        }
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
            SEND | RETRY_UNSENT => occipital_app_reader::send::MAX_BYTES,
            crate::removal::PREVIEW => crate::removal::MAX_BYTES,
            _ => MAX_REQUEST_BYTES,
        };
        if body_len > most {
            return too_large(body_len, most);
        }
        if method == KEPT_PART_DROP {
            let session = params["session"].as_str().unwrap_or_default().to_owned();
            return Box::pin(observe::request(&method, &session, correlation, async {
                match self.drop_kept_part(binding.as_ref(), params).await {
                    Ok(value) => {
                        observe::answer(format!("dropped={}", value["dropped"]));
                        route::result_outcome(value)
                    }
                    Err(error) => {
                        observe::refused(error.code, &error.message);
                        observe::outcome(error.code);
                        route::error_outcome(&error)
                    }
                }
            }))
            .await;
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
        if method != chat_list::WATCH {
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
                return route::chat_error(&ReadError::new(code, message));
            }
        };
        Box::pin(chat_list::serve_watch(
            self.clone(),
            watch_caller(binding.as_ref()),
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
pub(crate) mod tests;
