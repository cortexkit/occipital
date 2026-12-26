//! A chat whose older messages are sealed (llm-runner §9.31): its runner
//! serves them as closed rows, in Broca's shape, on pages of their own that end
//! at the border, and the newer ones in its harness's shape. The runner here is
//! made up after the contract's text: an OpenCode 2 chat of 30 messages, sealed
//! through 20.

use super::*;

const THROUGH: u64 = 20;
const COUNT: u64 = 30;

#[derive(Default)]
struct SealedChat {
    /// Why the sealed part can't be read, when it can't.
    unreadable: Mutex<Option<&'static str>>,
    /// The shape a page of closed rows names, `broca` when unset.
    shape: Mutex<Option<&'static str>>,
}

/// Message `ordinal` as its page serves it: the person's every tenth, and
/// otherwise a reply that read a file and says so.
fn entry(ordinal: u64) -> Value {
    let id = format!("call_{ordinal}");
    let person = ordinal % 10 == 1;
    let message = match (ordinal <= THROUGH, person) {
        (true, true) => json!({"role":"user", "content":[{"type":"text", "text":"Read it."}]}),
        (true, false) => json!({"role":"assistant", "content":[
            {"type":"tool_call", "tool_call_id":id, "tool_name":"read", "input":{"path":"a"}},
            {"type":"tool_result", "tool_call_id":id, "output":{"kind":"text", "text":"found"}},
            {"type":"text", "text":"Done."}]}),
        (false, true) => json!({"type":"user", "id":format!("m{ordinal}"), "text":"Read it.",
            "time":{"created":1}}),
        (false, false) => json!({"type":"assistant", "id":format!("m{ordinal}"),
            "time":{"created":1, "completed":2}, "content":[
            {"type":"tool", "id":id, "name":"read", "state":{"status":"completed",
                "input":{"path":"a"}, "content":[{"type":"text", "text":"found"}]}},
            {"type":"text", "text":"Done."}]}),
    };
    let mut entry = json!({"mid":format!("m{ordinal}"), "ordinal":ordinal,
        "written_at":1_780_000_000_000_u64 + ordinal, "message":message});
    if !person {
        entry["completed_at"] = json!(1_780_000_000_000_u64 + ordinal);
        entry["tool_times"] = json!([{"tool_call_id":id, "call_key":format!("key_{ordinal}")}]);
    }
    entry
}

/// The runner's refusal of a reader that doesn't ask for closed rows.
fn not_requested() -> ReadError {
    result(
        json!({"code":"sealed_history_not_requested", "message":"ask for closed rows",
        "detail":{"through":{"ordinal":THROUGH, "mid":"m20", "tag_checkpoint":9}}}),
    )
    .unwrap_err()
}

#[async_trait]
impl BrocaRoute for SealedChat {
    async fn read(&self, op: ReadOp, params: Value) -> Result<Value, ReadError> {
        match op {
            ReadOp::Head => Ok(json!({"first_ordinal":1, "last_ordinal":COUNT,
                "history_version":7, "incarnation":"inc-a", "updated_at":1_780_001_350_000_u64,
                "last_run_state":{"run_id":"run-1", "state":"finished"}})),
            ReadOp::Describe => {
                let mut describe =
                    describe_with(&["host_history", "read_display_facts", "sealed_history"]);
                describe["sealed_history"] =
                    json!({"store":"thalamus-harness", "reads":["thalamus-harness", "broca"]});
                Ok(describe)
            }
            ReadOp::History => {
                let mid = params["from_mid"].as_str().unwrap();
                let ordinal: u64 = mid[1..].parse().unwrap();
                let mut page = json!({"messages":[entry(ordinal)], "incarnation":"inc-a",
                    "history_version":7});
                if ordinal <= THROUGH {
                    if params["include_sealed"] != true {
                        return Err(not_requested());
                    }
                    page["row_shape"] = json!("broca");
                }
                Ok(page)
            }
            ReadOp::Read => {
                let from = params["from_ordinal"].as_u64().unwrap();
                let sealed = from <= THROUGH;
                if sealed && params["include_sealed"] != true {
                    return Err(not_requested());
                }
                let refused = *self.unreadable.lock().unwrap();
                if let (true, Some(reason)) = (sealed, refused) {
                    return result(json!({"code":"sealed_part_unreadable",
                        "message":"the part can't be opened",
                        "detail":{"through":{"ordinal":THROUGH, "mid":"m20", "tag_checkpoint":9},
                            "reason":reason}}));
                }
                let last = if sealed { THROUGH } else { COUNT };
                let end = (from + params["limit"].as_u64().unwrap()).min(last + 1);
                let messages: Vec<Value> = (from..end).map(entry).collect();
                let mut page = json!({"messages":messages, "incarnation":"inc-a",
                    "history_version":7, "next_from_ordinal":(end <= COUNT).then_some(end)});
                if sealed {
                    page["row_shape"] = json!(self.shape.lock().unwrap().unwrap_or("broca"));
                }
                Ok(page)
            }
            _ => panic!("unexpected read: {op:?}"),
        }
    }

    async fn subscribe(
        &self,
        _opt_ins: super::LiveOptIns,
    ) -> Result<Box<dyn EventStream>, ReadError> {
        panic!("a page read subscribed")
    }
}

struct Routes(Arc<SealedChat>);

#[async_trait]
impl BrocaRoutes for Routes {
    async fn open(&self, _: &Resolved) -> Result<Arc<dyn BrocaRoute>, ReadError> {
        Ok(self.0.clone())
    }
}

struct OnOpenCode;

#[async_trait]
impl Entorhinal for OnOpenCode {
    async fn request(&self, _method: &str, params: Value) -> Result<Value, ReadError> {
        Ok(
            json!({"result":{"agent_id":"agent-test", "ref_kind":"alfonso", "ref":"test-ref",
            "incarnation":"entorhinal-test", "ended_at_ms":null,
            "runner":THALAMUS_RUNNER_MODULE_ID, "session":params["session"], "harness":"opencode2",
            "project_root": crate::test_paths::absolute("/workspace/head"),
            "network":"unknown", "network_history":[]}}),
        )
    }
}

struct Chat {
    runner: Arc<SealedChat>,
    app: Arc<crate::app_reader::AppReader>,
}

impl Chat {
    fn new() -> Self {
        let runner = Arc::new(SealedChat::default());
        let sources = Arc::new(BrocaSources::new(
            Arc::new(Resolver::new(Arc::new(OnOpenCode))),
            Arc::new(Routes(runner.clone())),
        ));
        Self {
            app: Arc::new(crate::app_reader::AppReader::new(sources)),
            runner,
        }
    }

    async fn page(&self, extra: Value) -> Result<Value, ReadError> {
        let mut params = json!({"session":"ses_1", "harness":"opencode2", "limit":20});
        for (name, value) in extra.as_object().unwrap() {
            params[name] = value.clone();
        }
        self.app
            .read(crate::app_reader::TRANSCRIPT_PAGE, params)
            .await
    }
}

fn ordinals(page: &Value) -> Vec<u64> {
    page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["ordinal"].as_u64().unwrap())
        .collect()
}

/// One page can join sealed messages and messages in use. Each row is read in
/// its own page's shape, and both come out alike.
#[tokio::test]
async fn a_page_across_the_border_reads_each_side_in_its_own_shape() {
    let chat = Chat::new();
    let page = chat.page(json!({})).await.unwrap();
    assert_eq!(ordinals(&page), (11..=30).collect::<Vec<_>>());
    let row = |ordinal: usize| {
        let mut row = page["messages"][ordinal - 11].clone();
        assert_eq!(row["parts"][0]["callKey"], format!("key_{ordinal}"));
        for part in row["parts"].as_array_mut().unwrap() {
            for member in ["callKey", "callId", "partKey", "partIndex"] {
                part.as_object_mut().unwrap().remove(member);
            }
        }
        for member in [
            "messageId",
            "ordinal",
            "createdAtMs",
            "writtenAt",
            "completedAtMs",
            "toolCalls",
        ] {
            row.as_object_mut().unwrap().remove(member);
        }
        row
    };
    assert_eq!(row(20), row(22), "{page}");
    assert_eq!(page["messages"][0]["text"], "Read it.");
    assert_eq!(page["messages"][10]["text"], "Read it.");

    // An older page lies whole in the sealed part.
    let older = chat.page(json!({"beforeOrdinal":11})).await.unwrap();
    assert_eq!(ordinals(&older), (1..=10).collect::<Vec<_>>());
    assert!(older["nextBeforeOrdinal"].is_null(), "{older}");
}

/// While the sealed part can't be read, the chat opens with the messages after
/// it and says there is older history. Every read that needs a sealed message
/// is refused with the runner's reason, never answered with a gap.
#[tokio::test]
async fn a_chat_opens_after_a_sealed_part_that_cant_be_read() {
    let chat = Chat::new();
    *chat.runner.unreadable.lock().unwrap() = Some("key_unavailable");
    for view in [json!({}), json!({"view":"simple"})] {
        let page = chat.page(view.clone()).await.unwrap();
        assert_eq!(page["nextBeforeOrdinal"], 21, "{page}");
        assert!(ordinals(&page).iter().all(|at| *at > THROUGH), "{page}");
        let mut older = view;
        older["beforeOrdinal"] = json!(21);
        let refused = chat.page(older).await.unwrap_err();
        assert_eq!(refused.code, "provider_unavailable");
        assert_eq!(
            refused.detail,
            Some(json!({"cause":"key_unavailable", "sealedThrough":THROUGH}))
        );
    }
    let page = chat.page(json!({})).await.unwrap();
    assert_eq!(ordinals(&page), (21..=30).collect::<Vec<_>>());
    // Around a message in use, the page starts after the part.
    let around = chat
        .page(json!({"aroundMessageId":"m23", "limit":5}))
        .await
        .unwrap();
    assert_eq!(ordinals(&around), (21..=28).collect::<Vec<_>>());
    for needs_sealed in [
        json!({"aroundMessageId":"m18", "limit":5}),
        json!({"afterOrdinal":15}),
        json!({"messageOrdinal":18}),
    ] {
        let refused = chat.page(needs_sealed.clone()).await.unwrap_err();
        assert_eq!(refused.sealed_through(), Some(THROUGH), "{needs_sealed}");
    }

    // Once it can be read, the page back the app asks for again is served.
    *chat.runner.unreadable.lock().unwrap() = None;
    let page = chat.page(json!({})).await.unwrap();
    assert_eq!(ordinals(&page)[0], 11, "{page}");
    let older = json!({"view":"simple", "beforeOrdinal":21});
    let page = chat.page(older).await.unwrap();
    // The person's messages, and the answers that ended their turns. That the
    // last one did shows only in what stands below the page.
    assert_eq!(ordinals(&page), [1, 10, 11, 20], "{page}");
    assert!(page["nextBeforeOrdinal"].is_null(), "{page}");
}

/// The contract's own sample `name` of a page with sealed history.
fn contract(name: &str) -> Value {
    let (_, body) = cortexkit_role_llm_runner::vectors::sealed_history::FILES
        .iter()
        .find(|(file, _)| *file == name)
        .unwrap();
    serde_json::from_str(body).unwrap()
}

/// The contract's closed pages read in Broca's shape in an OpenCode 2 chat, with
/// the facts only a closed row carries.
#[test]
fn the_contracts_closed_pages_read() {
    let mut resolved = resolved();
    resolved.harness = "opencode2".into();
    let source = BrocaSource::new(resolved, FakeRoute::new());
    let rows = |name: &str| {
        let page = RawPage::read(contract(name)).unwrap();
        source.rows(&page.messages, false, &[]).unwrap()
    };
    let closed = rows("read-closed.json");
    assert_eq!(closed[0].display["text"], "What colors are available?");
    let file = rows("read-closed-file.json");
    assert_eq!(file[0].display["files"][0]["filename"], "colors.pdf");
    assert_eq!(file[0].display["files"][0]["byteCount"], 3);
    for name in ["read-at-border.json", "history-closed.json"] {
        let rows = rows(name);
        let reply = &rows.last().unwrap().display;
        assert_eq!(reply["completedAtMs"], 688, "{name}");
        let call = &reply["parts"][0];
        assert_eq!(call["tool"], "fixture_colors", "{name}");
        assert_eq!(call["callKey"], "fixture-call:1", "{name}");
        assert_eq!(call["providerExecuted"], true, "{name}");
    }
}

/// A row shape this build doesn't know is never read as another one.
#[tokio::test]
async fn an_unknown_row_shape_is_refused() {
    let chat = Chat::new();
    *chat.runner.shape.lock().unwrap() = Some("another");
    let refused = chat.page(json!({})).await.unwrap_err();
    assert_eq!(refused.code, "invalid_provider_reply", "{refused:?}");
}
