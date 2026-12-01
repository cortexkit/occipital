# phone-reader-restart-resume-v1

A run that a runner restart cut, as the apps read it. Such a run no longer
ends `interrupted`. It pauses with reason `restart`, and once the runner is
back it sends the cut step again and continues by itself. Only the third cut
of one step ends it.

Each `NN-*.request.json` is the app's request and `NN-*.json` the reply bytes it
receives, served through Occipital's real handlers. The run state is Broca's
recorded `run.status` from `restart-resume-1201` (Broca's serve layer, a test
rig with a scripted provider), with the run's id `r1` added as `session.head`
names it. All values are synthetic.

| Files | Case |
|---|---|
| `01-details-paused`, `02-watch-paused` | The run is paused while its runner restarts. `01` is the chat's details; `02` is the notice a transcript watch sends for a claim on the newest page. |
| `03-details-restart-loop`, `04-watch-restart-loop` | The same step was cut three times in a row, so the run ended. |

## Paused for a restart

```json
{"awaits":{"party":"runner","reason":"restart","sinceMs":1796146292872},"reason":"restart","runId":"r1","state":"paused"}
```

`lastRun.reason` and `lastRun.awaits.reason` are both `restart`, and
`party: runner` says the run moves by itself. The wait has no `nextMs`: the
runner can't say when it will be back, so there is no countdown to show. Show
the restart line instead. When the runner is back, the run turns `active`
again with the same `runId`. A live view first gets a `display_reset`, which
clears the half-written reply, and then the re-sent step's words.

A person's message sent while the run is paused stays listed in
`queuedSends` as `queued` until it is stored. It is never listed as unsent.
Stop works on a paused run as on any run: `session.stop` answers `stopped`.

## Cut three times

```json
{"reason":"restart_loop","runId":"r1","state":"interrupted"}
```

The run ended `interrupted`. `restart_loop` is Broca's reason, not a provider
code the runner contract names, so `lastRun.error` is absent: word the ending
from `reason`.
