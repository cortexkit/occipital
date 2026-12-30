# A model change during a turn

Each file is an independent `session.chat_read` result for an invented chat.
The test uses the runner contract's `mid-run-model.json` examples for the
selected model and pending choice, and adds an effort-only example.

- `waiting.json`: blue still runs on the fast tier. Green starts next step.
- `failed.json`: the change failed. Blue continues and green waits for the next turn.
- `none.json`: green is selected and no change is pending.
- `effort.json`: green continues at low effort. High effort starts next turn.

The same facts are checked on `session.details`. These are not live provider requests.
