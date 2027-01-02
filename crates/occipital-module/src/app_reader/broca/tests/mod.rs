mod held;
mod held_calls_samples;
mod host_chat;
mod mc_tool_views_samples;
mod media_1030;
mod phone_app;
mod provider_fallback_1028;
mod pruned_reasoning;
mod rich_ui;
mod rich_ui_stamp_1028;
mod session_change_1030;
mod tool_outage_1027;

use super::super::resolve::{
    Entorhinal, Network, NetworkChange, PI_RUNNER_MODULE_ID, THALAMUS_RUNNER_MODULE_ID,
};
use super::super::AppReader;
use super::*;
use occipital_app_reader::chat_list::live::{Live, Next};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, AtomicUsize};
use tokio::sync::mpsc;

struct FakeRoute {
    entries: Mutex<Vec<Value>>,
    calls: Mutex<Vec<Value>>,
    senders: Mutex<Vec<mpsc::Sender<Result<Value, ReadError>>>>,
    attaches: AtomicUsize,
    /// Whether each subscribe asked for `live_ids`, in order.
    live_ids: Mutex<Vec<bool>>,
    /// Whether each subscribe asked for `block_order`, in order.
    block_orders: Mutex<Vec<bool>>,
    /// Whether each subscribe asked for a reply's words, in order.
    words: Mutex<Vec<bool>>,
    detaches: Arc<AtomicUsize>,
    history: AtomicU64,
    /// The log identity on every head and page.
    incarnation: Mutex<String>,
    unavailable: AtomicBool,
    /// A runner refusal every read gets, as the runner's daemon call returns
    /// it, mapped the way a live read maps it ([`super::read_call_error`]).
    refusal: Mutex<Option<subc_protocol::ErrorBody>>,
    /// Refuses only these operations.
    refuses: Mutex<HashMap<&'static str, subc_protocol::ErrorBody>>,
    stuck: AtomicBool,
    /// Move the head's update time on every `session.head`, as a session whose
    /// run keeps changing it between any two reads while its stored history
    /// holds still.
    churning: AtomicBool,
    /// Rewrite the history between every two heads, as a host does that edits
    /// a stored message.
    rewriting: AtomicBool,
    updated_at: AtomicU64,
    run_state: Mutex<Value>,
    /// Members merged into every `session.head` answer, such as `model` or `incarnation`.
    head_extra: Mutex<serde_json::Map<String, Value>>,
    /// The `role.describe` answer, or `None` to refuse the call.
    describe: Mutex<Option<Value>>,
    history_replies: Mutex<HashMap<u64, Result<Value, ReadError>>>,
    anchor_replies: Mutex<HashMap<String, Result<Value, ReadError>>>,
    read_entries: AtomicUsize,
    /// The files `session.media_read` serves, by digest: type and bytes.
    media: Mutex<HashMap<String, (String, Vec<u8>)>>,
    /// The files prefrontal serves by artifact id, as `say` stores them sealed:
    /// type and bytes.
    artifacts: Mutex<HashMap<String, (String, Vec<u8>)>>,
    /// The `session.plan_view` answer, or its refusal; none refuses `no_plan`.
    plan_view: Mutex<Option<Result<Value, ReadError>>>,
    /// `session.plan_view` never answers while set, as a runner busy taking a
    /// moved chat's history in held it.
    plan_view_stalls: AtomicBool,
    /// The runner build the catalog names, or `None` for unknown.
    build: Mutex<Option<String>>,
    /// The modules the catalog lists as fronting voice calls.
    voice_fronts: Mutex<HashSet<String>>,
    card_writers: Mutex<HashSet<String>>,
    /// How long each `session.read` and `session.outline` takes.
    read_takes: Mutex<Duration>,
    /// What it answers about kept parts, by operation.
    kept: Mutex<HashMap<&'static str, Result<Value, subc_protocol::ErrorBody>>>,
}

/// A runner's one chat, session `s`, with one message in it. Any other session
/// is unknown to Entorhinal.
pub(in crate::app_reader) fn one_message_chat() -> Arc<BrocaSources> {
    struct OneSession;

    #[async_trait]
    impl Entorhinal for OneSession {
        async fn request(&self, _: &str, params: Value) -> Result<Value, ReadError> {
            if params["session"] != "s" {
                return Err(ReadError::new("session_unknown", "no such session"));
            }
            Ok(
                json!({"result": {"agent_id": "agent-test", "ref_kind": "alfonso",
                "ref": "test-ref", "incarnation": "entorhinal-test", "ended_at_ms": null,
                "runner": "broca", "session": "s", "harness": "broca",
                "project_root": crate::test_paths::absolute("/workspace/head"),
                "network": "unknown", "network_history": []}}),
            )
        }
    }

    let route = FakeRoute::new();
    *route.entries.lock().unwrap() = vec![json!({"mid": "m1", "ordinal": 1, "written_at": 42,
        "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}})];
    *route.run_state.lock().unwrap() = Value::Null;
    *route.describe.lock().unwrap() = Some(describe_with(&["attachments", "transcript_reads"]));
    Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(OneSession))),
        Arc::new(say_samples::OneRoute(route)),
    ))
}

/// A `role.describe` answer that passes the contract's check, declaring `groups`.
fn describe_with(groups: &[&str]) -> Value {
    use cortexkit_role_llm_runner::{describe::Major, ops, PROVIDES, REQUIRED_OPS};
    let mut served: Vec<String> = REQUIRED_OPS.iter().map(|op| op.to_string()).collect();
    served.push(ops::SESSION_HEAD.into());
    if groups.contains(&"history_display") || groups.contains(&"host_history") {
        served.push(ops::SESSION_HISTORY.into());
    }
    if groups.contains(&"sealed_history") {
        served.push(ops::SEALED_HISTORY_LEAVE.into());
        served.push(ops::SEALED_HISTORY_RELEASE_PART.into());
    }
    if groups.contains(&"live_events") {
        served.push(ops::SESSION_SUBSCRIBE.into());
    }
    if groups.contains(&"retract") {
        served.push(ops::SESSION_RETRACT.into());
    }
    if groups.contains(&"run_cancel") && !served.iter().any(|op| op == ops::RUN_CANCEL) {
        served.push(ops::RUN_CANCEL.into());
    }
    if groups.contains(&"session_outline") {
        served.push(ops::SESSION_OUTLINE.into());
    }
    if groups.contains(&"kept_parts") {
        for op in [
            ops::SESSION_KEPT_PARTS,
            ops::SESSION_KEPT_PART_FILE,
            ops::SESSION_KEPT_PART_READ,
            ops::SESSION_KEPT_PART_DROP,
        ] {
            served.push(op.into());
        }
    }
    if groups.contains(&"stop_all") {
        served.push(ops::SESSION_STOP_ALL.into());
    }
    // Both groups add members to `session.read`, so a runner declaring either
    // must serve it.
    if (groups.contains(&"rich_ui_stamp") || groups.contains(&"read_display_facts"))
        && !served.iter().any(|op| op == ops::SESSION_READ)
    {
        served.push(ops::SESSION_READ.into());
    }
    // A runner taking files serves the upload operations and the media read.
    if groups.contains(&"attachments") {
        for op in [
            "session.upload_begin",
            "session.upload_append",
            "session.upload_status",
            "session.upload_commit",
            "session.media_read",
            ops::SESSION_SEND,
            ops::SESSION_READ,
        ] {
            if !served.iter().any(|served| served == op) {
                served.push(op.into());
            }
        }
    }
    if groups.contains(&"plan_view") {
        served.push(ops::SESSION_PLAN_VIEW.into());
    }
    if groups.contains(&"send_promote") {
        served.push(ops::SESSION_PROMOTE.into());
    }
    if (groups.contains(&"steer")
        || groups.contains(&"delivery_order")
        || groups.contains(&"queue"))
        && !served.iter().any(|op| op == ops::SESSION_SEND)
    {
        served.push(ops::SESSION_SEND.into());
    }
    let mut describe = serde_json::to_value(
        RoleDescribe::new(vec![Major::new(PROVIDES, served, "alpha")], "fake-broca")
            .with_capabilities(groups.iter().map(|group| group.to_string()).collect())
            .with_session_capabilities_from("baseline"),
    )
    .unwrap();
    // A runner declaring `transcript_reads` states its read size limits.
    if groups.contains(&"transcript_reads") {
        describe["max_bytes"] = json!({"default": 1_048_576, "maximum": 4_194_304});
    }
    if groups.contains(&"run_cancel") {
        describe["run_cancel"] = json!({"at": ["now"]});
    }
    describe
}

/// A runner reply recorded under runner contract 0.7, as a runner on the current
/// contract serves the same session. Entries are now numbered from 1, so every
/// ordinal is one higher; the log is named by `incarnation`, which takes the
/// recorded `lineage_id` when the reply names none, and a reply recorded
/// before runners kept a history counter is at counter 0, since its history
/// was never rewritten; and a description that
/// lists `send.status` also lists the operation's current name, which a runner
/// declaring `send_status` must serve. Recorded samples keep their bytes and
/// checksums, and tests read them through this.
pub(crate) fn current_contract(mut value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(object) => {
                for key in [
                    "ordinal",
                    "first_ordinal",
                    "last_ordinal",
                    "next_from_ordinal",
                ] {
                    if let Some(ordinal) = object.get(key).and_then(Value::as_u64) {
                        object.insert(key.into(), json!(ordinal + 1));
                    }
                }
                if let Some(lineage) = object.remove("lineage_id") {
                    object.entry("incarnation").or_insert(lineage);
                    object.entry("history_version").or_insert(json!(0));
                }
                object.values_mut().for_each(walk);
            }
            Value::Array(values) => {
                let named = |name: &str| values.iter().any(|value| value == name);
                if named("send.status") && !named("session.send_status") {
                    values.push(json!("session.send_status"));
                }
                values.iter_mut().for_each(walk);
            }
            _ => {}
        }
    }
    walk(&mut value);
    value
}

fn raw_history(page: &Value, params: &Value) -> Result<Value, ReadError> {
    let entries = page["messages"].as_array().expect("raw fixture messages");
    let limit = params["limit"].as_u64().unwrap_or(100) as usize;
    let locate = |mid: &str| {
        entries
            .iter()
            .position(|entry| entry["mid"] == mid)
            .ok_or_else(expired)
    };
    let (start, end) = if let Some(mid) = params["from_mid"].as_str() {
        let start = locate(mid)?;
        (start, (start + limit).min(entries.len()))
    } else if let Some(ordinal) = params["from_ordinal"].as_u64() {
        let start = entries
            .iter()
            .position(|entry| entry["ordinal"] == ordinal)
            .ok_or_else(expired)?;
        (start, (start + limit).min(entries.len()))
    } else {
        let end = if let Some(mid) = params["before_mid"].as_str() {
            locate(mid)?
        } else if let Some(ordinal) = params["before_ordinal"].as_u64() {
            entries
                .iter()
                .position(|entry| entry["ordinal"] == ordinal)
                .ok_or_else(expired)?
        } else {
            entries.len()
        };
        (end.saturating_sub(limit), end)
    };
    Ok(
        json!({"messages":entries[start..end], "older":(start > 0).then_some("older"),
            "newer":(end < entries.len()).then_some("newer"),
            "history_version":page["history_version"], "incarnation":page["incarnation"]}),
    )
}

fn entry(mid: &str, ordinal: Option<u64>, at: i64) -> Value {
    json!({"mid":mid, "ordinal":ordinal, "created_at_ms":at, "message":{"role":"assistant", "content":[{"type":"text", "text":mid}]}})
}

fn resolved() -> Resolved {
    Resolved {
        reference: SessionRef {
            runner: "broca".into(),
            session: "alfonso:s1".into(),
        },
        harness: "broca".into(),
        project_root: crate::test_paths::absolute("/workspace/project").into(),
        network: Network::No,
        network_history: vec![
            NetworkChange {
                network: Network::Yes,
                since_ms: 700,
            },
            NetworkChange {
                network: Network::No,
                since_ms: 710,
            },
        ],
    }
}

impl FakeRoute {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            entries: Mutex::new(vec![
                entry("old-a", Some(18), 699),
                entry("old-b", Some(19), 700),
                entry("m20", Some(20), 705),
                entry("m21", Some(21), 710),
                entry("m22", Some(22), 720),
            ]),
            calls: Mutex::new(Vec::new()),
            senders: Mutex::new(Vec::new()),
            attaches: AtomicUsize::new(0),
            live_ids: Mutex::new(Vec::new()),
            block_orders: Mutex::new(Vec::new()),
            words: Mutex::new(Vec::new()),
            detaches: Arc::new(AtomicUsize::new(0)),
            history: AtomicU64::new(7),
            incarnation: Mutex::new("inc-a".into()),
            unavailable: AtomicBool::new(false),
            refusal: Mutex::new(None),
            refuses: Mutex::default(),
            stuck: AtomicBool::new(false),
            churning: AtomicBool::new(false),
            rewriting: AtomicBool::new(false),
            updated_at: AtomicU64::new(730),
            run_state: Mutex::new(json!({"run_id":"r1", "state":"active"})),
            head_extra: Mutex::new(serde_json::Map::new()),
            describe: Mutex::new(Some(describe_with(&[]))),
            history_replies: Mutex::new(HashMap::new()),
            anchor_replies: Mutex::new(HashMap::new()),
            read_entries: AtomicUsize::new(0),
            media: Mutex::new(HashMap::new()),
            artifacts: Mutex::new(HashMap::new()),
            plan_view: Mutex::new(None),
            plan_view_stalls: AtomicBool::new(false),
            build: Mutex::new(None),
            voice_fronts: Mutex::new(HashSet::new()),
            card_writers: Mutex::default(),
            read_takes: Mutex::default(),
            kept: Mutex::default(),
        })
    }

    /// Serve `bytes` of type `mime` from `session.media_read`, under their digest.
    fn hold_media(&self, mime: &str, bytes: &[u8]) -> String {
        let sha256 = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes));
        self.media
            .lock()
            .unwrap()
            .insert(sha256.clone(), (mime.into(), bytes.to_vec()));
        sha256
    }
    async fn emit(&self, value: Value) {
        let sender = self.senders.lock().unwrap().last().unwrap().clone();
        sender.send(Ok(value)).await.unwrap();
    }
}

/// A runner decodes these requests with the contract's types, which refuse
/// unknown members, so every read this module sends must decode under them.
fn runner_accepts(op: ReadOp, params: &Value) {
    use cortexkit_role_llm_runner::{history::HistoryRequest, kept_parts, read};
    let decoded = match op {
        ReadOp::Head => serde_json::from_value::<read::HeadRequest>(params.clone()).map(drop),
        ReadOp::Read | ReadOp::Exactly => {
            serde_json::from_value::<read::ReadRequest>(params.clone()).map(drop)
        }
        ReadOp::Outline => serde_json::from_value::<
            cortexkit_role_llm_runner::outline::OutlineRequest,
        >(params.clone())
        .map(drop),
        ReadOp::History => serde_json::from_value::<HistoryRequest>(params.clone()).map(drop),
        ReadOp::MediaRead => serde_json::from_value::<
            cortexkit_role_llm_runner::attachments::MediaReadRequest,
        >(params.clone())
        .map(drop),
        ReadOp::PlanView => serde_json::from_value::<
            cortexkit_role_llm_runner::plan_view::PlanViewRequest,
        >(params.clone())
        .map(drop),
        ReadOp::KeptParts => {
            serde_json::from_value::<kept_parts::KeptPartsRequest>(params.clone()).map(drop)
        }
        ReadOp::KeptPartFile => {
            serde_json::from_value::<kept_parts::KeptPartRequest>(params.clone()).map(drop)
        }
        ReadOp::KeptPartRead => {
            serde_json::from_value::<kept_parts::KeptPartReadRequest>(params.clone()).map(drop)
        }
        ReadOp::Status | ReadOp::Describe => Ok(()),
    };
    if let Err(error) = decoded {
        panic!(
            "{} {params} is refused by the runner contract: {error}",
            op.method()
        );
    }
}

#[async_trait]
impl BrocaRoute for FakeRoute {
    async fn runner_build(&self) -> Option<String> {
        self.build.lock().unwrap().clone()
    }

    async fn voice_fronts(&self) -> HashSet<String> {
        self.voice_fronts.lock().unwrap().clone()
    }

    async fn card_writers(&self) -> HashSet<String> {
        self.card_writers.lock().unwrap().clone()
    }

    async fn artifact_stat(&self, artifact: &str) -> Result<Value, ReadError> {
        let artifacts = self.artifacts.lock().unwrap();
        let (mime, bytes) = artifacts
            .get(artifact)
            .ok_or_else(|| ReadError::new("unknown_media", "prefrontal artifact_unknown"))?;
        Ok(json!({"artifactId": artifact, "mime": mime, "sealed": true,
            "size": bytes.len(), "title": "clip"}))
    }

    async fn artifact_range(
        &self,
        artifact: &str,
        offset: u64,
        length: u64,
    ) -> Result<Vec<u8>, ReadError> {
        assert!(length <= super::ARTIFACT_RANGE_MAX, "{length}");
        let artifacts = self.artifacts.lock().unwrap();
        let (_, bytes) = artifacts
            .get(artifact)
            .ok_or_else(|| ReadError::new("unknown_media", "prefrontal artifact_unknown"))?;
        let start = (offset as usize).min(bytes.len());
        let end = (offset + length).min(bytes.len() as u64) as usize;
        Ok(bytes[start..end].to_vec())
    }

    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        let request: Value = serde_json::from_slice(&body(op, params.clone())).unwrap();
        runner_accepts(op, &params);
        self.calls.lock().unwrap().push(request.clone());
        if self.unavailable.load(Ordering::Relaxed) {
            return Err(ReadError::new("provider_unavailable", "Broca route lost"));
        }
        if matches!(op, ReadOp::PlanView) && self.plan_view_stalls.load(Ordering::Relaxed) {
            std::future::pending::<()>().await;
        }
        let refused = self.refuses.lock().unwrap().get(op.method()).cloned();
        if let Some(body) = refused.or_else(|| self.refusal.lock().unwrap().clone()) {
            return Err(super::read_call_error(
                op,
                BROCA_RUNNER_MODULE_ID,
                CallError::Module(body),
            ));
        }
        let takes = *self.read_takes.lock().unwrap();
        if matches!(op, ReadOp::Read | ReadOp::Exactly | ReadOp::Outline) && !takes.is_zero() {
            tokio::time::sleep(takes).await;
        }
        match request["method"].as_str().unwrap() {
            "session.head" => {
                if self.churning.load(Ordering::Relaxed) {
                    self.updated_at.fetch_add(1, Ordering::Relaxed);
                }
                if self.rewriting.load(Ordering::Relaxed) {
                    self.history.fetch_add(1, Ordering::Relaxed);
                }
                let (first, last) = {
                    let entries = self.entries.lock().unwrap();
                    let mut ordinals = entries.iter().filter_map(|entry| entry["ordinal"].as_u64());
                    (
                        ordinals.next().unwrap_or(1),
                        entries
                            .iter()
                            .rev()
                            .find_map(|entry| entry["ordinal"].as_u64()),
                    )
                };
                let mut head = json!({"first_ordinal":first, "last_ordinal":last, "history_version":self.history.load(Ordering::Relaxed), "incarnation":*self.incarnation.lock().unwrap(),
                    "cut":{"mid":"m19", "digest":"0000000000000000000000000000000000000000000000000000000000000000", "written_at":699},
                    "updated_at":self.updated_at.load(Ordering::Relaxed), "last_run_state":*self.run_state.lock().unwrap(),
                    "input":{"attachments":"yes", "modalities":["image", "pdf"]}});
                // `u64::MAX` omits the required update time for a malformed-head test.
                if self.updated_at.load(Ordering::Relaxed) == u64::MAX {
                    head.as_object_mut().unwrap().remove("updated_at");
                }
                for (key, value) in self.head_extra.lock().unwrap().iter() {
                    head[key] = value.clone();
                }
                Ok(head)
            }
            "run.status" => Ok(json!({"state":"active"})),
            "role.describe" => self
                .describe
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| ReadError::new("provider_unavailable", "role.describe failed")),
            "session.outline" => {
                let version = self.history.load(Ordering::Relaxed);
                chat_list_outline::outline(version, &self.entries.lock().unwrap(), &params)
            }
            "session.read" if params.get("ordinals").is_some() => {
                let entries = self.entries.lock().unwrap();
                let page = chat_list_outline::exactly(
                    self.history.load(Ordering::Relaxed),
                    &entries,
                    &params,
                )?;
                let read = page["messages"].as_array().unwrap().len();
                self.read_entries.fetch_add(read, Ordering::Relaxed);
                Ok(page)
            }
            "session.read" => {
                assert_eq!(params["max_bytes"], 2_097_152);
                assert!(params.get("session").is_none());
                let entries = self.entries.lock().unwrap();
                let from = params["from_ordinal"].as_u64().unwrap_or_else(|| {
                    entries
                        .iter()
                        .rev()
                        .find_map(|entry| entry["ordinal"].as_u64())
                        .unwrap_or(0)
                });
                let limit = params["limit"].as_u64().unwrap_or(100).min(2) as usize;
                let selected: Vec<_> = entries
                    .iter()
                    .filter(|entry| {
                        entry["ordinal"]
                            .as_u64()
                            .map_or(from == 0, |ordinal| ordinal >= from)
                    })
                    .collect();
                let next = selected
                    .get(limit)
                    .and_then(|entry| entry["ordinal"].as_u64());
                self.read_entries
                    .fetch_add(selected.len().min(limit), Ordering::Relaxed);
                Ok(
                    json!({"messages":selected.into_iter().take(limit).collect::<Vec<_>>(), "next_from_ordinal":if self.stuck.load(Ordering::Relaxed) { Some(from) } else { next },
                        "history_version":self.history.load(Ordering::Relaxed), "incarnation":*self.incarnation.lock().unwrap()}),
                )
            }
            "session.history" if params["form"] != "display" => {
                if let Some(mid) = params["from_mid"]
                    .as_str()
                    .or_else(|| params["before_mid"].as_str())
                {
                    if let Some(reply) = self.anchor_replies.lock().unwrap().get(mid) {
                        return reply.clone();
                    }
                }
                let entries = self.entries.lock().unwrap();
                let limit = params["limit"].as_u64().unwrap_or(100) as usize;
                let find_mid = |mid: &str| {
                    entries
                        .iter()
                        .position(|entry| entry["mid"] == mid)
                        .ok_or_else(expired)
                };
                let (start, end) = if let Some(mid) = params["from_mid"].as_str() {
                    let start = find_mid(mid)?;
                    (start, (start + limit).min(entries.len()))
                } else if let Some(ordinal) = params["from_ordinal"].as_u64() {
                    let start = entries
                        .iter()
                        .position(|entry| entry["ordinal"] == ordinal)
                        .ok_or_else(expired)?;
                    (start, (start + limit).min(entries.len()))
                } else {
                    let end = if let Some(mid) = params["before_mid"].as_str() {
                        find_mid(mid)?
                    } else if let Some(ordinal) = params["before_ordinal"].as_u64() {
                        entries
                            .iter()
                            .position(|entry| entry["ordinal"] == ordinal)
                            .ok_or_else(expired)?
                    } else {
                        entries.len()
                    };
                    (end.saturating_sub(limit), end)
                };
                Ok(
                    json!({"messages":entries[start..end], "older":(start > 0).then_some("older"),
                        "newer":(end < entries.len()).then_some("newer"),
                        "history_version":self.history.load(Ordering::Relaxed), "incarnation":*self.incarnation.lock().unwrap()}),
                )
            }
            "session.history" => {
                let from = params["from_ordinal"].as_u64().unwrap();
                let entries = self.entries.lock().unwrap();
                let count = entries
                    .iter()
                    .filter(|entry| entry["ordinal"].as_u64().is_some_and(|n| n >= from))
                    .take(params["limit"].as_u64().unwrap() as usize)
                    .count();
                assert_eq!(
                    params,
                    json!({"from_ordinal":from, "limit":count, "form":"display"})
                );
                let replies = self.history_replies.lock().unwrap();
                if let Some(reply) = replies.get(&from) {
                    reply.clone()
                } else {
                    let mut messages: Vec<_> = replies
                        .values()
                        .filter_map(|reply| reply.as_ref().ok())
                        .filter_map(|page| page["messages"].as_array())
                        .flatten()
                        .filter(|entry| {
                            entry["ordinal"]
                                .as_u64()
                                .is_some_and(|ordinal| ordinal >= from)
                        })
                        .cloned()
                        .collect();
                    messages.sort_by_key(|entry| entry["ordinal"].as_u64());
                    messages.truncate(count);
                    Ok(
                        json!({"messages":messages, "history_version":self.history.load(Ordering::Relaxed), "incarnation":*self.incarnation.lock().unwrap()}),
                    )
                }
            }
            "session.kept_parts" | "session.kept_part_file" | "session.kept_part_read" => {
                let kept = self.kept.lock().unwrap();
                match &kept[op.method()] {
                    Ok(answer) => Ok(answer.clone()),
                    Err(body) => Err(super::read_call_error(
                        op,
                        BROCA_RUNNER_MODULE_ID,
                        CallError::Module(body.clone()),
                    )),
                }
            }
            "session.media_read" => {
                let media = self.media.lock().unwrap();
                let Some((mime, bytes)) = params["sha256"]
                    .as_str()
                    .and_then(|sha256| media.get(sha256))
                else {
                    return Err(ReadError::new("unknown_media", "no such media"));
                };
                let offset = params["offset"].as_u64().unwrap() as usize;
                let length = params["length"].as_u64().unwrap() as usize;
                let mut reply = json!({"size": bytes.len(), "mime": mime});
                if length > 0 {
                    let end = (offset + length).min(bytes.len());
                    reply["data"] = json!(crate::base64::encode(&bytes[offset..end]));
                }
                Ok(reply)
            }
            "session.plan_view" => self
                .plan_view
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| Err(ReadError::new("no_plan", "no plan is applied"))),
            method => Err(ReadError::new(
                "scope_owner_mismatch",
                format!("observer cannot call {method}"),
            )),
        }
    }
    async fn subscribe(&self, opt_ins: LiveOptIns) -> Result<Box<dyn EventStream>, ReadError> {
        self.attaches.fetch_add(1, Ordering::Relaxed);
        self.live_ids.lock().unwrap().push(opt_ins.live_ids);
        self.block_orders.lock().unwrap().push(opt_ins.block_order);
        self.words.lock().unwrap().push(opt_ins.words);
        let (sender, receiver) = mpsc::channel(16);
        self.senders.lock().unwrap().push(sender);
        Ok(Box::new(FakeEvents {
            receiver,
            detaches: self.detaches.clone(),
        }))
    }
}

struct FakeEvents {
    receiver: mpsc::Receiver<Result<Value, ReadError>>,
    detaches: Arc<AtomicUsize>,
}
#[async_trait]
impl EventStream for FakeEvents {
    async fn next(&mut self) -> Result<Option<Value>, ReadError> {
        self.receiver.recv().await.transpose()
    }
}
impl Drop for FakeEvents {
    fn drop(&mut self) {
        self.detaches.fetch_add(1, Ordering::Relaxed);
    }
}

/// The feed asks for `live_id` streams only from a runner declaring
/// `live_ids`, and passes a delta keyed on one, and the store that names its
/// message, to the display.
#[tokio::test]
async fn live_ids_are_asked_for_only_when_declared() {
    let plain = FakeRoute::new();
    let source = BrocaSource::new(resolved(), plain.clone());
    source.follow(true).await.unwrap();
    assert_eq!(*plain.live_ids.lock().unwrap(), [false]);

    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&["live_events", "live_ids"]));
    let source = BrocaSource::new(resolved(), route.clone());
    source.follow(true).await.unwrap();
    assert_eq!(*route.live_ids.lock().unwrap(), [true]);
}

#[test]
fn subscribe_params_carry_each_opt_in_only_when_asked() {
    assert_eq!(
        subscribe_params(LiveOptIns::default()),
        json!({"from": "live"})
    );
    assert_eq!(
        subscribe_params(LiveOptIns {
            live_ids: true,
            ..LiveOptIns::default()
        }),
        json!({"from": "live", "live_ids": true})
    );
    assert_eq!(
        subscribe_params(LiveOptIns {
            block_order: true,
            ..LiveOptIns::default()
        }),
        json!({"from": "live", "block_order": true})
    );
    assert_eq!(
        subscribe_params(LiveOptIns {
            words: false,
            ..LiveOptIns::default()
        }),
        json!({"from": "live", "lanes": ["control"]})
    );
}

/// `block_order` is asked for only from a runner declaring it, since an older
/// runner refuses the unknown member and with it the whole subscription.
#[tokio::test]
async fn block_order_is_asked_for_only_when_declared() {
    let plain = FakeRoute::new();
    *plain.describe.lock().unwrap() = Some(describe_with(&["live_events"]));
    let source = BrocaSource::new(resolved(), plain.clone());
    source.follow(true).await.unwrap();
    assert_eq!(*plain.block_orders.lock().unwrap(), [false]);

    let route = FakeRoute::new();
    *route.describe.lock().unwrap() = Some(describe_with(&[
        "live_events",
        "read_display_facts",
        "block_order",
    ]));
    let source = BrocaSource::new(resolved(), route.clone());
    source.follow(true).await.unwrap();
    assert_eq!(*route.block_orders.lock().unwrap(), [true]);
}

/// A runner that just started doesn't answer yet what it offers. The chat isn't
/// followed as if it offered nothing, which would last until the next restart.
#[tokio::test]
async fn a_chat_is_followed_only_once_its_runner_says_what_it_offers() {
    let route = FakeRoute::new();
    let offers = describe_with(&[
        "live_events",
        "live_ids",
        "read_display_facts",
        "block_order",
    ]);
    *route.describe.lock().unwrap() = None;
    let source = BrocaSource::new(resolved(), route.clone());
    let error = source.follow(true).await.err().unwrap();
    assert_eq!(error.code, "provider_unavailable");
    assert_eq!(*route.block_orders.lock().unwrap(), [] as [bool; 0]);

    *route.describe.lock().unwrap() = Some(offers);
    source.follow(true).await.unwrap();
    assert_eq!(*route.block_orders.lock().unwrap(), [true]);
    assert_eq!(*route.live_ids.lock().unwrap(), [true]);
}

#[tokio::test]
async fn the_head_names_the_running_run_and_its_stamp() {
    // The list follows from the live tail, so a run already going replays no
    // `run_started`; the head read beside it says what that would have said.
    let route = FakeRoute::new();
    route.head_extra.lock().unwrap().insert(
        "last_run_rich_ui".into(),
        json!({"dialect":"1.0", "catalog_digest":"a".repeat(64)}),
    );
    let source = BrocaSource::new(resolved(), route.clone());
    source.head().await.unwrap();
    let run = source.run_now();
    assert_eq!(run.turn.as_deref(), Some("r1"));
    assert_eq!(
        run.rich_ui,
        Some(json!({"dialect":"1.0", "catalogDigest":"a".repeat(64)}))
    );
    assert_eq!(run.reply_method, None);

    *route.run_state.lock().unwrap() = json!({"run_id":"r1", "state":"completed"});
    source.head().await.unwrap();
    assert!(source.run_now().turn.is_none() && source.run_now().rich_ui.is_none());
}

#[tokio::test]
async fn owner_free_reads_never_open_or_acquire_the_session() {
    let route = FakeRoute::new();
    let source = BrocaSource::new(resolved(), route.clone());
    source.head().await.unwrap();
    newest(&source, 10).await.unwrap();
    source.exact(&Anchor::Mid("m20".into())).await.unwrap();
    source.follow(true).await.unwrap();
    for request in route.calls.lock().unwrap().iter() {
        // `role.describe` is the one non-session read: it only tells what a
        // head without `sender` means.
        assert!(matches!(
            request["method"].as_str(),
            Some(
                "session.head"
                    | "session.read"
                    | "session.history"
                    | "run.status"
                    | "role.describe"
            )
        ));
        for forbidden in ["owner", "grant", "scope", "session", "run_id"] {
            assert!(
                request["params"].get(forbidden).is_none(),
                "read must not claim {forbidden}"
            );
        }
    }
    let identity = resolved().identity();
    assert_eq!(
        serde_json::to_value(identity).unwrap()["session"],
        "alfonso:s1"
    );
    assert_eq!(
        serde_json::to_value(target(&resolved())).unwrap()["module_id"],
        "broca"
    );
}

#[tokio::test]
async fn exact_read_pairs_from_the_selected_message_and_names_missing_results() {
    let route = FakeRoute::new();
    let call = |mid: &str, ordinal: u64| json!({"mid":mid, "ordinal":ordinal, "message":{"role":"assistant", "content":[{"type":"tool_call", "name":"read", "input":{"path":"x"}}]}});
    *route.entries.lock().unwrap() = vec![
        call("m20", 20),
        call("m21", 21),
        json!({"mid":"m22", "ordinal":22, "message":{"role":"tool", "content":[{"type":"tool_result", "output":[{"type":"text", "text":"body"}]}]}}),
    ];
    let source = BrocaSource::new(resolved(), route.clone());
    let row = source
        .exact(&Anchor::Mid("m21".into()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.display["parts"][0]["arguments"], json!({"path":"x"}));
    assert_eq!(row.display["parts"][0]["content"], "body");
    route.entries.lock().unwrap().pop();
    let error = source.exact(&Anchor::Mid("m21".into())).await.unwrap_err();
    assert_eq!(error.code, "full_content_unavailable");
    assert!(error.message.ends_with("for read"));
}

struct Lookup;
#[async_trait]
impl Entorhinal for Lookup {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        // A session named under another harness: Entorhinal knows none here.
        if ["agent.session_for_harness", "agent.for_session"].contains(&method) {
            return Ok(json!({"code":"not_found", "detail":null, "message":"no agent session"}));
        }
        assert_eq!(method, "agent.session_for_runner");
        // Nor of any session another runner hosts.
        if params["runner"] != "broca" {
            return Ok(json!({"code":"not_found", "detail":null, "message":"no agent session"}));
        }
        assert_eq!(params, json!({"runner":"broca", "session":"alfonso:s1"}));
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref", "incarnation":"entorhinal-test", "ended_at_ms":null,
                "runner":"broca", "session":"alfonso:s1", "harness":"broca", "project_root": crate::test_paths::absolute("/workspace/resolved-project"),
                "network":"yes", "network_history":[{"network":"yes", "since_ms":700}]}}),
        )
    }
}
#[tokio::test]
async fn resolved_identity_and_network_reach_the_source_without_owner_adoption() {
    let resolved = Resolver::new(Arc::new(Lookup))
        .resolve(&resolved().reference)
        .await
        .unwrap();
    // The runner's route names the session, never its folder; the folder
    // stays on the resolution, for placing uploads.
    let identity = serde_json::to_value(resolved.identity()).unwrap();
    assert_eq!(
        identity,
        json!({"harness": "broca", "session": "alfonso:s1"})
    );
    assert_eq!(
        resolved.project_root,
        std::path::PathBuf::from(crate::test_paths::absolute("/workspace/resolved-project"))
    );
    let source = BrocaSource::new(resolved, FakeRoute::new());
    assert_eq!(
        newest(&source, 1).await.unwrap().rows[0].display["network"],
        "yes"
    );
}

/// Entorhinal's answers for one head, with the runner it records: found by harness,
/// and then, for a runner this reader serves, by that runner. The head is a Pi
/// one under Thalamus's Pi runner and an OpenCode one otherwise.
struct ByHarness(Option<&'static str>);
impl ByHarness {
    fn harness(&self) -> &'static str {
        match self.0 {
            Some(PI_RUNNER_MODULE_ID) => "pi",
            _ => "opencode2",
        }
    }
}
#[async_trait]
impl Entorhinal for ByHarness {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        match method {
            "agent.session_for_harness" => assert_eq!(
                params,
                json!({"harness": self.harness(), "session":"ses_head"})
            ),
            "agent.session_for_runner" => {
                assert_eq!(params, json!({"runner": self.0, "session":"ses_head"}))
            }
            other => panic!("unexpected Entorhinal call {other}"),
        }
        Ok(match self.0 {
            Some("missing") => {
                json!({"code":"not_found", "detail":null, "message":"no agent session"})
            }
            runner => {
                json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
                    "incarnation":"entorhinal-test", "ended_at_ms":null, "runner":runner, "session":"ses_head",
                    "harness":self.harness(), "project_root": crate::test_paths::absolute("/workspace/head"), "network":"unknown", "network_history":[]}})
            }
        })
    }
}

/// A session the phone names under another harness is routed by the runner
/// Entorhinal records for it: one this reader doesn't serve, or none, is refused
/// `session_unknown` naming that runner, so the phone routes again; reads and watches
/// open no Broca route for it.
#[tokio::test]
async fn a_session_of_a_runner_this_reader_does_not_serve_is_refused_naming_it() {
    let opened = FakeRoute::new();
    // A session Entorhinal has no record of at all is opened on Thalamus's
    // runner instead (`an_unrecorded_session_of_another_harness_opens_on_thalamus`).
    for (recorded, code, runner) in [
        (None, "session_unknown", json!(null)),
        (Some("elsewhere"), "session_unknown", json!("elsewhere")),
        // This module hosts no sessions of its own.
        (
            Some(crate::MODULE_ID),
            "session_unknown",
            json!(crate::MODULE_ID),
        ),
    ] {
        let sources = BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(ByHarness(recorded)))),
            Arc::new(Routes(opened.clone())),
        );
        let read = match SourceResolver::resolve(&sources, "ses_head", Some("opencode2")).await {
            Err(error) => error,
            Ok(_) => panic!("{recorded:?}: a source was opened"),
        };
        assert_eq!(read.code, code, "{recorded:?}: {read:?}");
        if code == "session_unknown" {
            assert_eq!(read.detail, Some(json!({"runner": runner})), "{recorded:?}");
        }
    }
    assert!(
        opened.calls.lock().unwrap().is_empty(),
        "no Broca call was made"
    );
}

/// Entorhinal recording session `ses_head` as a session of `harness` on `runner`.
struct Hosts(&'static str, &'static str);
#[async_trait]
impl Entorhinal for Hosts {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        let Self(runner, harness) = *self;
        match method {
            "agent.session_for_harness" => {
                assert_eq!(params, json!({"harness": harness, "session":"ses_head"}))
            }
            "agent.session_for_runner" => {
                assert_eq!(params, json!({"runner": runner, "session":"ses_head"}))
            }
            other => panic!("unexpected Entorhinal call {other}"),
        }
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
                "incarnation":"entorhinal-test", "ended_at_ms":null, "runner":runner, "session":"ses_head",
                "harness":harness, "project_root": crate::test_paths::absolute("/workspace/head"), "network":"unknown", "network_history":[]}}),
        )
    }
}

/// Thalamus's runner hosts OpenCode 2, Claude Code and Pi sessions, so each
/// harness on it is read, as Pi is on the Pi runner until Pi sessions move; a
/// harness recorded on a runner that doesn't host it is refused, rather than
/// read in another harness's message shape.
#[tokio::test]
async fn a_runner_hosting_several_harnesses_serves_each_and_only_those() {
    for (runner, harness) in [
        (THALAMUS_RUNNER_MODULE_ID, "opencode2"),
        (THALAMUS_RUNNER_MODULE_ID, "claude-code"),
        (THALAMUS_RUNNER_MODULE_ID, "pi"),
        (PI_RUNNER_MODULE_ID, "pi"),
    ] {
        let sources = BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(Hosts(runner, harness)))),
            Arc::new(Routes(FakeRoute::new())),
        );
        sources
            .validate_session("ses_head", Some(harness))
            .await
            .unwrap_or_else(|error| panic!("{harness} on {runner}: {error:?}"));
    }
    let sources = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Hosts(
            PI_RUNNER_MODULE_ID,
            "claude-code",
        )))),
        Arc::new(Routes(FakeRoute::new())),
    );
    let refused = sources
        .validate_session("ses_head", Some("claude-code"))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "invalid_provider_reply", "{refused:?}");
    assert!(refused.message.contains("not a pi session"), "{refused:?}");
}

/// Routes that only count the send paths handed out.
#[derive(Default)]
struct CountingSends(std::sync::atomic::AtomicUsize);
struct NoCalls(SessionRef);
#[async_trait]
impl SendTarget for NoCalls {
    fn reference(&self) -> &SessionRef {
        &self.0
    }
    async fn call(
        &self,
        _: &'static str,
        _: Value,
    ) -> Result<Value, super::super::send::RunnerError> {
        unreachable!("routing only")
    }
}
#[async_trait]
impl BrocaRoutes for CountingSends {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        unreachable!("routing only")
    }
    fn sender(&self, resolved: &Resolved) -> Option<Arc<dyn SendTarget>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(Arc::new(NoCalls(resolved.reference.clone())))
    }
}

/// A send names its session's harness as a read does. A session Thalamus's
/// OpenCode or Pi runner hosts gets that runner's send path. Another recorded runner is
/// refused `session_unknown` with that runner in `detail.runner`, and no recorded
/// runner with `detail.runner` null. Neither opens a send path.
#[tokio::test]
async fn a_send_routes_by_the_runner_entorhinal_records() {
    let routes = Arc::new(CountingSends::default());
    let ours = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(ByHarness(Some(
            THALAMUS_RUNNER_MODULE_ID,
        ))))),
        routes.clone(),
    );
    let target = ours
        .send_target("ses_head", Some("opencode2"))
        .await
        .unwrap();
    assert_eq!(target.reference().runner, THALAMUS_RUNNER_MODULE_ID);
    assert_eq!(target.reference().session, "ses_head");
    let pi = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(ByHarness(Some(
            PI_RUNNER_MODULE_ID,
        ))))),
        routes.clone(),
    );
    let target = pi.send_target("ses_head", Some("pi")).await.unwrap();
    assert_eq!(target.reference().runner, PI_RUNNER_MODULE_ID);
    for (recorded, runner) in [(None, json!(null)), (Some("elsewhere"), json!("elsewhere"))] {
        let sources = BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(ByHarness(recorded)))),
            routes.clone(),
        );
        let error = match sources.send_target("ses_head", Some("opencode2")).await {
            Err(error) => error,
            Ok(_) => panic!("{recorded:?}: a send path was opened"),
        };
        assert_eq!(error.code, "session_unknown");
        assert_eq!(error.detail, Some(json!({"runner": runner})));
    }
    assert_eq!(routes.0.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// An Entorhinal with no record of any session, as for a quick session, or
/// one whose lookups fail.
struct NoRecords {
    fails: bool,
}
#[async_trait]
impl Entorhinal for NoRecords {
    async fn request(&self, _: &str, _: Value) -> Result<Value, ReadError> {
        if self.fails {
            return Err(ReadError::new("provider_unavailable", "entorhinal is down"));
        }
        Ok(json!({"code":"not_found", "detail":null, "message":"no agent session"}))
    }
}

/// The routes opened, each as (runner, harness, whether it has a project
/// folder), on one fake route.
struct Opened(Mutex<Vec<(String, String, bool)>>, Arc<FakeRoute>);
#[async_trait]
impl BrocaRoutes for Opened {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        self.0.lock().unwrap().push((
            resolved.reference.runner.clone(),
            resolved.harness.clone(),
            !resolved.project_root.as_os_str().is_empty(),
        ));
        Ok(self.1.clone())
    }
    fn sender(&self, resolved: &Resolved) -> Option<Arc<dyn SendTarget>> {
        Some(Arc::new(NoCalls(resolved.reference.clone())))
    }
}

/// A session Entorhinal has no record of, because no agent owns it, is
/// opened on its runner with the harness the app named: Thalamus's main runner
/// for a Thalamus harness, which then decides from the session's plan. Its
/// send path opens too, and it has no project folder. A failed lookup is
/// never taken for no record.
#[tokio::test]
async fn an_unrecorded_session_of_another_harness_opens_on_thalamus() {
    let routes = Arc::new(Opened(Mutex::default(), FakeRoute::new()));
    let sources = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(NoRecords { fails: false }))),
        routes.clone(),
    );
    // Each stays open, and none is taken for another of the same name.
    let mut open = Vec::new();
    for (harness, runner) in [
        ("opencode2", THALAMUS_RUNNER_MODULE_ID),
        ("claude-code", THALAMUS_RUNNER_MODULE_ID),
        ("pi", THALAMUS_RUNNER_MODULE_ID),
        ("broca", BROCA_RUNNER_MODULE_ID),
    ] {
        let source = SourceResolver::resolve(&sources, "quick-1", Some(harness)).await;
        open.push(source.unwrap_or_else(|error| panic!("{harness}: {}", error.message)));
        assert_eq!(
            std::mem::take(&mut *routes.0.lock().unwrap()),
            vec![(runner.to_owned(), harness.to_owned(), false)],
            "{harness}"
        );
        let target = sources.send_target("quick-1", Some(harness)).await.unwrap();
        assert_eq!(target.reference().runner, runner, "{harness}");
        assert_eq!(
            SourceResolver::project_root(&sources, "quick-1", Some(harness))
                .await
                .unwrap(),
            None,
            "{harness}"
        );
    }
    let routes = Arc::new(Opened(Mutex::default(), FakeRoute::new()));
    let sources = BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(NoRecords { fails: true }))),
        routes.clone(),
    );
    for harness in ["opencode2", "broca"] {
        let error = match SourceResolver::resolve(&sources, "quick-1", Some(harness)).await {
            Err(error) => error,
            Ok(_) => panic!("{harness}: a failed lookup opened a source"),
        };
        assert_eq!(error.code, "provider_unavailable", "{harness}");
        assert!(sources.send_target("quick-1", Some(harness)).await.is_err());
    }
    assert!(routes.0.lock().unwrap().is_empty());
}

/// Runners behind a prefrontal that keeps a folder for the quick session
/// `quick-1` on OpenCode 2, and answers for no other.
struct WithFolder;
#[async_trait]
impl BrocaRoutes for WithFolder {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        unreachable!("folders only")
    }
    async fn quick_folder(
        &self,
        reference: &SessionRef,
        harness: &str,
    ) -> Result<Option<std::path::PathBuf>, ReadError> {
        assert_eq!(reference.runner, THALAMUS_RUNNER_MODULE_ID);
        let named = (reference.session.as_str(), harness) == ("quick-1", "opencode2");
        Ok(named.then(|| "/quick-sessions/quick-1".into()))
    }
}

/// A quick session's files may go into the folder prefrontal keeps for it.
/// Entorhinal's record comes first, and its failure is never taken for none.
#[tokio::test]
async fn a_quick_sessions_files_have_a_folder() {
    let sources = |fails| {
        let resolver = Resolver::new(Arc::new(NoRecords { fails }));
        BrocaSources::new(Arc::new(resolver), Arc::new(WithFolder))
    };
    let of = |sources: BrocaSources, session: &'static str| async move {
        SourceResolver::project_root(&sources, session, Some("opencode2")).await
    };
    assert_eq!(
        of(sources(false), "quick-1").await.unwrap(),
        Some("/quick-sessions/quick-1".into())
    );
    assert_eq!(of(sources(false), "dream-1").await.unwrap(), None);
    let failed = of(sources(true), "quick-1").await.unwrap_err();
    assert_eq!(failed.code, "provider_unavailable");
}

/// What prefrontal answers about a quick session's folder: a folder, that it
/// knows no such session, or something that may pass.
#[test]
fn prefrontals_answer_names_a_folder_or_none() {
    let refused = |code: &str| {
        let body = subc_protocol::ErrorBody::new(code, "no");
        super::quick_folder_of(Err(super::CallError::Module(body)))
    };
    let folder = crate::test_paths::absolute("/quick-sessions/a");
    let told = json!({"result": {"folder": folder, "project_id": "project_1"}});
    assert_eq!(
        super::quick_folder_of(Ok(told.to_string().into_bytes())).unwrap(),
        Some(folder.into())
    );
    assert_eq!(refused("session_unknown").unwrap(), None);
    assert_eq!(refused("unknown_method").unwrap(), None);
    assert_eq!(refused("busy").unwrap_err().code, "provider_unavailable");
    for unclear in [json!({"result": {}}), json!({"result": {"folder": "a"}})] {
        let read = super::quick_folder_of(Ok(unclear.to_string().into_bytes()));
        assert_eq!(read.unwrap_err().code, "provider_unavailable");
    }
}

/// Prefrontal's own recorded exchanges
/// (`tests/data/prefrontal-quick-session-folder-v1/`): this module asks as it
/// was asked there, and reads a project's folder, a session's own one, and no
/// such session.
#[test]
fn prefrontals_recorded_folders_are_read() {
    let recorded = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/prefrontal-quick-session-folder-v1/folder.json"
    ));
    let recorded: Vec<Value> = serde_json::from_str(recorded).unwrap();
    let mut read = Vec::new();
    for exchange in recorded {
        let params = &exchange["request"]["params"];
        let reference = SessionRef {
            runner: params["runner"].as_str().unwrap().into(),
            session: params["session"].as_str().unwrap().into(),
        };
        let harness = params["harness"].as_str().unwrap();
        assert_eq!(
            super::quick_folder_request(&reference, harness),
            exchange["request"]
        );
        let mut reply = exchange["reply"].clone();
        let answer = match exchange["frame"].as_str().unwrap() {
            "error" => Err(super::CallError::Module(
                serde_json::from_value(reply).unwrap(),
            )),
            _ => {
                // On Windows, a path is absolute only with a drive.
                let folder = reply["result"]["folder"].as_str().unwrap();
                reply["result"]["folder"] = json!(crate::test_paths::absolute(folder));
                Ok(reply.to_string().into_bytes())
            }
        };
        read.push(super::quick_folder_of(answer).unwrap());
    }
    let folder = |path: &str| Some(crate::test_paths::absolute(path).into());
    assert_eq!(
        read,
        [
            folder("/Projects/Second"),
            folder("/Example/worktrees/quick-sessions/qs_open-without-project"),
            None
        ]
    );
}

/// A runner that finds a session's name under more than one project refuses
/// it, and the app hears that the chat can't be found, not to wait and retry.
#[test]
fn an_ambiguous_session_name_is_refused_as_unknown() {
    assert_eq!(
        super::read_code(Some("session_address_ambiguous")),
        "session_unknown"
    );
    assert_eq!(
        super::read_code(Some("module_warming")),
        "provider_unavailable"
    );
    // A send to it gets a send's answer for no such session, never held for a
    // resend.
    let send = crate::app_reader::send::refused("session_address_ambiguous", "two roots", None);
    assert_eq!(send.code, "not_found");
}

/// A chat that isn't back from the backup says what it waits for, whether its
/// runner refuses the call or answers with a refusal. One that the backup
/// doesn't hold has a code of its own, since asking again brings nothing back.
#[test]
fn a_chat_that_comes_back_from_the_backup_says_what_it_waits_for() {
    let body = json!({"code": "session_restoring", "message": "For the person.",
        "detail": {"reason": "needs_folder", "folder": "/home/mara/notes"}});
    let told = json!({"cause": "session_restoring", "reason": "needs_folder",
        "path": "/home/mara/notes"});
    let call = CallError::Module(serde_json::from_value(body.clone()).unwrap());
    for error in [
        super::call_error("thalamus-harness", call),
        super::result(body).unwrap_err(),
    ] {
        assert_eq!(error.code, "provider_unavailable");
        assert_eq!(error.detail.as_ref(), Some(&told));
    }
    let missing = json!({"code": "session_not_backed_up", "message": "For the person."});
    let error = super::result(missing).unwrap_err();
    assert_eq!(error.code, "session_not_backed_up");
    assert!(error.detail.is_none());
}

/// An app never asks again for the name of a chat that went on with another
/// harness, so it hears that from an unknown chat's refusal.
#[test]
fn a_chat_that_left_is_told_from_an_unknown_one() {
    for (code, detail) in [
        ("session_left", Some(json!({"cause": "session_left"}))),
        ("session_unknown", None),
    ] {
        let body = json!({"code": code, "message": "For the person."});
        let call = CallError::Module(serde_json::from_value(body.clone()).unwrap());
        for error in [
            super::call_error("thalamus-harness", call),
            super::result(body).unwrap_err(),
        ] {
            assert_eq!(error.code, "session_unknown");
            assert_eq!(error.detail, detail);
        }
    }
}

struct Routes(Arc<FakeRoute>);
#[async_trait]
impl BrocaRoutes for Routes {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        assert_eq!(
            resolved.project_root,
            std::path::PathBuf::from(crate::test_paths::absolute("/workspace/resolved-project"))
        );
        assert_eq!(resolved.harness, "broca");
        assert_eq!(resolved.reference.session, "alfonso:s1");
        Ok(self.0.clone())
    }
}

/// The kept records of some calls, and the notices beside calls and messages,
/// which the chat list reads for its entries. No app asks for them by name.
pub(crate) const RECORDS: &str = "a test's read of call records";
pub(crate) const NOTICES: &str = "a test's read of notices";
pub(crate) const WAKES: &str = "a test's read of wake records";

impl AppReader {
    /// A request from no particular caller. One for a page of messages, records
    /// or notices is answered with what the chat list reads.
    pub(crate) async fn read(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        let names = |member: &str| -> Vec<String> {
            let names = params[member].as_array().into_iter().flatten();
            names.filter_map(Value::as_str).map(Into::into).collect()
        };
        if method == super::super::TRANSCRIPT_PAGE && params.get("messageOrdinal").is_none() {
            return page(self, &params).await;
        }
        if ![RECORDS, NOTICES, WAKES].contains(&method) {
            return self.read_as(None, method, params).await;
        }
        let of = self.session_reference(&params).await?;
        let (runner, session) = (&of.runner, &of.session);
        let views = self.notice_views();
        if method == RECORDS {
            let tool = self.tool_display.get().unwrap();
            return {
                let calls = names("callKeys").into_iter();
                let calls = calls.map(occipital_app_reader::tool_times::CallIdentity::named);
                tool.records(runner, session, calls.collect()).await
            };
        }
        let notices = self.notices.get().unwrap();
        let with_records = params["acceptNoticeRecords"] == true;
        if method == NOTICES {
            let calls = names("callKeys");
            let mut reply = notices.of_calls(runner, session, calls, views).await?;
            // The list names an entry by the send id, and draws the record.
            // A test sees the record only when it says it looks at it.
            let calls = reply["calls"].as_object_mut().unwrap().values_mut();
            for notice in calls.flat_map(|notices| notices.as_array_mut().unwrap()) {
                notice.as_object_mut().unwrap().remove("sendId");
                if !with_records {
                    notice.as_object_mut().unwrap().remove("noticeRecord");
                }
            }
            return Ok(reply);
        }
        let mids = names("messageIds");
        let mut reply = notices.wake_records(runner, session, mids, views).await?;
        if !with_records {
            reply.as_object_mut().unwrap().remove("notices");
        }
        Ok(reply)
    }
}

/// What the chat list makes of `frame` in a chat it just opened: what it does
/// next, and the entries it draws.
fn heard(frame: &Value) -> (Next, Value) {
    let mut live = Live::default();
    (live.take(frame, 0), json!(live.entries()))
}

/// Takes `frame`, and where the chat list would read the stored messages first,
/// goes on as it does after that read, with nothing new stored.
fn take(live: &mut Live, frame: &Value) -> Next {
    let next = live.take(frame, 0);
    if next == Next::Read {
        live.caught_up(0);
    }
    next
}

/// Each entry of the running step as the chat list draws it while `frames` come
/// in: every form it takes, in order.
fn played<'a>(live: &mut Live, frames: impl IntoIterator<Item = &'a Value>) -> Vec<Value> {
    let mut last: HashMap<String, Value> = HashMap::new();
    let mut forms = Vec::new();
    for frame in frames {
        take(live, frame);
        for entry in live.entries() {
            let form = json!(entry);
            if last.insert(entry.id, form.clone()).as_ref() != Some(&form) {
                forms.push(form);
            }
        }
    }
    forms
}

/// What a step written after the frame `started` says of its run: its entry's
/// content.
fn step_after(started: &Value) -> Value {
    let block = json!({"type": "block_started", "mid": "m1", "order": 0, "kind": "text"});
    let words = json!({"type": "text_delta", "mid": "m1", "order": 0, "delta": "Hi"});
    let frames = [
        started.clone(),
        json!({"kind": "display", "event": block}),
        json!({"kind": "display", "event": words}),
    ];
    let forms = played(&mut Live::default(), &frames);
    forms.last().unwrap()["content"].clone()
}

/// `frames` with a word of its step before each call that starts. Without
/// one, a call belongs to a message that is stored already, and the chat list
/// draws it there.
fn in_their_steps(frames: &[Value]) -> Vec<Value> {
    let mut all = Vec::new();
    for frame in frames {
        if frame["event"]["type"] == "tool_started" {
            let word = json!({"type": "text_delta", "mid": frame["event"]["mid"], "delta": "."});
            all.push(json!({"kind": "display", "event": word}));
        }
        all.push(frame.clone());
    }
    all
}

/// What a running call is once the recorded frame `end` ends it.
fn state_after(end: &Value) -> Value {
    let event = &end["event"];
    let (mid, id) = (&event["mid"], &event["tool_call_id"]);
    let frames = [
        json!({"kind": "display", "event": {"type": "block_started", "mid": mid, "order": 0,
            "kind": "tool_call", "tool_call_id": id, "name": "work"}}),
        json!({"kind": "control", "event": {"type": "tool_started", "mid": mid,
            "tool_call_id": id, "name": "work"}}),
        end.clone(),
    ];
    calls_drawn(&played(&mut Live::default(), &frames))[0]["state"].clone()
}

/// How far a call's `entry` is. One that ended well says nothing.
fn state_of(entry: &Value) -> &str {
    entry["state"].as_str().unwrap_or("done")
}

/// The content of each call of `forms` ([`played`]) as it is in the end, with
/// the call's `state`.
fn calls_drawn(forms: &[Value]) -> Vec<Value> {
    let mut calls: Vec<(&Value, Value)> = Vec::new();
    for entry in forms.iter().filter(|entry| entry["kind"] == "call") {
        let mut content = entry["content"].clone();
        content["state"] = json!(state_of(entry));
        match calls.iter_mut().find(|(id, _)| *id == &entry["id"]) {
            Some((_, last)) => *last = content,
            None => calls.push((&entry["id"], content)),
        }
    }
    calls.into_iter().map(|(_, content)| content).collect()
}

/// What of `forms` ([`played`]) is on screen in the end, in the order it first
/// came: `message kind text`, and for a call its tool and state.
fn drawn(forms: &[Value]) -> Vec<String> {
    let mut lines: Vec<(&Value, String)> = Vec::new();
    for entry in forms {
        let content = &entry["content"];
        let word = |value: &Value| value.as_str().unwrap_or("-").to_owned();
        let said = match entry["kind"].as_str().unwrap() {
            "call" => format!("{} {}", word(&content["tool"]), state_of(entry)),
            _ => word(&content["text"]),
        };
        let line = format!(
            "{} {} {said}",
            word(&entry["message"]),
            word(&entry["kind"])
        );
        match lines.iter_mut().find(|(id, _)| *id == &entry["id"]) {
            Some((_, last)) => *last = line,
            None => lines.push((&entry["id"], line)),
        }
    }
    lines.into_iter().map(|(_, line)| line).collect()
}

/// The chat list takes `frames` one after the other, and makes none of them out
/// as lost events but a runner's own word that some were.
fn stays_open<'a>(what: &str, frames: impl IntoIterator<Item = &'a Value>) {
    let mut live = Live::default();
    for (index, frame) in frames.into_iter().enumerate() {
        let lost = frame["event"]["type"] == "display_gap";
        let next = take(&mut live, frame);
        assert_eq!(next == Next::Follow, lost, "{what}:{index}");
    }
}

/// What the chat list says of the chat itself.
async fn chat_entry(app: &Arc<super::super::AppReader>) -> Value {
    let ask = json!({"session": "alfonso:s1", "harness": "broca", "count": 1});
    let read = super::super::chat_list::READ;
    let reply = super::super::tests::serve(app, read, &ask).await;
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    let entries = reply["result"]["entries"].as_array().unwrap().iter();
    let mut chat = entries.filter(|entry| entry["kind"] == "chat");
    chat.next().unwrap()["content"].clone()
}

/// The newest `limit` messages as `source` reads them for the chat list.
async fn newest(source: &BrocaSource, limit: u32) -> Result<HistoryPage, ReadError> {
    let head = source.head().await?;
    source.newest_from(&head, limit).await
}

/// What the chat list builds its entries from, in the shape of the reply for a
/// whole message: the newest `limit` messages (100 without one), or those
/// before `beforeOrdinal`, as rows under `messages`, and the session's facts
/// beside them. `reachedStart` says that nothing stands before the first.
pub(super) async fn page(app: &AppReader, params: &Value) -> Result<Value, ReadError> {
    let session = params["session"].as_str().unwrap_or("alfonso:s1");
    let source = app
        .resolver
        .list_source(session, params["harness"].as_str())
        .await?;
    let limit = params["limit"].as_u64().unwrap_or(100) as u32;
    let head = source.head().await?;
    let from = params["afterOrdinal"].as_u64();
    let placed = match (params["aroundMessageId"].as_str(), from) {
        (Some(mid), _) => source.around(mid, limit).await?,
        (None, Some(from)) => Some(source.after(from, limit).await?),
        (None, None) => None,
    };
    let read = match (placed, params["beforeOrdinal"].as_u64()) {
        (Some(placed), _) => placed.page,
        (None, Some(end)) => source.older_from(&head, end, limit).await?,
        (None, None) => source.newest_from(&head, limit).await?,
    };
    let mut reply = occipital_app_reader::details::described(&head);
    occipital_app_reader::source::accepts(&mut reply, &head);
    if let Some((activity, at)) = source.activity_now() {
        reply["activity"] = json!(activity);
        reply["activityAtMs"] = json!(at);
    }
    reply["harness"] = json!(source.harness());
    if !read.older {
        reply["reachedStart"] = json!(true);
    }
    app.sends.attach_queued(&mut reply, session).await;
    let rows = read.rows.iter().map(Row::value);
    reply["messages"] = Value::Array(rows.collect::<Result<_, _>>()?);
    Ok(reply)
}

fn serving(route: Arc<FakeRoute>) -> (Arc<BrocaSources>, Arc<super::super::AppReader>) {
    let sources = Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(Arc::new(Lookup))),
        Arc::new(Routes(route)),
    ));
    let app = Arc::new(super::super::AppReader::new(sources.clone()));
    (sources, app)
}

fn params() -> Value {
    json!({"session":"alfonso:s1", "harness":"broca", "limit":3})
}

struct GatedConnector {
    calls: AtomicUsize,
    block: AtomicBool,
    fail: AtomicBool,
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
    sources: Arc<BrocaSources>,
}
#[async_trait]
impl SourceConnector for GatedConnector {
    async fn connect(&self) -> Result<Arc<BrocaSources>, ReadError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.block.swap(false, Ordering::Relaxed) {
            self.started.notify_one();
            self.release.notified().await;
        }
        if self.fail.load(Ordering::Relaxed) {
            Err(ReadError::new("connect_failed", "daemon unavailable"))
        } else {
            Ok(self.sources.clone())
        }
    }
}

#[tokio::test]
async fn lazy_consumers_share_failed_attempts_retry_and_cache_success() {
    let (sources, _) = serving(FakeRoute::new());
    let connector = Arc::new(GatedConnector {
        calls: AtomicUsize::new(0),
        block: AtomicBool::new(true),
        fail: AtomicBool::new(true),
        started: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
        sources,
    });
    let lazy = Arc::new(LazyBrocaSources::new(connector.clone()));
    assert_eq!(connector.calls.load(Ordering::Relaxed), 0);
    let first = {
        let lazy = lazy.clone();
        tokio::spawn(async move { lazy.connected().await })
    };
    connector.started.notified().await;
    let second = {
        let lazy = lazy.clone();
        tokio::spawn(async move { lazy.connected().await })
    };
    tokio::task::yield_now().await;
    assert_eq!(connector.calls.load(Ordering::Relaxed), 1);
    connector.release.notify_one();
    assert_eq!(
        first.await.unwrap().err().unwrap().code,
        "provider_unavailable"
    );
    assert_eq!(
        second.await.unwrap().err().unwrap().code,
        "provider_unavailable"
    );
    assert_eq!(connector.calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        lazy.connected().await.err().unwrap().code,
        "provider_unavailable"
    );
    assert_eq!(connector.calls.load(Ordering::Relaxed), 2);
    connector.fail.store(false, Ordering::Relaxed);
    assert!(lazy
        .resolve("alfonso:s1", Some("broca"))
        .await
        .unwrap()
        .is_some());
    assert!(lazy
        .resolve("alfonso:s1", Some("broca"))
        .await
        .unwrap()
        .is_some());
    assert_eq!(connector.calls.load(Ordering::Relaxed), 3);
}

struct SerialLookup {
    denied: AtomicBool,
    block: AtomicBool,
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
    inflight: AtomicUsize,
    maximum: AtomicUsize,
}
#[async_trait]
impl Entorhinal for SerialLookup {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        let active = self.inflight.fetch_add(1, Ordering::Relaxed) + 1;
        self.maximum.fetch_max(active, Ordering::Relaxed);
        let denied = self.denied.load(Ordering::Relaxed);
        let mut reply = Lookup.request(method, params).await?;
        if self.block.swap(false, Ordering::Relaxed) {
            self.started.notify_one();
            self.release.notified().await;
        }
        if denied {
            reply["result"]["network"] = json!("no");
            reply["result"]["network_history"]
                .as_array_mut()
                .unwrap()
                .push(json!({"network":"no", "since_ms":710}));
        }
        self.inflight.fetch_sub(1, Ordering::Relaxed);
        Ok(reply)
    }
}

#[tokio::test]
async fn concurrent_refreshes_cannot_publish_an_older_network_policy_last() {
    let lookup = Arc::new(SerialLookup {
        denied: AtomicBool::new(false),
        block: AtomicBool::new(false),
        started: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
        inflight: AtomicUsize::new(0),
        maximum: AtomicUsize::new(0),
    });
    let sources = Arc::new(BrocaSources::new(
        Arc::new(Resolver::new(lookup.clone())),
        Arc::new(Routes(FakeRoute::new())),
    ));
    let source = sources.source(&resolved().reference).await.unwrap();
    lookup.block.store(true, Ordering::Relaxed);
    let first = {
        let source = source.clone();
        tokio::spawn(async move { source.head().await })
    };
    lookup.started.notified().await;
    lookup.denied.store(true, Ordering::Relaxed);
    let second = {
        let sources = sources.clone();
        tokio::spawn(async move { sources.source(&resolved().reference).await })
    };
    tokio::task::yield_now().await;
    lookup.release.notify_one();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(lookup.maximum.load(Ordering::Relaxed), 1);
    assert_eq!(source.network(), Network::No);
}

#[tokio::test]
async fn a_plain_read_starts_no_subscription() {
    let route = FakeRoute::new();
    let (_, app) = serving(route.clone());
    let read = json!({"session":"alfonso:s1", "messageOrdinal":20});
    app.read(super::super::TRANSCRIPT_PAGE, read).await.unwrap();
    assert_eq!(route.attaches.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn idle_activity_time_survives_source_rebuilds_and_advances_with_a_run() {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = json!({"run_id":"r1", "state":"completed"});
    let (sources, _) = serving(route.clone());
    for _ in 0..2 {
        let source = sources.source(&resolved().reference).await.unwrap();
        let weak = Arc::downgrade(&source);
        source.head().await.unwrap();
        assert_eq!(source.activity_now(), Some(("idle", 730)));
        drop(source);
        assert!(weak.upgrade().is_none());
    }
    *route.run_state.lock().unwrap() = json!({"run_id":"r2", "state":"active"});
    route.updated_at.store(740, Ordering::Relaxed);
    let source = sources.source(&resolved().reference).await.unwrap();
    source.head().await.unwrap();
    assert_eq!(source.activity_now(), Some(("busy", 740)));
    assert_eq!(route.attaches.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn a_written_head_without_its_required_update_time_is_malformed() {
    let route = FakeRoute::new();
    *route.run_state.lock().unwrap() = json!({"run_id":"r1", "state":"completed"});
    route.updated_at.store(u64::MAX, Ordering::Relaxed);
    let (sources, _) = serving(route.clone());
    let source = sources.source(&resolved().reference).await.unwrap();
    // updated_at is absent only before the session is written; a written
    // session cannot report a partial head without its durable update time.
    let error = source.head().await.unwrap_err();
    assert_eq!(error.code, "invalid_provider_reply");
    // The log then says which member the runner got wrong.
    assert!(
        error.message.contains("updated_at None"),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn when_a_message_was_written_reaches_its_row() {
    let route = FakeRoute::new();
    {
        let mut entries = route.entries.lock().unwrap();
        for entry in entries.iter_mut() {
            let entry = entry.as_object_mut().unwrap();
            let at = entry.remove("created_at_ms").unwrap();
            entry.insert("written_at".into(), at);
        }
        entries[2]["mid"] = json!("opaque-mid-not-ordinal-20");
        entries[0]["message"] = json!({"role":42});
    }
    let (_, app) = serving(route);
    let params = json!({"session":"alfonso:s1", "limit": 100});
    let page = page(&app, &params).await.unwrap();
    let rows = page["messages"].as_array().unwrap();
    assert_eq!(rows[0]["createdAtMs"], 699);
    assert_eq!(rows[0]["unreadable"], true);
    let row = rows
        .iter()
        .find(|row| row["messageId"] == "opaque-mid-not-ordinal-20");
    assert_eq!(row.unwrap()["createdAtMs"], 705);
    let whole = json!({"session":"alfonso:s1", "messageOrdinal":20});
    let whole = app
        .read(super::super::TRANSCRIPT_PAGE, whole)
        .await
        .unwrap();
    assert_eq!(whole["messages"][0]["createdAtMs"], 705);
}

struct MovingLookup(AtomicBool);
#[async_trait]
impl Entorhinal for MovingLookup {
    async fn request(&self, method: &str, params: Value) -> Result<Value, ReadError> {
        let mut reply = Lookup.request(method, params).await?;
        if self.0.load(Ordering::Relaxed) {
            reply["result"]["project_root"] =
                json!(crate::test_paths::absolute("/workspace/moved"));
        }
        Ok(reply)
    }
}
struct MovingRoutes(Arc<FakeRoute>, Mutex<Vec<std::path::PathBuf>>);
#[async_trait]
impl BrocaRoutes for MovingRoutes {
    async fn open(&self, resolved: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        self.1.lock().unwrap().push(resolved.project_root.clone());
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn a_moved_binding_is_read_through_a_new_source() {
    let route = FakeRoute::new();
    let lookup = Arc::new(MovingLookup(AtomicBool::new(false)));
    let routes = Arc::new(MovingRoutes(route.clone(), Mutex::new(Vec::new())));
    let sources = BrocaSources::new(Arc::new(Resolver::new(lookup.clone())), routes.clone());
    let old = sources.source(&resolved().reference).await.unwrap();
    lookup.0.store(true, Ordering::Relaxed);
    let new = sources.source(&resolved().reference).await.unwrap();
    assert!(!Arc::ptr_eq(&old, &new));
    // The old one refuses from now on; whoever holds it opens the chat again.
    assert_eq!(
        old.head().await.unwrap_err().code,
        "session_binding_changed"
    );
    new.head().await.unwrap();
    assert_eq!(
        *routes.1.lock().unwrap(),
        vec![
            std::path::PathBuf::from(crate::test_paths::absolute("/workspace/resolved-project")),
            std::path::PathBuf::from(crate::test_paths::absolute("/workspace/moved"))
        ]
    );
}

/// A runner listing the turn-scoped system form of runner contract 0.8.29
/// (`turn_system_cleared`), or a delivery mode no contract names yet, still
/// passes the describe check. Before 0.8.30 the check refused any mode it
/// didn't know, and the reader then treated the runner as describing
/// nothing: no media references, no notices and an unknown send grant for
/// all its chats.
#[test]
fn a_runner_listing_a_newer_delivery_mode_is_still_described() {
    let mut value = describe_with(&[
        "attachments",
        "transcript_reads",
        "media_refs",
        "delivery_order",
        "steer",
        "queue",
    ]);
    for modes in [
        json!(["turn_system_cleared", "tool_result", "steer", "idle_start"]),
        json!(["a_mode_from_a_later_contract", "steer", "idle_start"]),
    ] {
        value["delivery_order_modes"] = modes;
        let describe = check_describe(&value).unwrap();
        assert!(stored_media(Some(&describe)).0.is_some());
    }
}

mod account_waits_v2;
mod aft_notice_1120;
mod aft_read_side_samples;
mod app_readers_1112;
mod archived_samples;
mod basal_tool_views_samples;
mod basal_tool_views_v11_samples;
mod basal_tool_views_v12_samples;
mod bounded_reads;
mod broca_call_outcomes;
mod broca_reply_method_samples;
mod broca_waits_samples;
mod cache_write_split_1113;
mod call_pins;
mod calls;
mod carried_cards_samples;
mod catalog_withdrawn_samples;
mod changed_by;
mod chat_list_cases;
mod chat_list_outline;
pub(crate) mod chat_list_samples;
mod chat_list_world;
mod chat_not_readable_samples;
mod claude_code_pages;
mod claude_code_samples;
mod client_message_ids;
mod contract_0085_samples;
mod contract_0748_samples;
mod contract_0811_samples;
mod contract_0821_writer_samples;
mod contract_096_samples;
mod contract_097_samples;
mod contract_goldens;
mod contract_heads;
mod credit_window_1111;
mod describe_samples;
mod describe_step_events_samples;
mod display_cut_samples;
mod exact_read_samples;
mod files_samples;
mod fork_answer_1112;
mod harness_not_installed_samples;
mod head_cut_samples;
mod head_error_cause;
mod head_fallback_samples;
mod head_provider_code_1112;
mod head_selection_samples;
mod host_refused_samples;
mod imported_heads_1110;
mod input_cap_withdrawn_1116;
mod kept_parts;
mod limit_window_samples;
mod media_limit_error_1203;
mod model_fallback_1113;
mod moved_calls;
mod moved_chat_samples;
mod not_delivered_samples;
pub(crate) mod not_delivered_step2_1116;
mod notice_records_samples;
mod notice_writer_1107;
mod open_transient_1113;
mod plan_facts;
mod plexus_tool_views_samples;
mod plexus_tool_views_v21_samples;
mod plexus_tool_views_v23_samples;
mod plexus_tool_views_v2_samples;
mod provider_views_samples;
mod queued_sends_samples;
mod quick_session_samples;
mod read_cause_samples;
mod read_cut_samples;
mod read_cut_v2_samples;
mod read_moved_samples;
mod read_role_samples;
mod request_context;
mod request_context_samples;
mod restoring_samples;
mod run_awaits_1112;
mod run_provider_code_1113;
mod runner_0842_samples;
mod running_call_frames_1204;
mod sealed_history;
mod sealed_pairs;
mod send_awaits_samples;
mod send_held_samples;
mod send_ids_1110;
mod send_moved_samples;
mod send_promote_1116;
mod send_released_samples;
mod send_runner_moving_samples;
mod session_converting_1115;
mod signed_reasoning_cause_1112;
mod speaks_for_name_1109;
mod switch_calls;
mod temperature_0844_1112;
mod text_upload_1108;
mod thalamus_096_samples;
mod thalamus_harness_move_reverse_1203;
mod tool_output_samples;
mod tool_picture_samples;
mod tool_result_cut_samples;
mod tool_result_cut_v2_samples;
mod tool_summary_samples;
mod unreadable_samples;
mod upload_answers;
mod video_media_samples;
mod wake_notice_record_1126;
mod wake_records_samples;

/// The chat's activity follows the llm-runner role crate's `RunState`: a
/// running or paused run keeps it busy, every terminal state leaves it idle,
/// and a state the crate doesn't know says nothing.
#[test]
fn activity_follows_the_contracts_run_states() {
    for (state, activity) in [
        ("active", Some("busy")),
        ("paused", Some("busy")),
        ("completed", Some("idle")),
        ("max_steps", Some("idle")),
        ("budget_exhausted", Some("idle")),
        ("context_ceiling", Some("idle")),
        ("cancelled", Some("idle")),
        ("error", Some("idle")),
        ("interrupted", Some("idle")),
        ("future_state", None),
    ] {
        assert_eq!(activity_for(Some(state)), activity, "{state}");
    }
    assert_eq!(activity_for(None), None);
}
mod antigravity_notices;
mod antigravity_pictures;
mod antigravity_samples;
mod capacity_refusal_1125b;
mod capacity_wait_1122;
mod changed_harness_1226;
mod closing_word_samples;
mod history_intake_samples;
mod host_parity_wave1;
mod host_parity_wave3;
mod host_parts;
mod host_text_1123;
mod host_unknown_samples;
mod kept_ends_samples;
mod model_names_samples;
mod notice_keep_1122;
mod notices_samples;
mod opencode2_pages;
mod output_limit_1127;
mod part_keys;
mod persistent_reasoning_samples;
mod pi_display;
mod pi_pages;
mod pi_photo_1118;
mod pi_samples;
mod plan_notes_1124;
mod recorded_feeds;
mod relayed_samples;
mod reply_method_samples;
mod reply_tags_1112;
mod riding_point_apply_1208;
mod run_endings_samples;
#[path = "../../../../../occipital-app-reader/tests/fixtures/broca_0_7.rs"]
pub(crate) mod samples_0_7;
mod say_pending_samples;
mod say_picture_samples;
mod say_samples;
mod say_video_samples;
pub(crate) mod served_samples;
mod session_facts;
mod session_retention_1123;
mod simple_samples;
mod speaks_to_the_person;
mod spend_limit_samples;
mod steer_stored_samples;
mod switch_samples;
mod tag_read_history_describe;
mod tag_rows;
mod take_back_samples;
mod thalamus_live_join;
mod thalamus_pi_head_input_1205;
mod thalamus_reply_method_v1;
mod thalamus_retention_1127;
mod thalamus_retract_describe_1208;
mod thalamus_tool_errors_1216;
mod thalamus_tool_media_1129;
mod thalamus_tool_routes_1129;
mod tool_display_samples;
mod tool_error_code;
mod tool_live_samples;
mod tool_routes_1128;
mod tool_times_samples;
mod tool_versions_samples;
mod turn_end_stamp;
mod view_read_samples;

/// Serve capability refusals against the same chat and rows as the message-tool samples.
pub(crate) fn recovery_chat(
    oversized_plan: bool,
) -> (Arc<crate::app_reader::AppReader>, &'static str) {
    let (app, route) = say_samples::chat(true);
    if oversized_plan {
        *route.plan_view.guard() = Some(Err(ReadError::new(
            "too_large",
            "plan exceeds the runner's reply limit",
        )));
    } else {
        route.describe.guard().take();
    }
    (app, say_samples::SESSION)
}
