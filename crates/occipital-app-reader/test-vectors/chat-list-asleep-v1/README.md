# chat-list-asleep-v1

A message was accepted (`held: true`) while its runner couldn't take it. Then the
person put the Fonso to sleep. A sleeping Fonso gets nothing until it wakes, so the
message waits, however long that is, also when its runner is back. Each file is the
entry alone, as `session.chat_read` has it in `entries`.

| File | `content` | What happened |
|---|---|---|
| `asleep.json` | `awaits: {party: "person", reason: "agent_asleep", sinceMs}` and `held` | The runner is back, and the Fonso sleeps. `sinceMs` is when it was put to sleep. |
| `an-hour-later.json` | the same | It still sleeps. `held.untilMs` moved on: the 10 minutes in which a message is tried don't run while the Fonso sleeps, so an app counts nothing down. |
| `awake.json` | neither `awaits` nor `held` | It woke, and its runner took the message. |

The person can take the message back or change it all the time, as any other that
waits. A message sent to a Fonso that sleeps already is meant to wake it and doesn't
wait for that.

`rev`, `asOf` and `atMs` have fixed numbers here. `SHA256SUMS` covers every file but
this README.
