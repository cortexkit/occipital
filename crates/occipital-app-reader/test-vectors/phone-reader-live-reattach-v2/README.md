# phone-reader-live-reattach-v2

This set replaces `phone-reader-live-reattach-v1`, which stays frozen. A message's `withdrawn` and `frozen` frames on the plain feed now name the message as `messageID`, as its text frames do: a model may reuse a call id in a later message, so `callId` alone can't say which message's text to withdraw. The ordered feed already named it. Only `04-watch-notice` changes; every other file is byte-identical to `phone-reader-live-reattach-v1`'s.

What `phone-reader-live-reattach-v1` said, still true:

What an app's display watch receives when the runner ends the chat's live
subscription mid-turn and Chat Views subscribes again in place. Third-Party
Harnesses ends a subscription this way, with a transient error ("subscription
source changed; reattach"), when a Claude Code host rewrites its newest
message during a turn. The watch stays open: it is never ended and never
needs reopening.

Each file is served through Chat Views' real request handling, so it is byte
for byte what an app receives. The runner is a stand-in whose plan gives the
agent prefrontal's `say`. The watch asks for `acceptToolFrames` and
`acceptMessageFrames`.

| File | What it shows |
| --- | --- |
| `01-session.display_watch.request.json` | The watch the app opens. |
| `02-watch-notice.json` | Its first notice, a baseline on the idle chat. |
| `03-watch-notice.json` | A run writes one `say` message whole, `call_sent`, whose call is answered, and begins a second, `call_open` ("Now the"). |
| `04-watch-notice.json` | The runner ends the subscription. On the same watch: a `display_gap`, where events may have been missed, then `call_open` withdrawn (`kind: "message"`, `withdrawn: true`). The message being written can't be trusted across the gap; the answered one isn't withdrawn. |
| `05-session.display_read-baseline` | A baseline read after the reopen still carries the answered `call_sent`, until its stored message shows it. |
| `06-watch-notice.json` | The new subscription's events reach the same watch: a `say` in the next message, `call_after`, with the run's rich UI stamp kept. |

Chat Views reopens a subscription the runner ends this way (a transient error
or a clean end) at most three times a minute. Past that, or when the reopen
fails, the watch ends as before, and the app opens it again from a baseline.
A runner that ends it for any other reason ends the watch at once.

A tool frame's `asOfMs` is fixed, so the bytes don't change from run to run.
`SHA256SUMS` covers every file but this README.
