//! Occipital on subc: the handler `subc_client_rs` drives.
//!
//! subc-client-rs owns HELLO, route binding, health checks and the frame
//! lifecycle. Routes to the management surface carry the apps' chat
//! operations ([`crate::app_reader`]); routes to the tool provider carry the
//! reply teaching and `show_ui`. HELLO_ACK names the store, and a store that
//! cannot be served stops the process, because serving on without one could
//! only fail every send, upload and record.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(feature = "show-ui")]
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use cortexkit_role_tool_provider::{catalog, describe};
use serde::Deserialize;
#[cfg(feature = "show-ui")]
use serde_json::value::RawValue;
use serde_json::Value;
use subc_client_rs::{
    BindDecision, HandlerOutcome, ModuleHandle, ModuleHandler, RequestClass, RequestCtx,
    RequestPools, RouteBindRequest, RouteCloseReason, RouteHandle, ScopeCallError, ScopeSyncReply,
    ServeOptions, UpgradeNotice,
};
use subc_protocol::session::{HealthAnswer, HealthReport, HealthStatus};
use subc_protocol::{ModuleHelloAckBody, RouteTarget};

use crate::app_reader::{self, AppReader, RouteBinding};
#[cfg(feature = "show-ui")]
use crate::show_ui::{self, PreparedCall, RouteStamp};
use crate::startup::{Fatal, EXIT_SERVE_FAILURE, EXIT_STORE_FAILURE};
use crate::store::{self, Store};

/// Admission has one exit into native execution, so a checker cannot receive
/// partially validated arguments or client-supplied provenance.
#[cfg(feature = "show-ui")]
pub trait NativeExecutor: Send + Sync {
    fn execute(&self, call: PreparedCall, store: Option<&Store>) -> HandlerOutcome;
}

fn internal(message: impl Into<String>) -> HandlerOutcome {
    HandlerOutcome::Error {
        code: "internal".into(),
        message: message.into(),
    }
}

fn response(value: &impl serde::Serialize) -> HandlerOutcome {
    match serde_json::to_vec(value) {
        Ok(bytes) => HandlerOutcome::Response(bytes),
        Err(error) => internal(format!("cannot encode response: {error}")),
    }
}

#[derive(Deserialize)]
struct Request {
    name: String,
    arguments: Value,
    // Keep explicit null distinct from an absent descriptor, and defer descriptor
    // validation until after the earlier ordered argument checks.
    #[cfg(feature = "show-ui")]
    #[serde(default, deserialize_with = "raw_member")]
    output_refs: Option<Box<RawValue>>,
}

#[cfg(feature = "show-ui")]
fn raw_member<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(deserializer).map(Some)
}

fn discovery(op: &str, arguments: &Value) -> HandlerOutcome {
    use cortexkit_role_tool_provider::{PROVIDES, REQUIRED_OPS};
    if op == "role.describe" {
        let described = describe::RoleDescribe::new(
            vec![describe::Major {
                version: PROVIDES.into(),
                ops: REQUIRED_OPS.iter().map(|op| (*op).into()).collect(),
                stability: "stable".into(),
            }],
            env!("CARGO_PKG_VERSION"),
        );
        // The display server's served limits ride `role.describe` as their own
        // group (tool-display §5), which the tool-provider type doesn't model.
        let mut described = match serde_json::to_value(described) {
            Ok(described) => described,
            Err(error) => return internal(error.to_string()),
        };
        described[cortexkit_role_tool_display::DESCRIBE_GROUP] =
            match serde_json::to_value(crate::display::store::served_limits()) {
                Ok(limits) => limits,
                Err(error) => return internal(error.to_string()),
            };
        return response(&described);
    }
    let request: catalog::CatalogRequest = match serde_json::from_value(arguments.clone()) {
        Ok(request) => request,
        Err(error) => {
            return HandlerOutcome::Error {
                code: "invalid_request".into(),
                message: error.to_string(),
            }
        }
    };
    if request.preset.is_some() {
        return HandlerOutcome::ErrorWithDetail {
            code: "invalid_request".into(),
            message: "occipital serves no presets".into(),
            detail: serde_json::json!({"field":"preset"}),
        };
    }
    if !request.params.is_empty() {
        return HandlerOutcome::ErrorWithDetail {
            code: "invalid_request".into(),
            message: "occipital serves no catalog params".into(),
            detail: serde_json::json!({"field":"params"}),
        };
    }
    let tools = {
        #[cfg(feature = "show-ui")]
        {
            let schema = crate::manifest::show_ui_schema();
            let digest = match catalog::schema_digest(&schema) {
                Ok(digest) => digest,
                Err(error) => return internal(error.to_string()),
            };
            vec![catalog::CatalogTool::new(
                crate::manifest::SHOW_UI,
                digest,
                1,
                schema,
            )]
        }
        #[cfg(not(feature = "show-ui"))]
        Vec::<catalog::CatalogTool>::new()
    };
    let system_text = match request
        .system_text
        .as_ref()
        .map(|item| crate::system_text::answer(item, request.composition.as_ref()))
    {
        None => None,
        Some(Ok(answer)) => Some(answer),
        Some(Err(crate::system_text::Refusal::Invalid { field, message })) => {
            return HandlerOutcome::ErrorWithDetail {
                code: "invalid_request".into(),
                message: message.into(),
                detail: serde_json::json!({ "field": field }),
            }
        }
        Some(Err(crate::system_text::Refusal::Internal(message))) => return internal(message),
    };
    // The catalog digest covers the tools and, when requested, the
    // system-text answer, so a digest-only fetch with the same system-text
    // item notices a changed text. Without a system-text item the digest
    // stays the digest of the tools alone, as before.
    let encoded = match &system_text {
        None => serde_json::to_vec(&tools),
        Some(text) => serde_json::to_vec(&(&tools, text)),
    };
    let encoded = match encoded {
        Ok(bytes) => bytes,
        Err(error) => return internal(error.to_string()),
    };
    let digest = hmac_sha256::Hash::hash(&encoded)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let answer = catalog::CatalogAnswer::new(digest.clone(), digest);
    if request.digest_only == Some(true) {
        return response(&answer);
    }
    let mut answer = answer.with_tools(tools);
    // A runner checks this against the digest of the composition it sent.
    // Nothing Occipital serves depends on the composition; the digest only
    // confirms which one the answer was resolved against.
    if let Some(composition) = &request.composition {
        match catalog::composition_digest(&Value::Object(composition.clone())) {
            Ok(digest) => answer = answer.with_composition_digest(digest),
            Err(error) => return internal(error.to_string()),
        }
    }
    response(&match system_text {
        None => answer,
        Some(text) => answer.with_system_text(text),
    })
}

/// What the process does when startup after HELLO_ACK fails. Production
/// writes the line and exits, so supervision restarts the module; tests
/// record the failure instead, because exiting would end the test binary.
pub type OnFatal = Box<dyn Fn(Fatal) + Send + Sync>;

/// Write the failure's one stderr line and exit with its status.
pub fn exit_with(fatal: Fatal) {
    cortexkit_cli_output::errln!("{}", fatal.line);
    std::process::exit(i32::from(fatal.code));
}

/// What the app reader needs to reach the runners, Entorhinal and the other
/// modules: the daemon's connection file. The daemon client proves this
/// module's identity on each connection itself. Absent in tests that serve no
/// reads.
pub struct Consumer {
    pub connection_file: PathBuf,
}

/// The sender whose held sends a runner's bus event nudges, and the model
/// names a catalog change makes old.
type BusParts = Option<(
    Arc<app_reader::send::Sender>,
    Option<Arc<crate::display::model_names::ModelNames>>,
)>;

pub struct OccipitalHandler {
    damaged: OnceLock<cortexkit_causes::Causes>,
    store: OnceLock<Arc<Store>>,
    app: OnceLock<Arc<AppReader>>,
    /// Providers' display writes, in their own file beside the store.
    display: OnceLock<crate::display::State>,
    /// Fetches writers' views off the write path; absent without a daemon
    /// connection to reach them.
    display_views: OnceLock<crate::display::views::Fetcher>,
    /// Where the app reader's pages report their calls' pins, set once the
    /// display store is open. The reader is built first, so it holds the slot.
    call_pins: crate::display::call_pins::CallPinSlot,
    /// Where the app reader's pages and live streams report the notices that
    /// rode their calls, set once the notices file is open. The reader is
    /// built first, so it holds the slot.
    notices: crate::notices::NoticeSlot,
    /// The apps' tool display reads over the display store, once it is open.
    tool_display: OnceLock<Arc<crate::display::app::ToolDisplay>>,
    /// The app reader's sender, which agent moves hold sends on.
    sends: OnceLock<Arc<app_reader::send::Sender>>,
    /// `notices.db`, which agent moves copy rows from and into.
    notice_store: OnceLock<Arc<crate::notices::NoticeStore>>,
    /// The agent-data participant, once the stores it copies are open.
    cuts: OnceLock<Arc<crate::moves::state::Cuts>>,
    moves: OnceLock<Arc<crate::moves::Moves>>,
    chat_calls: OnceLock<Arc<crate::chat_calls::ChatCalls>>,
    consumer: Option<Consumer>,
    /// The connection to other modules, made from `consumer` when first needed.
    daemon_calls: OnceLock<Arc<crate::display::daemon::DaemonCalls>>,
    /// What the message bus reader wakes, kept by the app reader's start until
    /// the display store is open and the reader starts.
    bus_parts: Mutex<BusParts>,
    /// The message bus reader's counts, once it has started.
    bus_stats: OnceLock<Arc<crate::bus::Stats>>,
    on_fatal: OnFatal,
    /// What each live route was bound with: admission and `show_ui`'s provenance
    /// read only these daemon-attested facts.
    routes: Mutex<HashMap<RouteHandle, RouteBinding>>,
    /// The routes bound when the daemon announced an in-place upgrade. They
    /// all belong to the connection the upgrade ends, and the SDK never
    /// reports them gone, so they are dropped once the new connection is up.
    upgrade_routes: Mutex<Vec<RouteHandle>>,
    /// When this process finished opening its stores and services, until the
    /// first route is bound. Logged with that bind, so a slow first bind after
    /// a start shows whether the module or its connection held it up.
    opened_at: Mutex<Option<std::time::Instant>>,
    /// The app reader's background work, each task with its name: receipt
    /// pruning, the follow-up of held sends, and upload cleanup. They run for
    /// the module's whole life, so one that has finished has failed.
    background: Mutex<Vec<(&'static str, tokio::task::JoinHandle<()>)>>,
    #[cfg(feature = "show-ui")]
    executor: Box<dyn NativeExecutor>,
}

impl OccipitalHandler {
    pub fn new(consumer: Option<Consumer>, on_fatal: OnFatal) -> Self {
        Self {
            store: OnceLock::new(),
            damaged: OnceLock::new(),
            app: OnceLock::new(),
            display: OnceLock::new(),
            display_views: OnceLock::new(),
            call_pins: Default::default(),
            notices: Default::default(),
            tool_display: OnceLock::new(),
            sends: OnceLock::new(),
            notice_store: OnceLock::new(),
            cuts: OnceLock::new(),
            moves: OnceLock::new(),
            chat_calls: OnceLock::new(),
            consumer,
            daemon_calls: OnceLock::new(),
            bus_parts: Mutex::new(None),
            bus_stats: OnceLock::new(),
            on_fatal,
            routes: Mutex::new(HashMap::new()),
            upgrade_routes: Mutex::new(Vec::new()),
            opened_at: Mutex::new(None),
            background: Mutex::new(Vec::new()),
            #[cfg(feature = "show-ui")]
            executor: Box::new(crate::native::Executor(crate::native::Language)),
        }
    }

    /// Serve the app reader with `app` instead of the one HELLO_ACK builds, so
    /// tests can drive it with their own runners.
    pub fn with_app_reader(self, app: Arc<AppReader>) -> Self {
        let _ = self.app.set(app);
        self
    }

    /// Serve display writes from `display` instead of the file HELLO_ACK opens,
    /// for tests whose daemon names no store.
    pub fn with_display(self, display: crate::display::State) -> Self {
        let _ = self.display.set(display);
        self
    }

    /// Serve the agent-data participant from `moves` instead of the one
    /// HELLO_ACK builds, for tests whose daemon names no store.
    pub fn with_moves(self, moves: Arc<crate::moves::Moves>) -> Self {
        let _ = self.moves.set(moves);
        self
    }

    fn binding(&self, handle: RouteHandle) -> Option<RouteBinding> {
        self.routes
            .lock()
            .ok()
            .and_then(|routes| routes.get(&handle).cloned())
    }

    fn dispatch(&self, handle: RouteHandle, body: &[u8]) -> HandlerOutcome {
        let request: Request = match serde_json::from_slice(body) {
            Ok(request) => request,
            Err(error) => {
                return HandlerOutcome::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                }
            }
        };
        if matches!(request.name.as_str(), "role.describe" | "tool.catalog") {
            return discovery(&request.name, &request.arguments);
        }
        #[cfg(feature = "show-ui")]
        {
            self.dispatch_show_ui(handle, request)
        }
        #[cfg(not(feature = "show-ui"))]
        {
            let _ = handle;
            HandlerOutcome::Error {
                code: "unknown_tool".into(),
                message: "ck-occipital serves no tools in this build".into(),
            }
        }
    }

    #[cfg(feature = "show-ui")]
    fn dispatch_show_ui(&self, handle: RouteHandle, request: Request) -> HandlerOutcome {
        if request.name != crate::manifest::SHOW_UI {
            return HandlerOutcome::Error {
                code: "unknown_tool".into(),
                message: "ck-occipital serves only show_ui".into(),
            };
        }
        let stamp = match self.routes.lock() {
            Ok(routes) => routes
                .get(&handle)
                .map(|(principal, _, scope, _, _)| RouteStamp {
                    scope: scope.clone(),
                    principal: principal.clone(),
                })
                .unwrap_or_default(),
            Err(_) => return internal("route stamps are unavailable"),
        };
        let now_ms = match SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
        {
            Some(now) => now,
            None => return internal("receipt time is unavailable"),
        };
        let now = match occipital_lang::Decimal::from_integer(i128::from(now_ms)) {
            Ok(now) => now,
            Err(error) => return internal(error.code()),
        };
        match show_ui::prepare(
            &request.arguments,
            request.output_refs.as_ref().map(|raw| raw.get().as_bytes()),
            &stamp,
            now_ms,
            now,
        ) {
            Ok(call) => self
                .executor
                .execute(call, self.store.get().map(AsRef::as_ref)),
            Err(refusal) => crate::native::refused(refusal),
        }
    }

    /// Build the app reader over the store HELLO_ACK opened, and start its
    /// background work. A table that cannot be opened stops the process, as the
    /// store itself does.
    fn start_app_reader(
        &self,
        store: &Store,
        cuts: Arc<crate::moves::state::Cuts>,
    ) -> Result<bool, crate::Error> {
        if self.app.get().is_some() {
            return Ok(false);
        }
        let receipts = app_reader::send_store::Receipts::open(store.shared())?;
        crate::removal::migrate(&store.shared())?;
        let uploads = app_reader::uploads::Uploads::open(store.shared(), store.data_root())?;
        // No follower, resender or cleanup may see the previous computer's work.
        let restoring = crate::backup::restore::prepare(store)?;
        let resolver = Arc::new(match &self.consumer {
            Some(consumer) => app_reader::broca::LazyBrocaSources::live(
                consumer.connection_file.clone(),
                self.call_pins.clone(),
                self.notices.clone(),
            ),
            None => app_reader::broca::LazyBrocaSources::unavailable(),
        });
        let sends = Arc::new(
            app_reader::send::Sender::new(resolver.clone(), Some(receipts))
                .with_uploads(Some(uploads.clone())),
        );
        sends.set_moves(cuts);
        let mut background = sends.start();
        background.push(("upload cleanup", uploads.start()));
        let _ = self.sends.set(sends.clone());
        let app = AppReader::with_sender(resolver, sends.clone()).with_uploads(Some(uploads));
        app.quick_restore.arm(store.data_root())?;
        if let Some(calls) = self.daemon_calls() {
            let names = Arc::new(crate::display::model_names::ModelNames::new(Arc::new(
                crate::display::model_names::DaemonNameSources::new(calls.clone()),
            )));
            app.set_model_names(names.clone());
            app.set_commands(Arc::new(crate::commands::Commands::new(Arc::new(
                crate::commands::DaemonModules::new(calls.clone()),
            ))));
            // Started once the display store is open too ([`Self::start_bus`]),
            // since the records the bus announces are stored there.
            if let Ok(mut parts) = self.bus_parts.lock() {
                *parts = Some((sends, Some(names)));
            }
        }
        if self.app.set(Arc::new(app)).is_ok() {
            if let Ok(mut tasks) = self.background.lock() {
                tasks.extend(background);
            }
        } else {
            background.iter().for_each(|(_, task)| task.abort());
        }
        Ok(restoring)
    }
}

/// Watches are held open for as long as an app shows a chat, so they wait in
/// their own pool and can never take the slots reads and sends need. The pool
/// is a little larger than the watch limit, so the watch past the limit gets
/// its `watch_capacity` refusal at once instead of waiting for a slot.
const WATCH_SLOTS: usize = occipital_app_reader::watches::MAX_OPEN_WATCHES + 4;

const DAMAGED: &str = "The Chat Views database is damaged. Run ck doctor and restore a backup.";
const STORE_DAMAGED: &str = "store_damaged";

fn damage_detail(causes: &cortexkit_causes::Causes) -> Value {
    serde_json::json!({"causes": causes, "retryable": false})
}

fn damage(error: &(dyn std::error::Error + 'static)) -> Option<cortexkit_causes::Causes> {
    if let Some(store) = error.downcast_ref::<cortexkit_store::StoreError>() {
        return store
            .is_damaged()
            .then(|| store.cause(crate::MODULE_ID).into());
    }
    let sql = error.downcast_ref::<rusqlite::Error>()?;
    cortexkit_store::sqlite_error_is_damaged(sql)
        .then(|| cortexkit_store::sqlite_error_cause(sql, crate::MODULE_ID).into())
}

#[async_trait]
impl ModuleHandler for OccipitalHandler {
    /// An empty settings schema: Chat Views has no settings (see `settings`).
    fn config_declaration(&self) -> Option<subc_client_rs::config::ConfigDeclareRequest> {
        Some(crate::settings::declaration())
    }

    /// The only view an empty schema allows is empty, so there is nothing to
    /// apply.
    async fn config_apply(
        &self,
        _view: subc_client_rs::config::ConfigView,
    ) -> Result<(), Vec<String>> {
        Ok(())
    }

    async fn handle(&self, ctx: RequestCtx, body: Vec<u8>) -> HandlerOutcome {
        if let Some(causes) = self.damaged.get() {
            if app_reader::restore_preview::local(self.binding(ctx.route_handle()).as_ref()) {
                if let Some(answer) = app_reader::restore_preview::unreadable(body) {
                    return answer;
                }
            }
            return HandlerOutcome::ErrorWithDetail {
                code: STORE_DAMAGED.into(),
                message: DAMAGED.into(),
                detail: damage_detail(causes),
            };
        }
        let handle = ctx.route_handle();
        let binding = self.binding(handle);
        let to_moves = binding.as_ref().is_some_and(|(_, target, ..)| {
            matches!(target, RouteTarget::InternalService { module_id, service_id }
                if module_id == crate::MODULE_ID && service_id == crate::moves::SERVICE_ID)
        });
        if to_moves {
            let caller = binding
                .as_ref()
                .and_then(|(principal, ..)| principal.as_ref());
            return match self.moves.get() {
                Some(moves) => moves.serve(caller, &body).await,
                None => HandlerOutcome::Error {
                    code: "unavailable".into(),
                    message: "agent moves start once the stores are open; retry".into(),
                },
            };
        }
        let to_app_reader = binding.as_ref().is_some_and(|(_, target, ..)| {
            matches!(target, RouteTarget::ManagementSurface { module_id } if module_id == crate::MODULE_ID)
        });
        if !to_app_reader {
            #[derive(Deserialize)]
            struct Named {
                name: String,
                #[serde(default)]
                arguments: Value,
            }
            if let Ok(named) = serde_json::from_slice::<Named>(&body) {
                if named.name == cortexkit_role_tool_display::DISPLAY_WRITE {
                    let writer = binding.and_then(|(principal, ..)| principal);
                    let attested = writer.clone();
                    // Wake and notice records are kept with the notices, not
                    // the display data (`crate::notices`).
                    let outcome = match named.arguments.get("kind").and_then(Value::as_str) {
                        Some("wake") => {
                            crate::notices::wakes::write(
                                self.notices.get(),
                                writer,
                                &named.arguments,
                            )
                            .await
                        }
                        Some("notice") => {
                            crate::notices::notice_records::write(
                                self.notices.get(),
                                self.display_views.get(),
                                writer,
                                &named.arguments,
                            )
                            .await
                        }
                        _ => {
                            crate::display::write(
                                self.display.get(),
                                self.display_views.get(),
                                self.tool_display.get().map(|tool| tool.hints()),
                                writer,
                                &named.arguments,
                            )
                            .await
                        }
                    };
                    crate::display::write_refused(attested.as_ref(), &named.arguments, &outcome);
                    return outcome;
                }
            }
            return self.dispatch(handle, &body);
        }
        match self.app.get() {
            Some(app) => app.serve(binding, ctx, body).await,
            None => HandlerOutcome::Error {
                code: "provider_unavailable".into(),
                message: "the app reader starts once the daemon names the store; retry".into(),
            },
        }
    }

    async fn on_bind(&self, request: &RouteBindRequest) -> BindDecision {
        if let Some(causes) = self.damaged.get() {
            if !app_reader::restore_preview::local(Some(&app_reader::binding(request))) {
                return BindDecision::reject_with_detail(
                    STORE_DAMAGED,
                    DAMAGED,
                    damage_detail(causes),
                );
            }
        }
        if let Some(opened) = self.opened_at.lock().ok().and_then(|mut at| at.take()) {
            tracing::info!(
                after_open_ms = opened.elapsed().as_millis(),
                "first route bound since start"
            );
        }
        match self.routes.lock() {
            Ok(mut routes) => {
                routes.insert(request.handle, app_reader::binding(request));
                BindDecision::accept()
            }
            Err(_) => BindDecision::reject("internal", "route stamps are unavailable"),
        }
    }

    async fn on_route_gone(&self, handle: &RouteHandle) {
        if let Ok(mut routes) = self.routes.lock() {
            routes.remove(handle);
        }
        if let Some(app) = self.app.get() {
            app.end_route(handle.channel, handle.epoch);
        }
    }

    fn request_pools(&self) -> RequestPools {
        RequestPools::new().with_long_held(WATCH_SLOTS, |body| {
            if app_reader::is_watch(body) {
                RequestClass::long_held().with_op("app_watch")
            } else {
                RequestClass::default_pool()
            }
        })
    }

    async fn on_draining(&self, _reason: RouteCloseReason, _deadline: std::time::SystemTime) {
        // Each watch ends with its StreamEnd now, before the daemon's GOODBYE,
        // so an app reconnects to the next instance instead of waiting on a
        // route that will never answer again.
        if let Some(app) = self.app.get() {
            app.shutdown();
        }
    }

    /// The daemon is about to replace itself in place and carry this process
    /// over (`live-upgrade/v1`). Every route and watch belongs to the
    /// connection about to end. Each watch ends with its StreamEnd now, as on a
    /// drain, so an app reconnects as soon as the new daemon is up. Everything
    /// else carries on: the stores stay open, and calls to other modules fail
    /// over to the new daemon as they would across any reconnect.
    async fn on_upgrading(&self, _notice: UpgradeNotice) {
        let routes = self.begin_upgrade();
        tracing::info!(
            routes,
            "daemon upgrade announced; ending watches on this connection"
        );
    }

    /// The new daemon took this process back: drop the old connection's routes.
    /// Occipital owns no scopes and has no settings, so nothing else is
    /// rebuilt here. Its own connections to other modules reconnect when next
    /// used, and the message bus never went through the daemon.
    async fn on_reconnected(
        &self,
        _handle: &ModuleHandle,
        _scope_sync: Option<Result<ScopeSyncReply, ScopeCallError>>,
    ) {
        let dropped = self.finish_upgrade();
        tracing::info!(dropped, "resumed on the upgraded daemon");
    }

    async fn on_hello_ack(&self, ack: &ModuleHelloAckBody) {
        // A reconnect delivers HELLO_ACK again. The store stays open across
        // it: reopening would contend with this process's own lease.
        if self.store.get().is_some() || self.damaged.get().is_some() {
            return;
        }
        let began = std::time::Instant::now();
        match crate::backup::restore::refused(ack) {
            Ok(false) => (),
            Ok(true) => {
                return (self.on_fatal)(Fatal::new(
                    EXIT_STORE_FAILURE,
                    store::UNAVAILABLE_PREFIX,
                    "restore already refused",
                ))
            }
            Err(error) => {
                return (self.on_fatal)(Fatal::new(
                    EXIT_STORE_FAILURE,
                    store::UNAVAILABLE_PREFIX,
                    error,
                ))
            }
        }
        let stop = |fatal: Fatal| {
            let newer = fatal.line.starts_with(store::VERSION_UNSUPPORTED_PREFIX)
                || fatal.line.ends_with("_schema_ahead");
            crate::backup::restore::refuse(ack, newer);
            (self.on_fatal)(fatal)
        };
        let opened = match store::descriptor_from_ack(ack).and_then(|d| store::open(&d)) {
            Ok(opened) => Arc::new(opened),
            Err(error) => {
                if let store::OpenError::Store(failure) = &error {
                    if let Some(causes) = damage(failure) {
                        crate::backup::restore::refuse(ack, false);
                        let _ = self.damaged.set(causes);
                        return;
                    }
                }
                return stop(error.fatal());
            }
        };
        let cuts = self
            .cuts
            .get_or_init(|| Arc::new(crate::moves::state::Cuts::unopened(opened.data_root())))
            .clone();
        if let Err(error) = cuts.recover() {
            tracing::error!(%error,"cannot read agent move records; sends are refused");
        }
        let restoring = match self.start_app_reader(&opened, cuts.clone()) {
            Ok(restoring) => restoring,
            Err(error) => {
                if let Some(causes) = damage(error.as_ref()) {
                    crate::backup::restore::refuse(ack, false);
                    let _ = self.damaged.set(causes);
                    return;
                }
                return stop(Fatal::new(
                    EXIT_STORE_FAILURE,
                    store::UNAVAILABLE_PREFIX,
                    error,
                ));
            }
        };
        let display = self.open_display(ack, &opened);
        let notices = self.open_notices(ack, &opened);
        if let (Some(crate::display::State::Open(display)), Some(notices), Some(app)) =
            (self.display.get(), self.notice_store.get(), self.app.get())
        {
            let stores = Arc::new(crate::moves::Stores {
                display: display.clone(),
                notices: notices.clone(),
                store: opened.shared(),
            });
            app.set_preview_stores(stores.clone());
            if let Some(calls) = self.daemon_calls() {
                app.quick_restore
                    .start(opened.data_root().to_owned(), stores, calls);
            }
        }
        if restoring {
            if let Some(fatal) = display.or(notices) {
                return stop(fatal);
            }
            if let Err(error) = crate::backup::restore::accept(&opened) {
                return stop(Fatal::new(
                    EXIT_STORE_FAILURE,
                    store::UNAVAILABLE_PREFIX,
                    error,
                ));
            }
        }
        self.open_moves(&opened, cuts);
        self.open_removal(&opened);
        self.start_bus();
        self.keep_chats_ready();
        // Without the catalog, Engram skips the store; serving goes on.
        let display = match self.display.get() {
            Some(crate::display::State::Open(store)) => crate::backup::wal(store.files().records),
            _ => None,
        };
        let notices = self
            .notice_store
            .get()
            .and_then(|store| crate::backup::wal(store.file()));
        let taken = match self.display.get() {
            Some(crate::display::State::Open(store)) => store.is_taken_over(),
            _ => false,
        };
        let (root, file) = (opened.data_root(), opened.file_name());
        if let Err(error) = crate::backup::write_catalog(root, file, display, notices, taken) {
            tracing::warn!(%error, "cannot write the Engram backup catalog");
        }
        let _ = self.store.set(opened);
        tracing::info!(
            elapsed_ms = began.elapsed().as_millis(),
            "stores and services open"
        );
        if let Ok(mut at) = self.opened_at.lock() {
            *at = Some(std::time::Instant::now());
        }
    }

    async fn health_answer(&self) -> HealthAnswer {
        HealthAnswer::from(self.health().await).with_causes(self.damaged.get().cloned())
    }

    async fn health(&self) -> HealthReport {
        if self.damaged.get().is_some() {
            return HealthReport {
                status: HealthStatus::Failing,
                detail: Some("store.db is damaged".into()),
                metrics: None,
                summary: Some(DAMAGED.into()),
            };
        }
        // Read from memory only: a health check must answer even while a
        // write holds the store. Dispatch saturation is folded in by the SDK.
        if self.cuts.get().is_some_and(|cuts| !cuts.readable()) {
            return HealthReport {
                status: HealthStatus::Failing,
                detail: Some("agent move records are unreadable".into()),
                metrics: None,
                summary: Some(
                    "Can't read its records of Fonso moves, so it refuses messages to chats."
                        .into(),
                ),
            };
        }
        if let Some(missing) = self.unopened_file() {
            return missing;
        }
        match (self.store.get(), self.app.get()) {
            (Some(store), Some(app)) => match self.stopped_background().as_slice() {
                [] => {
                    let summary = app.quick_restore.problem().map(str::to_owned);
                    HealthReport {
                        status: if summary.is_some() {
                            HealthStatus::Degraded
                        } else {
                            HealthStatus::Ok
                        },
                        detail: Some(format!("store open at lease epoch {}", store.epoch())),
                        metrics: self
                            .bus_stats
                            .get()
                            .map(|stats| serde_json::json!({"bus": stats.metrics()})),
                        summary,
                    }
                }
                // Reads still work, but held sends are no longer followed or
                // expired receipts no longer pruned, and nothing else says so.
                stopped => HealthReport {
                    status: HealthStatus::Failing,
                    detail: Some(format!(
                        "app reader background work stopped: {}",
                        stopped.join(", ")
                    )),
                    metrics: None,
                    summary: Some(
                        "Some background work stopped, so waiting messages are no longer followed."
                            .into(),
                    ),
                },
            },
            _ => HealthReport {
                status: HealthStatus::Degraded,
                detail: Some("waiting for HELLO_ACK to name the store".into()),
                metrics: None,
                summary: Some("Starting: waiting for the daemon to name its storage.".into()),
            },
        }
    }
}

impl OccipitalHandler {
    /// Note the routes the upgrade's connection holds and end its watches.
    /// Returns how many routes it holds.
    fn begin_upgrade(&self) -> usize {
        let held: Vec<RouteHandle> = match self.routes.lock() {
            Ok(routes) => routes.keys().copied().collect(),
            Err(_) => Vec::new(),
        };
        let count = held.len();
        if let Ok(mut noted) = self.upgrade_routes.lock() {
            *noted = held;
        }
        if let Some(app) = self.app.get() {
            app.end_watches();
        }
        count
    }

    /// Forget the routes [`Self::begin_upgrade`] noted. A route the new
    /// connection binds has a handle of its own, even on the same channel
    /// and epoch, so it is never among them. Returns how many were dropped.
    fn finish_upgrade(&self) -> usize {
        let noted = match self.upgrade_routes.lock() {
            Ok(mut noted) => std::mem::take(&mut *noted),
            Err(_) => return 0,
        };
        match self.routes.lock() {
            Ok(mut routes) => noted
                .iter()
                .filter(|handle| routes.remove(handle).is_some())
                .count(),
            Err(_) => 0,
        }
    }

    /// Open the notices file beside the store and start keeping notices. A
    /// file that can't be opened is logged, and
    /// chats are served without their notices.
    fn open_notices(&self, ack: &ModuleHelloAckBody, store: &Store) -> Option<Fatal> {
        let opened = store::descriptor_from_ack(ack).and_then(|descriptor| {
            crate::notices::NoticeStore::open(&descriptor, store.data_root())
        });
        match opened {
            Ok(file) => {
                let file = Arc::new(file);
                let _ = self.notice_store.set(file.clone());
                let (notices, task) = crate::notices::Notices::start(file);
                let _ = self.notices.set(notices.clone());
                if let Some(app) = self.app.get() {
                    app.set_notices(notices);
                }
                if let Ok(mut tasks) = self.background.lock() {
                    tasks.push(("notice keeping", task));
                }
            }
            Err(error) => {
                let fatal = error.fatal();
                let reason = &fatal.line;
                tracing::error!(%reason, "cannot open the notices file; notices are not served");
                return Some(fatal);
            }
        }
        None
    }

    /// Open the display file beside the store and start its pruning. A file
    /// that can't be opened is logged, and writes are refused from then on:
    /// chats are served without display data.
    fn open_display(&self, ack: &ModuleHelloAckBody, store: &Store) -> Option<Fatal> {
        use crate::display::{store::DisplayStore, State};
        if self.display.get().is_some() {
            return None;
        }
        let opened = store::descriptor_from_ack(ack)
            .and_then(|descriptor| DisplayStore::open(&descriptor, store.data_root()));
        let state = match opened {
            Ok(display) => {
                let display = Arc::new(display);
                let hints = tokio::sync::broadcast::channel(crate::display::app::HINTS).0;
                let root = store.data_root().to_owned();
                let file = store.file_name().to_owned();
                // From then on the new file is the one to back up.
                let done = move |display: &DisplayStore| {
                    let pages = crate::backup::wal(display.files().records);
                    let data = std::path::Path::new(&root);
                    if let Err(error) = crate::backup::write_catalog(data, &file, pages, None, true)
                    {
                        tracing::warn!(%error, "cannot write the Engram backup catalog");
                    }
                };
                let taking_over = crate::display::store::start_taking_over(
                    display.clone(),
                    store.data_root().to_owned(),
                    done,
                );
                let mut started = vec![
                    (
                        "display pruning",
                        crate::display::store::start_pruning(display.clone()),
                    ),
                    ("taking old cards over", taking_over),
                ];
                if let Some(calls) = self.daemon_calls() {
                    let providers = crate::display::views::DaemonProviders::new(calls);
                    let (fetcher, task) = crate::display::views::start(
                        display.clone(),
                        Arc::new(providers),
                        Some(hints.clone()),
                    );
                    let _ = self.display_views.set(fetcher);
                    started.push(("display view fetching", task));
                }
                let (call_pins, task) = crate::display::call_pins::start(
                    display.clone(),
                    self.display_views.get().cloned(),
                );
                let _ = self.call_pins.set(call_pins);
                started.push(("call pin keeping", task));
                let tool = Arc::new(crate::display::app::ToolDisplay::new(
                    display.clone(),
                    self.display_views.get().cloned(),
                    hints,
                ));
                if let Some(calls) = self.daemon_calls() {
                    tool.set_reads(Arc::new(crate::display::views::DaemonProviders::new(calls)));
                }
                if let Some(app) = self.app.get() {
                    app.set_tool_display(tool.clone());
                }
                let _ = self.tool_display.set(tool);
                if let Ok(mut tasks) = self.background.lock() {
                    tasks.extend(started);
                }
                State::Open(display)
            }
            Err(error) => {
                let fatal = error.fatal();
                let reason = fatal.line.clone();
                tracing::error!(%reason, "cannot open the display store; display writes are refused");
                let _ = self.display.set(State::Failed(reason));
                return Some(fatal);
            }
        };
        let _ = self.display.set(state);
        None
    }

    /// Open the record of agent moves in the module's data folder, so sends to
    /// a moving or moved chat are held, and serve the agent-data participant
    /// once the files it copies are open. Without them, or without a daemon
    /// connection to reach Entorhinal and Engram, Entorhinal's calls are
    /// refused, retryably.
    fn open_moves(&self, store: &Store, cuts: Arc<crate::moves::state::Cuts>) {
        let retry = cuts.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                if !retry.readable() {
                    let retry = retry.clone();
                    if let Ok(Err(error)) =
                        tokio::task::spawn_blocking(move || retry.recover()).await
                    {
                        tracing::debug!(%error,"move records remain unreadable");
                    }
                }
            }
        });
        if let Ok(mut tasks) = self.background.lock() {
            tasks.push(("move records recovery", task));
        }
        let (Some(crate::display::State::Open(display)), Some(notices), Some(calls), Some(app)) = (
            self.display.get(),
            self.notice_store.get(),
            self.daemon_calls(),
            self.app.get(),
        ) else {
            return;
        };
        let moves = crate::moves::Moves::new(
            cuts,
            Arc::new(crate::moves::remote::DaemonRemote(calls)),
            self.chat_calls(app, display),
            Arc::new(crate::moves::Stores {
                display: display.clone(),
                notices: notices.clone(),
                store: store.shared(),
            }),
            crate::display::store::now_ms,
        );
        let _ = self.moves.set(Arc::new(moves));
    }

    /// What learns the tool calls of whole chats, one for moves and removals.
    fn chat_calls(
        &self,
        app: &Arc<AppReader>,
        display: &Arc<crate::display::store::DisplayStore>,
    ) -> Arc<crate::chat_calls::ChatCalls> {
        self.chat_calls
            .get_or_init(|| crate::chat_calls::ChatCalls::new(app.clone(), display.clone()))
            .clone()
    }

    /// Serve a project removal's part here once the display and notices files
    /// are open and other modules can be reached, and start the work that
    /// follows its receipts. Without them its preview and status are refused,
    /// retryably.
    fn open_removal(&self, store: &Store) {
        let (Some(crate::display::State::Open(display)), Some(notices), Some(calls), Some(app)) = (
            self.display.get(),
            self.notice_store.get(),
            self.daemon_calls(),
            self.app.get(),
        ) else {
            return;
        };
        let removal = crate::removal::Removal::new(
            Arc::new(crate::moves::Stores {
                display: display.clone(),
                notices: notices.clone(),
                store: store.shared(),
            }),
            Arc::new(crate::removal::DaemonRemote(calls)),
            self.chat_calls(app, display),
            crate::display::store::now_ms,
        );
        app.set_removal(removal.clone());
        if let Ok(mut tasks) = self.background.lock() {
            tasks.push(("project removal", removal.start()));
        }
    }

    /// Keep every agent's chat ready, once the files that its cards and notices
    /// come from are open.
    fn keep_chats_ready(&self) {
        let (Some(app), Some(calls)) = (self.app.get(), self.daemon_calls()) else {
            return;
        };
        let agents = Arc::new(app_reader::ready::DaemonAgents(calls));
        let task = app_reader::ready::start(app.clone(), agents);
        if let Ok(mut tasks) = self.background.lock() {
            tasks.push(("keeping chats ready", task));
        }
    }

    /// Start the message bus reader once the app reader and the display store
    /// are open, with what each event wakes. Without a daemon connection there
    /// is no bus to read.
    fn start_bus(&self) {
        let Some(calls) = self.daemon_calls() else {
            return;
        };
        let Some((sends, model_names)) = self
            .bus_parts
            .lock()
            .ok()
            .and_then(|mut parts| parts.take())
        else {
            return;
        };
        let records = crate::display::pull::Sink {
            state: self.display.get().cloned(),
            views: self.display_views.get().cloned(),
            hints: self.tool_display.get().map(|tool| tool.hints().clone()),
            notices: self.notices.get().cloned(),
        };
        let task = crate::bus::start(
            calls.clone(),
            crate::bus::Handlers {
                sends,
                model_names,
                records: Some((
                    Arc::new(crate::display::pull::DaemonProviders::new(calls)),
                    records,
                )),
                views: self.display_views.get().cloned(),
                stats: self.bus_stats.get_or_init(Default::default).clone(),
            },
        );
        if let Ok(mut tasks) = self.background.lock() {
            tasks.push(("message bus reader", task));
        }
    }

    /// The one connection this module calls other modules on, for views and
    /// model names; `None` when the daemon gave no connection file.
    fn daemon_calls(&self) -> Option<Arc<crate::display::daemon::DaemonCalls>> {
        let consumer = self.consumer.as_ref()?;
        Some(
            self.daemon_calls
                .get_or_init(|| {
                    crate::display::daemon::DaemonCalls::new(consumer.connection_file.clone())
                })
                .clone(),
        )
    }

    /// What the health says when a file beside the store couldn't be opened at
    /// the start. Chats work without it, so it isn't a failure, which would take an
    /// update back. Nothing tries again, so the person has to know.
    fn unopened_file(&self) -> Option<HealthReport> {
        self.store.get()?;
        let (file, missing) = if !matches!(self.display.get(), Some(crate::display::State::Open(_)))
        {
            ("display", "the cards of tool calls")
        } else if self.notice_store.get().is_none() {
            ("notices", "notices and calls")
        } else {
            return None;
        };
        Some(HealthReport {
            status: HealthStatus::Degraded,
            detail: Some(format!("the {file} file isn't open")),
            metrics: None,
            summary: Some(format!(
                "Can't open its file for {missing}, so chats show without them. Run `ck doctor`, which says what helps."
            )),
        })
    }

    /// The names of background tasks that have finished. The list is written
    /// once at startup, so `try_lock` only fails then; a health check never
    /// waits for it.
    fn stopped_background(&self) -> Vec<&'static str> {
        match self.background.try_lock() {
            Ok(tasks) => tasks
                .iter()
                .filter(|(_, task)| task.is_finished())
                .map(|(name, _)| *name)
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl Drop for OccipitalHandler {
    fn drop(&mut self) {
        if let Ok(tasks) = self.background.get_mut() {
            tasks.iter().for_each(|(_, task)| task.abort());
        }
    }
}

/// Connect to the daemon and serve until it ends the connection.
pub fn run(consumer: Consumer) -> Result<(), Fatal> {
    let manifest = crate::manifest::manifest()
        .map_err(|error| Fatal::new(EXIT_SERVE_FAILURE, "ck-occipital:", error))?;
    // The main thread runs the runtime's `block_on`, so it is protected like
    // the runtime's own threads.
    subc_os::protect_current_thread().map_err(|error| {
        Fatal::new(
            EXIT_SERVE_FAILURE,
            "ck-occipital: cannot protect the main thread:",
            error,
        )
    })?;
    let runtime = runtime().map_err(|error| {
        Fatal::new(
            EXIT_SERVE_FAILURE,
            "ck-occipital: cannot start the runtime:",
            error,
        )
    })?;
    runtime
        .block_on(
            // Declares `live-upgrade/v1`: an in-place daemon upgrade carries
            // this process over instead of restarting it (`on_upgrading`,
            // `on_reconnected`).
            ServeOptions::default().with_live_upgrade(true).serve(
                manifest,
                OccipitalHandler::new(Some(consumer), Box::new(exit_with)),
            ),
        )
        .map_err(|error| Fatal::new(EXIT_SERVE_FAILURE, "ck-occipital: serving failed:", error))
}

/// The module's runtime. Each of its worker and blocking-pool threads
/// protects itself before it runs anything: on Windows, a thread left with
/// the default access list can be suspended, read or rewritten by any other
/// program running as the same user (`subc_os::protect_current_thread`; a
/// no-op elsewhere).
fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .on_thread_start(protect_runtime_thread)
        .enable_all()
        .build()
}

/// Protect a runtime thread as it starts. A thread that can't be protected
/// means a broken environment, and Occipital won't serve from one
/// unprotected, so the process exits and supervision restarts it.
fn protect_runtime_thread() {
    if let Err(error) = subc_os::protect_current_thread() {
        exit_with(Fatal::new(
            EXIT_SERVE_FAILURE,
            "ck-occipital: cannot protect a runtime thread:",
            error,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "show-ui")]
    use crate::show_ui::tests::{arguments, descriptor};
    #[cfg(feature = "show-ui")]
    use cortexkit_role_tool_provider::result::ToolResult;
    use serde_json::json;
    use subc_client_rs::test_support::ModuleHarness;
    use subc_protocol::{FrameType, Principal};

    /// The module's runtime starts, and its worker and blocking-pool threads
    /// run work after protecting themselves. On Windows this is where a
    /// failing protection would end the test process.
    #[test]
    fn the_runtime_runs_work_on_protected_threads() {
        let runtime = runtime().unwrap();
        let answer = runtime.block_on(async {
            let worker = tokio::spawn(async { 1 }).await.unwrap();
            let blocking = tokio::task::spawn_blocking(|| 2).await.unwrap();
            worker + blocking
        });
        assert_eq!(answer, 3);
    }

    /// A route to the management surface from a phone, as Callosum binds it.
    fn app_route(channel: u16) -> RouteBindRequest {
        let mut request = RouteBindRequest::new(
            RouteHandle::detached(channel, 1),
            RouteTarget::ManagementSurface {
                module_id: crate::MODULE_ID.into(),
            },
            subc_protocol::BindIdentity::new("fed-phone:0123456789abcdef0123456789abcdef", "app"),
        );
        request.principal = Some(Principal::Reserved {
            module_id: "callosum".into(),
        });
        request
    }

    fn app_request(method: &str, params: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({ "method": method, "params": params })).unwrap()
    }

    fn reply_body(frame: &subc_protocol::Frame) -> Value {
        serde_json::from_slice(&frame.body).unwrap()
    }

    /// Through the SDK, a management-surface route reaches the app reader: a read
    /// answers `{"result": …}`, a watch streams until the app cancels it, and a
    /// refusal keeps its code. A tool-provider route on the same connection still
    /// reaches the tools.
    #[tokio::test]
    async fn app_routes_reach_the_reader_and_tool_routes_the_tools() {
        let app = crate::app_reader::tests::one_chat_reader();
        let serving = app.clone();
        let mut harness = ModuleHarness::start(
            |_| OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(serving),
            [],
        )
        .await;
        let route = harness.bind_route(app_route(7)).await;

        let corr = harness
            .send_request(
                route,
                app_request("session.details", json!({"session": "s"})),
            )
            .await;
        let reply = harness.read_reply(route, corr).await;
        assert_eq!(reply.header.ty, FrameType::Response);
        assert_eq!(reply_body(&reply)["result"]["incarnation"], "inc-a");

        let corr = harness
            .send_request(
                route,
                app_request("session.chat_watch", json!({"session": "s"})),
            )
            .await;
        let opened = harness.next_frame().await.unwrap();
        assert_eq!(opened.header.ty, FrameType::StreamData, "{opened:?}");
        assert_eq!(app.watches.open_count(), 1);
        harness.cancel_request(route, corr).await;
        let ended = harness.read_reply(route, corr).await;
        assert_eq!(ended.header.ty, FrameType::StreamEnd, "{ended:?}");

        let corr = harness
            .send_request(route, app_request("session.unknown", json!({})))
            .await;
        let refused = harness.read_reply(route, corr).await;
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(reply_body(&refused)["code"], "invalid_request");

        let mut tools = RouteBindRequest::new(
            RouteHandle::detached(8, 1),
            RouteTarget::ToolProvider {
                module_id: crate::MODULE_ID.into(),
            },
            subc_protocol::BindIdentity::new("broca", "s"),
        );
        tools.principal = Some(Principal::Reserved {
            module_id: "broca".into(),
        });
        let tools = harness.bind_route(tools).await;
        let corr = harness
            .send_request(
                tools,
                serde_json::to_vec(&json!({"name": "role.describe", "arguments": {}})).unwrap(),
            )
            .await;
        let reply = harness.read_reply(tools, corr).await;
        assert_eq!(reply.header.ty, FrameType::Response);
        describe::check_describe(&reply_body(&reply)).unwrap();
        // The display server's served limits (tool-display §5), which also
        // tell providers it takes start records and live output.
        assert_eq!(
            reply_body(&reply)["tool_display"],
            json!({"max_record_bytes": 16384, "max_detail_bytes": 3145728,
                   "max_completion_bytes": 16384, "loading_window_ms": 5000,
                   "start": true, "max_live_bytes": 65536})
        );
        harness.shutdown().await;
    }

    /// The agent-data service is reached only on its own internal-service
    /// route, and answers only Entorhinal there.
    #[tokio::test]
    async fn the_agent_data_route_reaches_the_move_participant() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-moves");
        let moves = crate::moves::tests::participant(&dir);
        let mut harness = ModuleHarness::start(
            |_| OccipitalHandler::new(None, Box::new(|_| {})).with_moves(moves),
            [],
        )
        .await;
        let route = |channel, principal| {
            let mut request = RouteBindRequest::new(
                RouteHandle::detached(channel, 1),
                RouteTarget::InternalService {
                    module_id: crate::MODULE_ID.into(),
                    service_id: crate::moves::SERVICE_ID.into(),
                },
                subc_protocol::BindIdentity::new("entorhinal", "move"),
            );
            request.principal = Some(principal);
            request
        };
        let describe =
            serde_json::to_vec(&json!({"method": "agent_data.describe", "params": {}})).unwrap();
        let entorhinal = harness.bind_route(route(12, reserved("entorhinal"))).await;
        let corr = harness.send_request(entorhinal, describe.clone()).await;
        let reply = harness.read_reply(entorhinal, corr).await;
        assert_eq!(reply.header.ty, FrameType::Response, "{reply:?}");
        assert_eq!(reply_body(&reply)["result"]["ref_kinds"], json!(["agent"]));

        let other = harness.bind_route(route(13, reserved("broca"))).await;
        let corr = harness.send_request(other, describe).await;
        let refused = harness.read_reply(other, corr).await;
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(reply_body(&refused)["code"], "caller_forbidden");
        harness.shutdown().await;
    }

    /// A route to Occipital's tool provider, opened by `principal`.
    fn provider_route(channel: u16, principal: Option<Principal>) -> RouteBindRequest {
        let mut request = RouteBindRequest::new(
            RouteHandle::detached(channel, 1),
            RouteTarget::ToolProvider {
                module_id: crate::MODULE_ID.into(),
            },
            subc_protocol::BindIdentity::new("aft", "s"),
        );
        request.principal = principal;
        request
    }

    fn reserved(module: &str) -> Principal {
        Principal::Reserved {
            module_id: module.into(),
        }
    }

    fn display_write(arguments: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"name": "display.write", "arguments": arguments})).unwrap()
    }

    /// A record for call `call-1` of a Broca session, claiming to come from
    /// `claimed`; the store must ignore that and keep the route's opener.
    fn record_write(claimed: &str) -> Value {
        json!({
            "runner": serde_json::to_value(reserved("broca")).unwrap(),
            "call_key": "call-1",
            "kind": "record",
            "schema_pin": "tp1:bash:0123:1",
            "writer": claimed,
            "body": {"durationMs": 5, "outcome": "success"},
        })
    }

    /// A refused `display.write` leaves one WARN line a minute for its writer,
    /// kind and code, naming the call key and never the body; a stored one
    /// leaves none. (The log capture sees only this thread, so this calls the
    /// logger as the write route does after each write.)
    #[test]
    fn a_refused_display_write_is_logged_once_a_minute() {
        #[derive(Clone, Default)]
        struct Log(Arc<std::sync::Mutex<String>>);
        impl crate::test_tracing::Capture for Log {
            fn event(&self, event: &tracing::Event<'_>) {
                if event.metadata().target() != "occipital_module::display" {
                    return;
                }
                struct Fields(String);
                impl tracing::field::Visit for Fields {
                    fn record_debug(
                        &mut self,
                        field: &tracing::field::Field,
                        value: &dyn std::fmt::Debug,
                    ) {
                        self.0.push_str(&format!("{}={value:?} ", field.name()));
                    }
                }
                let mut fields = Fields(format!("level={} ", event.metadata().level()));
                event.record(&mut fields);
                let mut text = self.0.lock().unwrap();
                text.push_str(&fields.0);
                text.push('\n');
            }
        }
        impl Log {
            fn text(&self) -> String {
                self.0.lock().unwrap().clone()
            }
        }
        let log = Log::default();
        let _guard = crate::test_tracing::enter(log.clone());
        let writer = reserved("refusedwriter");
        let mut write = record_write("");
        write["body"] = json!({"durationMs": 6, "outcome": "kept-out-of-the-log"});
        crate::display::write_refused(
            Some(&writer),
            &write,
            &HandlerOutcome::Response(br#"{"result":"stored"}"#.to_vec()),
        );
        for _ in 0..2 {
            crate::display::write_refused(
                Some(&writer),
                &write,
                &HandlerOutcome::Error {
                    code: "display_write_conflict".into(),
                    message: "kept-out-of-the-log".into(),
                },
            );
        }
        let text = log.text();
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("display write refused"))
            .collect();
        assert_eq!(lines.len(), 1, "{text}");
        for part in [
            "level=WARN",
            "reserved:refusedwriter",
            "record",
            "display_write_conflict",
            "call-1",
        ] {
            assert!(lines[0].contains(part), "{part} in {}", lines[0]);
        }
        assert!(!text.contains("kept-out-of-the-log"), "{text}");
    }

    /// Through the SDK, `display.write` on a tool-provider route is stored once
    /// under the route's attested opener, never a writer named in the params, and
    /// a route the daemon couldn't verify is refused before anything is stored.
    #[tokio::test]
    async fn display_writes_are_stored_under_the_route_s_attested_opener() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-display");
        let descriptor = crate::store::tests::descriptor(&dir);
        let display =
            Arc::new(crate::display::store::DisplayStore::open(&descriptor, dir.path()).unwrap());
        let serving = crate::display::State::Open(display.clone());
        let mut harness = ModuleHarness::start(
            |_| OccipitalHandler::new(None, Box::new(|_| {})).with_display(serving),
            [],
        )
        .await;
        let aft = harness
            .bind_route(provider_route(9, Some(reserved("aft"))))
            .await;
        for expected in ["stored", "already_stored"] {
            let corr = harness
                .send_request(aft, display_write(record_write("reserved:intruder")))
                .await;
            let reply = harness.read_reply(aft, corr).await;
            assert_eq!(reply.header.ty, FrameType::Response, "{reply:?}");
            assert_eq!(reply_body(&reply), json!({"result": expected}));
        }
        let mut missing = record_write("");
        missing.as_object_mut().unwrap().remove("call_key");
        let corr = harness.send_request(aft, display_write(missing)).await;
        let refused = harness.read_reply(aft, corr).await;
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(reply_body(&refused)["code"], "invalid_params");
        assert_eq!(reply_body(&refused)["detail"], json!({"field": "call_key"}));

        for (channel, opener) in [(10, Some(Principal::Direct)), (11, None)] {
            let route = harness.bind_route(provider_route(channel, opener)).await;
            let corr = harness
                .send_request(route, display_write(record_write("")))
                .await;
            let refused = harness.read_reply(route, corr).await;
            assert_eq!(refused.header.ty, FrameType::Error);
            assert_eq!(reply_body(&refused)["code"], "display_writer_unverified");
        }
        harness.shutdown().await;
        let stored = display.writes(&reserved("broca"), "call-1").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].writer, reserved("aft"));
    }

    /// Before HELLO_ACK names the data folder there is no display store, and a
    /// write gets the contract's retryable not-ready refusal.
    #[tokio::test]
    async fn a_display_write_before_the_store_is_named_is_refused_as_warming() {
        let mut harness =
            ModuleHarness::start(|_| OccipitalHandler::new(None, Box::new(|_| {})), []).await;
        let route = harness
            .bind_route(provider_route(9, Some(reserved("aft"))))
            .await;
        let corr = harness
            .send_request(route, display_write(record_write("")))
            .await;
        let refused = harness.read_reply(route, corr).await;
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(reply_body(&refused)["code"], "module_warming");
        harness.shutdown().await;
    }

    /// The daemon's operator-app stamp reaches admission through the SDK: a route
    /// whose opener the daemon could not verify reads when the stamp names the
    /// desktop app, and is refused without it.
    #[tokio::test]
    async fn the_operator_app_stamp_on_a_bind_reaches_admission() {
        let app = crate::app_reader::tests::one_chat_reader();
        let serving = app.clone();
        let mut harness = ModuleHarness::start(
            |_| OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(serving),
            [],
        )
        .await;
        for (channel, stamp, admitted) in [
            (
                7,
                Some(subc_protocol::peer::OperatorApp::new(
                    "alfonso-desktop",
                    4242,
                )),
                true,
            ),
            (8, None, false),
        ] {
            let mut request = app_route(channel);
            request.principal = Some(Principal::Unverified);
            request.peer.operator_app = stamp;
            let route = harness.bind_route(request).await;
            let corr = harness
                .send_request(
                    route,
                    app_request("session.details", json!({"session": "s"})),
                )
                .await;
            let reply = harness.read_reply(route, corr).await;
            if admitted {
                assert_eq!(reply.header.ty, FrameType::Response, "{reply:?}");
            } else {
                assert_eq!(reply.header.ty, FrameType::Error);
                assert_eq!(reply_body(&reply)["code"], "carrier_op_not_permitted");
            }
        }
        harness.shutdown().await;
    }

    /// A Callosum bind whose scope stamp carries subc-protocol 0.37.4's
    /// federated members (the origin module, the peer's box id, the portable
    /// project, a run id) decodes through the SDK and reaches admission. A
    /// strict older decoder refused the whole bind instead.
    ///
    /// Callosum stamps a route only to a module that declares
    /// `scope-federated/v1`, which Occipital doesn't, so the phone's routes here
    /// arrive unstamped and a stamped one is still a carrier's, refused. A
    /// module that declares it must first admit a `federated` stamp owned by
    /// Callosum, naming a phone, sim or app and no `remote_claim`.
    #[tokio::test]
    async fn a_bind_with_federated_stamp_members_decodes() {
        use subc_protocol::scope::{
            FederatedAttributes, FederatedPeerClass, FederatedProject, RemoteClaim, RootKey,
            RootKeyKind, ScopeAttributes, ScopeKind, ScopeStamp,
        };
        let app = crate::app_reader::tests::one_chat_reader();
        let serving = app.clone();
        let mut harness = ModuleHarness::start(
            |_| OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(serving),
            [],
        )
        .await;
        let mut facts = FederatedAttributes::new(
            FederatedPeerClass::Phone,
            "0123456789abcdef0123456789abcdef".into(),
            "pair:1".into(),
            "Phone".into(),
        )
        .with_origin_principal(Some(Principal::Reserved {
            module_id: "prefrontal".into(),
        }))
        .with_project(Some(FederatedProject::new(
            "project",
            RootKey::new(RootKeyKind::Remote, "owner/repo"),
        )))
        .with_remote_claim(Some(RemoteClaim::run("remote-agent").with_run_id("run-1")));
        facts.peer_box_id = Some("d".repeat(32));
        facts.validate().unwrap();
        let stamp = ScopeStamp::new(
            Principal::Reserved {
                module_id: "callosum".into(),
            },
            "peer",
            1,
            ScopeKind::Federated,
        )
        .with_attributes(ScopeAttributes::new().with_federated(Some(facts)));
        for (channel, scope) in [(7, None), (8, Some(stamp))] {
            let stamped = scope.is_some();
            let mut request = app_route(channel);
            request.scope = scope;
            let route = harness.bind_route(request).await;
            let corr = harness
                .send_request(
                    route,
                    app_request("session.details", json!({"session": "s"})),
                )
                .await;
            let reply = harness.read_reply(route, corr).await;
            if stamped {
                assert_eq!(reply.header.ty, FrameType::Error, "{reply:?}");
                assert_eq!(reply_body(&reply)["code"], "carrier_op_not_permitted");
            } else {
                assert_eq!(reply.header.ty, FrameType::Response, "{reply:?}");
            }
        }
        harness.shutdown().await;
    }

    /// Before HELLO_ACK names the store there is no app reader, and an app
    /// request is refused with a code the apps retry.
    #[tokio::test]
    async fn an_app_request_before_the_store_is_named_is_refused_as_retryable() {
        let mut harness =
            ModuleHarness::start(|_| OccipitalHandler::new(None, Box::new(|_| {})), []).await;
        let route = harness.bind_route(app_route(7)).await;
        let corr = harness
            .send_request(
                route,
                app_request("session.details", json!({"session": "s"})),
            )
            .await;
        let refused = harness.read_reply(route, corr).await;
        assert_eq!(refused.header.ty, FrameType::Error);
        assert_eq!(reply_body(&refused)["code"], "provider_unavailable");
        harness.shutdown().await;
    }

    /// A route that goes ends the watches open on it, and only those; a drain
    /// ends every watch and refuses new ones.
    #[tokio::test]
    async fn route_loss_and_drains_end_the_watches_they_cover() {
        use occipital_app_reader::watches::{OpenRefusal, WatchRoute};
        let app = Arc::new(AppReader::default());
        let handler = OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(app.clone());
        let (gone, kept) = (app_route(7), app_route(8));
        handler.on_bind(&gone).await;
        handler.on_bind(&kept).await;
        let watch = |channel: u16| {
            app.watches
                .open(WatchRoute {
                    channel: channel.into(),
                    epoch: 1,
                })
                .unwrap()
        };
        let (on_gone, on_kept) = (watch(7), watch(8));
        handler.on_route_gone(&gone.handle).await;
        assert!(*on_gone.ended().borrow());
        assert!(!*on_kept.ended().borrow());
        assert!(handler.binding(gone.handle).is_none());
        assert!(handler.binding(kept.handle).is_some());
        handler
            .on_draining(
                RouteCloseReason::Restart,
                std::time::SystemTime::now() + std::time::Duration::from_secs(30),
            )
            .await;
        assert!(*on_kept.ended().borrow());
        assert!(matches!(
            app.watches.open(WatchRoute {
                channel: 9,
                epoch: 1
            }),
            Err(OpenRefusal::Stopping)
        ));
    }

    /// An announced daemon upgrade ends every watch, as a drain does, but
    /// keeps taking new ones. Once the new connection is up, only the routes
    /// bound before the announcement are forgotten.
    #[tokio::test]
    async fn an_upgrade_ends_watches_and_forgets_only_the_old_connection_s_routes() {
        use occipital_app_reader::watches::WatchRoute;
        let app = Arc::new(AppReader::default());
        let handler = OccipitalHandler::new(None, Box::new(|_| {})).with_app_reader(app.clone());
        let (old, new) = (app_route(7), app_route(8));
        handler.on_bind(&old).await;
        let watch = |channel: u16| {
            app.watches
                .open(WatchRoute {
                    channel: channel.into(),
                    epoch: 1,
                })
                .unwrap()
        };
        let on_old = watch(7);
        assert_eq!(handler.begin_upgrade(), 1);
        assert!(*on_old.ended().borrow());
        handler.on_bind(&new).await;
        let on_new = watch(8);
        assert!(!*on_new.ended().borrow());
        assert_eq!(handler.finish_upgrade(), 1);
        assert!(handler.binding(old.handle).is_none());
        assert!(handler.binding(new.handle).is_some());
        assert!(!*on_new.ended().borrow());
        assert_eq!(handler.finish_upgrade(), 0);
    }

    #[test]
    fn only_the_chat_watch_waits_in_the_long_held_pool() {
        for (method, watch) in [
            ("session.chat_watch", true),
            ("session.chat_read", false),
            ("session.transcript_page", false),
            ("session.enqueue_user_message", false),
            ("upload.chunk", false),
        ] {
            assert_eq!(
                app_reader::is_watch(&app_request(method, json!({"session": "s"}))),
                watch,
                "{method}"
            );
        }
        assert!(!app_reader::is_watch(b"\0\0\0\x02{}bytes"));
        let pools = OccipitalHandler::new(None, Box::new(|_| {})).request_pools();
        assert_eq!(pools.long_held_limit(), Some(WATCH_SLOTS));
    }

    #[cfg(feature = "show-ui")]
    use std::sync::Mutex;

    #[cfg(feature = "show-ui")]
    struct Recorder(Arc<Mutex<Vec<PreparedCall>>>);

    #[cfg(feature = "show-ui")]
    impl NativeExecutor for Recorder {
        fn execute(&self, call: PreparedCall, _store: Option<&Store>) -> HandlerOutcome {
            self.0.lock().unwrap().push(call);
            internal("recorded at native execution boundary")
        }
    }

    #[cfg(feature = "show-ui")]
    fn bind_request(scoped: bool) -> RouteBindRequest {
        let sample: Value = serde_json::from_str(include_str!("../tests/fixtures/pinned/subc-protocol-0.33.1/module_control_request_route_bind_with_scope.json")).unwrap();
        let mut request = RouteBindRequest::new(
            RouteHandle::detached(42, 7),
            serde_json::from_value(sample["target"].clone()).unwrap(),
            serde_json::from_value(sample["identity"].clone()).unwrap(),
        );
        request.principal = Some(serde_json::from_value(sample["principal"].clone()).unwrap());
        if scoped {
            request.scope = Some(serde_json::from_value(sample["scope"].clone()).unwrap());
        }
        request
    }

    fn decode(outcome: HandlerOutcome) -> Value {
        match outcome {
            HandlerOutcome::Response(bytes) => serde_json::from_slice(&bytes).unwrap(),
            other => panic!("expected response: {other:?}"),
        }
    }

    #[cfg(feature = "show-ui")]
    fn body(args: Value, refs: Option<Value>) -> Vec<u8> {
        let mut request = json!({"name":"show_ui", "arguments":args});
        if let Some(refs) = refs {
            request["output_refs"] = refs;
        }
        serde_json::to_vec(&request).unwrap()
    }

    #[cfg(feature = "show-ui")]
    fn rows(dir: &cortexkit_test_support::ScratchDir) -> i64 {
        let descriptor = crate::store::tests::descriptor(dir);
        let cortexkit_store::StorageBackend::Sqlite { path } = descriptor.backend else {
            panic!("sqlite descriptor")
        };
        rusqlite::Connection::open(path)
            .unwrap()
            .query_row("SELECT count(*) FROM native_records", [], |row| row.get(0))
            .unwrap()
    }

    #[cfg(feature = "show-ui")]
    async fn with_recorder(
        dir: &cortexkit_test_support::ScratchDir,
    ) -> (OccipitalHandler, Arc<Mutex<Vec<PreparedCall>>>) {
        let calls = Arc::new(Mutex::new(vec![]));
        let mut handler = OccipitalHandler::new(
            None,
            Box::new(|fatal| panic!("unexpected fatal: {}", fatal.line)),
        );
        handler.executor = Box::new(Recorder(calls.clone()));
        let storage = serde_json::to_value(crate::store::tests::descriptor(dir)).unwrap();
        handler.on_hello_ack(&ack(Some(storage))).await;
        (handler, calls)
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn refusal_samples_have_literal_codes_exact_members_and_zero_rows() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-refusals");
        let (handler, calls) = with_recorder(&dir).await;
        let cases: Value =
            serde_json::from_str(include_str!("../test-vectors/show-ui-v1/refusals.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let request = bind_request(case["scoped"].as_bool().unwrap());
            handler.on_bind(&request).await;
            let output = decode(handler.dispatch(
                request.handle,
                &body(case["arguments"].clone(), case.get("output_refs").cloned()),
            ));
            assert_eq!(output["isError"], true, "{}", case["name"]);
            assert_eq!(output["errorCode"], case["code"]);
            let content = &output["structuredContent"];
            assert_eq!(content["schema"], "occipital.show_ui/1");
            assert_eq!(content["outcome"], "refused");
            assert_eq!(content["code"], case["code"]);
            let mut keys: Vec<_> = content
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort();
            assert_eq!(keys, ["code", "message", "outcome", "schema"]);
            let mirrored: Value =
                serde_json::from_str(output["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(&mirrored, content);
            let wire: ToolResult = serde_json::from_value(output).unwrap();
            cortexkit_role_tool_provider::result::validate(&wire).unwrap();
            assert!(calls.lock().unwrap().is_empty());
            assert_eq!(rows(&dir), 0);
        }
        let mut args = arguments();
        args["data_columns"] = Value::Object(serde_json::Map::from_iter([(
            "x".repeat(1_048_576),
            "text".into(),
        )]));
        let request = bind_request(true);
        handler.on_bind(&request).await;
        let output = decode(handler.dispatch(request.handle, &body(args, None)));
        assert_eq!(output["structuredContent"]["code"], "argument_invalid");
        assert_eq!(rows(&dir), 0);
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn provenance_comes_only_from_route_stamp_not_bind_identity() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-provenance");
        let (handler, calls) = with_recorder(&dir).await;
        let mut request = bind_request(true);
        request.identity = serde_json::from_value(json!({"project_root":"unattested/root", "harness":"unattested-harness", "session":"unattested-session", "project_id":"unattested-project"})).unwrap();
        handler.on_bind(&request).await;
        handler.dispatch(request.handle, &body(arguments(), Some(descriptor(0))));
        // Changing every identity field must leave the entire prepared provenance
        // unchanged: the caller's configuration cannot rename the scope owner.
        request.identity = subc_protocol::BindIdentity::new("", "");
        handler.on_bind(&request).await;
        handler.dispatch(request.handle, &body(arguments(), None));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for call in calls.iter() {
            assert_eq!(
                call.provenance.owner,
                subc_protocol::Principal::Reserved {
                    module_id: "prefrontal-core".into()
                }
            );
            assert_eq!(call.provenance.scope_ref, "head-1");
            assert_eq!(call.provenance.scope_epoch, 3);
            assert_eq!(
                call.provenance.principal,
                subc_protocol::Principal::Reserved {
                    module_id: "broca".into()
                }
            );
            assert_eq!(call.source.as_bytes(), "source\n雪".as_bytes());
            assert_eq!(call.context.show_ui.title, "Title 🦉");
            assert!(call.context.references.is_empty());
            assert!(call.host.data.is_none());
            assert!(call.host.snapshots.is_empty());
            assert_eq!(
                call.host.now,
                occipital_lang::Decimal::from_integer(i128::from(call.now_ms)).unwrap()
            );
        }
        assert_eq!(rows(&dir), 0);
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn empty_descriptors_are_admitted_but_nonempty_sets_are_not() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-descriptor");
        let (handler, calls) = with_recorder(&dir).await;
        let request = bind_request(true);
        handler.on_bind(&request).await;
        let raw = format!("{{ \"set_id\" : \"s\\u0065t\", \"mid\":\"mid\", \"dialect\":\"rich-ui/1\", \"count\":0, \"digest\":\"{}\", \"future\":true }}", "a".repeat(64));
        let input = format!(
            "{{\"name\":\"show_ui\",\"arguments\":{},\"output_refs\":{raw}}}",
            arguments()
        );
        handler.dispatch(request.handle, input.as_bytes());
        let decoded: Request = serde_json::from_slice(input.as_bytes()).unwrap();
        assert_eq!(
            decoded.output_refs.unwrap().get().as_bytes(),
            raw.as_bytes()
        );
        assert!(calls.lock().unwrap()[0].host.data.is_none());
        let sample: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/pinned/commons-d75cf9966453/output-refs.json"
        ))
        .unwrap();
        assert_eq!(sample["records"].as_array().unwrap().len(), 4);
        assert!(sample["descriptor"].get("records").is_none());
        let output = decode(handler.dispatch(
            request.handle,
            &body(arguments(), Some(sample["descriptor"].clone())),
        ));
        assert_eq!(
            output["structuredContent"]["code"],
            "references_unavailable"
        );
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(rows(&dir), 0);
    }

    #[test]
    fn the_system_text_item_gets_the_stamped_reply_teaching() {
        let full = decode(discovery("tool.catalog", &json!({"system_text": {}})));
        let catalog: catalog::CatalogAnswer = serde_json::from_value(full.clone()).unwrap();
        let text = catalog.system_text.clone().unwrap();
        assert_eq!(
            text.text.as_deref(),
            Some(occipital_lang::reply_teaching().text.as_str())
        );
        assert_eq!(text.rich_ui, Some(crate::system_text::stamp().unwrap()));
        // The text is composed for exactly the tools served beside it.
        let names: Vec<String> = catalog.tools.iter().map(|t| t.name.clone()).collect();
        assert_eq!(text.tool_names, Some(names));
        // A digest-only fetch with the same item carries the same digest,
        // and the text is part of what that digest covers.
        let cheap = decode(discovery(
            "tool.catalog",
            &json!({"system_text": {}, "digest_only": true}),
        ));
        assert_eq!(cheap["catalog_digest"], full["catalog_digest"]);
        assert!(cheap.get("system_text").is_none());
        let plain = decode(discovery("tool.catalog", &json!({})));
        assert_ne!(plain["catalog_digest"], full["catalog_digest"]);
    }

    #[test]
    fn a_sent_composition_is_named_on_the_catalog_and_the_system_text() {
        let composition = json!({"persona": "x", "n": 1});
        let expected = catalog::composition_digest(&composition).unwrap();
        let answer: catalog::CatalogAnswer = serde_json::from_value(decode(discovery(
            "tool.catalog",
            &json!({"composition": composition, "system_text": {}}),
        )))
        .unwrap();
        assert_eq!(
            answer.composition_digest.as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(
            answer.system_text.unwrap().composition_digest.as_deref(),
            Some(expected.as_str())
        );
        let preflight = decode(discovery("tool.catalog", &json!({})));
        assert!(preflight.get("composition_digest").is_none());
    }

    #[test]
    fn an_answer_without_the_teaching_text_carries_no_stamp() {
        for request in [json!({}), json!({"digest_only": true})] {
            let answer = decode(discovery("tool.catalog", &request));
            assert!(answer.get("system_text").is_none(), "{answer}");
            assert!(!answer.to_string().contains("rich_ui"), "{answer}");
        }
    }

    #[test]
    fn a_system_text_preset_or_param_is_refused_naming_the_member() {
        for (item, field) in [
            (json!({"preset": "default"}), "system_text.preset"),
            (json!({"params": {"tone": "x"}}), "system_text.params"),
        ] {
            match discovery("tool.catalog", &json!({ "system_text": item })) {
                HandlerOutcome::ErrorWithDetail { code, detail, .. } => {
                    assert_eq!(code, "invalid_request");
                    assert_eq!(detail, json!({ "field": field }));
                }
                other => panic!("expected a refusal: {other:?}"),
            }
        }
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn unscoped_discovery_and_show_ui_run_through_the_real_handler() {
        use subc_client_rs::test_support::ModuleHarness;
        let mut harness =
            ModuleHarness::start(|_| OccipitalHandler::new(None, Box::new(|_| {})), []).await;
        let route = harness.bind_route(bind_request(false)).await;
        for name in ["role.describe", "tool.catalog"] {
            let corr = harness
                .send_request(
                    route,
                    serde_json::to_vec(&json!({"name":name,"arguments":{}})).unwrap(),
                )
                .await;
            let reply = harness.read_reply(route, corr).await;
            assert_eq!(reply.header.ty, subc_protocol::FrameType::Response);
            let value: Value = serde_json::from_slice(&reply.body).unwrap();
            if name == "role.describe" {
                describe::check_describe(&value).unwrap();
            } else {
                let catalog: catalog::CatalogAnswer = serde_json::from_value(value).unwrap();
                assert_eq!(catalog.tools.len(), 1);
                assert_eq!(catalog.tools[0].name, "show_ui");
                assert_eq!(
                    catalog.tools[0].input_schema,
                    crate::manifest::show_ui_schema()
                );
            }
        }
        let corr = harness
            .send_request(
                route,
                serde_json::to_vec(&json!({"name":"tool.catalog","arguments":{"system_text":{}}}))
                    .unwrap(),
            )
            .await;
        let reply = harness.read_reply(route, corr).await;
        let catalog: catalog::CatalogAnswer = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(
            catalog.system_text.unwrap().rich_ui,
            Some(crate::system_text::stamp().unwrap())
        );
        let corr = harness.send_request(route, body(arguments(), None)).await;
        let reply = harness.read_reply(route, corr).await;
        let value: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(value["structuredContent"]["code"], "route_unscoped");
        harness.shutdown().await;
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn route_teardown_drops_authority_and_new_epochs_do_not_inherit_it() {
        let (handler, _) = recording();
        let request = bind_request(true);
        handler.on_bind(&request).await;
        let other = RouteHandle::detached(request.handle.channel, request.handle.epoch + 1);
        assert_eq!(
            decode(handler.dispatch(other, &body(arguments(), None)))["structuredContent"]["code"],
            "route_unscoped"
        );
        handler.on_route_gone(&request.handle).await;
        assert_eq!(
            decode(handler.dispatch(request.handle, &body(arguments(), None)))["structuredContent"]
                ["code"],
            "route_unscoped"
        );
    }

    #[tokio::test]
    #[cfg(feature = "show-ui")]
    async fn production_handler_checks_and_stores_with_route_not_bind_provenance() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-native-handler");
        let (handler, _) = recording();
        let descriptor = crate::store::tests::descriptor(&dir);
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        let mut request = bind_request(true);
        request.identity =
            subc_protocol::BindIdentity::new("unattested-harness", "unattested-session");
        handler.on_bind(&request).await;
        let mut args = arguments();
        args["program"] = "Text(\"Hello 雪\")".into();
        let output = decode(handler.dispatch(request.handle, &body(args, None)));
        assert_eq!(output["structuredContent"]["outcome"], "stored");
        assert_eq!(rows(&dir), 1);
        let scope = request.scope.unwrap();
        let expected = (
            crate::store::principal_text(&scope.owner),
            scope.scope_ref,
            i64::try_from(scope.scope_epoch).unwrap(),
            crate::store::principal_text(&request.principal.unwrap()),
        );
        drop(handler);
        // The app reader's background tasks hold the store too; dropping the
        // handler aborts them, and the runtime drops them on its next turn.
        let mut reopened = crate::store::open(&descriptor);
        for _ in 0..10 {
            if reopened.is_ok() {
                break;
            }
            tokio::task::yield_now().await;
            reopened = crate::store::open(&descriptor);
        }
        let reopened = reopened.unwrap();
        let cortexkit_store::StorageBackend::Sqlite { path } = descriptor.backend else {
            panic!("sqlite");
        };
        let conn = rusqlite::Connection::open(path).unwrap();
        let actual: (String, String, i64, String) = conn
            .query_row(
                "SELECT owner, ref, scope_epoch, principal FROM native_records",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(actual, expected);
        assert!(
            !format!("{actual:?}").contains("unattested"),
            "client-supplied bind fields must not be stored"
        );
        drop(reopened);
    }

    #[test]
    #[cfg(feature = "show-ui")]
    fn pinned_wire_samples_decode_with_the_same_request_and_result_types() {
        let raw = include_bytes!(
            "../tests/fixtures/pinned/subc-protocol-0.33.1/tool_call_request_with_output_refs.json"
        );
        let request: Request = serde_json::from_slice(raw).unwrap();
        let sdk: subc_protocol::tool_call::ToolCallRequest = serde_json::from_slice(raw).unwrap();
        assert_eq!(request.name, sdk.name);
        assert_eq!(request.arguments, sdk.arguments);
        let refs: Value = serde_json::from_str(request.output_refs.unwrap().get()).unwrap();
        assert_eq!(refs, serde_json::to_value(sdk.output_refs).unwrap());
        assert_eq!(refs["count"], 2);
        let results: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/pinned/cortexkit-role-tool-provider-0.13.0/tool-result-v1.json"
        ))
        .unwrap();
        for vector in results["valid"].as_array().unwrap() {
            let result: ToolResult = serde_json::from_value(vector["body"].clone()).unwrap();
            cortexkit_role_tool_provider::result::validate(&result).unwrap();
        }
        let describes: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/pinned/cortexkit-role-tool-provider-0.13.0/role-describe.json"
        ))
        .unwrap();
        for vector in describes["accepted"].as_array().unwrap() {
            let describe = describe::check_describe(&vector["answer"]).unwrap();
            assert!(describe
                .major(cortexkit_role_tool_provider::PROVIDES)
                .is_some());
        }
        let catalogs: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/pinned/cortexkit-role-tool-provider-0.13.0/catalog-answers.json"
        ))
        .unwrap();
        let full: catalog::CatalogAnswer =
            serde_json::from_value(catalogs["full"].clone()).unwrap();
        assert_eq!(full.tools[0].name, "read");
        assert_eq!(full.tools[0].semantics, 1);
    }

    fn recording() -> (OccipitalHandler, Arc<Mutex<Vec<Fatal>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let handler = OccipitalHandler::new(
            None,
            Box::new(move |fatal| {
                sink.lock().unwrap().push(fatal);
            }),
        );
        (handler, seen)
    }

    fn ack(storage: Option<serde_json::Value>) -> ModuleHelloAckBody {
        ModuleHelloAckBody {
            negotiated_ver: subc_protocol::PROTOCOL_VERSION,
            subc_ops: vec![],
            subc_capabilities: vec![],
            storage,
            machine_id: None,
            resume_token: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unreadable_move_records_block_sends_but_not_the_app_reader_until_repaired() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-moves");
        let descriptor = crate::store::tests::descriptor(&dir);
        let folder = dir.path().join("cortexkit/occipital/moves");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("cut.json");
        std::fs::write(&path, b"{").unwrap();
        let (handler, _) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        assert!(handler.app.get().is_some());
        let report = handler.health().await;
        assert_eq!(report.status, HealthStatus::Failing);
        assert!(report.detail.unwrap().contains("move records"));
        let refusal = handler
            .sends
            .get()
            .unwrap()
            .send(serde_json::json!({"session":"s","text":"hello","clientMessageId":"x"}))
            .await
            .unwrap_err();
        assert_eq!(refusal.code, "provider_unavailable");
        assert!(refusal.message.contains("move state is unreadable"));
        assert_eq!(refusal.detail.unwrap()["retryable"], true);
        std::fs::remove_file(path).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while handler.health().await.status != HealthStatus::Ok {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        })
        .await
        .unwrap();
    }

    /// Chats work without the cards or the notices, so a damaged file beside the
    /// store is no failure: an update that finds one isn't taken back.
    #[tokio::test]
    async fn a_damaged_file_beside_the_store_degrades_the_health() {
        for (file, lost) in [
            (crate::display::store::FILE, "cards"),
            (crate::notices::FILE, "notices"),
        ] {
            let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-damaged");
            let descriptor = crate::store::tests::descriptor(&dir);
            drop(crate::store::open(&descriptor).map(|store| {
                std::fs::write(store.data_root().join(file), b"this is not a database").unwrap();
            }));
            let (handler, _) = recording();
            handler
                .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
                .await;
            assert!(handler.app.get().is_some());
            let report = handler.health().await;
            assert_eq!(report.status, HealthStatus::Degraded, "{file}");
            assert!(report.summary.unwrap().contains(lost), "{file}");
        }
    }

    #[tokio::test]
    async fn replacement_home_names_a_newer_database() {
        let dir = cortexkit_test_support::ScratchDir::new("restored-newer");
        let descriptor = crate::store::tests::descriptor(&dir);
        let root = dir.path().join("cortexkit/occipital");
        std::fs::create_dir_all(&root).unwrap();
        rusqlite::Connection::open(root.join("store.db"))
            .unwrap()
            .execute_batch("PRAGMA user_version=9999")
            .unwrap();
        std::fs::write(
            root.join("restored.json"),
            br#"{"format":"engram-restore/v1","module":"occipital","restored_at_ms":500000000}"#,
        )
        .unwrap();
        let (handler, seen) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        assert_eq!(seen.lock().unwrap().len(), 1);
        let answer = std::fs::read(root.join("restored-refused.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&answer).unwrap()["code"],
            "update_required"
        );
    }

    #[tokio::test]
    async fn replacement_home_is_accepted_only_when_all_stores_open() {
        for damaged in [
            None,
            Some(crate::display::store::FILE),
            Some(crate::notices::FILE),
        ] {
            let dir = cortexkit_test_support::ScratchDir::new("restored-stores");
            let descriptor = crate::store::tests::descriptor(&dir);
            let root = dir.path().join("cortexkit/occipital");
            std::fs::create_dir_all(&root).unwrap();
            if let Some(file) = damaged {
                std::fs::write(root.join(file), b"not a database").unwrap();
            }
            let marker = root.join("restored.json");
            std::fs::write(&marker, br#"{"format":"engram-restore/v1","module":"occipital","restored_at_ms":500000000}"#).unwrap();
            let (handler, seen) = recording();
            handler
                .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
                .await;
            assert_eq!(seen.lock().unwrap().is_empty(), damaged.is_none());
            assert_eq!(marker.exists(), damaged.is_some());
            assert_eq!(
                root.join("restored-refused.json").exists(),
                damaged.is_some()
            );
        }
    }

    #[tokio::test]
    async fn damaged_store_still_answers_the_local_restore_preview() {
        let dir = cortexkit_test_support::ScratchDir::new("damaged-preview");
        let descriptor = crate::store::tests::descriptor(&dir);
        let root = dir.path().join("cortexkit/occipital");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("store.db"), b"broken database").unwrap();
        let (handler, _) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        assert!(handler.damaged.get().is_some());
        let mut harness = ModuleHarness::start(|_| handler, []).await;
        let mut request = app_route(7);
        request.principal = Some(Principal::Direct);
        let route = harness.bind_route(request).await;
        let corr = harness
            .send_request(
                route,
                app_request("restore.here_since", json!({"since_ms":1})),
            )
            .await;
        let reply = harness.read_reply(route, corr).await;
        assert_eq!(reply.header.ty, FrameType::Response);
        assert_eq!(
            reply_body(&reply)["result"],
            json!({"here_now":[{"what":"unreadable"}]})
        );
        let corr = harness
            .send_request(
                route,
                app_request("session.details", json!({"session":"test"})),
            )
            .await;
        let reply = harness.read_reply(route, corr).await;
        assert_eq!(reply_body(&reply)["code"], "store_damaged");
        assert_eq!(reply_body(&reply)["detail"]["retryable"], false);
    }

    #[tokio::test]
    async fn damaged_main_store_stays_registered_without_starting_work() {
        let dir = cortexkit_test_support::ScratchDir::new("damaged-main");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = crate::store::open(&descriptor)
            .map_err(|e| e.fatal())
            .unwrap();
        let file = store.data_root().join(store.file_name());
        drop(store);
        let damaged = b"not a sqlite database; preserve these bytes";
        std::fs::write(&file, damaged).unwrap();
        let (handler, seen) = recording();
        let ack = ack(Some(serde_json::to_value(&descriptor).unwrap()));
        for _ in 0..2 {
            handler.on_hello_ack(&ack).await;
            assert!(seen.lock().unwrap().is_empty(), "startup asked to exit");
            assert!(handler.store.get().is_none() && handler.app.get().is_none());
            assert!(handler.background.lock().unwrap().is_empty());
            let report = handler.health().await;
            assert_eq!(report.status, HealthStatus::Failing);
            assert!(report.summary.unwrap().contains("ck doctor"));
            let answer = serde_json::to_value(handler.health_answer().await).unwrap();
            assert_eq!(answer["causes"][0]["code"], "database_damaged");
            let detail = damage_detail(handler.damaged.get().unwrap());
            assert_eq!(detail["retryable"], false);
            assert_eq!(detail["causes"], answer["causes"]);
            let request = app_route(7);
            let _ = handler.on_bind(&request).await;
            assert!(handler.binding(request.handle).is_none());
            assert_eq!(std::fs::read(&file).unwrap(), damaged);
        }
    }

    #[tokio::test]
    async fn replacement_home_refusal_prevents_a_second_open() {
        let dir = cortexkit_test_support::ScratchDir::new("restored-refused");
        let descriptor = crate::store::tests::descriptor(&dir);
        let root = dir.path().join("cortexkit/occipital");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("restored.json"), b"{}").unwrap();
        for bytes in [br#"{"code":"update_required"}"#.as_slice(), b"{"] {
            std::fs::write(root.join("restored-refused.json"), bytes).unwrap();
            let (handler, seen) = recording();
            handler
                .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
                .await;
            assert_eq!(seen.lock().unwrap().len(), 1);
            assert!(!root.join("store.db").exists());
            assert_eq!(
                std::fs::read(root.join("restored-refused.json")).unwrap(),
                bytes
            );
        }
    }

    #[tokio::test]
    async fn replacement_home_requires_a_readable_marker_before_starting_any_sender() {
        let dir = cortexkit_test_support::ScratchDir::new("restored-home");
        let descriptor = crate::store::tests::descriptor(&dir);
        let root = dir.path().join("cortexkit/occipital");
        std::fs::create_dir_all(&root).unwrap();
        let marker = root.join("restored.json");
        std::fs::write(&marker, b"{").unwrap();
        let (handler, seen) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(handler.sends.get().is_none());
        assert!(handler.app.get().is_none());
        assert!(marker.exists());
        let answer = std::fs::read(root.join("restored-refused.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&answer).unwrap()["code"],
            "folder_unreadable"
        );
    }

    #[tokio::test]
    async fn hello_ack_opens_the_named_store_once() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-open");
        let descriptor = crate::store::tests::descriptor(&dir);
        let (handler, seen) = recording();
        assert_eq!(handler.health().await.status, HealthStatus::Degraded);
        let ack = ack(Some(serde_json::to_value(&descriptor).unwrap()));
        handler.on_hello_ack(&ack).await;
        // A second HELLO_ACK after a reconnect must not try to take the
        // leases this process already holds, the store's or the display file's.
        handler.on_hello_ack(&ack).await;
        assert!(
            seen.lock().unwrap().is_empty(),
            "{:?}",
            seen.lock().unwrap()
        );
        assert_eq!(handler.health().await.status, HealthStatus::Ok);
        assert!(matches!(
            handler.display.get(),
            Some(crate::display::State::Open(_))
        ));
        let data_root = dir.path().join("cortexkit").join("occipital");
        assert!(data_root.join(crate::display::store::FILE).exists());
        let pruning = handler
            .background
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| *name == "display pruning")
            .count();
        assert_eq!(pruning, 1);
    }

    /// The background tasks run for the module's whole life, so one that has
    /// finished (a panic, say) leaves held sends unfollowed with no other sign.
    #[tokio::test]
    async fn a_stopped_background_task_fails_the_health_check_by_name() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-background");
        let descriptor = crate::store::tests::descriptor(&dir);
        let (handler, _) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        assert_eq!(handler.health().await.status, HealthStatus::Ok);
        let (name, task) = {
            let tasks = handler.background.lock().unwrap();
            let (name, task) = tasks
                .iter()
                .find(|(name, _)| *name == "held send follow-up")
                .unwrap();
            task.abort();
            (*name, task.abort_handle())
        };
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        let report = handler.health().await;
        assert_eq!(report.status, HealthStatus::Failing);
        assert_eq!(
            report.detail.as_deref(),
            Some(format!("app reader background work stopped: {name}").as_str())
        );
    }

    #[tokio::test]
    async fn hello_ack_with_a_newer_store_reports_exit_1() {
        let dir = cortexkit_test_support::ScratchDir::new("occipital-serve-newer");
        let descriptor = crate::store::tests::descriptor(&dir);
        drop(
            crate::store::open(&descriptor)
                .map_err(|e| e.fatal())
                .unwrap(),
        );
        let cortexkit_store::StorageBackend::Sqlite { path } = &descriptor.backend else {
            panic!("the test descriptor is sqlite");
        };
        rusqlite::Connection::open(path)
            .unwrap()
            .pragma_update(None, "user_version", 2)
            .unwrap();
        let (handler, seen) = recording();
        handler
            .on_hello_ack(&ack(Some(serde_json::to_value(&descriptor).unwrap())))
            .await;
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].code, 1);
        assert!(
            seen[0]
                .line
                .starts_with(crate::store::VERSION_UNSUPPORTED_PREFIX),
            "{}",
            seen[0].line
        );
    }
}
