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
    #[serde(default)]
    pub registered_at_ms: i64,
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

/// This module's reason in Entorhinal's logs.
const PURPOSE: &str = "ready-chats";

#[async_trait]
impl Agents for DaemonAgents {
    async fn current(&self) -> Result<Vec<Current>, CallFailure> {
        let mut chats = Vec::new();
        let mut params = json!({});
        loop {
            let body = json!({"method": "agent.current_sessions", "params": params});
            let answer = self.0.call(entorhinal(), PURPOSE, &body, None).await?;
            let (some, next) = page(&answer)?;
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

async fn run(app: &Arc<AppReader>, agents: &dyn Agents) -> Result<(), CallFailure> {
    let mut changes = agents.changes().await?;
    let mut changed = changes.next().await;
    while changed.is_some() {
        let mut chats = agents.current().await?;
        let named = |chat: &Current| (chat.harness.clone(), chat.session.clone());
        chat_list::keep_only(app, &chats.iter().map(named).collect::<HashSet<_>>());
        // Those at work first, and then the newest.
        chats.sort_by_key(|chat| (chat.liveness != "live", -chat.registered_at_ms));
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

    #[test]
    fn a_page_names_the_chats_and_what_follows() {
        let answer = json!({"result": {"revision": 4, "incarnation": "i", "next_cursor": "c",
            "sessions": [{"agent_id": "agent_1", "harness": "pi", "runner": "thalamus-harness",
                "session": "s", "liveness": "live", "registered_at_ms": 5}]}});
        let (chats, next) = page(&answer).unwrap();
        let chat = &chats[0];
        assert_eq!((&*chat.harness, &*chat.session), ("pi", "s"));
        assert_eq!(next, "c");
        let refused = json!({"result": {"code": "cursor_expired", "message": "begin again"}});
        let refused = page(&refused).unwrap_err();
        assert_eq!(refused.code.as_deref(), Some("cursor_expired"));
    }
}
