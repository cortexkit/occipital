# phone-reader-send-awaits-v1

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

The runner's replies are Model Runner's recorded ones
(`occipital-module/tests/data/broca-send-awaits-v1/after/`). Every file is
what Chat Views' real request handling sends, byte for byte.

| File | What the app receives |
| --- | --- |
| `01-send-restarting.json` | The send's reply while Model Runner drains for a restart: accepted (`ok: true`) |
| `02-page-restarting.json` | The newest page: the send listed `queued` with `awaits` (`runner`, `runner_restart`, `sinceMs`, `deadlineMs`) |
| `03-page-started.json` | The newest page after the restarted runner started the run and named no wait: still `queued`, with no `awaits` |

Each `NN-*.request.json` beside a file is the request that produced it.
`SHA256SUMS` lists every file but this README. Checked by
`occipital-module/src/app_reader/broca/tests/send_awaits_samples.rs`.
