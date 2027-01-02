//! Keeps the chat of every agent ready, so that it opens without asking anybody.
//!
//! Agents and Projects (Entorhinal) lists the agents that live on this computer
//! with their chats, and says when that list changed. Each of these chats is
//! followed all the time, without the words of a reply while it is written, and
//! its newest messages are held in the compact form of the chat list. They are
//! read in one after the other, and an app that opens one meanwhile doesn't wait
//! for the others.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use subc_protocol::RouteTarget;
use tokio::task::JoinHandle;

use super::{chat_list, AppReader};
use crate::display::daemon::{CallFailure, DaemonCalls};

/// How long to wait before asking again after a failure. An Entorhinal without
/// these calls may be replaced by one that has them.
const AGAIN: Duration = Duration::from_secs(60);
/// How often chats that couldn't be read in are tried again.
const ROUND: Duration = Duration::from_secs(300);
/// Beyond this only the newest messages of further chats are read in.
const MOST: usize = 256 * 1024 * 1024;

/// One agent's chat now.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Current {
    pub harness: String,
    pub session: String,
    #[serde(default)]
    pub liveness: Value,
    /// Counts up with each registration.
    #[serde(default)]
    pub registration_revision: i64,
}

/// Where the list of the agents' chats comes from.
#[async_trait]
pub(crate) trait Agents: Send + Sync + 'static {
    async fn current(&self) -> Result<Vec<Current>, CallFailure>;
    /// Says that the list has to be read, once at the beginning and then whenever
    /// it changed.
    async fn changes(&self) -> Result<Box<dyn Changes>, CallFailure>;
}

#[async_trait]
pub(crate) trait Changes: Send {
    /// `None` at the end.
    async fn next(&mut self) -> Option<()>;
}

pub(crate) struct DaemonAgents(pub Arc<DaemonCalls>);

fn entorhinal() -> RouteTarget {
    RouteTarget::ManagementSurface {
        module_id: "entorhinal".into(),
    }
}

/// The refusal of a cursor whose list has changed.
const EXPIRED: &str = "invalid_cursor";
/// This module's reason in Entorhinal's logs.
const PURPOSE: &str = "ready-chats";

#[async_trait]
impl Agents for DaemonAgents {
    async fn current(&self) -> Result<Vec<Current>, CallFailure> {
        let mut chats = Vec::new();
        let mut params = json!({});
        loop {
            let body = json!({"method": "agent.current_sessions", "params": params});
            let answer = self.0.call(entorhinal(), PURPOSE, &body, None).await;
            let (some, next) = match answer.and_then(|answer| page(&answer)) {
                Ok(page) => page,
                // The list changed since its first page, so it begins anew.
                Err(error) if error.code.as_deref() == Some(EXPIRED) => {
                    chats.clear();
                    params = json!({});
                    continue;
                }
                Err(error) => return Err(error),
            };
            chats.extend(some);
            if next.is_null() {
                return Ok(chats);
            }
            params = json!({ "cursor": next });
        }
    }

    async fn changes(&self) -> Result<Box<dyn Changes>, CallFailure> {
        let body = json!({"method": "agent.current_sessions_watch", "params": {}});
        let watch = self.0.watch(entorhinal(), PURPOSE, &body).await?;
        Ok(Box::new(DaemonChanges(watch)))
    }
}

struct DaemonChanges(subc_client_rs::Subscription);

#[async_trait]
impl Changes for DaemonChanges {
    async fn next(&mut self) -> Option<()> {
        self.0.events().recv().await.map(|_| ())
    }
}

/// The chats of one page of the list, and the cursor of the next one.
fn page(answer: &Value) -> Result<(Vec<Current>, Value), CallFailure> {
    let result = answer.get("result").unwrap_or(answer);
    if let Some(code) = result["code"].as_str() {
        return Err(CallFailure {
            code: Some(code.to_owned()),
            message: result["message"].as_str().unwrap_or_default().to_owned(),
        });
    }
    let chats = serde_json::from_value(result["sessions"].clone());
    let chats = chats.map_err(|error| CallFailure {
        code: None,
        message: format!("entorhinal agent.current_sessions: {error}"),
    })?;
    Ok((chats, result["next_cursor"].clone()))
}

pub(crate) fn start(app: Arc<AppReader>, agents: Arc<dyn Agents>) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Err(error) = run(&app, agents.as_ref()).await {
                tracing::debug!(target: "app_reader", %error, "cannot learn the agents' chats");
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
}

/// Has nothing remembered of where chats live once their changes aren't told.
struct Told<'a>(&'a AppReader);

impl Drop for Told<'_> {
    fn drop(&mut self) {
        self.0.resolver.agents_changed(false);
    }
}

async fn run(app: &Arc<AppReader>, agents: &dyn Agents) -> Result<(), CallFailure> {
    let mut changes = agents.changes().await?;
    let _told = Told(app);
    let mut changed = changes.next().await;
    while changed.is_some() {
        app.resolver.agents_changed(true);
        let mut chats = agents.current().await?;
        let named = |chat: &Current| (chat.harness.clone(), chat.session.clone());
        chat_list::keep_only(app, &chats.iter().map(named).collect::<HashSet<_>>());
        // Those at work first, and then the newest.
        chats.sort_by_key(|chat| (chat.liveness != "active", -chat.registration_revision));
        let rounds = async {
            loop {
                read_in(app, &chats).await;
                tokio::time::sleep(ROUND).await;
            }
        };
        changed = tokio::select! {
            () = rounds => None,
            changed = changes.next() => changed,
        };
    }
    Ok(())
}

/// Reads in what isn't held yet. A chat that can't be read is left for the next
/// round.
async fn read_in(app: &Arc<AppReader>, chats: &[Current]) {
    for chat in chats {
        let further = chat_list::bytes(app) < MOST;
        let harness = Some(chat.harness.as_str());
        if let Err(error) = chat_list::keep(app, &chat.session, harness, further).await {
            tracing::debug!(target: "app_reader", session = %chat.session, code = %error.code,
                "a chat can't be made ready");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entorhinal's own answers, as it recorded them.
    #[test]
    fn the_recorded_lists_are_read() {
        let samples = include_str!("../../tests/data/entorhinal-current-sessions-v1/samples.json");
        let samples: Vec<Value> = serde_json::from_str(samples).unwrap();
        let read = |label: &str| {
            let sample = samples.iter().find(|sample| sample["label"] == label);
            page(&sample.unwrap()["reply"]).unwrap()
        };
        let named = |chats: &[Current]| -> Vec<String> {
            chats.iter().map(|chat| chat.session.clone()).collect()
        };
        let (first, next) = read("first page");
        let second = samples
            .iter()
            .find(|sample| sample["label"] == "second page");
        assert_eq!(next, second.unwrap()["params"]["cursor"]);
        let (second, end) = read("second page");
        assert!(end.is_null());
        let (all, _) = read("sharing off");
        assert_eq!([first, second].concat(), all);
        assert_eq!(named(&all), ["ada-1", "grace-1"]);
        assert_eq!(named(&read("new chat").0), ["ada-2", "grace-1"]);

        let refused = json!({"code": EXPIRED, "message": "begin again"});
        let refused = page(&refused).unwrap_err();
        assert_eq!(refused.code.as_deref(), Some(EXPIRED));
    }
}
