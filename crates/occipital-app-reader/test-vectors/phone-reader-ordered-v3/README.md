# Ordered chat feed, v3

This set replaces `phone-reader-ordered-v2`, which stays published unchanged. What changed:

- Every ordered watch notice and ordered `session.display_read` reply carries `ring`, the identity of the ring its `seq` counts in. A cursored read sends it back as `sinceRing`; a cursor from another ring, such as one from before a restart, is answered `windowExpired`, and the app reads a baseline again. A watch always starts at a baseline, and starts again from one when the chat's live view is replaced. The set shows every `ring` as `@RING@`, since each live view's is new.
- A reply streamed under a runner-minted `live_id` (Pi) is renamed by a `rekey` frame (`liveID`, `messageID`) when the runner stores it, and every later frame about it carries the stored `mid`. An ordered transcript page or watch notice (`acceptOrderedFrames: true` on `session.transcript_page` and `session.transcript_watch`) carries a top-level `liveIDs` list naming the `live_id` of each of its rows that streamed under one, so the app joins a stored row to its live blocks whichever reaches it first.
- A block apps don't draw (hidden reasoning, a provider item) is announced with a `block` frame of kind `other`, so every order of a message has its frame: a message always begins at order 0, and orders come one by one.
- Cases recorded from Thalamus's real OpenCode 2 and Pi replies are new.


What the apps receive on the ordered feed (`acceptOrderedFrames: true`, with `acceptToolFrames` and `acceptMessageFrames`), served through Chat Views' handlers. Each block of a reply the runner orders (`block_order`, llm-runner 0.10.24) is placed by a `block` frame the moment it is announced, and its content carries its `order`. An app places every block by `messageID` and `order`, draws nothing for a block of kind `other`, leaves holes (orders the stored row has no part for) empty, and replaces a live block with the stored part of the same `messageID` and `order`.

**Recorded cases** come from Model Runner's real `block_order` streams (copied unchanged into `occipital-module/tests/data/broca-block-order-v1.1/`), with synthetic ids:

- `anthropic-*`, `gemini-*`: a reply with reasoning (0), text (1) and a call (2), all announced before their content; the call runs once the step is stored. Then the next step's text block. `-page.json` is the stored page: each reply part carries the same `order`.
- `openai-responses-*`: an OpenAI Responses reply whose encrypted reasoning has a summary: it is announced as `reasoning` (0) and its summary streams there, as the stored row shows it.
- `openai-responses-no-summary-*`: the same reply with no summary: its reasoning is announced as a block of kind `other`, which apps don't draw, and the stored row has no part at order 0.
- `openai-chat-unordered-*`: Model Runner leaves OpenAI Chat replies unordered until it stores their pieces in arrival order, so the ordered feed shows nothing of the reply live (the wait rule). Only the call of the already stored message is shown, with no `order`. Its stored parts carry no `order`.
- `reset-*`: a reply announced with a call (0) and text (1); the call is dropped before storage, so the runner resets and announces the reply again from 0. After the `display_gap`, the app holds only text at order 0.
- `attach-*`: a watch attaching mid-step gets the runner's snapshot: reasoning (0), a block of kind `other` (1), text (2) and a call (3). `attach-baseline.json` is a `session.display_read` taken then, with no cursor: `blocks` lists each live block in order with its text so far.

**Recorded on OpenCode 2 and Pi** (Thalamus's `thalamus-block-order-v1`, copied unchanged into `occipital-module/tests/data/thalamus-block-order-v1/`, synthetic tool and model):

- `opencode2-*`: an empty text block (0), text (1) and a call (2), then the next step's text. Each step is stored after its call ends, so the call frames come before the message is stored.
- `pi-*`: the same reply on Pi, streamed under `live-…`: its blocks carry the `live_id` until the `rekey` frame names the stored `mid`, and the call that runs after storage carries the `mid`.
- `pi-stored-*`: the same Pi stream, then an ordered `session.transcript_page` holding the stored row under Pi's `mid` (the row is Model Runner's recorded reply under that `mid`): `liveIDs` names the `live_id`. Replay it before and after the `pi-stored` notices to see both orders of arrival.
- `opencode2-gap-*`, `pi-gap-*`: the live words were lost, so the runner announces each block when it stores the reply; the stored row then fixes every place.
- `cursor-this-ring`, `cursor-other-ring`: an ordered `session.display_read` with `sinceSeq` and the ring of this live view reads on; with another ring's identity it is answered `windowExpired`.

**Contract-shaped cases** feed events shaped by the runner contract to a chat whose agent talks through `say`, for cases no recording holds yet:

- `say-before-streaming-call-*`: a `say` (0) whose text streams before and after the next call (1) is announced; the message stays above the call.
- `call-before-one-chunk-say-*`: a call (0) then a `say` (1) whose text arrives whole before the call starts; the message stays below the call's card.
- `five-blocks-*`: text, a call, a call, reasoning, text in one step. The two texts are separate blocks (0 and 4).
- `say-announced-as-call-*`: a call block announced before its tool is known becomes a `message` block at the same order when its first chunk names `say`; the call then fails, and the message is withdrawn at that order (the state frame names `messageID`, `callId` and `order`).
- `replayed-call-before-its-block-*`: a call frame replayed before its block's announcement waits for it.
- `gap-*`: frames were lost, so an announcement may be missing; the message shows nothing more live until it is stored.
- `oversize-*`: a text frame too large for one notice (about 192 KiB) is replaced by a numbered `windowExpired` notice (`seq` 3), and the watch reads on after it (block 1 at `seq` 4). Treat the notice as a `display_gap` for the messages live then, and keep the watch open.
- `oversize-baseline-*`: a watch opened while that text is still live finds its baseline too large too, so its first notice is the same numbered `windowExpired`. A reopened watch would get it again until the message is stored; keep the watch and wait for the stored row.

Claude Code is not in this set: its runner renumbers a stored reply after a call returns, which the contract forbids, and is being fixed. Model Runner's recorded cases come from `block-order-v1.1`; Model Runner is reworking its side, and the set is recorded again from its next recording before it is tagged.

| Files | What they show |
| --- | --- |
| `<case>-01-session.display_watch.request.json` | The watch request. |
| `<case>-NN-watch-notice.json` | Each notice the watch sent, in order. |
| `<case>-page.json` | `session.transcript_page` once the reply is stored. |
| `attach-baseline.json` | A `session.display_read` with no cursor on the ordered feed, mid-step. |
| `pi-stored-page.json` | An ordered `session.transcript_page` with `liveIDs`. |
| `cursor-*.json` | A cursored ordered `session.display_read`, with this ring and with another. |

`SHA256SUMS` lists every file but this README.
