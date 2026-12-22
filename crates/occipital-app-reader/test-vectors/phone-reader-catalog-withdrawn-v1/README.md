# phone-reader-catalog-withdrawn-v1

What the apps receive in a chat while the computer's model list isn't trusted
(runner contract §14.8, code `catalog_withdrawn`). A runner takes model
settings from that list, so it starts nothing new until it can trust one.

The runner's answers are the contract's own examples
(`catalog-withdrawn.json`), and every reply is served through Chat Views' real
request handling, byte for byte what an app gets. Each `NN-*.request.json` is
the app's request, and `NN-*.json` beside it the reply.

## `cause` says which case it is

| `cause` | The case | What helps |
| --- | --- | --- |
| absent | The list is withdrawn now. | Waiting for a trusted list. |
| `trust_record_unreadable` | The list can't be checked, which isn't the same as untrusted. | Waiting; it usually repairs itself. |
| `model_list_refresh_failed` | The list is trusted again, but the runner couldn't read it yet. | The same message after a short wait. |
| `model_list_replaced` | The list is trusted, but it isn't the one the stopped reply began with. | A new message, at once. |

No other cause reaches an app with this code. `retryAfterMs` is always absent
beside it: nobody knows how long a withdrawal lasts, so the contract has the
runner name no time, and the app uses its own pause before it sends again. A
computer that never had a trusted list never gets this code.

## A message refused at once: `01` to `03`

`session.enqueue_user_message` is refused `runner_refused` with
`detail: {class: "transient", runnerCode: "catalog_withdrawn", cause?}`. The
message never ran and nothing was recorded, so an app keeps it and may send
it again under the same `clientMessageId`.

- `01-send-refused-withdrawn`: no `cause`.
- `02-send-refused-unreadable`
- `03-send-refused-refresh-failed`

## A message that was waiting: `04` and `05`

The runner had taken the message, and the list was withdrawn before its turn
came. The page lists it in `queuedSends` as `state: "unsent"`, with `reason`
and `runnerCode` both `catalog_withdrawn`, and `cause` when there is one. It
never ran, so its words may be sent again as a new message.

- `04-page-unsent-withdrawn`: no `cause`.
- `05-page-unsent-refresh-failed`

## A reply that stopped between two steps: `06` to `08`

`lastRun.state` is `error` and `lastRun.error` is
`{class: "transient", providerCode: "catalog_withdrawn", cause?}`. Earlier
steps ran, so never send the person's message again; a new message continues
the chat.

- `06-page-run-stopped-withdrawn`: no `cause`.
- `07-page-run-stopped-replaced`
- `08-page-run-stopped-unreadable`

A runner older than contract 0.10.54 sends no `cause` here, so a missing one
doesn't prove that the list is withdrawn: show the general sentence.

`SHA256SUMS` covers every file but this README.
