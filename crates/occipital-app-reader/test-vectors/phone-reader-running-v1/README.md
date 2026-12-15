# phone-reader-running-v1

The session's `running` fact: the newest tool call still running, so an app
can say what the agent is doing now. An app that sends `acceptRunning: true`
on `session.transcript_page`, `session.transcript_watch` or `session.details`
gets it beside `lastRun`:

```json
"running": {"callKey": "…", "tool": "bash", "pin": "tp2:bash:…:2", "startedAtMs": 1796901958469}
```

`pin` and `startedAtMs` are there when the runner named them. Chat Views adds
no words. The app takes them from the pin's view (its `summary`) and the
call's record, as it does for the call's row. A call of the agent's message
tool (`say`) is its message, never a running call.

Chat Views learns that a call runs only from the chat's live view, so the
fact is there only while an app watches the chat (a display watch or read
within the last minute). Without one, `running` is absent, which means
unknown, not idle. A transcript watch sends a notice when the fact changes,
as for any session fact. Without the opt-in, no reply carries it.

## Files

Model Runner's recorded `bash` turn (`broca-running-pinned-call-v1`), whose
call a stand-in shell provider holds. The app first opens the chat's live
view with a display read.

- `01-page-before-the-turn`: the page before the turn. No call runs.
- `02-watch-call-started`: the step is stored and its call goes to its tool.
  The transcript watch's notice carries `running`.
- `03-page-call-running`: a page while the call runs carries it.
- `04-page-without-opt-in`: the same page without `acceptRunning`. There is
  no `running`.
- `05-details-call-running`: `session.details` while the call runs carries
  it.
- `06-watch-run-ended`: the call ended and the run finished. The watch's
  notice has no `running`.
- `07-details-run-ended`: the details after the run. There is no `running`.

The watch's request is the same in 02 and 06.
