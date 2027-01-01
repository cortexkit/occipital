//! The cards of calls from before the agent changed its harness.
//!
//! Tools write what they did under the key of their call. When an agent
//! changes its harness, a runner that takes the chat over should serve each
//! older call under the key it had (runner contract §9.16). Some versions make
//! up a new one, and then nothing connects the call with its card, its diff or
//! its output. Such a call still has the id its model gave it, and a key of
//! Third-Party Harnesses ends with that id. So the call is looked up among
//! those this module saw in the agent's earlier chats, and is served as the
//! runner should have served it.

use super::*;

/// How long a page waits to learn which chats came before.
const WAIT: Duration = Duration::from_secs(2);
/// After a failure they aren't asked for again for so long.
const PAUSE: Duration = Duration::from_secs(60);

/// The chats that came before a source's own, once they are known.
#[derive(Default)]
pub(super) struct Earlier {
    routes: std::sync::OnceLock<Arc<dyn BrocaRoutes>>,
    chats: tokio::sync::OnceCell<Vec<String>>,
    failed: Mutex<Option<tokio::time::Instant>>,
}

impl Earlier {
    pub(super) fn ask(&self, routes: Arc<dyn BrocaRoutes>) {
        let _ = self.routes.set(routes);
    }
}

/// The id of the call that `fact` is about, when it may have lost its key: a
/// call that went to a tool has a pin, unless its runner took it over without.
fn lost(fact: &Value) -> Option<&str> {
    let has_pin = fact.get("schema_pin").is_some();
    let id = fact["tool_call_id"].as_str()?;
    (!has_pin && fact["call_key"].is_string()).then_some(id)
}

impl BrocaSource {
    /// Names the calls in `entries` that an earlier chat of the agent had as
    /// they were named there. Entries that a run wrote here are left alone.
    pub(super) async fn name_old_calls(&self, entries: &mut [Value]) {
        let lost_in = |entry: &Value| -> Vec<String> {
            let is_own = entry["run"]["run_id"].is_string();
            let facts = entry["tool_times"].as_array().filter(|_| !is_own);
            let lost = facts.into_iter().flatten().filter_map(lost);
            lost.map(str::to_owned).collect()
        };
        let ids: HashSet<String> = entries.iter().flat_map(lost_in).collect();
        let slot = self.call_pins.guard().clone();
        let (false, Some(call_pins)) = (ids.is_empty(), slot.get()) else {
            return;
        };
        let mut sessions = self.earlier_chats().await;
        if sessions.is_empty() {
            return;
        }
        // Once found, a call is filed under the chat it stands in now.
        sessions.push(self.resolved.guard().reference.session.clone());
        let known = call_pins.calls_by_id(sessions, ids).await;
        let runner = self.runner();
        for entry in entries {
            let old: HashSet<String> = lost_in(entry).into_iter().collect();
            for member in ["tool_calls", "tool_times"] {
                for fact in entry[member].as_array_mut().into_iter().flatten() {
                    let id = fact["tool_call_id"].as_str().unwrap_or_default();
                    let Some(call) = known.get(id).filter(|_| old.contains(id)) else {
                        continue;
                    };
                    fact["call_key"] = json!(call.call_key);
                    fact["call_carrier"] = json!(call.carrier);
                    if call.carrier.as_deref() == Some(runner.as_str()) {
                        fact.as_object_mut().map(|fact| fact.remove("call_carrier"));
                    }
                    if member == "tool_times" {
                        fact["schema_pin"] = json!(call.schema_pin);
                    }
                }
            }
        }
    }

    /// The sessions whose history went on in this one, or none while that
    /// can't be learned.
    async fn earlier_chats(&self) -> Vec<String> {
        let resolver = self.resolver.guard().clone();
        let (Some(routes), Some(resolver)) = (self.earlier.routes.get(), resolver) else {
            return Vec::new();
        };
        let failed = *self.earlier.failed.guard();
        if self.earlier.chats.get().is_none() && failed.is_some_and(|at| at.elapsed() < PAUSE) {
            return Vec::new();
        }
        let session = self.resolved.guard().reference.session.clone();
        let harness = self.harness();
        let ask = || chats_before(&resolver, routes.as_ref(), harness, &session);
        let asked = self.earlier.chats.get_or_try_init(ask);
        match tokio::time::timeout(WAIT, asked).await {
            Ok(Ok(chats)) => chats.clone(),
            failed => {
                let why = match failed {
                    Ok(Err(error)) => error.message,
                    _ => format!("no answer within {WAIT:?}"),
                };
                *self.earlier.failed.guard() = Some(tokio::time::Instant::now());
                tracing::warn!(%session, reason = %why,
                    "the chats before a harness change can't be read, so calls from before it show without their cards");
                Vec::new()
            }
        }
    }
}

/// The sessions whose history went on in `session`.
pub(super) async fn chats_before(
    resolver: &Resolver,
    routes: &dyn BrocaRoutes,
    harness: &str,
    session: &str,
) -> Result<Vec<String>, ReadError> {
    let now = crate::app_reader::switches::Place {
        harness: harness.into(),
        session: session.into(),
    };
    let earlier = places_before(resolver, routes, &now).await?;
    Ok(earlier.into_iter().map(|chat| chat.session).collect())
}

/// The chats whose history went on in `now`, newest first.
pub(super) async fn places_before(
    resolver: &Resolver,
    routes: &dyn BrocaRoutes,
    now: &crate::app_reader::switches::Place,
) -> Result<Vec<crate::app_reader::switches::Place>, ReadError> {
    let Some(agent) = resolver.agent(&now.harness, &now.session).await? else {
        return Ok(Vec::new());
    };
    let switches = routes.switches(&agent).await?;
    Ok(crate::app_reader::switches::places_before(&switches, now))
}
