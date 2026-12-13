# Ordered chat feed, v4

This set replaces `phone-reader-ordered-v3`, which stays published unchanged. What changed:

- Claude Code is in the set. After its call returns, Claude Code rewrites the stored reply under the same `mid` without its empty first block. The rewritten reply keeps the orders the live view placed (1 and 2, with a hole at 0), so no block an app holds moves.
- A reply the runner can't give orders is stored with none. Its stored parts didn't match what was announced live, so the stored row has no part with an `order`. The app replaces all of that message's live blocks with the stored row and finds the row's call by `callId`. The session's next reply is ordered as usual.
- A reply whose live words were lost is stored with no orders too. The runner no longer announces its blocks at storage, so after the `display_gap` nothing more of it shows live.
- Every Thalamus case is served as its own harness (`opencode2`, `pi`, `claude-code`) and ends with the stored page. `pi-page.json` replaces v3's `pi-stored-*`: its `liveIDs` names the `live_id` Pi streamed the reply under.
- OpenCode 2's stored replies carry their `order` on every part. OpenCode 2 keeps a call and its result in one stored part, and Chat Views now counts that as one stored part when it checks the runner's orders. Before, it discarded OpenCode 2's orders, which no earlier set showed because none had an OpenCode 2 page.
- Model Runner's cases come from its `broca-block-order-v1.3` recording, which has the same frames and orders as v1.2 under new ids and times.

What the apps receive on the ordered feed (`acceptOrderedFrames: true`, with `acceptToolFrames` and `acceptMessageFrames`), served through Chat Views' handlers. Each block of a reply the runner orders (`block_order`, llm-runner 0.10.24) is placed by a `block` frame the moment it is announced, and its content carries its `order`. An app places every block by `messageID` and `order`, draws nothing for a block of kind `other`, and leaves holes (orders the stored row has no part for) empty. When the reply is stored, the app replaces each live block with the stored part of the same `messageID` and `order`. When the stored row's parts carry no `order`, the app replaces all of the message's live blocks with the row.

**Recorded cases** come from Model Runner's real `block_order` streams (copied unchanged into `occipital-module/tests/data/broca-block-order-v1.3/`), with synthetic ids:

- `anthropic-*`, `gemini-*`: a reply with reasoning (0), text (1) and a call (2), all announced before their content; the call runs once the step is stored. Then the next step's text block. `-page.json` is the stored page: each reply part carries the same `order`.
- `openai-responses-*`: an OpenAI Responses reply whose encrypted reasoning has a summary: it is announced as `reasoning` (0) and its summary streams there, as the stored row shows it.
- `openai-responses-no-summary-*`: the same reply with no summary: its reasoning is announced as a block of kind `other`, which apps don't draw, and the stored row has no part at order 0.
- `openai-chat-unordered-*`: Model Runner leaves OpenAI Chat replies unordered until it stores their pieces in arrival order, so the ordered feed shows nothing of the reply live (the wait rule). Only the call of the already stored message is shown, with no `order`. Its stored parts carry no `order`.
- `reset-*`: a reply announced with a call (0) and text (1); the call is dropped before storage, so the runner resets and announces the reply again from 0. After the `display_gap`, the app holds only text at order 0.
- `attach-*`: a watch attaching mid-step gets the runner's snapshot: reasoning (0), a block of kind `other` (1), text (2) and a call (3). `attach-baseline.json` is a `session.display_read` taken then, with no cursor: `blocks` lists each live block in order with its text so far.

**Recorded on OpenCode 2, Pi and Claude Code** (Thalamus's `thalamus-block-order-v1.3`, copied unchanged into `occipital-module/tests/data/thalamus-block-order-v1.3/`, synthetic tool and model). Each case is a watch, then `<case>-page.json`, the ordered `session.transcript_page` once the replies are stored:

- `opencode2-*`: an empty text block (0), text (1) and a call (2), then the next step's text. Each step is stored after its call ends, so the call frames come before the message is stored.
- `pi-*`: the same reply on Pi, streamed under `live-…`: its blocks carry the `live_id` until the `rekey` frame names the stored `mid`, and the call that runs after storage carries the `mid`. The page's `liveIDs` names the `live_id`, so the app joins the stored row to its live blocks whichever reaches it first.
- `claude-code-*`: the same reply on Claude Code. Its call starts while the runner stores the reply, and carries its `order` 2.
- `claude-code-after-rewrite-page.json`: the same Claude Code chat once its call returned and Claude Code rewrote the stored reply: its text and call keep orders 1 and 2, and no part has order 0.
- `opencode2-gap-*`, `pi-gap-*`, `claude-code-gap-*`: the live words were lost, so the ordered feed shows the `display_gap` and nothing more until the reply is stored. Its stored parts carry no `order`.
- `opencode2-unrepairable-*`, `pi-unrepairable-*`, `claude-code-unrepairable-*`: the reply's first block was announced as reasoning, but the host stored empty text there. The runner can't match the stored parts to the announced orders, so the stored row's parts carry no `order`. The call's frames name the stored message. On OpenCode 2 the call starts before storage and keeps its live `order` 2. On Pi and Claude Code it starts after storage, and the runner gives it no `order`. Either way, the app finds the call by `callId`. The session's next reply is ordered as usual. In `claude-code-unrepairable` that reply's live words are lost, and the call of the stored reply is sent again after the `display_gap`.
- `cursor-this-ring`, `cursor-other-ring`: an ordered `session.display_read` on the Pi chat, with `sinceSeq` and the ring of this live view, reads on. With another ring's identity, it is answered `windowExpired`.

**Contract-shaped cases** feed events shaped by the runner contract to a chat whose agent talks through `say`, for cases no recording holds yet:

- `say-before-streaming-call-*`: a `say` (0) whose text streams before and after the next call (1) is announced; the message stays above the call.
- `call-before-one-chunk-say-*`: a call (0) then a `say` (1) whose text arrives whole before the call starts; the message stays below the call's card.
- `five-blocks-*`: text, a call, a call, reasoning, text in one step. The two texts are separate blocks (0 and 4).
- `say-announced-as-call-*`: a call block announced before its tool is known becomes a `message` block at the same order when its first chunk names `say`; the call then fails, and the message is withdrawn at that order (the state frame names `messageID`, `callId` and `order`).
- `replayed-call-before-its-block-*`: a call frame replayed before its block's announcement waits for it.
- `gap-*`: frames were lost, so an announcement may be missing; the message shows nothing more live until it is stored.
- `oversize-*`: a text frame too large for one notice (about 192 KiB) is replaced by a numbered `windowExpired` notice (`seq` 3), and the watch reads on after it (block 1 at `seq` 4). Treat the notice as a `display_gap` for the messages live then, and keep the watch open.
- `oversize-baseline-*`: a watch opened while that text is still live finds its baseline too large too, so its first notice is the same numbered `windowExpired`. A reopened watch would get it again until the message is stored; keep the watch and wait for the stored row.

| Files | What they show |
| --- | --- |
| `<case>-01-session.display_watch.request.json` | The watch request. |
| `<case>-NN-watch-notice.json` | Each notice the watch sent, in order. |
| `<case>-page.json` | The ordered `session.transcript_page` once the reply is stored. |
| `attach-baseline.json` | A `session.display_read` with no cursor on the ordered feed, mid-step. |
| `cursor-*.json` | A cursored ordered `session.display_read`, with this ring and with another. |

`SHA256SUMS` lists every file but this README.
