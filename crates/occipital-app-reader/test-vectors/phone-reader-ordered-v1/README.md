# Ordered chat feed, v1

What the apps receive on the ordered feed (`acceptOrderedFrames: true`, with `acceptToolFrames` and `acceptMessageFrames`), served through Chat Views' handlers. Each block of a reply the runner orders (`block_order`, llm-runner 0.10.24) is placed by a `block` frame the moment it is announced, and its content carries its `order`. An app places every block by `messageID` and `order`, leaves holes empty, and replaces a live block with the stored part of the same `messageID` and `order`.

**Recorded cases** come from Model Runner's real `block_order` streams (copied unchanged into `occipital-module/tests/data/broca-block-order-v1/`), with synthetic ids:

- `anthropic-*`, `gemini-*`: a reply with reasoning (0), text (1) and a call (2), all announced before their content; the call runs once the step is stored. Then the next step's text block. `-page.json` is the stored page: each reply part carries the same `order`.
- `openai-chat-unordered-*`: Model Runner leaves OpenAI Chat replies unordered until the switch, so the ordered feed shows nothing of the reply live (the wait rule). Only the call of the already stored message is shown, with no `order`. Its stored parts carry no `order`.
- `reset-*`: a reply announced with a call (0) and text (1); the call is dropped before storage, so the runner resets and announces the reply again from 0. After the `display_gap`, the app holds only text at order 0.
- `attach-*`: a watch attaching mid-step gets the runner's snapshot: reasoning (0), a block apps don't draw (1, a hole), text (2) and a call (3). `attach-baseline.json` is a `session.display_read` taken then, with no cursor: `blocks` lists each live block in order with its text so far.

**Contract-shaped cases** feed events shaped by the runner contract to a chat whose agent talks through `say`, for cases no recording holds yet:

- `say-before-streaming-call-*`: a `say` (0) whose text streams before and after the next call (1) is announced; the message stays above the call.
- `call-before-one-chunk-say-*`: a call (0) then a `say` (1) whose text arrives whole before the call starts; the message stays below the call's card.
- `five-blocks-*`: text, a call, a call, reasoning, text in one step. The two texts are separate blocks (0 and 4).
- `say-announced-as-call-*`: a call block announced before its tool is known becomes a `message` block at the same order when its first chunk names `say`; the call then fails, and the message is withdrawn at that order.
- `replayed-call-before-its-block-*`: a call frame replayed before its block's announcement waits for it.
- `gap-*`: frames were lost, so an announcement may be missing; the message shows nothing more live until it is stored.

Model Runner's OpenAI Responses case is not in this set yet: its runner announces encrypted reasoning as a block apps don't draw, though a summary streams for it. It joins in the next version, with Thalamus's recordings.

| Files | What they show |
| --- | --- |
| `<case>-01-session.display_watch.request.json` | The watch request. |
| `<case>-NN-watch-notice.json` | Each notice the watch sent, in order. |
| `<case>-page.json` | `session.transcript_page` once the reply is stored. |
| `attach-baseline.json` | A `session.display_read` with no cursor on the ordered feed, mid-step. |

`SHA256SUMS` lists every file but this README.
