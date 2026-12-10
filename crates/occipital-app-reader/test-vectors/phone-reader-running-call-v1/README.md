# phone-reader-running-call-v1

A Model Runner agent's `bash` call while it runs and after it ends, as an
app's display watch and page reads see them. The call is pinned to its tool
version, as a real call of a tool from the agent's plan is.

## What the apps see

Model Runner stores a step when the model finishes it, before the step's calls
run. So the newest page read while a call runs holds the step with the call,
and the call has no `finishedAtMs`, `outputBytes` or result yet.

The call's running frame (`kind: "tool"`, `phase: "running"`) carries the same
`callId`, `callKey` and `schemaPin` as the stored tool part, and the call's
whole `input`, with `inputTruncatedFields` naming any field that was cut (none
here). An app can draw the call's page from that frame before the stored copy
arrives, and match the two by `callId` or `callKey`.

The answered frame carries `outputBytes`, and the stored part after the run has
the same `outputBytes` and its `finishedAtMs`.

A call held for an approval before it's dispatched is the one exception: its
running frame has no `callKey`, `schemaPin` or `input`, because Model Runner
has no call record yet. This set doesn't cover that case.

No frame gains a member. A watch notice has the same shape as a read reply.

## Where the files come from

Model Runner recorded the turn through its real serve loop, with a stand-in
shell provider that holds the call until the recorder releases it. The
recording is copied unchanged into
`crates/occipital-module/tests/data/broca-running-pinned-call-v1/`, which has
its own README and SHA256SUMS. These replies come from Occipital's real
handlers fed with that recording: its live frames in order, and the stored
messages and head as Model Runner answered them during the call and after the
run. The `.request.json` files are the requests. The test
`app_reader::broca::tests::running_call_samples::the_running_call_samples_are_what_the_reader_serves`
in `occipital-module` serves every request again and fails if a byte changes.
Tool frames carry a fixed `asOfMs`, so the bytes don't change from run to run.

## Cases

| Files | What it shows |
| --- | --- |
| `01-session.display_watch.request.json` | The watch: `acceptToolFrames: true`. |
| `02-watch-notice` | The watch opens before the turn. |
| `03-watch-notice` | The step's words, its `display_end`, then the call `example-tests` running, with `schemaPin`, `callKey` and `input`. |
| `04-page-step-stored-call-running` | The newest page while the call runs: the stored step holds the words and the call, with no result. |
| `05-session.display_read-baseline-call-running` | A read without a cursor while the call runs: the running call, with its `input`. |
| `06-watch-notice` | The call is answered (`outputBytes` 35), then the final step's words and the run's end. |
| `07-page-call-answered-run-ended` | The newest page after the run: the call with its finish time and size, its result row, and the final reply. |
