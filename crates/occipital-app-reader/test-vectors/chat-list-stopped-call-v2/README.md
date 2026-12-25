# chat-list-stopped-call-v2

How each tool call of a chat ended, as the chat list tells it. `claude-code.json`: finished, failed, never run because of the step limit, and stopped by the person, recorded by Third-Party Harnesses from Claude Code. `model-runner.json`: three calls at once, one of which had ended when the person stopped the turn, recorded by Model Runner. Both have invented words and are played through the module's own list by `crates/occipital-app-reader/src/chat_list/tests.rs`.

Each has the answer that opens the watch (`opened`), each notice after it (`notices`), and what stands on the screen in the end (`screen`).

## The rule

- `state: "failed"` is a call that ran and answered with an error. Only that one counts as a failure.
- `state: "unanswered"` is a call that got no answer, and the content's `unanswered` says why: `cancelled` (the person stopped the turn), `not_executed` (it never ran), `denied`, `interrupted` (a restart cut it), or a word that comes later.
- The state is the same while the turn runs and once it's stored. `isError: true` can stand in the content of an `unanswered` call, since the runner stores an error for the model; the state decides.
- Model Runner before 0.4.288 says `interrupted` for a stopped call while the turn runs, and `cancelled` once it's stored.

Against `chat-list-stopped-call-v1`, `model-runner.json` is new; `claude-code.json` is the same file.
