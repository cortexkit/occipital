//! The apps' tool display operations: views by pin, templates by digest, a
//! session's records by call, and a call's detail. The watch that tells an
//! app when to read again is in the app reader, over [`ToolDisplay::hints`].
//!
//! Pages carry only each call's `callKey` and `schemaPin`; everything here is
//! read beside them, so a provider's write never changes a page's version.
//!
//! A write joins a call only through a view its own writer serves for the pin
//! the runner stored for the call, as the `cortexkit-role-tool-display`
//! contract requires. That pin comes from the call pins kept while pages were
//! built, never from the app or the write. A
//! call two writers could join shows neither, since one of them is wrong and
//! nothing says which.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use cortexkit_role_tool_display::{DisplayKind, RecordSchema};
use cortexkit_role_tool_provider::views::{NoticeView, ViewManifest};
use occipital_app_reader::source::ReadError;
use serde_json::{json, Map, Value};
use subc_protocol::Principal;
use tokio::sync::broadcast;

use super::store::{DisplayStore, KeptView, Stored, ViewState};
use super::views::Fetcher;

pub const VIEWS: &str = "display.views";
pub const TEMPLATE: &str = "display.template";
pub const RECORDS: &str = "session.tool_records";
pub const DETAIL: &str = "session.tool_detail";
pub const RECORDS_WATCH: &str = "session.tool_records_watch";

/// The most pins one `display.views` asks about.
pub const MAX_PINS: usize = 64;
/// The most calls one `session.tool_records` asks about: a page's worth.
pub const MAX_CALLS: usize = 100;
/// The longest pin or call key accepted. A pin is at most 256 bytes; call
/// keys are shorter.
const MAX_ID_BYTES: usize = 256;

/// What makes an app read again, published to every records watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hint {
    /// A write was stored for a call of `runner`.
    Write { runner: String, call_key: String },
    /// Newer live output, numbered `seq`, was stored for a running call of
    /// `runner`.
    Live {
        runner: String,
        call_key: String,
        seq: u64,
    },
    /// A newer template revision was kept for a pin.
    Pin(String),
}

/// How many hints wait for a slow watch before it falls behind. A watch that
/// falls behind ends, and the app reads everything again when it reopens.
pub const HINTS: usize = 1024;

pub mod view_read;

pub struct ToolDisplay {
    store: Arc<DisplayStore>,
    views: Option<Fetcher>,
    hints: broadcast::Sender<Hint>,
    /// Where a call's declared reads are sent: its provider, through the
    /// daemon. Unset without a daemon, and then every read is unavailable.
    reads: std::sync::OnceLock<Arc<dyn view_read::ProviderReads>>,
    /// Each kept view's checked templates, keyed by the view's and its input
    /// schema's bytes. A view is checked once per process, so a checker fix
    /// in a new build re-checks every view.
    verdicts: Mutex<HashMap<Vec<u8>, Verdict>>,
    /// Every passing template by digest, filled as views are checked.
    templates: Mutex<HashMap<String, Value>>,
}

/// The digests of a view's templates that passed the checks.
#[derive(Debug, Clone, Default)]
struct Verdict {
    row: Option<String>,
    page: Option<String>,
}

/// The views that one read has looked up so far, by writer and pin: most calls
/// of a chat share a few, and each is a file of its own to read and decode.
#[derive(Default)]
struct Views(HashMap<(String, String), Serves>);

#[derive(Clone)]
enum Serves {
    No,
    /// With the view's record schema. A kept view that no longer decodes has
    /// none to check against, so its records and completions are left out.
    Yes(Option<Arc<RecordSchema>>),
}

/// A call's writes from the one writer that may join it.
#[derive(Debug, Default)]
struct Joined {
    /// That writer.
    writer: String,
    record: Option<Value>,
    /// What the writer knew when the call started, served only until the
    /// record joins.
    start: Option<Value>,
    completion: Option<Value>,
    has_detail: bool,
    detail: Option<Value>,
    /// What the running call has produced so far, served only until the
    /// detail is stored, which drops it.
    live: Option<Value>,
}

impl ToolDisplay {
    /// Serve `store`'s writes, asking `views` for views not fetched yet.
    /// `hints` is where stored writes and kept revisions are announced.
    pub fn new(
        store: Arc<DisplayStore>,
        views: Option<Fetcher>,
        hints: broadcast::Sender<Hint>,
    ) -> Self {
        Self {
            store,
            views,
            hints,
            reads: std::sync::OnceLock::new(),
            verdicts: Mutex::new(HashMap::new()),
            templates: Mutex::new(HashMap::new()),
        }
    }

    /// Where stored writes and kept revisions are announced.
    pub fn hints(&self) -> &broadcast::Sender<Hint> {
        &self.hints
    }

    /// `display.views {pins, held?}`: for each pin, its view, `"unknown"` or
    /// `"unavailable"`. A pin `held` at the kept revision or a higher one is
    /// left out, so an app drawing a chat afresh learns only what changed.
    pub async fn views(self: &Arc<Self>, params: &Value) -> Result<Value, ReadError> {
        let pins = ids(params, "pins", MAX_PINS)?;
        let held = held(params)?;
        let this = self.clone();
        blocking(move || {
            let mut answers = Map::new();
            for pin in pins {
                let kept = this.store.views_for_pin(&pin).map_err(unavailable)?;
                // A kept answer may be due to be asked again, after its
                // writer's version changed or an hour since it was asked. The
                // fetcher decides and never waits; this answers from what is
                // kept now.
                if let Some(views) = &this.views {
                    for (writer, _) in &kept {
                        views.want(writer, &pin);
                    }
                }
                if let Some(answer) = this.answer(&pin, &kept, held.get(&pin).copied()) {
                    answers.insert(pin, answer);
                }
            }
            Ok(json!({ "views": answers }))
        })
        .await
    }

    fn answer(&self, pin: &str, kept: &[(String, KeptView)], held: Option<u64>) -> Option<Value> {
        if let Some((writer, ..)) = cortexkit_role_tool_display::parse_notice_view_key(pin) {
            return self.notice_answer(pin, writer, kept, held);
        }
        let views: Vec<(&String, &Vec<u8>, &Vec<u8>)> = kept
            .iter()
            .filter_map(|(writer, kept)| match &kept.state {
                ViewState::View {
                    manifest,
                    input_schema,
                } => Some((writer, manifest, input_schema)),
                _ => None,
            })
            .collect();
        match views.as_slice() {
            [(writer, manifest, input_schema)] => {
                let Ok(view) = serde_json::from_slice::<ViewManifest>(manifest) else {
                    tracing::warn!(%pin, %writer, "a kept view no longer decodes");
                    return Some(json!("unavailable"));
                };
                if held.is_some_and(|held| held >= view.template_revision) {
                    return None;
                }
                let verdict = self.verdict(
                    manifest,
                    input_schema,
                    &view.template,
                    &view.record_schema,
                    false,
                );
                let mut answer = json!({
                    "provider": writer,
                    "recordSchema": view.record_schema,
                    "reads": view.reads,
                    "templateRevision": view.template_revision,
                });
                if let Some(row) = verdict.row {
                    answer["row"] = json!(row);
                }
                if let Some(page) = verdict.page {
                    answer["page"] = json!(page);
                }
                // The wake record this row is the other half of, so the apps
                // show and hide the two together. An unknown kind is passed
                // on as written: the apps then treat the row as an ordinary one.
                if let Some(half_of) = &view.half_of {
                    answer["halfOf"] = json!(half_of);
                }
                // The words the apps use for this tool's calls when they shut
                // a stretch of work to one line, and for the line saying what
                // a running call does now (tool-provider §2.1). Passed on as
                // the writer served it; one that broke its rules was dropped
                // when the view was fetched.
                if let Some(summary) = &view.summary {
                    answer["summary"] = json!(summary);
                }
                Some(answer)
            }
            // A module whose catalog holds the pin said it has no view.
            [] if kept
                .iter()
                .any(|(_, kept)| matches!(kept.state, ViewState::Unknown)) =>
            {
                Some(json!("unknown"))
            }
            [] => {
                if let Some(views) = &self.views {
                    views.want_pin(pin);
                }
                Some(json!("unavailable"))
            }
            _ => {
                let writers: Vec<&str> = views.iter().map(|(writer, ..)| writer.as_str()).collect();
                tracing::warn!(%pin, ?writers, "several modules serve a view for one pin; drawing none");
                Some(json!("unknown"))
            }
        }
    }

    /// A notice view's answer (tool-display §10.2): only from the writer its
    /// key names, since a module draws only its own notices. Its templates
    /// are checked with the record's `data` as `input` and the fixed view of
    /// a notice, which has no call and no record.
    fn notice_answer(
        &self,
        pin: &str,
        writer: &str,
        kept: &[(String, KeptView)],
        held: Option<u64>,
    ) -> Option<Value> {
        let own = kept
            .iter()
            .find(|(kept_by, _)| kept_by == writer)
            .map(|(_, kept)| &kept.state);
        match own {
            Some(ViewState::View {
                manifest,
                input_schema,
            }) => {
                let Ok(view) = serde_json::from_slice::<NoticeView>(manifest) else {
                    tracing::warn!(%pin, %writer, "a kept notice view no longer decodes");
                    return Some(json!("unavailable"));
                };
                if held.is_some_and(|held| held >= view.template_revision) {
                    return None;
                }
                let template = serde_json::to_value(&view.template).unwrap_or(Value::Null);
                let verdict =
                    self.verdict(manifest, input_schema, &template, &notice_records(), true);
                let mut answer = json!({
                    "provider": writer,
                    "templateRevision": view.template_revision,
                });
                if let Some(row) = verdict.row {
                    answer["row"] = json!(row);
                }
                if let Some(page) = verdict.page {
                    answer["page"] = json!(page);
                }
                Some(answer)
            }
            Some(_) => Some(json!("unknown")),
            None => {
                if let Some(views) = &self.views {
                    views.want(writer, pin);
                }
                Some(json!("unavailable"))
            }
        }
    }

    /// Whether `writer` serves the notice view `key` names, as kept: the
    /// condition a notice record joins on (tool-display §10.2). When it does,
    /// the view's data schema in the language's subset, which a record a wake
    /// points at must fit (§8.4). The fetcher is asked about the key either
    /// way: a view not kept yet is fetched so a later read can join it, and a
    /// kept one is fetched again once its writer's version changed or an hour
    /// after it was asked, as `display.views` does for a pin. Otherwise a
    /// notice view would be refreshed only when an app asks for it, and its
    /// records joined against a writer's older data schema meanwhile.
    pub fn serves_notice_view(&self, writer: &str, key: &str) -> Option<occipital_lang::Schema> {
        if let Some(views) = &self.views {
            views.want(writer, key);
        }
        match self.store.view(writer, key) {
            Ok(Some(ViewState::View { manifest, .. })) => {
                let view = serde_json::from_slice::<NoticeView>(&manifest).ok()?;
                Some(occipital_registry::view::input(&view.notice.data_schema))
            }
            _ => None,
        }
    }

    /// Check a kept view's templates once, keeping each passing one by digest.
    /// `template` is the view's `{row?, page?}`, checked against
    /// `record_schema` and the input schema kept with it; `notice` for a
    /// notice view's, which the rules for a call's row and page don't cover.
    fn verdict(
        &self,
        manifest: &[u8],
        input_schema: &[u8],
        template: &Value,
        record_schema: &RecordSchema,
        notice: bool,
    ) -> Verdict {
        let key = [manifest, b"\0", input_schema].concat();
        if let Some(verdict) = self.verdicts.lock().ok().and_then(|v| v.get(&key).cloned()) {
            return verdict;
        }
        let mut verdict = Verdict::default();
        let input_schema: Value = serde_json::from_slice(input_schema).unwrap_or(Value::Null);
        let checked = if notice {
            occipital_registry::view::check_notice_view(template, record_schema, &input_schema)
        } else {
            occipital_registry::view::check_view(template, record_schema, &input_schema)
        };
        match checked {
            Ok(reports) => {
                for report in reports {
                    let Some(digest) = report.digest.clone() else {
                        continue;
                    };
                    if !report.passed() {
                        tracing::warn!(
                            slot = report.slot,
                            %digest,
                            problems = ?report.problems,
                            diagnostics = report.diagnostics.len(),
                            "a provider's template fails the checks; its calls draw as the plain chip"
                        );
                        continue;
                    }
                    if let Some(document) = canonical_document(&template[report.slot]) {
                        if let Ok(mut templates) = self.templates.lock() {
                            templates.insert(digest.clone(), document);
                        }
                    }
                    match report.slot {
                        "row" => verdict.row = Some(digest),
                        _ => verdict.page = Some(digest),
                    }
                }
            }
            Err(problem) => tracing::warn!(%problem, "a provider's view has a malformed template"),
        }
        if let Ok(mut verdicts) = self.verdicts.lock() {
            verdicts.insert(key, verdict.clone());
        }
        verdict
    }

    /// `display.template {digest}`: a passing template of a kept view.
    pub async fn template(self: &Arc<Self>, params: &Value) -> Result<Value, ReadError> {
        let digest = id(params, "digest")?;
        if !occipital_registry::grammar::is_sha256_digest(&digest) {
            return Err(invalid("digest"));
        }
        let this = self.clone();
        blocking(move || {
            if let Some(document) = this.kept_template(&digest) {
                return Ok(json!({ "template": document }));
            }
            // Not checked yet in this process: check every kept view once.
            for (writer, pin, manifest) in this.store.all_views().map_err(unavailable)? {
                let Some(KeptView {
                    state: ViewState::View { input_schema, .. },
                    ..
                }) = this.store.kept_view(&writer, &pin).map_err(unavailable)?
                else {
                    continue;
                };
                if let Ok(view) = serde_json::from_slice::<ViewManifest>(&manifest) {
                    this.verdict(
                        &manifest,
                        &input_schema,
                        &view.template,
                        &view.record_schema,
                        false,
                    );
                } else if let Ok(view) = serde_json::from_slice::<NoticeView>(&manifest) {
                    let template = serde_json::to_value(&view.template).unwrap_or(Value::Null);
                    this.verdict(&manifest, &input_schema, &template, &notice_records(), true);
                }
            }
            this.kept_template(&digest)
                .map(|document| json!({ "template": document }))
                .ok_or_else(|| {
                    ReadError::new(
                        "not_found",
                        "no kept view has a passing template with this digest",
                    )
                })
        })
        .await
    }

    fn kept_template(&self, digest: &str) -> Option<Value> {
        self.templates.lock().ok()?.get(digest).cloned()
    }

    /// `session.tool_records`: for each call of `runner`'s `session` that a
    /// writer may join, its record, its completion, and whether it has a
    /// detail. A call with none of these is left out. While a call has no
    /// record, its start record is served as `start` (tool-display §3.2);
    /// once the record joins, the start record is never served again, so data
    /// that arrives late never replaces final data.
    pub async fn records(
        self: &Arc<Self>,
        runner: &str,
        session: &str,
        params: &Value,
    ) -> Result<Value, ReadError> {
        let call_keys = ids(params, "callKeys", MAX_CALLS)?;
        let (this, runner, session) = (self.clone(), runner.to_owned(), session.to_owned());
        blocking(move || {
            let mut calls = Map::new();
            let mut views = Views::default();
            for call_key in call_keys {
                let joined = this.join(&runner, &session, &call_key, false, &mut views)?;
                let Some(joined) = joined else {
                    continue;
                };
                let mut call = json!({ "detail": joined.has_detail });
                match (joined.record, joined.start) {
                    (Some(record), _) => call["record"] = record,
                    (None, Some(start)) => call["start"] = start,
                    (None, None) => {}
                }
                if let Some(completion) = joined.completion {
                    call["completion"] = completion;
                }
                calls.insert(call_key, call);
            }
            Ok(json!({
                "calls": calls,
                "loadingWindowMs": this.store.limits().loading_window_ms,
            }))
        })
        .await
    }

    /// `session.tool_detail {callKey}`: the call's detail, when it has one;
    /// otherwise its live output as `live`, with the `seq` it was written
    /// under, when its writer sent any (tool-display §4.1). That includes the
    /// last body kept for a call whose writer never wrote a detail.
    ///
    /// An open page of a running call asks once a second. With `after`, the
    /// `seq` it shows, it gets `{unchanged: true}` while there is no newer one.
    pub async fn detail(
        self: &Arc<Self>,
        runner: &str,
        session: &str,
        params: &Value,
    ) -> Result<Value, ReadError> {
        let call_key = id(params, "callKey")?;
        let after = params["after"].as_u64();
        let (this, runner, session) = (self.clone(), runner.to_owned(), session.to_owned());
        blocking(move || {
            let joined = this.join(&runner, &session, &call_key, true, &mut Views::default())?;
            Ok(match joined.map(|joined| (joined.detail, joined.live)) {
                Some((Some(detail), _)) => json!({ "detail": detail }),
                Some((None, Some(live)))
                    if after
                        .zip(live["seq"].as_u64())
                        .is_some_and(|(after, seq)| seq <= after) =>
                {
                    json!({ "unchanged": true })
                }
                Some((None, Some(live))) => json!({ "live": live }),
                _ => json!({}),
            })
        })
        .await
    }

    /// The call's writes from the one writer whose own view of the runner's
    /// pin authorizes it, or `None`: an unknown call, a call of another
    /// session, no such writer, or more than one. A call moved here from
    /// another runner is read under the runner that minted its key, which
    /// providers wrote its records for.
    fn join(
        &self,
        runner: &str,
        session: &str,
        call_key: &str,
        with_detail: bool,
        views: &mut Views,
    ) -> Result<Option<Joined>, ReadError> {
        let Some((minted_by, pin)) = self
            .store
            .session_call_pin(runner, session, call_key)
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let runner_principal = Principal::Reserved {
            module_id: minted_by.clone(),
        };
        let mut by_writer: BTreeMap<String, Vec<Stored>> = BTreeMap::new();
        let detail_writers = if with_detail {
            Vec::new()
        } else {
            self.store
                .detail_writers(&runner_principal, call_key)
                .map_err(unavailable)?
        };
        for writer in &detail_writers {
            by_writer.entry(writer.clone()).or_default();
        }
        for stored in self
            .store
            .call_writes(&runner_principal, call_key, with_detail)
            .map_err(unavailable)?
        {
            if let Principal::Reserved { module_id } = &stored.writer {
                by_writer.entry(module_id.clone()).or_default().push(stored);
            }
        }
        let mut authorized = Vec::new();
        for (writer, writes) in by_writer {
            let key = (writer, pin.clone());
            let known = match views.0.get(&key) {
                Some(known) => known.clone(),
                None => {
                    let known = self.serves(&key.0, &pin)?;
                    views.0.insert(key.clone(), known.clone());
                    known
                }
            };
            if let Serves::Yes(schema) = known {
                authorized.push((key.0, writes, schema));
            }
        }
        let (writer, writes, schema) = match authorized.as_slice() {
            [entry] => entry,
            [] => return Ok(None),
            _ => {
                let writers: Vec<&str> = authorized
                    .iter()
                    .map(|(writer, _, _)| writer.as_str())
                    .collect();
                tracing::warn!(runner = %minted_by, %call_key, ?writers, "several writers may join one call; showing none");
                return Ok(None);
            }
        };
        let mut joined = Joined {
            writer: writer.clone(),
            has_detail: detail_writers.contains(writer),
            ..Default::default()
        };
        for stored in writes {
            let body = serde_json::from_slice::<Value>(&stored.body).ok();
            let checked = |completion: bool| {
                let schema = schema.as_deref()?;
                match checked_body(body.clone()?, schema, completion) {
                    Ok(body) => Some(body),
                    Err(error) => {
                        tracing::warn!(%writer, %pin, %call_key, %error, "left out a display body that breaks its record schema");
                        None
                    }
                }
            };
            match stored.kind {
                DisplayKind::Record => joined.record = checked(false),
                DisplayKind::Start => {
                    joined.start = schema
                        .as_deref()
                        .and_then(|schema| match checked_start(body.clone()?, schema) {
                            Ok(body) => Some(body),
                            Err(error) => {
                                tracing::warn!(%writer, %pin, %call_key, %error, "left out a start record that breaks its record schema");
                                None
                            }
                        })
                }
                DisplayKind::Completion => joined.completion = checked(true),
                DisplayKind::Detail => joined.detail = body,
                DisplayKind::Live => joined.live = body,
                // A kind this build doesn't know is never stored (the write
                // is refused), so nothing else can be read back.
                _ => {}
            }
        }
        Ok((joined.record.is_some()
            || joined.start.is_some()
            || joined.completion.is_some()
            || joined.has_detail
            || joined.detail.is_some()
            || joined.live.is_some())
        .then_some(joined))
    }

    /// Whether `writer` serves a view for `pin`. One that wasn't asked yet is
    /// asked now, and the next read may join it.
    fn serves(&self, writer: &str, pin: &str) -> Result<Serves, ReadError> {
        Ok(match self.store.view(writer, pin).map_err(unavailable)? {
            Some(ViewState::View { manifest, .. }) => {
                let view = serde_json::from_slice::<ViewManifest>(&manifest).ok();
                Serves::Yes(view.map(|view| Arc::new(view.record_schema)))
            }
            None => {
                if let Some(views) = &self.views {
                    views.want(writer, pin);
                }
                Serves::No
            }
            Some(_) => Serves::No,
        })
    }

    /// Whether a write stored for a call of `runner` (the runner that minted
    /// its key) belongs to `session`, so that session's watch should say so.
    /// The session may be on another runner, for a call that moved there.
    pub async fn is_session_call(
        self: &Arc<Self>,
        runner: &str,
        session: &str,
        call_key: &str,
    ) -> bool {
        let (this, runner, call_key) = (self.clone(), runner.to_owned(), call_key.to_owned());
        let found =
            tokio::task::spawn_blocking(move || this.store.call_pin(&runner, &call_key)).await;
        matches!(found, Ok(Ok(Some((call_session, _)))) if call_session == session)
    }
}

/// A record or completion as the apps may read it, through the contract's own
/// join rule (tool-display §3.1): a field its view's record schema doesn't
/// declare is dropped, since a provider may write a field before the view that
/// declares it is kept, and the apps should never see a field their held
/// schema doesn't name. A standard or declared field that breaks its rule
/// leaves the whole body out, so the call draws without it.
fn checked_body(
    body: Value,
    schema: &RecordSchema,
    completion: bool,
) -> Result<Value, cortexkit_role_tool_display::InvalidParams> {
    use cortexkit_role_tool_display::schema::{join_completion, join_record};
    let Value::Object(body) = body else {
        return Err(cortexkit_role_tool_display::InvalidParams::new("body"));
    };
    let joined = if completion {
        join_completion(body, schema)?
    } else {
        join_record(body, schema)?
    };
    Ok(Value::Object(joined))
}

/// A start record as the apps may read it (tool-display §3.2): only the
/// fields its view declares for records, since a start record carries no
/// standard field. An undeclared field is dropped, as in a record, and a
/// declared one of the wrong kind leaves the whole start record out.
fn checked_start(
    body: Value,
    schema: &RecordSchema,
) -> Result<Value, cortexkit_role_tool_display::InvalidParams> {
    let Value::Object(mut body) = body else {
        return Err(cortexkit_role_tool_display::InvalidParams::new("body"));
    };
    body.retain(|field, _| schema.fields.contains_key(field));
    cortexkit_role_tool_display::schema::validate_start(&body, schema)?;
    Ok(Value::Object(body))
}

/// The record schema a notice view's templates are checked with: one with no
/// fields, since a notice has no call, so its `view.record` is always null.
fn notice_records() -> RecordSchema {
    RecordSchema::new("notice", 1, BTreeMap::new())
}

/// A template document in its canonical form, as its digest covers it.
fn canonical_document(document: &Value) -> Option<Value> {
    let bytes = serde_json::to_vec(document).ok()?;
    let canonical = occipital_registry::Template::parse(&bytes)
        .ok()?
        .to_canonical()
        .ok()?;
    serde_json::from_slice(&canonical).ok()
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ReadError> + Send + 'static,
) -> Result<T, ReadError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ReadError::new("internal", format!("display read stopped: {error}")))?
}

/// A required string member, 1 to 256 bytes.
fn id(params: &Value, field: &'static str) -> Result<String, ReadError> {
    params[field]
        .as_str()
        .filter(|text| !text.is_empty() && text.len() <= MAX_ID_BYTES)
        .map(str::to_owned)
        .ok_or_else(|| invalid(field))
}

/// A required array of 1 to `max` distinct such strings, in the order given.
/// `session.notices` (`crate::notices`) reads its call keys the same way.
pub(crate) fn ids(
    params: &Value,
    field: &'static str,
    max: usize,
) -> Result<Vec<String>, ReadError> {
    let items = params[field]
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= max)
        .ok_or_else(|| invalid(field))?;
    let mut ids: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .as_str()
            .filter(|text| !text.is_empty() && text.len() <= MAX_ID_BYTES)
            .ok_or_else(|| invalid(field))?;
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

/// The optional `held` member: the template revision an app holds for each
/// pin, as an object of non-negative integers.
fn held(params: &Value) -> Result<BTreeMap<String, u64>, ReadError> {
    let Some(held) = params.get("held").filter(|held| !held.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let members = held.as_object().ok_or_else(|| invalid("held"))?;
    members
        .iter()
        .map(|(pin, revision)| {
            revision
                .as_u64()
                .map(|revision| (pin.clone(), revision))
                .ok_or_else(|| invalid("held"))
        })
        .collect()
}

fn invalid(field: &str) -> ReadError {
    ReadError::new("invalid_params", format!("{field} is missing or malformed"))
        .with_detail(json!({ "field": field }))
}

fn unavailable(error: impl std::fmt::Display) -> ReadError {
    ReadError::new(
        "provider_unavailable",
        format!("display store unavailable: {error}"),
    )
    .with_detail(json!({ "retryable": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `display.views` passes a view's summary words on as its writer served
    /// them, beside its reads.
    #[tokio::test]
    async fn a_view_s_summary_is_served_with_it() {
        let vector: Value =
            serde_json::from_str(cortexkit_role_tool_provider::vectors::VIEW_SUMMARY_JSON).unwrap();
        let pin = vector["pin"].as_str().unwrap();
        let view: ViewManifest = serde_json::from_value(vector["view"].clone()).unwrap();
        let dir = cortexkit_test_support::ScratchDir::new("occipital-display-summary");
        let descriptor = crate::store::tests::descriptor(&dir);
        let store = Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap());
        let state = ViewState::View {
            manifest: serde_jcs::to_vec(&view).unwrap(),
            input_schema: b"{}".to_vec(),
        };
        store.keep_view("aft", pin, &state, "1.0", 1).unwrap();
        let hints = broadcast::channel(HINTS).0;
        let display = Arc::new(ToolDisplay::new(store, None, hints));
        let answer = display.views(&json!({ "pins": [pin] })).await.unwrap();
        let served = &answer["views"][pin];
        assert_eq!(served["summary"], vector["view"]["summary"], "{served}");
        assert_eq!(served["reads"], vector["view"]["reads"], "{served}");
    }

    /// A `label` field, the record field kind for short text a person reads
    /// (tool-display §3.1), joins as the text the writer wrote. One that breaks the kind's rules, here with a space at its end,
    /// leaves the whole record out, as any declared field of the wrong kind
    /// does, so the call draws without it.
    #[test]
    fn a_label_field_joins_only_when_it_keeps_its_rules() {
        let schema: RecordSchema = serde_json::from_value(json!({
            "name": "plex.web_search", "revision": 2,
            "fields": {"query": "label", "results": "integer"}
        }))
        .unwrap();
        let record = |query: &str| json!({"durationMs": 40, "outcome": "success", "query": query, "results": 3});
        assert_eq!(
            checked_body(record("rust async traits"), &schema, false).unwrap(),
            record("rust async traits")
        );
        let refused = checked_body(record("rust async traits "), &schema, false).unwrap_err();
        assert_eq!(refused.field, "query");
    }
}
