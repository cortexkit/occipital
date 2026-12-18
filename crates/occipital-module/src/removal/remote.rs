//! What a removal asks of other modules: Agents and Projects for this
//! computer's id and the removal receipts naming Chat Views, and Agent
//! Coordination for which reviewed chats it deleted.

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use subc_protocol::RouteTarget;

use crate::display::daemon::{CallFailure, DaemonCalls};

/// One removal receipt as Agents and Projects shows it to Chat Views: only
/// the entries naming this module.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Receipt {
    pub removal_id: String,
    pub project_id: String,
    #[serde(default)]
    pub owners: Vec<Owner>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Owner {
    pub computer: String,
    pub module: String,
    pub scope: String,
    pub review_digest: String,
    #[serde(default)]
    pub selected: Vec<String>,
}

/// Agent Coordination's answer on which chats a removal deleted here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Settled {
    pub removal_id: String,
    /// Absent while Agent Coordination has no receipt for the removal.
    #[serde(default)]
    pub project_id: Option<String>,
    /// `known` once Agent Coordination has the removal's receipt.
    pub receipt: String,
    #[serde(default)]
    pub groups: Vec<SettledGroup>,
}

/// One of Agent Coordination's chat groups: `pending`, `done` with the chats
/// it deleted, or a verdict under which it deleted none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct SettledGroup {
    pub group: String,
    pub status: String,
    #[serde(default)]
    pub chats: Option<Vec<SettledChat>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct SettledChat {
    pub runner: String,
    pub harness: String,
    pub session_id: String,
    /// `deleted` or `already_gone`.
    pub outcome: String,
}

#[async_trait]
pub(crate) trait Remote: Send + Sync {
    /// This computer's 32-hex id, or `None` while it isn't known.
    async fn computer(&self) -> Result<Option<String>, CallFailure>;

    /// The removal receipts naming this module, its entries only.
    async fn receipts(&self) -> Result<Vec<Receipt>, CallFailure>;

    /// Which reviewed chats the removal `removal_id` deleted on this computer.
    async fn deleted_chats(&self, removal_id: &str) -> Result<Settled, CallFailure>;
}

/// [`Remote`] through the daemon, as this module.
pub(crate) struct DaemonRemote(pub Arc<DaemonCalls>);

impl DaemonRemote {
    async fn call(&self, module: &str, method: &str, params: Value) -> Result<Value, CallFailure> {
        let reply = self
            .0
            .call(
                RouteTarget::ManagementSurface {
                    module_id: module.into(),
                },
                "project removal",
                &json!({"method": method, "params": params}),
                None,
            )
            .await?;
        match reply {
            Value::Object(mut object) => object
                .remove("result")
                .ok_or_else(|| failure("the reply has no result")),
            _ => Err(failure("the reply is not an object")),
        }
    }
}

#[async_trait]
impl Remote for DaemonRemote {
    async fn computer(&self) -> Result<Option<String>, CallFailure> {
        let reply = self.call("entorhinal", "node.self", json!({})).await?;
        Ok(reply["box_id"]
            .as_str()
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_owned))
    }

    async fn receipts(&self) -> Result<Vec<Receipt>, CallFailure> {
        let reply = self
            .call("entorhinal", "project.removal_receipts", json!({}))
            .await?;
        decode(reply["receipts"].clone())
    }

    async fn deleted_chats(&self, removal_id: &str) -> Result<Settled, CallFailure> {
        let reply = self
            .call(
                "prefrontal",
                "project.removal_deleted_chats",
                json!({"removal_id": removal_id}),
            )
            .await?;
        decode(reply)
    }
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, CallFailure> {
    serde_json::from_value(value)
        .map_err(|error| failure(format!("the reply didn't decode: {error}")))
}

fn failure(message: impl Into<String>) -> CallFailure {
    CallFailure {
        code: None,
        message: message.into(),
    }
}
