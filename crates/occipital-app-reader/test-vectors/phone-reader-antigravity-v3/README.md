# phone-reader-antigravity-v3

An Antigravity chat as Chat Views serves it once Thalamus declares `call_identity` for the `antigravity` harness. Since then, each Antigravity call reaches the apps like other hosts' calls: it has its key, its tool version and its start and finish times, on a page and on the live feed. Before, an Antigravity call had none of these. The phone couldn't say whether it finished or failed, and no tool card could join it. Nothing else changed from `phone-reader-antigravity-v2`. An app needs nothing new.

The runner bodies are Thalamus's recording `thalamus-antigravity-call-identity-v1` (copied byte for byte into `crates/occipital-module/tests/data/`), fed through Chat Views' real handlers. It is a real Antigravity agent 1.5.29 chat with two turns. Each turn calls the plan tool `echo`. The first call is answered, and the second fails. The text is synthetic.

A call's key is `<step id>/<call id>`, such as `step-1/e36ebbdc-…`. The tool here is a stand-in, so no tool card exists for its `schemaPin`.

## Files

- `live-01-session.display_watch.request.json`, `live-02-watch-notice.json`, `live-03-watch-notice.json`: a watch while the two calls run. The chat's live view is `plain` (Antigravity doesn't order its blocks). After the opening `display_gap`, each call has a `running` frame with its `callKey`, `schemaPin` and `startedAtMs`, and then an `answered` frame with `finishedAtMs` and `outputBytes`. The failed call's `answered` frame has `isError: true`. Before this change a failed Antigravity call had no end frame.
- `page.json`, `page.request.json`: the newest page after both turns. Each turn has four rows: the person's message, the model's words with its `echo` call, the tool step (no parts) and the final reply. Each call has `callKey`, `schemaPin`, `startedAtMs` and `finishedAtMs`, which are the same values as its live frames. The answered call has 14 output bytes, and the failed call has `isError: true` and 48 bytes.

Each `.json` file is the response body, and each `.request.json` file is the request. `@RING@` stands for the live view's ring id, which is new on every run. `SHA256SUMS` covers every file but this README.
