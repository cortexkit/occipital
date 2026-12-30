# Earlier spending is still being added up

Each file is an independent `session.chat_read` result. The test uses the
runner contract's `spending-unsettled.json` example and an invented chat.
It does not simulate a real outage or measure the time spent waiting.

- `paused.json`: the reply waits. `lastRun.awaits` names the start and deadline.
- `queued.json`: the message waits. Its `awaits` has the same 30-second window.
- `unsent.json`: the deadline passed before delivery. Only here can the person send the message again under a new id.
- `stored.json`: the same error after the message entered the chat. The stored row and delivery receipt are synthetic. Do not send it again.

None of these cases means that a spending limit was reached.
