# chat-list-stopped-call-v1

How each tool call of a chat ended, as the chat list tells it: finished, failed, never run because of the step limit, and stopped by the person. Recorded by Third-Party Harnesses from Claude Code, with invented words, and played through the module's own list by `crates/occipital-app-reader/src/chat_list/tests.rs`.

`claude-code.json` has the answer that opens the watch (`opened`), each notice after it (`notices`), and what stands on the screen in the end (`screen`).

## The rule

- `state: "failed"` is a call that ran and answered with an error. Only that one counts as a failure.
- `state: "unanswered"` is a call that got no answer, and the content's `unanswered` says why: `cancelled` (the person stopped the turn), `not_executed` (it never ran), `denied`, `interrupted` (a restart cut it), or a word that comes later.
- The state is the same while the turn runs and once it's stored. `isError: true` can stand in the content of an `unanswered` call, since the runner stores an error for the model; the state decides.
- Model Runner before 0.4.288 says `interrupted` for a stopped call while the turn runs, and `cancelled` once it's stored.
