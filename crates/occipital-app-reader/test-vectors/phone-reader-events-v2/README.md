# phone-reader-events-v2

Version 1 with one list changed: in `pi-renames-a-live-step.jsonl` the pages
now name the live message that a stored one replaces (`liveIDs`). The other
fifteen lists are the same, byte for byte.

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
- **Two watches told of one thing at once** have the same `at`. Either may
  come first in reality; the lists put the one asked for first.
- **The person's own actions** (scrolling, another level of detail) aren't
  events here, except where they send a request.
- A list may begin with a watch, for a chat whose rows don't matter to it.

| List | What happens |
| --- | --- |
| `message-before-its-tools-end.jsonl` | A reply with a `say` message and four tools at once. The step is stored before its tools ran, so the stored copy holds the message as `pending`; the results come together, when the slowest tool ends. Rows and live words on two watches. As `phone-reader-say-pending-v1` |
| `each-tool-ends-by-itself.jsonl` | The same reply from a runner that records each tool's end at once: a card's end reaches the stored row while the slow tool still runs. As `phone-reader-call-outcomes-v1` |
| `pi-renames-a-live-step.jsonl` | A chat on the harness Pi: live words under a temporary id, which the stored message replaces, and tool calls that follow. The pages say in `liveIDs` which live message each stored one replaces. As `phone-reader-live-ids-v4` |
| `live-feed-reopened.jsonl` | The runner ends the live feed in the middle of a reply. The watch stays open: a gap, an unfinished message withdrawn, a sent one kept. As `phone-reader-live-reattach-v2` |
| `history-rewritten-during-a-claim.jsonl` | An app asks whether what it holds is still right while the chat is busy, once while its history is rewritten. As `phone-reader-claim-retry-v3` |
| `messages-wait-for-the-runner.jsonl` | Messages sent while the runner is away: held, listed as waiting, delivered, given up. As `phone-reader-send-held-v1` |

These have no other sample set (`event_cases.rs` writes them):

| List | What happens |
| --- | --- |
| `late-piece-of-an-old-watch.jsonl` | An app opens a new live watch while words of the old one are on their way. They arrive after the new request, and the new watch's first notice holds them, too |
| `chat-left-and-opened-again.jsonl` | The person leaves in the middle of a reply and comes back while it runs. The new watch's first notice holds everything so far and replaces the part the app kept |
| `runner-restarts-during-a-reply.jsonl` | **Model Runner** restarts, and with it the writing. Both watches end, a page fails, a message sent meanwhile is held. Then the runner is back: the unfinished words were never stored, the reply starts over under a new id, and the held message is delivered |
| `harness-writes-on-through-a-restart.jsonl` | The module that hosts **OpenCode** restarts, but OpenCode writes on. Both watches end; the next live watch gets the reply from its first word again, under the **same** id, and it is stored under that id |
| `fonso-switches-its-harness.jsonl` | The Fonso moves to another harness on the same computer while its chat is open. A message is refused with `session_moving`, both watches end, the old session answers `session_unknown`. Under the new session: the same messages with the same ids and numbers, another version, and the same message sent again under its own `clientMessageId` |
| `older-page-during-a-reply.jsonl` | The person scrolls up during a reply: the older page arrives between live words |
| `older-page-crosses-a-rewrite.jsonl` | An older page is asked for, then the history is rewritten. The watch brings the new rows first; the older page then fails with `observation_unstable`. The rows on screen stay |
| `older-page-overtaken.jsonl` | **One line of this list was moved by hand.** An older page was answered before the history was rewritten, but arrives after the new rows, as it can on the way to a phone. Its `version` is not the one the app now holds, so the app drops it |
| `newest-page-of-hidden-work.jsonl` | The newest pages hold only tool calls, which the simplest level hides. The app goes on to older pages until a message shows, and new rows that arrive meanwhile don't end that search |
| `call-id-used-again.jsonl` | Two replies with a call `call_0` each, as Gemini numbers them. Only the message and the call together name a call; each has a `callKey` of its own |

The tests that write the sets of the first table write its lists too, from the
same run, so the two can't differ (`served_samples.rs`). `SHA256SUMS` lists every file but
this README. All names, ids and texts are invented.
