# phone-reader-antigravity-v4

This set replaces `phone-reader-antigravity-v3`, which stays frozen. An
Antigravity call to a plan tool now has the same name on a page as on the live
feed. Antigravity stores each plan call under its MCP name
(`mcp_thalamus_echo`), and its live frames name the plan tool (`echo`). In v3,
the page used the stored name. Thalamus now names each plan call in its
`tool_times` item (`name: "echo"`, llm-runner 0.10.45 §4.2), and Chat Views
takes that name for the page's tool part and the row's `toolCalls`. A call to
the agent's own tools has no `name` and keeps its stored name. Nothing else
changed from v3, and an app needs nothing new.

The runner bodies are Thalamus's recording `thalamus-antigravity-tool-name-v1`
(copied byte for byte into `crates/occipital-module/tests/data/`), fed through
Chat Views' real handlers. It is a real Antigravity agent 1.6.1 chat with two
turns. Each turn calls the plan tool `echo`. The first call is answered, and
the second fails. The text is synthetic.

A call's key is `<step id>/<call id>`, such as `step-1/e968f8a5-…`. The tool
here is a stand-in, so no tool card exists for its `schemaPin`.

## Files

- `live-01-session.display_watch.request.json`, `live-02-watch-notice.json`,
  `live-03-watch-notice.json`: a watch while the two calls run, as in v3. The
  chat's live view is `plain`. Each call has a `running` frame with its
  `callKey`, `schemaPin` and `startedAtMs`, then an `answered` frame with
  `finishedAtMs` and `outputBytes`. The failed call's `answered` frame has
  `isError: true`. Its frames name the tool `echo`.
- `page.json`, `page.request.json`: the newest page after both turns. Each
  call's tool part has `tool: "echo"`, and each row's `toolCalls` names it
  `echo`, matching the live frames. Each call has `callKey`, `schemaPin`,
  `startedAtMs` and `finishedAtMs`, the same values as its live frames. The
  failed call has `isError: true`.

Each `.json` file is the response body, and each `.request.json` file is the
request. `@RING@` stands for the live view's ring id, which is new on every run.
`SHA256SUMS` covers every file but this README.
