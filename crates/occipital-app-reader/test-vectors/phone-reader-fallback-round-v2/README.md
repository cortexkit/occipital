# phone-reader-fallback-round-v2

This set replaces `phone-reader-fallback-round-v1`, whose heads named a
`model` unrelated to the round. Here every head's `model` is the plan's model,
the one the round names as `requested`, as on a real chat: the idle round's
head names `anthropic/claude-opus-5`, as Model Runner's recorded head does,
and the probe round's names `example/requested`. Only `model` changed; the
rounds and every other member are v1's.

The fallback round in force on a chat, as Chat Views serves it to the apps,
so both can show that another model is answering in place of the plan's.
While a round is in force, `session.details`, the newest
`session.transcript_page` and each `session.transcript_watch` notice that
carries the session facts carry `fallback` at their top level, beside
`model`:

| Member | Meaning |
|---|---|
| `requested` | The plan's model, the one the chat asks for. |
| `answered` | The model answering now. |
| `sinceMs` | When the refusal that started the round was recorded (Unix-epoch milliseconds). |
| `until` | What ends the round: `idle` (the chat stays idle until `untilMs`), or `probe` (the next step tries the plan's model again). A value an app doesn't know means the round ends in a way it can't say; show the round and promise no time. |
| `untilMs` | The idle deadline, with `until: idle`. |
| `category` | The provider's refusal category, when it gave one, such as `cyber`. |
| `remainingReplies` | How many more replies the fallback model gives at most, when the runner knows. |

No `fallback` means no round is in force. The runner works the round out
each time the head is read, so an ended round never appears: the indicator
goes when `fallback` does. A new refusal can extend a round, so don't promise
a switch-back time from `untilMs`. A round that breaks the rules of the
runner contract (`cortexkit-role-llm-runner` 0.10.29 §4.3), such as an idle
round without its deadline or the same model twice, is left out, and the chat
still reads. Each reply the round answered carries its own
`modelFallback` note, as `phone-reader-fallback-reason-v2` shows.

`unchanged: true` answers carry no session facts, so `fallback` missing there
means nothing new. Every claim answer and every newest page that isn't
`unchanged` carries the facts read for that request.

The idle round is the one Model Runner recorded on a test daemon whose
stand-in provider refuses (`broca-head-fallback-v1`). Model Runner's rounds
always end on an idle clock. The probe round is the example that contract
gives for a runner that ends a round by trying the plan's model again.

| File | What it shows |
|---|---|
| `01-details-no-round` | `session.details` with no round: no `fallback`. |
| `02-details-idle-round` | The idle round on `session.details`. |
| `03-newest-page-idle-round` | The same round on the newest page. |
| `04-watch-idle-round` | The same round on a transcript watch's first notice. |
| `05-details-probe-round`, `06-newest-page-probe-round`, `07-watch-probe-round` | The probe round the same three ways. |
| `08-details-round-ended` | The round has ended: no `fallback`. |

Each `.request.json` is the request the app sent. `SHA256SUMS` lists every
other file.
