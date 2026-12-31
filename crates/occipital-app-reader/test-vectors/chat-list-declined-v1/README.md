# chat-list-declined-v1

What an app hears after the person answered a spending card with "Don't allow". The data is made up: these are the module's own answers when a runner reports such a turn or message in the form its contract gives.

| File | What it is |
| --- | --- |
| `declined-first.json` | `lastRun` of a turn that ended before any model request left the computer. `nothingRan: true` says so. |
| `declined-later.json` | `lastRun` of a turn that ended in the middle. `nothingRan` is absent: something ran, or the runner doesn't know. |
| `unsent.json` | The entry of a message that was waiting and was never delivered. |
| `refused.json` | The `detail` of a send that was refused at once. |

## The rule

- `detail.limit.reason: "declined"` says that the person didn't allow the cost. In a run's error, `detail.limit` also names the limit, with the members of `lastRun.spendLimit`. On a message it has only the reason.
- Any other reason, or none, isn't a no: the spending limit was reached, or couldn't be checked.
- Neither Chat Views nor an app sends such a message again by itself. The person can, as a new message.
- An app doesn't work out `nothingRan` from anything else.
