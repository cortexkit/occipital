# phone-reader-say-v5

This set replaces `phone-reader-say-v4`, which stays frozen. A `say` call still
running is now already a `message` part, marked `pending: true` and holding
only its text, at the call's place. v4 left it out of the row until it was
answered, which took the message off the screen whenever a runner stored the
step before its calls ran. Only `01-newest-page` and
`04-newest-page-plan-without-say` change, in `m7`.

What v4 said, still true:

This set replaced `phone-reader-say-v3`, which stays frozen. Chat Views no
longer draws a call named `say` as a message by the plan in force. It goes by
what each reply recorded when it was written, so an agent's messages stay
messages after its persona drops `say`, and a page never waits for the plan.

An agent's `say` calls as the apps get them. An agent given prefrontal's `say`
tool talks to the person through it, and each call's `text` is a message, drawn
as the agent's chat bubble rather than a tool card.

## When a call is a message

A runner declaring `reply_method` records with each reply how it was meant to
reach the person (runner contract §9.28), and the row carries it as
`replyMethod`: `"say"` or `"text"`, absent when unknown, as for every reply
written before runners recorded it. A call named `say` is prefrontal's `say`
when its row's method is `"say"`, or when prefrontal's message record for the
call exists, which only prefrontal's `say` writes. Then:

- **Answered without an error:** the call's tool part is replaced, at the same
  place in the row, by a `message` part.
- **Still running:** the call's tool part is replaced, at the same place, by a
  `message` part marked `pending: true` that holds only `text` (and the part's
  identity): no `level`, `key`, `done`, `replyTo` or `media` until it's
  answered, since the person hasn't got it yet. Its answer removes `pending`
  and adds the rest, in place.
- **Failed or unanswered:** it stays a tool card, so the full view shows why no
  message was sent.

Any other call named `say` is an ordinary tool card. A message isn't a tool
call of its row, so it's left out of `toolCalls` and `blockSummaries`.

## The `message` part

`{"type": "message", "partIndex", "partKey", "callId", "callKey"?, "text", "level"?, "key"?, "done"?, "pending"?}`

- `pending`: `true` while the call hasn't been answered, absent once it has.

- `text`: the call's whole `text`, never cut like tool arguments. It holds
  Markdown and the reply tags, drawn with the row's `richUi` stamp, as a reply's
  text is.
- `level`, `key`, `done`: as the call wrote them, each left out when it isn't a
  value `say` takes (`level` is `chat`, `info`, `attention` or `urgent`; `key` is
  at most 64 bytes; `done` counts only with a `key`).
- `callId` and `callKey`: the call's identity, so riding notices and the push
  that opens the chat at the message can find it.

The message the call answers, its verified quote and its media join this part
from prefrontal's record when there is one.

## `session.details`

With `messageTool: true`, the details name the tool the plan in force gives
the chat's agent, `messageTool: "say"`, and leave the member out otherwise.
The apps offer their Simple view only where it's present. It says nothing
about how older replies draw.

## Files

The chat: the person asks a question (`m1`); the agent reads a file and
answers by `say` (`m2`, results in `m3` and `m4`); a second `say` fails (`m5`,
`m6`); a third is still being written (`m7`).

- `01-newest-page`: the replies record the method `say`. `m2` carries
  `replyMethod: "say"` and ends with the `message` part, `m5` keeps its tool
  card, and `m7` has no parts.
- `02-exact-read`: the exact read of `m2`, with the same `message` part.
- `03-details`: `session.details` with `messageTool: true`, naming `say`.
- `04-newest-page-plan-without-say`: the same replies on a plan without `say`.
  Nothing changes: `m2` still ends with the `message` part.
- `05-details-without-say`: the details on that plan, with no `messageTool`.
- `06-newest-page-unknown-method`: the same chat from a runner that records no
  method, with no message records. Nothing says a call named `say` is
  prefrontal's, so every call is a tool card, `m7`'s still running.
- `07-newest-page-with-records` and `08-exact-read-with-records`: the chat with
  each call's key, from a runner that records no method, and prefrontal's
  records for two calls. The record alone makes each a message: the first
  carries a verified quote and media, and the second (`m8`) has no verified
  quote. `m5` failed and `m7` has no record yet, so both stay tool cards.

These replies come from Occipital's real handlers, fed these runner entries and
plans. Each `.json` file is the response body, `{"result": …}`, and each
`.request.json` file is the request. `SHA256SUMS` covers every file but this
README.
