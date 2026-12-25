# chat-list-switched-v2

A chat that changed its harness and came back, as an app reads it on the chat list. Third-Party Harnesses recorded the chat with the real programs (OpenCode, then Claude Code, then OpenCode again), with invented words; the answers here are the module's own to those pages. Written by `app_reader/broca/tests/switch_calls.rs`. Versions are counted from 1 in each view, and the answers' own `atMs` is always the same.

| File | The chat |
| --- | --- |
| `1-before.json` | On OpenCode, before the switch. |
| `2-switched.json` | On Claude Code, after a turn there. The older messages come from the first harness's closed part. |
| `3-back.json` | On OpenCode again, after a turn there: 50 messages, over both switches. |

Each file has the two views, `full` and `simple`. A view is a list of `{params, answer}`: what the app asked of `session.chat_read`, and what it got, in this order:

1. the newest entries, which is also how a watch opens;
2. page after page before the place where the last one began, until an answer has a stretch without `from`, which is the chat's beginning;
3. the whole chat in one answer, to compare with;
4. a jump to its first entry (`around`), as an app asks that holds only the end.

An app that took 1 and 2 holds one unbroken run with the same entries as 3, each once. After 1 and 4 it holds two runs with something missing between them, or one if the chat is short.

Against `chat-list-switched-v1` one thing is new: a call that got no answer (`unanswered` in its content) has the state `unanswered`, where it was `failed`.
