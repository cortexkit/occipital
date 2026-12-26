# chat-list-kept-ends-v1

A message that was accepted (`held: true`) while its runner couldn't take it, and
that ended undelivered. Before this set, its entry said `runner_unavailable`
whatever had held it up. Now it says what the last try met. Each file is the
entry alone, as `session.chat_read` has it in `entries`.

| File | `content` | What happened |
|---|---|---|
| `nobody-there.json` | `reason: "runner_unavailable"` | The runner wasn't there for 10 minutes. |
| `moving.json` | `reason: "session_moving"` | The Fonso was moving to another computer or changing its program, and the time ran out. |
| `restoring.json` | `reason: "runner_refused"`, `runnerCode`, `cause`, `retryAfterMs` | The runner was there, and refused the message in a way that can pass. `retryAfterMs` is what is left of the wait it named, counted from `endedAtMs`. |
| `folder-gone.json` | `reason: "runner_refused"`, `runnerCode`, `cause` | The runner refused it for good, so it ended at once. |

An app words each state itself and shows the message with its words, to send again
or to delete. The entry stays until then. When the person sends the same words and
files again under a new `clientMessageId`, this entry goes by itself.

`rev`, `asOf` and `atMs` have fixed numbers here. `SHA256SUMS` covers every file but
this README.
