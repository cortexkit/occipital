//! `session.view_read {session, harness?, messageId, callKey, read}`: one of
//! a call's declared reads, the text its page shows now, which the call's
//! provider answers when the page opens (tool-display §6, "Declared reads";
//! tool-provider §2.1).
//!
//! The app names the message holding the call, and Chat Views reads that
//! message from the chat's runner first. So the runner decides that the app
//! may read the chat, and the call's input comes from the runner, never from
//! the app. The read's ids are taken from the call where the view says: its
//! input, record, completion or detail. Chat Views then calls the read's
//! operation on the provider's route as this module and passes the answer on
//! unchanged. Nothing is kept: each opening of a page reads again, since the
//! read shows what is true now.

use cortexkit_role_tool_display::{ViewReadCall, ViewReadRequest, MAX_VIEW_READ_IDS};
use cortexkit_role_tool_provider::views::{ViewRead, ViewReadFrom};

use super::*;
use crate::display::daemon::CallFailure;

pub const OPERATION: &str = "session.view_read";

/// The largest answer passed on. A provider holds its answer under this
/// (tool-display §6), so a larger one is a broken answer, never cut.
pub const MAX_ANSWER_BYTES: usize = 256 * 1024;

/// Where a call's declared read is sent: the operation `op` on `writer`'s
/// route, as this module.
#[async_trait::async_trait]
pub trait ProviderReads: Send + Sync {
    async fn read(&self, writer: &str, op: &str, arguments: Value) -> Result<Value, CallFailure>;
}

/// What a read needs, found in the display store: the writer whose view
/// declares it, the read itself, the runner that minted the call's key, and
/// the ids' source when it is one of the call's writes.
struct Planned {
    writer: String,
    read: ViewRead,
    from: ViewReadFrom,
    field: String,
    runner: String,
    written: Option<Value>,
}

impl ToolDisplay {
    /// Send declared reads through `reads`. Set once, when the module can
    /// reach the daemon.
    pub fn set_reads(&self, reads: Arc<dyn ProviderReads>) {
        let _ = self.reads.set(reads);
    }

    /// Answer the read `name` of `call_key`, a call of `runner`'s `session`,
    /// whose tool part `part` an exact read of its message served.
    pub async fn view_read(
        self: &Arc<Self>,
        runner: &str,
        session: &str,
        call_key: &str,
        name: &str,
        part: Value,
    ) -> Result<Value, ReadError> {
        let reads = self.reads.get().cloned().ok_or_else(|| {
            unavailable_read("this module can't reach the call's provider".into())
        })?;
        let pin = part["schemaPin"].as_str().map(str::to_owned);
        let (this, runner_id, session_id, key, read_name) = (
            self.clone(),
            runner.to_owned(),
            session.to_owned(),
            call_key.to_owned(),
            name.to_owned(),
        );
        let planned =
            blocking(move || this.plan(&runner_id, &session_id, &key, pin.as_deref(), &read_name))
                .await?;
        let source = match planned.from {
            ViewReadFrom::Input => Some(part["input"].clone()),
            _ => planned.written,
        };
        let ids = source
            .as_ref()
            .and_then(|source| ids_at(source, &planned.field))
            .ok_or_else(ids_absent)?;
        let request = ViewReadRequest::new(
            ViewReadCall::new(
                Principal::Reserved {
                    module_id: planned.runner,
                },
                session,
                call_key,
            ),
            ids,
        );
        request.validate().map_err(|_| ids_absent())?;
        let arguments = serde_json::to_value(&request)
            .map_err(|error| ReadError::new("internal", error.to_string()))?;
        let answer = reads
            .read(&planned.writer, &planned.read.op, arguments)
            .await
            .map_err(|failure| refused(&planned.writer, failure))?;
        let bytes = serde_json::to_vec(&answer).map_or(usize::MAX, |bytes| bytes.len());
        if bytes > MAX_ANSWER_BYTES {
            return Err(ReadError::new(
                "invalid_provider_reply",
                format!(
                    "{}'s answer is {bytes} bytes, over the {MAX_ANSWER_BYTES} a read may be",
                    planned.writer
                ),
            ));
        }
        Ok(answer)
    }

    /// The writer, read and ids' source for the read `name` of a call. The
    /// call's pin is the one kept for it when a page was built, or else the
    /// one the exact read just served, which comes from the same runner read.
    /// Only a writer whose view of that pin declares the read may answer it,
    /// and the ids come only from that writer's own writes.
    fn plan(
        &self,
        runner: &str,
        session: &str,
        call_key: &str,
        served_pin: Option<&str>,
        name: &str,
    ) -> Result<Planned, ReadError> {
        let kept = self
            .store
            .session_call_pin(runner, session, call_key)
            .map_err(unavailable)?;
        let (minted_by, pin) = match (kept, served_pin) {
            (Some(kept), _) => kept,
            (None, Some(pin)) => (runner.to_owned(), pin.to_owned()),
            (None, None) => return Err(not_declared("the call names no tool version")),
        };
        let views: Vec<(String, ViewManifest)> = self
            .store
            .views_for_pin(&pin)
            .map_err(unavailable)?
            .into_iter()
            .filter_map(|(writer, kept)| match kept.state {
                ViewState::View { manifest, .. } => serde_json::from_slice(&manifest)
                    .ok()
                    .map(|view| (writer, view)),
                _ => None,
            })
            .collect();
        let [(writer, view)] = views.as_slice() else {
            return Err(not_declared(
                "no one module serves a view for the call's tool",
            ));
        };
        let read = view
            .reads
            .iter()
            .find(|read| read.name.as_deref() == Some(name))
            .cloned()
            .ok_or_else(|| not_declared("the call's view declares no read of that name"))?;
        let Some(ids) = read.ids.clone() else {
            return Err(not_declared("the read names no ids"));
        };
        let written = match ids.from {
            ViewReadFrom::Input => None,
            from => {
                let joined = self
                    .join(
                        runner,
                        session,
                        call_key,
                        from == ViewReadFrom::Detail,
                        &mut Default::default(),
                    )?
                    .filter(|joined| joined.writer == *writer);
                joined.and_then(|joined| match from {
                    ViewReadFrom::Record => joined.record,
                    ViewReadFrom::Completion => joined.completion,
                    _ => joined.detail,
                })
            }
        };
        Ok(Planned {
            writer: writer.clone(),
            read,
            from: ids.from,
            field: ids.field,
            runner: minted_by,
            written,
        })
    }
}

/// The ids at `field`, a dotted path in `source`: one string, or a list of 1
/// to [`MAX_VIEW_READ_IDS`] strings. Anything else holds no ids.
fn ids_at(source: &Value, field: &str) -> Option<Vec<String>> {
    let value = field
        .split('.')
        .try_fold(source, |value, step| value.as_object()?.get(step))?;
    match value {
        Value::String(id) => Some(vec![id.clone()]),
        Value::Array(items) if (1..=MAX_VIEW_READ_IDS).contains(&items.len()) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

/// Final: the call's view declares no such read, so no app may ask for it.
fn not_declared(why: &str) -> ReadError {
    ReadError::new("read_not_declared", why)
}

/// Final: the call holds no ids where its read takes them from, such as a
/// command that started no background task.
fn ids_absent() -> ReadError {
    ReadError::new(
        "read_ids_absent",
        "the call holds no ids where its read takes them from",
    )
}

/// Retryable: the provider didn't answer.
fn unavailable_read(why: String) -> ReadError {
    ReadError::new("read_unavailable", why).with_detail(json!({ "retryable": true }))
}

/// The provider's refusal as the app gets it. One that says the provider
/// can't be reached now is `read_unavailable`, which the app retries. Any
/// other is the provider's own and final: `read_refused`, with the provider's
/// code as `providerCode`.
fn refused(writer: &str, failure: CallFailure) -> ReadError {
    match failure.code.as_deref() {
        None
        | Some(
            "module_reloading"
            | "module_warming"
            | "target_unavailable"
            | "module_timeout"
            | "route_busy"
            | "scope_not_synced"
            | "scope_changed"
            | "provider_unavailable",
        ) => unavailable_read(format!("{writer} didn't answer the read: {failure}")),
        Some(code) => ReadError::new(
            "read_refused",
            format!("{writer} refused the read: {failure}"),
        )
        .with_detail(json!({ "providerCode": code })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_from_one_string_or_a_short_list_at_the_path() {
        let source = json!({"task": {"id": "bg_7f3a", "ids": ["a", "b"], "none": [],
            "mixed": ["a", 1]}, "count": 3});
        assert_eq!(ids_at(&source, "task.id"), Some(vec!["bg_7f3a".into()]));
        assert_eq!(
            ids_at(&source, "task.ids"),
            Some(vec!["a".into(), "b".into()])
        );
        for field in ["task.none", "task.mixed", "count", "task.missing", "task"] {
            assert_eq!(ids_at(&source, field), None, "{field}");
        }
        let many = json!({"ids": (0..51).map(|n| n.to_string()).collect::<Vec<_>>()});
        assert_eq!(ids_at(&many, "ids"), None);
    }
}
