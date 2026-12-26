//! Fetching each writer's view for a pin (`tool.views`), off the write path.
//!
//! A write's view authorizes the join only when the writer itself serves it for
//! the pin, and the pin is the tool's (tool-display §6): the view's own `tool`
//! recomputes to the pin, and its input schema is the one kept; or, for a view
//! without `tool`, the pin belongs to a tool in the writer's current
//! `tool.catalog`, whose input schema is kept. A `tool` that doesn't recompute
//! to the pin makes the answer `unknown`. Every wanted pin is asked about, so a
//! pin that left the catalog still joins when its view carries its tool. When
//! two writers each have an accepted view for one pin, the apps' `display.views`
//! answers `unknown` for it, so neither view is drawn: a match proves the
//! tool's definition, not which writer owns the tool. The answer is kept with the
//! writer's version (see [`ModuleFacts::version`]), so a call recorded before
//! its provider changed its catalog still joins. A kept view or `unknown` is
//! fetched again, as is a pin kept as not in the catalog, when that version
//! changes (tool-provider §2.1), and also when
//! it was last asked an hour or more ago, because a provider that declares no
//! build can serve a revised template under an unchanged `module_version`:
//! many modules keep one across builds.
//! A view with a higher template revision replaces the kept one, and any other
//! difference keeps it. A writer whose views bucket on the message bus is
//! watched is the exception: it puts every pin it serves there and puts it again
//! whenever its answer changes, so while the watch is open (or opening) none of
//! its kept answers falls due, and `tool.views` is asked only about a pin with
//! nothing kept, even after the writer's version changes.
//! A failed fetch keeps nothing new: the next write or page that names the pin
//! asks again.
//!
//! Only a writer that declares `tool-views/v1` is asked, because that
//! capability is its promise to serve `tool.views`. A module can write records
//! before it serves views; its calls draw as plain chips until it declares
//! the capability, and the new build that does is asked at the next want.
//!
//! A pin can also be wanted without a writer, when a page or an app names a
//! call no provider has written for yet: rows draw from a call's input alone.
//! Then every module that serves views (`tool-views/v1`) is asked, and each
//! answer is kept as for a writer's pin.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use async_trait::async_trait;
use cortexkit_role_tool_provider::call::SchemaPin;
use cortexkit_role_tool_provider::catalog::{CatalogAnswer, CatalogTool};
use cortexkit_role_tool_provider::views::{
    NoticeView, ViewChange, ViewEntry, ViewManifest, ViewsReply, ViewsRequest, MAX_PINS,
};
use serde_json::{json, Value};
use subc_protocol::RouteTarget;
use tokio::sync::{broadcast, mpsc};
use tokio::time::{Duration, Instant};

use super::app::Hint;
use super::daemon::DaemonCalls;
use super::store::{now_ms, DisplayStore, KeptView, ViewState};
use crate::app_reader::Guard;

/// How many wanted pins wait to be fetched before more are dropped. A dropped
/// pin is asked for again the next time a write or page names it.
const QUEUE: usize = 1024;

/// After a failed fetch, a writer isn't asked again for this long, so a
/// provider that is down isn't asked once per write.
const REST_AFTER_FAILURE: Duration = Duration::from_secs(60);

/// How long a kept answer is trusted under an unchanged writer version: past
/// this, the next want for its pin asks the writer again. One `tool.views`
/// call per writer an hour at most, and only while its calls are drawn.
const ASK_AGAIN_AFTER_MS: i64 = 60 * 60 * 1000;

/// A registered module as the fetcher needs it, from the daemon's
/// `catalog.list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleFacts {
    /// The module's `module_version`, followed by `+` and its declared build
    /// commit when the catalog carries one (`provenance.build_git_sha`), as in
    /// a semver build suffix. Empty from a daemon that reports no version.
    pub version: String,
    /// Whether it declares `tool-views/v1`, so has views to ask for.
    pub serves_views: bool,
}

/// What the fetcher asks: the daemon for the registered modules, and a writer
/// for its catalog and views, on its tool-provider route.
#[async_trait]
pub trait Providers: Send + Sync {
    /// Every registered module, by module id.
    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String>;
    /// The daemon catalog's generation, which says when [`Providers::modules`]
    /// may have changed. Without a daemon it is unwatched.
    fn catalog_generation(&self) -> crate::catalog_generation::CatalogGeneration {
        crate::catalog_generation::CatalogGeneration::unwatched()
    }
    /// The writer's catalog, every tool it serves.
    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String>;
    /// The writer's `tool.views` answer for `request`.
    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String>;
}

/// A view the fetcher is asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// One writer's view of a pin: the writer of a stored write.
    Writer(String, String),
    /// A pin's view from whichever module serves views has it.
    Pin(String),
    /// A writer's `tool.views` answer for one pin that it put in its views
    /// bucket on the message bus: kept as a fetched answer is, without asking.
    Served(String, String, ViewsReply),
}

/// The writers whose views bucket is being watched, or about to be: each puts
/// every pin it serves in its bucket and puts it again when its answer changes,
/// and a watch that opens delivers every pin anew, so none of their kept
/// answers ever falls due.
type Watched = Arc<std::sync::Mutex<BTreeSet<String>>>;

/// Asks for views to be fetched; the fetch itself runs in the fetcher's task.
#[derive(Clone)]
pub struct Fetcher {
    queue: mpsc::Sender<Want>,
    watched: Watched,
}

impl Fetcher {
    /// A fetcher whose wants arrive on `queue`, for tests of who asks.
    #[cfg(test)]
    pub(crate) fn from_queue(queue: mpsc::Sender<Want>) -> Self {
        Self {
            queue,
            watched: Watched::default(),
        }
    }

    /// Fetch `writer`'s view for `pin`, unless it is already kept under the
    /// writer's current version, or kept at all while the writer's bucket is
    /// watched, or the writer doesn't serve views. Never waits: when the queue
    /// is full the pin is dropped and asked for later.
    pub fn want(&self, writer: &str, pin: &str) {
        let _ = self
            .queue
            .try_send(Want::Writer(writer.to_owned(), pin.to_owned()));
    }

    /// Fetch `pin`'s view from every module that serves views and hasn't
    /// answered for it under its current version. Never waits, as for
    /// [`Fetcher::want`].
    pub fn want_pin(&self, pin: &str) {
        let _ = self.queue.try_send(Want::Pin(pin.to_owned()));
    }

    /// Keep `reply`, `writer`'s `tool.views` answer for `pin` from its views
    /// bucket, through the same checks as a fetched one. Unlike a want, it waits
    /// for room in the queue, since nothing would offer it again until the
    /// writer changes it.
    pub async fn offer(&self, writer: &str, pin: &str, reply: ViewsReply) {
        let _ = self
            .queue
            .send(Want::Served(writer.to_owned(), pin.to_owned(), reply))
            .await;
    }

    /// `writer`'s bucket watch is opening: from now its kept answers change only
    /// by what it puts, so wants for a pin already kept ask nothing, even after
    /// the writer's version changes. Called before the watch opens, so a want
    /// that arrives before the watch delivers the bucket's pins asks nothing
    /// either. A pin with nothing kept is still fetched.
    pub fn bucket_watched(&self, writer: &str) {
        self.watched.guard().insert(writer.to_owned());
    }

    /// `writer`'s bucket watch ended or couldn't open: a change to its views
    /// would go unseen, so its kept answers fall due again by version and age,
    /// as for a writer with no bucket, until the watch opens again.
    pub fn bucket_closed(&self, writer: &str) {
        self.watched.guard().remove(writer);
    }
}

/// One writer's share of a batch of wants: the pins to ask it about, and the
/// answers it served on its own.
#[derive(Default)]
struct Batch {
    wanted: BTreeSet<String>,
    served: Vec<(String, ViewsReply)>,
}

/// Start the fetcher's task. It runs while any [`Fetcher`] is held. A view
/// that replaces a kept answer, such as a newer template revision, is
/// announced to `hints`, so apps showing the pin's calls learn of it.
pub fn start(
    store: Arc<DisplayStore>,
    providers: Arc<dyn Providers>,
    hints: Option<broadcast::Sender<Hint>>,
) -> (Fetcher, tokio::task::JoinHandle<()>) {
    let (queue, mut wanted) = mpsc::channel::<Want>(QUEUE);
    let watched = Watched::default();
    let in_bucket = watched.clone();
    let task = tokio::spawn(async move {
        let mut resting: HashMap<String, Instant> = HashMap::new();
        // The writers' versions, read again when the daemon's catalog has
        // changed, so a burst of wants costs one daemon read.
        let generation = providers.catalog_generation();
        let mut modules: Option<(
            crate::catalog_generation::Checked,
            HashMap<String, ModuleFacts>,
        )> = None;
        // The bus delivers each published view once. Keep the latest failed offer per
        // pin until its writer can be tried again, even if no page asks.
        let mut retries = BTreeMap::<(String, String), (Instant, ViewsReply)>::new();
        loop {
            // Take everything already queued, so one catalog read and one
            // `tool.views` call serve every pin a writer is waiting on.
            let mut queued = Vec::new();
            let deadline = retries.values().map(|(when, _)| *when).min();
            tokio::select! {
                first = wanted.recv() => match first { Some(want) => queued.push(want), None => break },
                _ = async { if let Some(when) = deadline { tokio::time::sleep_until(when).await } }, if deadline.is_some() => {}
            }
            let now = Instant::now();
            let due: Vec<_> = retries
                .iter()
                .filter(|(_, (when, _))| *when <= now)
                .map(|(key, _)| key.clone())
                .collect();
            let mut ready = Vec::new();
            for key in due {
                if let Some((_, reply)) = retries.remove(&key) {
                    ready.push(Want::Served(key.0, key.1, reply));
                }
            }
            ready.append(&mut queued);
            let mut queued = ready;
            while let Ok(next) = wanted.try_recv() {
                queued.push(next);
            }
            queued.retain_mut(|want| {
                if let Want::Served(writer, pin, reply) = want {
                    if let Some((_, kept)) = retries.get_mut(&(writer.clone(), pin.clone())) {
                        std::mem::swap(kept, reply);
                        return false;
                    }
                }
                true
            });
            if queued.is_empty() {
                continue;
            }
            if !generation.fresh(modules.as_ref().map(|(read, _)| read)) {
                let checked = generation.check();
                match providers.modules().await {
                    Ok(read) => modules = Some((checked, read)),
                    Err(error) => {
                        // Nothing can be compared without them; the pins are
                        // asked for again by the next write or page.
                        tracing::warn!(%error, "cannot read the writers' versions");
                        for want in queued {
                            if let Want::Served(w, p, r) = want {
                                retries.insert((w, p), (Instant::now() + REST_AFTER_FAILURE, r));
                            }
                        }
                        continue;
                    }
                }
            }
            let Some((_, current)) = modules.as_ref() else {
                continue;
            };
            let mut batch: BTreeMap<String, Batch> = BTreeMap::new();
            for want in queued {
                match want {
                    Want::Writer(writer, pin) => {
                        batch.entry(writer).or_default().wanted.insert(pin);
                    }
                    Want::Pin(pin) => {
                        for (writer, _) in current.iter().filter(|(_, facts)| facts.serves_views) {
                            batch
                                .entry(writer.clone())
                                .or_default()
                                .wanted
                                .insert(pin.clone());
                        }
                    }
                    Want::Served(writer, pin, reply) => {
                        batch.entry(writer).or_default().served.push((pin, reply));
                    }
                }
            }
            for (writer, Batch { wanted, served }) in batch {
                // A writer that just served an answer is up, so it isn't rested.
                if served.is_empty()
                    && resting
                        .get(&writer)
                        .is_some_and(|since| since.elapsed() < REST_AFTER_FAILURE)
                {
                    continue;
                }
                // A writer the daemon doesn't list isn't running to ask, and one
                // that doesn't declare views has none to give.
                let Some(version) = current
                    .get(&writer)
                    .filter(|facts| facts.serves_views)
                    .map(|facts| &facts.version)
                else {
                    // One that starts can put its answers before it is listed as
                    // running.
                    let again = Instant::now() + REST_AFTER_FAILURE;
                    for (pin, reply) in served {
                        retries.insert((writer.clone(), pin), (again, reply));
                    }
                    continue;
                };
                let now = now_ms();
                let watched = in_bucket.guard().contains(&writer);
                // A pin the writer just served needs no asking, and nor does a
                // kept one while its bucket is watched: it puts what changes.
                let due: Vec<(String, Option<ViewState>)> = wanted
                    .into_iter()
                    .filter(|pin| !served.iter().any(|(served, _)| served == pin))
                    .filter_map(|pin| match store.kept_view(&writer, &pin) {
                        Ok(None) => Some((pin, None)),
                        Ok(Some(kept)) if !watched && is_due(&kept, version, now) => {
                            Some((pin, Some(kept.state)))
                        }
                        _ => None,
                    })
                    .collect();
                if due.is_empty() && served.is_empty() {
                    continue;
                }
                match fetch(
                    &store,
                    providers.as_ref(),
                    &writer,
                    version,
                    &due,
                    &served,
                    hints.as_ref(),
                )
                .await
                {
                    Ok(()) => {
                        resting.remove(&writer);
                    }
                    Err(error) => {
                        tracing::warn!(%writer, %error, "cannot fetch display views");
                        for (pin, reply) in served {
                            retries.insert(
                                (writer.clone(), pin),
                                (Instant::now() + REST_AFTER_FAILURE, reply),
                            );
                        }
                        resting.insert(writer, Instant::now());
                    }
                }
            }
        }
    });
    (Fetcher { queue, watched }, task)
}

/// A writer's version as [`ModuleFacts::version`] keeps it: `module_version`,
/// then `+build` when a build commit is declared, so a new build of an
/// unchanged version is a new version here.
fn versioned(module_version: Option<&str>, build: Option<&str>) -> String {
    let version = module_version.unwrap_or_default();
    match build {
        Some(build) if !build.is_empty() => format!("{version}+{build}"),
        _ => version.to_owned(),
    }
}

/// Whether a kept answer is fetched again under the writer's `version` at
/// `now_ms`: one kept under another version, or last asked
/// [`ASK_AGAIN_AFTER_MS`] or more ago. That includes a pin kept as not in the
/// catalog, which a later answer carrying the pin's tool can still accept.
fn is_due(kept: &KeptView, version: &str, now_ms: i64) -> bool {
    kept.module_version != version || now_ms.saturating_sub(kept.asked_at_ms) >= ASK_AGAIN_AFTER_MS
}

/// Fetch `writer`'s answers for `due`, each pin with what is kept for it, take
/// the answers it `served` without asking, and keep, replace or stamp each as
/// [`decide`] says. A served answer that isn't one entry for its own pin is
/// left out. Announce each usable view once stored: a later entry in the
/// batch can fail after this entry is already visible.
async fn fetch(
    store: &DisplayStore,
    providers: &dyn Providers,
    writer: &str,
    version: &str,
    due: &[(String, Option<ViewState>)],
    served: &[(String, ViewsReply)],
    hints: Option<&broadcast::Sender<Hint>>,
) -> Result<(), String> {
    let catalog = providers.catalog(writer).await?;
    let schemas: HashMap<String, &Value> = catalog
        .iter()
        .filter_map(|tool| {
            SchemaPin::new(&tool.name, &tool.schema_digest, tool.semantics)
                .encode()
                .ok()
                .map(|pin| (pin, &tool.input_schema))
        })
        .collect();
    let now = now_ms();
    let take = |pin: &String, kept: Option<&ViewState>, answer: &ViewEntry| -> Result<(), String> {
        let decision = match answer {
            ViewEntry::Notice(view) => decide_notice(kept, writer, pin, view)?,
            _ => {
                let (view, input_schema) = resolve(pin, answer, schemas.get(pin).copied());
                decide(kept, view, input_schema)?
            }
        };
        if let Decision::Stamp(Some(reason)) = &decision {
            tracing::warn!(%writer, %pin, %reason, "kept the display view");
        }
        let changed = matches!(
            decision,
            Decision::Replace(_) | Decision::Keep(ViewState::View { .. })
        );
        put(store, writer, pin, decision, version, now)?;
        if changed {
            if let Some(hints) = hints {
                let _ = hints.send(Hint::Pin(pin.clone()));
            }
        }
        Ok(())
    };
    for (pin, reply) in served {
        if let Err(refusal) = reply.validate_for(&ViewsRequest::new(vec![pin.clone()])) {
            tracing::warn!(%writer, %pin, code = %refusal.code, "left out a served display view");
            continue;
        }
        let kept = store
            .kept_view(writer, pin)
            .map_err(|error| error.to_string())?
            .map(|kept| kept.state);
        take(pin, kept.as_ref(), &reply.views[pin])?;
    }
    for chunk in due.chunks(MAX_PINS) {
        let request = ViewsRequest::new(chunk.iter().map(|(pin, _)| pin.clone()).collect());
        let reply = providers.views(writer, &request).await?;
        reply
            .validate_for(&request)
            .map_err(|refusal| format!("{}: {}", refusal.code, refusal.message))?;
        for (pin, kept) in chunk {
            take(pin, kept.as_ref(), &reply.views[pin])?;
        }
    }
    Ok(())
}

/// The writer's answer for `pin` as [`decide`] reads it: the view, and the input
/// schema that comes with it. A view whose `tool` recomputes to the pin brings
/// that tool's input schema; a view without `tool` brings `catalog`, the input
/// schema of the writer's current catalog tool with the pin, if any. A view
/// whose `tool` doesn't recompute to the pin is `unknown`, never checked
/// against the catalog instead (tool-display §6).
fn resolve<'a>(
    pin: &str,
    answer: &'a ViewEntry,
    catalog: Option<&'a Value>,
) -> (Option<&'a ViewManifest>, Option<&'a Value>) {
    match answer {
        ViewEntry::Manifest(view) => match view.check_pin(pin) {
            Ok(true) => (
                Some(view),
                view.tool.as_ref().map(|tool| &tool.input_schema),
            ),
            Ok(false) => (Some(view), catalog),
            Err(_) => (None, None),
        },
        _ => (None, catalog),
    }
}

/// What to do with a writer's answer for a pin.
#[derive(Debug, PartialEq)]
enum Decision {
    /// The first answer for the pin: keep it.
    Keep(ViewState),
    /// Put this in place of the kept answer.
    Replace(ViewState),
    /// The kept answer stays, checked under the current version; with a
    /// reason when the writer's answer broke its contract.
    Stamp(Option<String>),
}

/// Decide on `fetched`, the view the writer serves for a pin (`None` for
/// `unknown`), given what is `kept` for it and the input schema [`resolve`]
/// found, absent when the view carries no tool and no catalog tool has the pin.
fn decide(
    kept: Option<&ViewState>,
    fetched: Option<&ViewManifest>,
    input_schema: Option<&Value>,
) -> Result<Decision, String> {
    Ok(match (kept, fetched) {
        // A first answer: a view with an input schema joins; one without is
        // a pin outside the catalog.
        (None, Some(view)) => match input_schema {
            Some(schema) => Decision::Keep(ViewState::View {
                manifest: canonical(view)?,
                input_schema: canonical(schema)?,
            }),
            None => Decision::Keep(ViewState::NotInCatalog),
        },
        (None, None) => Decision::Keep(ViewState::Unknown),
        // A view where the writer had answered `unknown`. Without its tool,
        // its input schema comes only from the catalog, and a tool already
        // gone from it can't join.
        (Some(ViewState::Unknown), Some(view)) => match input_schema {
            Some(schema) => Decision::Replace(ViewState::View {
                manifest: canonical(view)?,
                input_schema: canonical(schema)?,
            }),
            None => Decision::Stamp(Some(
                "its tool left the catalog before it served a view".into(),
            )),
        },
        (Some(ViewState::Unknown | ViewState::NotInCatalog), None) => Decision::Stamp(None),
        (
            Some(ViewState::View {
                manifest,
                input_schema: kept_input,
            }),
            fetched,
        ) => {
            let Some(view) = fetched else {
                return Ok(Decision::Stamp(Some(
                    "the writer now answers unknown for a pin it served".into(),
                )));
            };
            let Ok(kept_view) = serde_json::from_slice::<ViewManifest>(manifest) else {
                // A kept view this build can't read is replaced by the one
                // the writer serves now, with the input schema it was kept with.
                return Ok(Decision::Replace(ViewState::View {
                    manifest: canonical(view)?,
                    input_schema: kept_input.clone(),
                }));
            };
            match view.compare_with_kept(&kept_view) {
                // A newer revision, its record schema unchanged or grown under
                // the pin. The pin's definition may have moved to a newer
                // version of the same major too (a clearer description, say),
                // so its templates are checked with the input schema the
                // writer serves now, when it names one.
                ViewChange::NewerTemplate => Decision::Replace(ViewState::View {
                    manifest: canonical(view)?,
                    input_schema: match input_schema {
                        Some(schema) => canonical(schema)?,
                        None => kept_input.clone(),
                    },
                }),
                ViewChange::Conflict => Decision::Stamp(Some(conflict(view, &kept_view))),
                // Same, or an older revision than the one kept.
                _ => Decision::Stamp(None),
            }
        }
        // A pin kept as outside the catalog now joins if the view carries its
        // tool or the pin is back in the catalog.
        (Some(ViewState::NotInCatalog), Some(view)) => match input_schema {
            Some(schema) => Decision::Replace(ViewState::View {
                manifest: canonical(view)?,
                input_schema: canonical(schema)?,
            }),
            None => Decision::Stamp(None),
        },
    })
}

/// Why the contract's `compare_with_kept` found `view` in conflict with the
/// `kept` view for the same pin, for the log: the first of its rules that
/// `view` breaks, in the order it checks them, with the revisions it compared,
/// so the writer knows what to change.
fn conflict(view: &ViewManifest, kept: &ViewManifest) -> String {
    let revisions = format!(
        "template revision {} served, {} kept",
        view.template_revision, kept.template_revision
    );
    // Reads may only grow: the kept ones first, unchanged and in order, with
    // new ones after them at a higher template revision.
    let kept_reads_first =
        view.reads.len() >= kept.reads.len() && view.reads[..kept.reads.len()] == kept.reads[..];
    if !kept_reads_first {
        return format!("its reads changed other than by adding new ones after them ({revisions})");
    }
    let same_schema = view.record_schema == kept.record_schema;
    match (&view.tool, &kept.tool) {
        (None, Some(_)) => return format!("it no longer carries its tool ({revisions})"),
        (Some(served), Some(held)) => {
            match (served.schema_pin(), held.schema_pin()) {
                (Ok(served_pin), Ok(held_pin)) if served_pin != held_pin => {
                    return format!("its tool's pin changed ({revisions})");
                }
                (Ok(_), Ok(_)) => {}
                _ => return format!("its tool's pin can't be computed ({revisions})"),
            }
            if view.template_revision > kept.template_revision && served.version != held.version {
                let versions = format!(
                    "tool version {} served, {} kept",
                    version(served.version.as_ref()),
                    version(held.version.as_ref())
                );
                if served.version < held.version {
                    return format!("its tool's version went down ({versions}, {revisions})");
                }
                if same_schema && served.input_schema == held.input_schema {
                    return format!(
                        "its tool's version rose with its input and record schema unchanged \
                         ({versions}, {revisions})"
                    );
                }
            }
        }
        _ => {}
    }
    if view.template_revision == kept.template_revision {
        let mut changed = Vec::new();
        if view.template != kept.template {
            changed.push("template");
        }
        if !same_schema {
            changed.push("record schema");
        }
        if view.tool != kept.tool {
            changed.push("tool");
        }
        if view.reads != kept.reads {
            changed.push("reads");
        }
        if view.summary != kept.summary {
            changed.push("summary");
        }
        return format!(
            "its {} changed without a higher template revision ({revisions})",
            changed.join(" and ")
        );
    }
    format!(
        "its record schema changed without growing (record schema revision {} served, {} kept, \
         {revisions})",
        view.record_schema.revision, kept.record_schema.revision
    )
}

fn version(version: Option<&cortexkit_role_tool_provider::catalog::ToolVersion>) -> String {
    version.map_or_else(|| "none".to_owned(), ToString::to_string)
}

/// Decide on `fetched`, `writer`'s notice view for `pin`, an `nv1:` key
/// (tool-provider §2.1). It is kept like a tool view, its `data_schema` as the
/// input schema its templates are checked with, but only when the key names
/// `writer`: a module serves views for its own notices only. A higher template
/// revision replaces the kept view; the same revision with another view, or a
/// changed data schema, breaks the contract, as a changed shape needs a new
/// key, and the kept one stays.
fn decide_notice(
    kept: Option<&ViewState>,
    writer: &str,
    pin: &str,
    fetched: &NoticeView,
) -> Result<Decision, String> {
    if let Err(refusal) = fetched.check_pin(writer, pin) {
        // A notice view this writer can't serve for this key reads as
        // `unknown`, as a tool view whose tool isn't the pin's does.
        tracing::warn!(%writer, %pin, reason = %refusal.message, "left out a served notice view");
        return decide(kept, None, None);
    }
    let state = ViewState::View {
        manifest: canonical(fetched)?,
        input_schema: canonical(&fetched.notice.data_schema)?,
    };
    Ok(match kept {
        None => Decision::Keep(state),
        Some(ViewState::Unknown | ViewState::NotInCatalog) => Decision::Replace(state),
        Some(kept @ ViewState::View { manifest, .. }) => {
            let Ok(kept_view) = serde_json::from_slice::<NoticeView>(manifest) else {
                return Ok(Decision::Replace(state));
            };
            if *kept == state || fetched.template_revision < kept_view.template_revision {
                Decision::Stamp(None)
            } else if fetched.notice != kept_view.notice
                || fetched.template_revision == kept_view.template_revision
            {
                Decision::Stamp(Some(
                    "its data schema changed, or its template changed without a higher revision"
                        .into(),
                ))
            } else {
                Decision::Replace(state)
            }
        }
    })
}

fn put(
    store: &DisplayStore,
    writer: &str,
    pin: &str,
    decision: Decision,
    version: &str,
    now: i64,
) -> Result<(), String> {
    match decision {
        Decision::Keep(state) => store.keep_view(writer, pin, &state, version, now),
        Decision::Replace(state) => store.replace_view(writer, pin, &state, version, now),
        Decision::Stamp(_) => store.stamp_view(writer, pin, version, now),
    }
    .map_err(|error| error.to_string())
}

fn canonical(value: &impl serde::Serialize) -> Result<Vec<u8>, String> {
    serde_jcs::to_vec(value).map_err(|error| error.to_string())
}

/// The writers, reached through the daemon as this module.
pub struct DaemonProviders {
    calls: Arc<DaemonCalls>,
}

impl DaemonProviders {
    pub fn new(calls: Arc<DaemonCalls>) -> Self {
        Self { calls }
    }

    async fn named(&self, writer: &str, name: &str, arguments: Value) -> Result<Value, String> {
        self.calls
            .call(
                RouteTarget::ToolProvider {
                    module_id: writer.into(),
                },
                "display-views",
                &json!({"name": name, "arguments": arguments}),
                Some(BTreeMap::from([("tool-provider".into(), "v1".into())])),
            )
            .await
            .map_err(|failure| format!("{writer}: {failure}"))
    }
}

/// A call's declared read goes to its provider on the same route as its
/// views: a named request on the provider's tool surface, as this module,
/// which the provider admits only from the display server (tool-display §6).
#[async_trait]
impl super::app::view_read::ProviderReads for DaemonProviders {
    async fn read(
        &self,
        writer: &str,
        op: &str,
        arguments: Value,
    ) -> Result<Value, super::daemon::CallFailure> {
        self.calls
            .call(
                RouteTarget::ToolProvider {
                    module_id: writer.into(),
                },
                "view-read",
                &json!({"name": op, "arguments": arguments}),
                Some(BTreeMap::from([("tool-provider".into(), "v1".into())])),
            )
            .await
    }
}

/// What fetching views needs to know of a listed module.
fn module_facts(module: subc_client_rs::CatalogEntry) -> (String, ModuleFacts) {
    // A module listed without a version comes from a daemon that
    // predates the field; its views are kept under the empty version, so
    // they are fetched again once the daemon reports one or by age. A
    // module listed as not running can't answer a fetch, so it counts as
    // serving none until it runs; the views already kept stay served.
    let serves_views = module.is_running()
        && module.capabilities.as_ref().is_some_and(|declared| {
            declared
                .provides
                .iter()
                .any(|capability| capability == cortexkit_role_tool_provider::TOOL_VIEWS_CAPABILITY)
        });
    let build = module
        .provenance
        .as_ref()
        .and_then(|provenance| provenance.build_git_sha.as_deref());
    let facts = ModuleFacts {
        version: versioned(module.module_version.as_deref(), build),
        serves_views,
    };
    (module.module_id, facts)
}

#[async_trait]
impl Providers for DaemonProviders {
    fn catalog_generation(&self) -> crate::catalog_generation::CatalogGeneration {
        self.calls.catalog_generation()
    }

    async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
        let consumer = self
            .calls
            .consumer()
            .await
            .map_err(|failure| format!("catalog.list: {failure}"))?;
        let listed = match consumer.catalog_list().await {
            Ok(listed) => listed,
            Err(error) => {
                self.calls.failed(error.code()).await;
                return Err(format!("catalog.list: {error}"));
            }
        };
        Ok(listed.modules.into_iter().map(module_facts).collect())
    }

    async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
        let answer: CatalogAnswer = decode(
            writer,
            "tool.catalog",
            self.named(writer, "tool.catalog", json!({})).await?,
        )?;
        Ok(answer.tools)
    }

    async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
        let arguments = serde_json::to_value(request).map_err(|error| error.to_string())?;
        let answer = self.named(writer, "tool.views", arguments).await?;
        decode_views(writer, answer)
    }
}

/// A writer's `tool.views` answer, decoded for display: a view whose
/// `summary` is malformed or breaks its rules is kept without it
/// (tool-provider §2.1), so a bad summary never costs a call its card.
pub(crate) fn decode_views(writer: &str, answer: Value) -> Result<ViewsReply, String> {
    let bytes = serde_json::to_vec(&answer).map_err(|error| error.to_string())?;
    ViewsReply::decode_for_display(&bytes).map_err(|error| {
        match answer["code"]
            .as_str()
            .or_else(|| answer["error"]["code"].as_str())
        {
            Some(code) => format!("{writer}: tool.views refused: {code}"),
            None => format!("{writer}: tool.views: {error}"),
        }
    })
}

/// A writer's answer to `op`, decoded. An answer that doesn't decode is named
/// by the refusal code it carries, when it carries one (`{code}` or
/// `{error: {code}}`), so the log says the writer refused rather than that a
/// field is missing.
fn decode<T: serde::de::DeserializeOwned>(
    writer: &str,
    op: &str,
    answer: Value,
) -> Result<T, String> {
    let refused = answer["code"]
        .as_str()
        .or_else(|| answer["error"]["code"].as_str())
        .map(str::to_owned);
    serde_json::from_value(answer).map_err(|error| match refused {
        Some(code) => format!("{writer}: {op} refused: {code}"),
        None => format!("{writer}: {op}: {error}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortexkit_role_tool_provider::catalog::schema_digest;
    use cortexkit_role_tool_provider::views::{RecordSchema, ViewManifest, ViewTool};
    use cortexkit_test_support::ScratchDir;
    use std::sync::Mutex;

    /// A writer that refuses the call is named by its refusal's code, not by
    /// the field the refusal lacks.
    #[test]
    fn an_answer_that_is_a_refusal_is_named_by_its_code() {
        for refusal in [
            json!({"code": "principal_denied", "message": "no"}),
            json!({"error": {"code": "principal_denied", "message": "no"}}),
        ] {
            let error = decode::<CatalogAnswer>("plexus", "tool.catalog", refusal).unwrap_err();
            assert_eq!(error, "plexus: tool.catalog refused: principal_denied");
        }
        let error =
            decode::<CatalogAnswer>("plexus", "tool.catalog", json!({"tools": []})).unwrap_err();
        assert!(
            error.starts_with("plexus: tool.catalog: missing field"),
            "{error}"
        );
    }

    /// A provider the catalog lists as not running serves no views until it
    /// runs, so none is fetched from it; one listed running, or by a daemon that
    /// predates `state`, serves the views it declares.
    #[test]
    fn only_a_running_provider_serves_views() {
        let entry = |state: Option<&str>| {
            let mut entry = json!({"module_id": "aft", "roles": [], "control_ops": [],
            "module_version": "0.7",
            "capabilities": {"provides": [cortexkit_role_tool_provider::TOOL_VIEWS_CAPABILITY]}});
            if let Some(state) = state {
                entry["state"] = json!(state);
            }
            serde_json::from_value(entry).unwrap()
        };
        for (state, serves) in [
            (None, true),
            (Some("running"), true),
            (Some("stopped"), false),
            (Some("starting"), false),
            (Some("restarting"), false),
        ] {
            let (module, facts) = super::module_facts(entry(state));
            assert_eq!(module, "aft");
            assert_eq!(facts.serves_views, serves, "{state:?}");
        }
    }

    /// A writer with two tools in its catalog, `bash` and `edit`, at module
    /// version `version`. It serves `bash_view` for `bash` (`unknown` while it
    /// is `None`), `unknown` for `edit`, and `outside` for pins outside its
    /// catalog. It counts its catalog and views calls, and fails its catalog
    /// while `down` is set.
    struct Aft {
        calls: Mutex<Vec<String>>,
        down: Mutex<bool>,
        version: Mutex<String>,
        bash_view: Mutex<Option<ViewManifest>>,
        outside: Mutex<HashMap<String, ViewManifest>>,
    }

    impl Aft {
        /// Outside its catalog it serves the `old` tool's view carrying that
        /// tool, a view without `tool` for `legacy`, and for `forged` a view
        /// whose `tool` is `old`'s, so it recomputes to another pin.
        fn new(down: bool) -> Arc<Self> {
            let old = manifest().with_tool(ViewTool::from(&tool("old")));
            Arc::new(Self {
                calls: Mutex::new(vec![]),
                down: Mutex::new(down),
                version: Mutex::new("1.0".into()),
                bash_view: Mutex::new(Some(manifest())),
                outside: Mutex::new(HashMap::from([
                    (pin("old"), old.clone()),
                    (pin("legacy"), manifest()),
                    (pin("forged"), old),
                ])),
            })
        }
    }

    fn tool(name: &str) -> CatalogTool {
        let schema = json!({"type": "object", "properties": {name: {"type": "string"}}});
        CatalogTool::new(name, schema_digest(&schema).unwrap(), 1, schema)
    }

    fn pin(name: &str) -> String {
        let tool = tool(name);
        SchemaPin::new(&tool.name, &tool.schema_digest, tool.semantics)
            .encode()
            .unwrap()
    }

    fn manifest() -> ViewManifest {
        let schema: RecordSchema =
            serde_json::from_value(json!({"name": "aft.bash", "revision": 1, "fields": {}}))
                .unwrap();
        ViewManifest::new(schema, vec![], json!({"row": {"source": "x"}}))
    }

    #[async_trait]
    impl Providers for Aft {
        async fn modules(&self) -> Result<HashMap<String, ModuleFacts>, String> {
            let version = self.version.lock().unwrap().clone();
            Ok(HashMap::from([
                (
                    "aft".to_owned(),
                    ModuleFacts {
                        version,
                        serves_views: true,
                    },
                ),
                // A module that serves no views is never asked for a pin.
                (
                    "broca".to_owned(),
                    ModuleFacts {
                        version: "0.3".into(),
                        serves_views: false,
                    },
                ),
            ]))
        }

        async fn catalog(&self, writer: &str) -> Result<Vec<CatalogTool>, String> {
            self.calls.lock().unwrap().push(format!("{writer} catalog"));
            if *self.down.lock().unwrap() {
                return Err("aft is down".into());
            }
            Ok(vec![tool("bash"), tool("edit")])
        }

        async fn views(&self, writer: &str, request: &ViewsRequest) -> Result<ViewsReply, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{writer} views {}", request.pins.len()));
            Ok(ViewsReply::new(
                request
                    .pins
                    .iter()
                    .map(|asked| {
                        let served = if *asked == pin("bash") {
                            self.bash_view.lock().unwrap().clone()
                        } else {
                            self.outside.lock().unwrap().get(asked).cloned()
                        };
                        let entry = served.map_or(ViewEntry::Unknown, ViewEntry::Manifest);
                        (asked.clone(), entry)
                    })
                    .collect(),
            ))
        }
    }

    fn opened(dir: &ScratchDir) -> Arc<DisplayStore> {
        let descriptor = crate::store::tests::descriptor(dir);
        Arc::new(DisplayStore::open(&descriptor, dir.path()).unwrap())
    }

    async fn until(mut done: impl FnMut() -> bool) {
        for _ in 0..1_000 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("the fetcher never got there");
    }

    /// One catalog read and one `tool.views` call serve every pin queued for a
    /// writer, in its catalog or not. Each answer is kept: a catalog pin's view
    /// with the catalog tool's input schema; a view carrying its tool, outside
    /// the catalog, with that tool's input schema; `unknown` as unknown, and so
    /// is a view whose tool recomputes to another pin; and a view without a
    /// tool for a pin outside the catalog as not in the catalog.
    #[tokio::test(start_paused = true)]
    async fn each_answer_is_kept_and_every_pin_is_asked() {
        let dir = ScratchDir::new("occipital-views-kept");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        let foreign = "tp1:gone:0000000000000000000000000000000000000000000000000000000000000000:1";
        let wanted = [
            pin("bash"),
            pin("edit"),
            foreign.into(),
            pin("old"),
            pin("legacy"),
            pin("forged"),
        ];
        for pin in &wanted {
            fetcher.want("aft", pin);
        }
        for pin in &wanted {
            until(|| matches!(store.view("aft", pin), Ok(Some(_)))).await;
        }
        assert_eq!(*aft.calls.lock().unwrap(), ["aft catalog", "aft views 6"]);
        let view = |name: &str, manifest: &ViewManifest| {
            Some(ViewState::View {
                manifest: serde_jcs::to_vec(manifest).unwrap(),
                input_schema: serde_jcs::to_vec(&tool(name).input_schema).unwrap(),
            })
        };
        assert_eq!(
            store.view("aft", &pin("bash")).unwrap(),
            view("bash", &manifest())
        );
        assert_eq!(
            store.view("aft", &pin("old")).unwrap(),
            view("old", &manifest().with_tool(ViewTool::from(&tool("old"))))
        );
        for unknown in [pin("edit"), foreign.into(), pin("forged")] {
            assert_eq!(
                store.view("aft", &unknown).unwrap(),
                Some(ViewState::Unknown),
                "{unknown}"
            );
        }
        assert_eq!(
            store.view("aft", &pin("legacy")).unwrap(),
            Some(ViewState::NotInCatalog)
        );
        // Another writer's view of the same pin is a different question.
        assert_eq!(store.view("core", &pin("bash")).unwrap(), None);
        // A kept pin isn't fetched again while the writer's version stays.
        fetcher.want("aft", &pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(aft.calls.lock().unwrap().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_bucket_offer_is_retried_without_another_put() {
        let dir = ScratchDir::new("views-retry");
        let store = opened(&dir);
        let aft = Aft::new(true);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        fetcher.bucket_watched("aft");
        let served = ViewsReply::new(BTreeMap::from([(
            pin("bash"),
            ViewEntry::Manifest(manifest()),
        )]));
        fetcher.offer("aft", &pin("bash"), served).await;
        until(|| !aft.calls.lock().unwrap().is_empty()).await;
        *aft.down.lock().unwrap() = false;
        tokio::time::advance(REST_AFTER_FAILURE).await;
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
    }

    /// A view a writer puts in its views bucket is kept through the same
    /// checks as a fetched one, with no `tool.views` call: the writer's catalog
    /// still says which tool the pin is. A higher revision served later
    /// replaces it, and an answer that isn't one entry for its own pin is left
    /// out.
    #[tokio::test(start_paused = true)]
    async fn a_served_view_is_kept_without_asking() {
        let dir = ScratchDir::new("occipital-views-served");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (hints, mut announced) = broadcast::channel(8);
        let (fetcher, _task) = start(store.clone(), aft.clone(), Some(hints));
        let served = |manifest: ViewManifest| {
            ViewsReply::new(BTreeMap::from([(
                pin("bash"),
                ViewEntry::Manifest(manifest),
            )]))
        };
        fetcher.offer("aft", &pin("bash"), served(manifest())).await;
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
        assert_eq!(*aft.calls.lock().unwrap(), ["aft catalog"]);
        let kept = |manifest: &ViewManifest| {
            Some(ViewState::View {
                manifest: serde_jcs::to_vec(manifest).unwrap(),
                input_schema: serde_jcs::to_vec(&tool("bash").input_schema).unwrap(),
            })
        };
        assert_eq!(store.view("aft", &pin("bash")).unwrap(), kept(&manifest()));
        assert_eq!(announced.try_recv().unwrap(), Hint::Pin(pin("bash")));
        // A want for it under the same version asks nothing.
        fetcher.want("aft", &pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(aft.calls.lock().unwrap().len(), 1);

        let schema: RecordSchema =
            serde_json::from_value(json!({"name": "aft.bash", "revision": 1, "fields": {}}))
                .unwrap();
        let revised = ViewManifest::new(schema, vec![], json!({"row": {"source": "y"}}))
            .with_template_revision(2);
        fetcher
            .offer("aft", &pin("bash"), served(revised.clone()))
            .await;
        until(|| store.view("aft", &pin("bash")).unwrap() == kept(&revised)).await;
        assert_eq!(announced.recv().await.unwrap(), Hint::Pin(pin("bash")));

        // Served under another pin's key: left out, the kept view stays.
        fetcher.offer("aft", &pin("edit"), served(manifest())).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(store.view("aft", &pin("edit")).unwrap(), None);
        assert_eq!(store.view("aft", &pin("bash")).unwrap(), kept(&revised));
    }

    /// While a writer's bucket is watched (from the moment the watch starts
    /// opening), a pin with a kept answer isn't fetched again when the writer's
    /// version changes, whether the answer came from the bucket or from an
    /// earlier fetch, as at a restart before the bucket's pins arrive: the
    /// writer puts what changes. A pin with nothing kept is still fetched. Once
    /// the watch closes, kept answers fall due by version as for any writer.
    #[tokio::test(start_paused = true)]
    async fn a_watched_writer_s_kept_views_are_not_fetched_again() {
        let dir = ScratchDir::new("occipital-views-bucketed");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        let views = || {
            aft.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.contains("views"))
                .count()
        };
        // `bash` kept by a fetch under 1.0, before any watch.
        fetcher.want("aft", &pin("bash"));
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
        assert_eq!(views(), 1);

        // The watch starts opening and puts `old`; then a new build of aft.
        fetcher.bucket_watched("aft");
        let served = ViewsReply::new(BTreeMap::from([(
            pin("old"),
            ViewEntry::Manifest(manifest().with_tool(ViewTool::from(&tool("old")))),
        )]));
        fetcher.offer("aft", &pin("old"), served).await;
        until(|| matches!(store.view("aft", &pin("old")), Ok(Some(_)))).await;
        tokio::time::sleep(crate::catalog_generation::POLL).await;
        *aft.version.lock().unwrap() = "1.1".into();
        fetcher.want("aft", &pin("bash"));
        fetcher.want("aft", &pin("old"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(views(), 1, "kept views of a watched writer asked again");

        // A pin with nothing kept is still asked about.
        fetcher.want("aft", &pin("edit"));
        until(|| matches!(store.view("aft", &pin("edit")), Ok(Some(_)))).await;
        assert_eq!(views(), 2);

        // The watch closed: the kept view is due under the new version.
        fetcher.bucket_closed("aft");
        fetcher.want("aft", &pin("bash"));
        until(|| {
            store
                .kept_view("aft", &pin("bash"))
                .unwrap()
                .is_some_and(|kept| kept.module_version == "1.1")
        })
        .await;
        assert_eq!(views(), 3);
    }

    /// When the writer's version changes, a kept `unknown` and a kept view are
    /// fetched again: a view replaces `unknown`, a higher template revision
    /// replaces the kept view, and a template changed without a higher
    /// revision is ignored.
    #[tokio::test(start_paused = true)]
    async fn a_new_writer_version_brings_revised_templates_only() {
        let dir = ScratchDir::new("occipital-views-revised");
        let store = opened(&dir);
        let aft = Aft::new(false);
        *aft.bash_view.lock().unwrap() = None;
        let (hints, mut announced) = broadcast::channel(8);
        let (fetcher, _task) = start(store.clone(), aft.clone(), Some(hints));
        let kept = |pin: &str| store.kept_view("aft", pin).unwrap();
        // Under each version: set what aft serves, want the pins, and wait
        // until the bash pin was checked under that version.
        let step = |version: &str, served: Option<ViewManifest>| {
            *aft.version.lock().unwrap() = version.into();
            *aft.bash_view.lock().unwrap() = served;
            fetcher.want("aft", &pin("bash"));
        };
        let bash_at = |version: &str| {
            let version = version.to_owned();
            let store = store.clone();
            move || {
                store
                    .kept_view("aft", &pin("bash"))
                    .unwrap()
                    .is_some_and(|kept| kept.module_version == version)
            }
        };
        let view = |manifest: &ViewManifest| ViewState::View {
            manifest: serde_jcs::to_vec(manifest).unwrap(),
            input_schema: serde_jcs::to_vec(&tool("bash").input_schema).unwrap(),
        };
        let revised = |revision: u64, source: &str| {
            let schema: RecordSchema =
                serde_json::from_value(json!({"name": "aft.bash", "revision": 1, "fields": {}}))
                    .unwrap();
            ViewManifest::new(schema, vec![], json!({"row": {"source": source}}))
                .with_template_revision(revision)
        };

        step("1.0", None);
        until(bash_at("1.0")).await;
        assert_eq!(kept(&pin("bash")).unwrap().state, ViewState::Unknown);

        // Same version: nothing is asked, even though aft serves a view now.
        step("1.0", Some(manifest()));
        tokio::time::sleep(crate::catalog_generation::POLL).await;
        let calls = aft.calls.lock().unwrap().len();
        fetcher.want("aft", &pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(aft.calls.lock().unwrap().len(), calls);

        tokio::time::sleep(crate::catalog_generation::POLL).await;
        step("1.1", Some(manifest()));
        until(bash_at("1.1")).await;
        assert_eq!(kept(&pin("bash")).unwrap().state, view(&manifest()));

        tokio::time::sleep(crate::catalog_generation::POLL).await;
        step("1.2", Some(revised(0, "changed without a revision")));
        until(bash_at("1.2")).await;
        assert_eq!(kept(&pin("bash")).unwrap().state, view(&manifest()));

        tokio::time::sleep(crate::catalog_generation::POLL).await;
        step("1.3", Some(revised(1, "fixed")));
        until(bash_at("1.3")).await;
        assert_eq!(
            kept(&pin("bash")).unwrap().state,
            view(&revised(1, "fixed"))
        );

        // Each replacement was announced, the view in place of `unknown` and
        // the fixed template; the ignored change wasn't.
        let mut pins = Vec::new();
        while let Ok(hint) = announced.try_recv() {
            pins.push(hint);
        }
        assert_eq!(pins, [Hint::Pin(pin("bash")), Hint::Pin(pin("bash"))]);
    }

    /// A declared build is part of the writer's version, so a new build of the
    /// same `module_version` makes its kept answers due.
    #[test]
    fn a_declared_build_is_part_of_the_version() {
        assert_eq!(versioned(Some("0.1.0"), None), "0.1.0");
        assert_eq!(versioned(Some("0.1.0"), Some("")), "0.1.0");
        assert_eq!(versioned(Some("0.1.0"), Some("4a1d473")), "0.1.0+4a1d473");
        assert_eq!(versioned(None, None), "");
        let kept = KeptView {
            state: ViewState::Unknown,
            module_version: versioned(Some("0.1.0"), Some("4a1d473")),
            asked_at_ms: 1_000,
        };
        assert!(!is_due(
            &kept,
            &versioned(Some("0.1.0"), Some("4a1d473")),
            1_000
        ));
        assert!(is_due(
            &kept,
            &versioned(Some("0.1.0"), Some("f67814a")),
            1_000
        ));
    }

    /// A kept answer is asked again under a new writer version, or once it was
    /// last asked an hour ago under the same one; a pin outside the writer's
    /// catalog never is.
    #[test]
    fn kept_answers_fall_due_by_version_or_age() {
        let kept = |state: ViewState| KeptView {
            state,
            module_version: "1.0".into(),
            asked_at_ms: 1_000,
        };
        let due = |kept: &KeptView, version: &str, now: i64| is_due(kept, version, now);
        let unknown = kept(ViewState::Unknown);
        assert!(!due(&unknown, "1.0", 1_000 + ASK_AGAIN_AFTER_MS - 1));
        assert!(due(&unknown, "1.0", 1_000 + ASK_AGAIN_AFTER_MS));
        assert!(due(&unknown, "1.1", 1_000));
        // A pin kept as outside the catalog falls due by the same rules: a
        // later answer can carry its tool.
        let outside = kept(ViewState::NotInCatalog);
        assert!(!due(&outside, "1.0", 1_000 + ASK_AGAIN_AFTER_MS - 1));
        assert!(due(&outside, "1.0", 1_000 + ASK_AGAIN_AFTER_MS));
        assert!(due(&outside, "1.1", 1_000));
    }

    /// A pin kept as outside the catalog is asked again under the writer's
    /// next version, and joins once the writer's view carries its tool.
    #[tokio::test(start_paused = true)]
    async fn a_pin_outside_the_catalog_joins_once_its_view_carries_its_tool() {
        let dir = ScratchDir::new("occipital-views-outside");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        fetcher.want("aft", &pin("legacy"));
        until(|| matches!(store.view("aft", &pin("legacy")), Ok(Some(_)))).await;
        assert_eq!(
            store.view("aft", &pin("legacy")).unwrap(),
            Some(ViewState::NotInCatalog)
        );

        let carried = manifest().with_tool(ViewTool::from(&tool("legacy")));
        aft.outside
            .lock()
            .unwrap()
            .insert(pin("legacy"), carried.clone());
        *aft.version.lock().unwrap() = "1.1".into();
        tokio::time::sleep(crate::catalog_generation::POLL).await;
        fetcher.want("aft", &pin("legacy"));
        until(|| {
            matches!(
                store.view("aft", &pin("legacy")),
                Ok(Some(ViewState::View { .. }))
            )
        })
        .await;
        assert_eq!(
            store.view("aft", &pin("legacy")).unwrap(),
            Some(ViewState::View {
                manifest: serde_jcs::to_vec(&carried).unwrap(),
                input_schema: serde_jcs::to_vec(&tool("legacy").input_schema).unwrap(),
            })
        );
    }

    /// Every refetch outcome the integration test doesn't reach: the same view,
    /// an older revision, a writer answering `unknown` for a pin it served,
    /// and a view for a kept `unknown` whose tool has left the catalog. Each
    /// keeps what is kept, with a reason when the writer broke its contract.
    #[test]
    fn refetches_that_keep_the_kept_answer() {
        let newer = manifest().with_template_revision(2);
        let kept = ViewState::View {
            manifest: serde_jcs::to_vec(&newer).unwrap(),
            input_schema: b"{}".to_vec(),
        };
        let schema = json!({});
        let stamped =
            |kept: &ViewState, fetched: Option<ViewManifest>, schema: Option<&Value>| match decide(
                Some(kept),
                fetched.as_ref(),
                schema,
            )
            .unwrap()
            {
                Decision::Stamp(reason) => reason.is_some(),
                other => panic!("expected the kept answer to stay, got {other:?}"),
            };
        assert!(!stamped(&kept, Some(newer.clone()), Some(&schema)));
        assert!(!stamped(&kept, Some(manifest()), Some(&schema)));
        assert!(stamped(&kept, None, Some(&schema)));
        assert!(stamped(&ViewState::Unknown, Some(manifest()), None));
        assert!(!stamped(&ViewState::Unknown, None, Some(&schema)));
        assert!(!stamped(&ViewState::NotInCatalog, Some(manifest()), None));
    }

    /// Under one `tp2` pin, a view grows: a higher template revision whose
    /// record schema keeps every field and adds some, at a higher revision,
    /// replaces the kept view. Its templates are then checked with the input
    /// schema the writer serves now, which a newer version of the same major
    /// may have changed (a clearer description, say). A higher revision that
    /// drops a field is not growth, and the kept view stays.
    #[test]
    fn a_view_grows_under_its_tp2_pin() {
        use cortexkit_role_tool_provider::catalog::ToolVersion;
        use cortexkit_role_tool_provider::views::ViewTool;
        let versioned = |description: &str, minor: u64| {
            ViewTool::new_versioned(
                "bash",
                json!({"type": "object", "description": description,
                    "properties": {"command": {"type": "string"}}}),
                ToolVersion::new(2, minor, 0),
            )
        };
        let view = |revision: u64, fields: Value, tool: ViewTool| {
            let schema: RecordSchema = serde_json::from_value(
                json!({"name": "aft.bash", "revision": revision, "fields": fields}),
            )
            .unwrap();
            ViewManifest::new(schema, vec![], json!({"row": {"source": "x"}}))
                .with_template_revision(revision)
                .with_tool(tool)
        };
        let held = view(
            1,
            json!({"exitCode": "integer"}),
            versioned("Run a command", 0),
        );
        let pin = held.tool.as_ref().unwrap().schema_pin().unwrap();
        assert!(pin.starts_with("tp2:bash:"), "{pin}");
        assert!(pin.ends_with(":2"), "{pin}");
        let fetch = |kept: &ViewState, fetched: &ViewManifest| {
            let entry = ViewEntry::Manifest(fetched.clone());
            let (view, input) = resolve(&pin, &entry, None);
            decide(Some(kept), view, input).unwrap()
        };
        let kept = match decide(
            None,
            Some(&held),
            Some(&held.tool.as_ref().unwrap().input_schema),
        )
        .unwrap()
        {
            Decision::Keep(state) => state,
            other => panic!("a first tp2 view with its tool is kept, got {other:?}"),
        };

        // A clearer description keeps the structural digest, so the pin.
        let grown = view(
            2,
            json!({"exitCode": "integer", "tail": "code"}),
            versioned("Run a shell command", 1),
        );
        assert_eq!(grown.tool.as_ref().unwrap().schema_pin().unwrap(), pin);
        match fetch(&kept, &grown) {
            Decision::Replace(ViewState::View { input_schema, .. }) => assert_eq!(
                input_schema,
                canonical(&grown.tool.as_ref().unwrap().input_schema).unwrap()
            ),
            other => panic!("a grown view replaces the kept one, got {other:?}"),
        }

        let shrunk = view(
            2,
            json!({"tail": "code"}),
            versioned("Run a shell command", 1),
        );
        // Each refusal names the rule the view breaks, so its writer knows
        // what to change.
        assert_eq!(
            fetch(&kept, &shrunk),
            Decision::Stamp(Some(
                "its record schema changed without growing (record schema revision 2 served, \
                 1 kept, template revision 2 served, 1 kept)"
                    .into()
            ))
        );
        // A clearer description at the kept revision is still a change.
        assert_eq!(
            fetch(
                &kept,
                &view(1, json!({"exitCode": "integer"}), versioned("Run it", 0))
            ),
            Decision::Stamp(Some(
                "its tool changed without a higher template revision \
                 (template revision 1 served, 1 kept)"
                    .into()
            ))
        );
        let newer = match fetch(&kept, &grown) {
            Decision::Replace(state) => state,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            fetch(
                &newer,
                &view(
                    3,
                    json!({"exitCode": "integer", "tail": "code"}),
                    versioned("Run a shell command", 0)
                )
            ),
            Decision::Stamp(Some(
                "its tool's version went down (tool version 2.0.0 served, 2.1.0 kept, \
                 template revision 3 served, 2 kept)"
                    .into()
            ))
        );

        // A tp2 view must name its tool, or it can't be checked for its pin.
        let toolless = ViewEntry::Manifest(ViewManifest::new(
            held.record_schema.clone(),
            vec![],
            json!({"row": {"source": "x"}}),
        ));
        assert_eq!(resolve(&pin, &toolless, None), (None, None));
    }

    /// A view may grow a `label` field, short text a person reads such as a
    /// search's query (tool-display §3.1), under the pin it already has.
    #[test]
    fn a_view_grows_a_label_field_under_its_pin() {
        use cortexkit_role_tool_provider::catalog::ToolVersion;
        use cortexkit_role_tool_provider::views::ViewTool;
        let tool = ViewTool::new_versioned(
            "web_search",
            json!({"type": "object", "properties": {"query": {"type": "string"}}}),
            ToolVersion::new(1, 0, 0),
        );
        let view = |revision: u64, template_revision: u64, fields: Value| {
            let schema: RecordSchema = serde_json::from_value(
                json!({"name": "plex.web_search", "revision": revision, "fields": fields}),
            )
            .unwrap();
            ViewManifest::new(schema, vec![], json!({"row": {"source": "x"}}))
                .with_template_revision(template_revision)
                .with_tool(tool.clone())
        };
        let held = view(1, 0, json!({"results": "integer"}));
        let pin = tool.schema_pin().unwrap();
        let Decision::Keep(kept) = decide(None, Some(&held), Some(&tool.input_schema)).unwrap()
        else {
            panic!("a first view with its tool is kept");
        };
        let grown =
            ViewEntry::Manifest(view(2, 1, json!({"results": "integer", "query": "label"})));
        let (fetched, input) = resolve(&pin, &grown, None);
        assert!(
            matches!(
                decide(Some(&kept), fetched, input).unwrap(),
                Decision::Replace(ViewState::View { .. })
            ),
            "a view that grows a label field replaces the kept one"
        );
    }

    /// The contract's own view with summary words and named reads
    /// (`view-summary.json` in tool-provider's vectors).
    fn summary_vector() -> (String, Value) {
        let vector: Value =
            serde_json::from_str(cortexkit_role_tool_provider::vectors::VIEW_SUMMARY_JSON).unwrap();
        (
            vector["pin"].as_str().unwrap().to_owned(),
            vector["view"].clone(),
        )
    }

    /// A view's summary words are kept with it, and one that breaks the
    /// summary rules is dropped without dropping the view, its reads or its
    /// template (tool-provider §2.1).
    #[test]
    fn a_bad_summary_is_dropped_and_its_view_kept() {
        let (pin, view) = summary_vector();
        let decoded = |view: &Value| match decode_views("aft", json!({"views": {&pin: view}}))
            .unwrap()
            .views
            .remove(&pin)
        {
            Some(ViewEntry::Manifest(view)) => view,
            other => panic!("a view decodes as a manifest, got {other:?}"),
        };
        let kept = decoded(&view);
        assert_eq!(
            kept.summary.as_ref().map(|summary| summary.cases.len()),
            Some(2)
        );
        let mut bad = view.clone();
        bad["summary"][0]["verb"] = json!("");
        let without = decoded(&bad);
        assert_eq!(without.summary, None);
        assert_eq!(without.reads, kept.reads);
        assert_eq!(without.template, kept.template);
    }

    /// Reads may grow under a pin, the kept ones first and unchanged, at a
    /// higher template revision. Reordering them is a conflict, and the kept
    /// view stays.
    #[test]
    fn reads_grow_only_by_adding_after_the_kept_ones() {
        use cortexkit_role_tool_provider::catalog::ToolVersion;
        use cortexkit_role_tool_provider::views::{ViewRead, ViewReadFrom, ViewReadIds, ViewTool};
        let tool = ViewTool::new_versioned(
            "bash",
            json!({"type": "object", "properties": {"command": {"type": "string"}}}),
            ToolVersion::new(1, 0, 0),
        );
        let output = ViewRead::new("bash.output");
        let lines = ViewRead::new("bash.lines")
            .with_ids("lines", ViewReadIds::new(ViewReadFrom::Record, "taskId"));
        let view = |template_revision: u64, reads: Vec<ViewRead>| {
            let schema: RecordSchema = serde_json::from_value(
                json!({"name": "aft.bash", "revision": 1, "fields": {"taskId": "id"}}),
            )
            .unwrap();
            ViewManifest::new(schema, reads, json!({"row": {"source": "x"}}))
                .with_template_revision(template_revision)
                .with_tool(tool.clone())
        };
        let held = view(1, vec![output.clone()]);
        let pin = tool.schema_pin().unwrap();
        let Decision::Keep(kept) = decide(None, Some(&held), Some(&tool.input_schema)).unwrap()
        else {
            panic!("a first view with its tool is kept");
        };
        let fetch = |fetched: ViewManifest| {
            let entry = ViewEntry::Manifest(fetched);
            let (fetched, input) = resolve(&pin, &entry, None);
            decide(Some(&kept), fetched, input).unwrap()
        };
        assert!(matches!(
            fetch(view(2, vec![output.clone(), lines.clone()])),
            Decision::Replace(ViewState::View { .. })
        ));
        assert_eq!(
            fetch(view(2, vec![lines.clone(), output.clone()])),
            Decision::Stamp(Some(
                "its reads changed other than by adding new ones after them \
                 (template revision 2 served, 1 kept)"
                    .into()
            ))
        );
        assert_eq!(
            fetch(view(1, vec![output, lines])),
            Decision::Stamp(Some(
                "its reads changed without a higher template revision \
                 (template revision 1 served, 1 kept)"
                    .into()
            ))
        );
    }

    /// A failed fetch keeps nothing, and the writer isn't asked again until
    /// its rest is over.
    #[tokio::test(start_paused = true)]
    async fn a_failed_fetch_keeps_nothing_and_rests_the_writer() {
        let dir = ScratchDir::new("occipital-views-rest");
        let store = opened(&dir);
        let aft = Aft::new(true);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        fetcher.want("aft", &pin("bash"));
        until(|| aft.calls.lock().unwrap().len() == 1).await;
        fetcher.want("aft", &pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(aft.calls.lock().unwrap().len(), 1, "asked while resting");
        assert_eq!(store.view("aft", &pin("bash")).unwrap(), None);

        *aft.down.lock().unwrap() = false;
        tokio::time::sleep(REST_AFTER_FAILURE).await;
        fetcher.want("aft", &pin("bash"));
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
        assert_eq!(aft.calls.lock().unwrap().len(), 3);
    }

    /// A pin wanted without a writer is asked of every module that serves
    /// views, and of no other. The answers are kept as for a writer's pin, so
    /// asking again costs nothing.
    #[tokio::test(start_paused = true)]
    async fn a_pin_wanted_without_a_writer_asks_each_module_that_serves_views() {
        let dir = ScratchDir::new("occipital-views-by-pin");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        let foreign = "tp1:gone:0000000000000000000000000000000000000000000000000000000000000000:1";
        fetcher.want_pin(&pin("bash"));
        fetcher.want_pin(foreign);
        until(|| matches!(store.view("aft", foreign), Ok(Some(_)))).await;
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
        assert!(matches!(
            store.view("aft", &pin("bash")).unwrap(),
            Some(ViewState::View { .. })
        ));
        assert_eq!(
            store.view("aft", foreign).unwrap(),
            Some(ViewState::Unknown)
        );
        // Broca serves no views, so it was never asked and keeps nothing.
        assert_eq!(store.view("broca", &pin("bash")).unwrap(), None);
        assert_eq!(*aft.calls.lock().unwrap(), ["aft catalog", "aft views 2"]);
        fetcher.want_pin(&pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(aft.calls.lock().unwrap().len(), 2);
    }

    /// A module may write records before it serves views. Its writes don't
    /// make it be asked for views, since it hasn't declared `tool-views/v1`.
    #[tokio::test(start_paused = true)]
    async fn a_writer_that_serves_no_views_is_never_asked() {
        let dir = ScratchDir::new("occipital-views-no-views");
        let store = opened(&dir);
        let aft = Aft::new(false);
        let (fetcher, _task) = start(store.clone(), aft.clone(), None);
        // Broca's want is taken first, in a pass of its own.
        fetcher.want("broca", &pin("bash"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        fetcher.want("aft", &pin("bash"));
        until(|| matches!(store.view("aft", &pin("bash")), Ok(Some(_)))).await;
        assert_eq!(store.view("broca", &pin("bash")).unwrap(), None);
        assert_eq!(*aft.calls.lock().unwrap(), ["aft catalog", "aft views 1"]);
    }

    fn notice_view(revision: u64, title: &str) -> NoticeView {
        use cortexkit_role_tool_provider::views::{NoticeViewDefinition, NoticeViewTemplates};
        NoticeView::new(
            NoticeViewDefinition::new(
                "finished",
                1,
                json!({"type": "object", "properties": {"title": {"type": "string"}}}),
            ),
            NoticeViewTemplates::new(json!({"source": title}), json!({"source": title})),
            revision,
        )
    }

    /// A notice view is kept like a tool view, with its data schema as the
    /// schema its templates are checked against, only for the writer its key
    /// names. Another writer's key reads as `unknown`. A higher revision
    /// replaces the kept view; the same revision with other templates, or a
    /// changed data schema, keeps it and says the writer broke its contract.
    #[test]
    fn a_notice_view_is_kept_only_for_its_own_writer_s_key() {
        let key = "nv1:aft:finished:1";
        let first = notice_view(1, "a");
        let kept = match decide_notice(None, "aft", key, &first).unwrap() {
            Decision::Keep(state) => state,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            kept,
            ViewState::View {
                manifest: serde_jcs::to_vec(&first).unwrap(),
                input_schema: serde_jcs::to_vec(&first.notice.data_schema).unwrap(),
            }
        );
        assert_eq!(
            decide_notice(None, "cerebellum", key, &first).unwrap(),
            Decision::Keep(ViewState::Unknown)
        );
        assert_eq!(
            decide_notice(Some(&kept), "aft", key, &first).unwrap(),
            Decision::Stamp(None)
        );
        assert!(matches!(
            decide_notice(Some(&kept), "aft", key, &notice_view(2, "b")).unwrap(),
            Decision::Replace(_)
        ));
        assert!(matches!(
            decide_notice(Some(&kept), "aft", key, &notice_view(1, "b")).unwrap(),
            Decision::Stamp(Some(_))
        ));
        let mut reshaped = notice_view(2, "a");
        reshaped.notice.data_schema = json!({"type": "object"});
        assert!(matches!(
            decide_notice(Some(&kept), "aft", key, &reshaped).unwrap(),
            Decision::Stamp(Some(_))
        ));
    }
}
