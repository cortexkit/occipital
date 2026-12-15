# phone-reader-send-awaits-v2

This set extends `phone-reader-send-awaits-v1`, which stays frozen. Files 01
to 03 are v1's bytes. Files 04 and 05 are new: the same wait on a Thalamus
chat while Thalamus swaps a harness server for an update. Thalamus also sends
it for a send held while Thalamus itself restarts.

A message waiting while its runner restarts, and what the chat's waiting list
says about it. While the runner holds a send and names what it waits on (the
runner contract's `send_awaits`), the send's entry in `queuedSends` carries
`awaits`, so an app can say why the message hasn't started a turn:

```json
"awaits": {"party": "runner", "reason": "runner_restart", "sinceMs": …, "deadlineMs": …}
```

`awaits` uses the same members as `lastRun.awaits`: `party` (who ends the
wait), `reason`, `sinceMs`, and when the runner names them `deadlineMs` (when
the runner gives up waiting), `nextMs`, `attempt`, `person` and `message`.
`party` and `reason` are open strings, so a value an app doesn't know passes as
written. Today's case is `party: "runner"`, `reason: "runner_restart"`: the
runner is restarting, for an update or not, and starts the message when it's
back. Only a `queued` entry carries `awaits`. It comes from the runner's latest
answer about the send: the send's own reply, then each status check. It goes
away as soon as an answer names no wait, while the entry itself stays `queued`
until the message is stored. A watch that carries `queuedSends` sends a notice
when it changes.

The runners' replies are their recorded ones: Model Runner's
(`occipital-module/tests/data/broca-send-awaits-v1/after/`) for 01 to 03, and
Thalamus's (`occipital-module/tests/data/thalamus-send-awaits-drain-v1/`) for
04 and 05. Every file is what Chat Views' real request handling sends, byte for
byte.

| File | What the app receives |
| --- | --- |
| `01-send-restarting.json` | The send's reply while Model Runner drains for a restart: accepted (`ok: true`) |
| `02-page-restarting.json` | The newest page: the send listed `queued` with `awaits` (`runner`, `runner_restart`, `sinceMs`, `deadlineMs`) |
| `03-page-started.json` | The newest page after the restarted runner started the run and named no wait: still `queued`, with no `awaits` |
| `04-send-updating-thalamus.json` | The send's reply on a Thalamus chat (harness `opencode2`) while Thalamus drains a harness server: accepted |
| `05-page-updating-thalamus.json` | The newest page: the send listed `queued` with `awaits` (`runner`, `runner_restart`); `deadlineMs` is the drain's bound plus 60 s for the new server to start |

Each `NN-*.request.json` beside a file is the request that produced it.
`SHA256SUMS` lists every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/send_awaits_samples.rs`.
