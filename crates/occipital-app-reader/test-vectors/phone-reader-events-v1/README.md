# phone-reader-events-v1

Whole chats as lists of events: every request an app sends to Chat Views and
everything it receives, in order. The apps' shared chat rules replay them: the
events go in, and what the screen, the connection and the store should do comes
out. What should come out isn't here; it belongs to the rules.

One line is one event, a JSON object:

| Member | What it is |
| --- | --- |
| `at` | milliseconds since the list began |
| `stream` | which request the event belongs to: 1 for the first request of the list, 2 for the second, and so on. A watch keeps its number until it ends |
| `request` | the app sent this: `{method, params}` |
| `reply` | the one answer to a request |
| `notice` | the next thing a watch sent |
| `error` | the request or watch was refused or failed: `{code, message, …}`. Nothing follows on this stream |
| `end` | the watch ended by itself (`null`). Nothing follows on this stream |
| `cancel` | the app closed the watch (`null`). What was already on its way still arrives |

Each line has `at`, `stream` and exactly one of the others.

- **The order is what counts.** Events of two streams arrive in the order of
  the lines, and an app can't expect another one. The times come from a test
  with a clock of its own, which waits half a minute after some steps to be
  sure that nothing more comes; only their order and rough distance mean
  anything.
- **The person's own actions** (scrolling, another level of detail) aren't
  events here, except where they send a request.
- A list may begin with a watch, for a chat whose rows don't matter to it.

| List | What happens |
| --- | --- |
| `message-before-its-tools-end.jsonl` | A reply with a `say` message and four tools at once. The step is stored before its tools ran, so the stored copy holds the message as `pending`; the results come together, when the slowest tool ends. Rows and live words on two watches. As `phone-reader-say-pending-v1` |
| `each-tool-ends-by-itself.jsonl` | The same reply from a runner that records each tool's end at once: a card's end reaches the stored row while the slow tool still runs. As `phone-reader-call-outcomes-v1` |
| `pi-renames-a-live-step.jsonl` | A Pi chat: live words under a temporary id, which the stored message replaces, and tool calls that follow. As `phone-reader-live-ids-v3` |
| `live-feed-reopened.jsonl` | The runner ends the live feed in the middle of a reply. The watch stays open: a gap, an unfinished message withdrawn, a sent one kept. As `phone-reader-live-reattach-v2` |
| `history-rewritten-during-a-claim.jsonl` | An app asks whether what it holds is still right while the chat is busy, once while its history is rewritten. As `phone-reader-claim-retry-v3` |
| `messages-wait-for-the-runner.jsonl` | Messages sent while the runner is away: held, listed as waiting, delivered, given up. As `phone-reader-send-held-v1` |

The tests that write those sets write these lists too, from the same run, so
the two can't differ (`served_samples.rs`). `SHA256SUMS` lists every file but
this README. All names, ids and texts are invented.
