# Ordered chat feed, v9

This set replaces `phone-reader-ordered-v8`, which stays frozen. A message's `withdrawn` and `frozen` frames on the plain feed now name the message as `messageID`, as its text frames do: a model may reuse a call id in a later message, so `callId` alone can't say which message's text to withdraw. The ordered feed already named it. Only `plain-gap-03-watch-notice` changes; every other file is byte-identical to `phone-reader-ordered-v8`'s.

What `phone-reader-ordered-v8` said, still true:

This set replaces `phone-reader-ordered-v7`, which stays published unchanged. Every ordered watch notice and ordered `session.display_read` reply now names its live view's `mode` beside its `ring`:

- `"ordered"`: the frames described below.
- `"plain"`: the chat's runner doesn't order its blocks for this chat's harness (Antigravity today), so the notice carries the frames a reader of `acceptToolFrames` and `acceptMessageFrames` gets, without `block` frames or `order`, and the reply's words stream as they always did. Draw them as the plain feed. Each reply's stored row then replaces its live text as on the plain feed.

A ring keeps one mode for its life. A chat whose mode changes (its runner restarts with another declaration) gets a new live view on a new `ring`: a watch starts again from a baseline, and a cursored read naming the old ring is answered `windowExpired`. A reply that names no `mode`, from a Chat Views build before this one, is the ordered feed. A single unordered reply inside an ordered chat still waits for its stored row (the wait rule below).

New cases:

- `plain-*`: an Antigravity chat, whose runner doesn't order its blocks. The watch's notices say `mode: "plain"`. Its reasoning and words stream as `display` frames, and its call as `tool` frames, with no `order`.
- `antigravity-*`: recorded: a real Antigravity turn (Third-Party Harnesses' `thalamus-antigravity-plain-feed-v1.1`, Antigravity 1.5.29), whose runner doesn't order its blocks. Every notice says `mode: "plain"` and carries no `order`. The reply's first words stream under the step's `mid` (`step-1`). Its `echo` call runs and is answered under that `mid`, with the stored call's id and `callKey`. The final words stream under `step-3`. Each step's live words match its stored text, and each stored row is a finished step.
- `plain-gap-*`: a `display_gap` on a plain ring, on a chat whose agent talks through `say` (contract-shaped: a Model Runner chat served as if its runner didn't order its blocks). The gap drops the reply words shown so far; words after it stream as a fresh reply. The message being written gets `message` state `frozen: true`: keep the prefix you hold, which won't grow and isn't sent again, until its stored part replaces it. The running call is sent again after the gap. `plain-gap-baseline.json` is a read after the gap: the frozen message in `messages` with its text so far, the running call in `tools`, and no `blocks`.
- `plain-oversize-*`: a text frame too large for one notice on a plain ring is replaced by a numbered `windowExpired` notice with `mode: "plain"`, and the watch reads on after it (here to a call starting). A plain ring batches a reply's words into one frame, so words that came in the same batch are lost with it. Nothing else is sent for it: no `display_gap`, no replayed call, no frozen state. Treat it as a gap you make yourself, as on the ordered ring.
- `order`, `block` and `rekey` never appear on a plain ring, in frames or in baselines; treat one as a bug and read a fresh baseline.
- `mode-change-*`: the same chat once its runner restarted declaring ordering. The watch opened then starts from a baseline with `mode: "ordered"` on a new ring. `mode-change-cursor-plain-ring.json` is an ordered read with `sinceSeq` and the plain ring's identity (written `@PLAIN_RING@` in the request): it is answered `windowExpired`, `mode: "ordered"`.

The other cases are v7's, with `mode: "ordered"` added to each notice and read. What v7 changed since v6, still true: the OpenCode 2, Pi and Claude Code cases are recorded from Thalamus's released build (`thalamus-block-order-v1.4`), which declares `block_order` itself. Three races between independent events came out the other way from v6:

- `claude-code-*`: the call starts before the reply is stored (in v6, after). The frames the app gets are the same.
- `opencode2-unrepairable-*`: the tool reply is stored after the next reply has started and streamed its first words. The frames the app gets are the same.
- `claude-code-unrepairable-*`: the call starts before the reply is stored, so its frames carry the live `order` 2. In v6 it started after storage and its frames had no `order`. Keep v6 pinned beside v7, so both are replayed.

Pi's call also finished before its page was read, so the call in `pi-page.json` has `finishedAtMs`. Every file's ring identity is written `@RING@`, since a live view's ring is new on every run.

What v6 changed since v5, still true:

- A message block on a baseline names its call's `callKey` once the call has gone to its tool, so an app joins a message it reopens to whatever else names that call, such as a notice. Live `message` text frames carry `callKey` once it's known, as before.
- `say-sent-whole-03-watch-notice.json` now carries the `callKey` the runner sends on the call's start, and `say-sent-whole-baseline.json` is new: a baseline read while the step's next call runs, whose `say` block has its text and `callKey`.

What v5 changed since v4, still true:

- `say-sent-whole-*` is new: a runner that streams no argument pieces (OpenCode 2) sends a `say` call's whole arguments when the call goes to its tool. Chat Views then sends the message's text, and only its text, as one text frame at the `say` block's order, while the step's next call still runs and before the step is stored.
- The gap rule is spelled out. At a `display_gap`, drop every live block and keep the stored rows. Show nothing more live for a reply in flight until its stored row arrives, or a block announcement starts it afresh. A lost frame may be a delta to a block already on screen, or a reset, so the blocks shown before a gap are not kept. After every gap, Chat Views sends the running calls of stored messages again. Draw each one once, as an update matched by `messageID` and `callId`, never as a second card.

What the apps receive on the ordered feed (`acceptOrderedFrames: true`, with `acceptToolFrames` and `acceptMessageFrames`), served through Chat Views' handlers. Each block of a reply the runner orders (`block_order`, llm-runner 0.10.24) is placed by a `block` frame the moment it is announced, and its content carries its `order`. An app places every block by `messageID` and `order`, draws nothing for a block of kind `other`, and leaves holes (orders the stored row has no part for) empty. When the reply is stored, the app replaces each live block with the stored part of the same `messageID` and `order`. When the stored row's parts carry no `order`, the app replaces all of the message's live blocks with the row.

**Recorded cases** come from Model Runner's real `block_order` streams (copied unchanged into `occipital-module/tests/data/broca-block-order-v1.3/`), with synthetic ids:

- `anthropic-*`, `gemini-*`: a reply with reasoning (0), text (1) and a call (2), all announced before their content; the call runs once the step is stored. Then the next step's text block. `-page.json` is the stored page: each reply part carries the same `order`.
- `openai-responses-*`: an OpenAI Responses reply whose encrypted reasoning has a summary: it is announced as `reasoning` (0) and its summary streams there, as the stored row shows it.
- `openai-responses-no-summary-*`: the same reply with no summary: its reasoning is announced as a block of kind `other`, which apps don't draw, and the stored row has no part at order 0.
- `openai-chat-unordered-*`: Model Runner leaves OpenAI Chat replies unordered until it stores their pieces in arrival order, so the ordered feed shows nothing of the reply live (the wait rule). Only the call of the already stored message is shown, with no `order`. Its stored parts carry no `order`.
- `reset-*`: a reply announced with a call (0) and text (1); the call is dropped before storage, so the runner resets and announces the reply again from 0. After the `display_gap`, the app holds only text at order 0.
- `attach-*`: a watch attaching mid-step gets the runner's snapshot: reasoning (0), a block of kind `other` (1), text (2) and a call (3). `attach-baseline.json` is a `session.display_read` taken then, with no cursor: `blocks` lists each live block in order with its text so far.

**Recorded on OpenCode 2, Pi and Claude Code** (Thalamus's `thalamus-block-order-v1.4`, copied unchanged into `occipital-module/tests/data/thalamus-block-order-v1.4/`, synthetic tool and model). Each case is a watch, then `<case>-page.json`, the ordered `session.transcript_page` once the replies are stored:

- `opencode2-*`: an empty text block (0), text (1) and a call (2), then the next step's text. Each step is stored after its call ends, so the call frames come before the message is stored.
- `pi-*`: the same reply on Pi, streamed under `live-…`: its blocks carry the `live_id` until the `rekey` frame names the stored `mid`, and the call that runs after storage carries the `mid`. The page's `liveIDs` names the `live_id`, so the app joins the stored row to its live blocks whichever reaches it first.
- `claude-code-*`: the same reply on Claude Code. Its call starts before the reply is stored, and carries its `order` 2.
- `claude-code-after-rewrite-page.json`: the same Claude Code chat once its call returned and Claude Code rewrote the stored reply: its text and call keep orders 1 and 2, and no part has order 0.
- `opencode2-gap-*`, `pi-gap-*`, `claude-code-gap-*`: the live words were lost, so the ordered feed shows the `display_gap` and nothing more until the reply is stored. Its stored parts carry no `order`.
- `opencode2-unrepairable-*`, `pi-unrepairable-*`, `claude-code-unrepairable-*`: the reply's first block was announced as reasoning, but the host stored empty text there. The runner can't match the stored parts to the announced orders, so the stored row's parts carry no `order`. The call's frames name the stored message. On OpenCode 2 and Claude Code the call starts before storage and keeps its live `order` 2. On Pi it starts after storage, and the runner gives it no `order`. Either way, the app finds the call by `callId`. The session's next reply is ordered as usual. In `claude-code-unrepairable` that reply's live words are lost, and the call of the stored reply is sent again after the `display_gap`.
- `cursor-this-ring`, `cursor-other-ring`: an ordered `session.display_read` on the Pi chat, with `sinceSeq` and the ring of this live view, reads on. With another ring's identity, it is answered `windowExpired`.

**Contract-shaped cases** feed events shaped by the runner contract to a chat whose agent talks through `say`, for cases no recording holds yet:

- `say-before-streaming-call-*`: a `say` (0) whose text streams before and after the next call (1) is announced; the message stays above the call.
- `call-before-one-chunk-say-*`: a call (0) then a `say` (1) whose text arrives whole before the call starts; the message stays below the call's card.
- `five-blocks-*`: text, a call, a call, reasoning, text in one step. The two texts are separate blocks (0 and 4).
- `say-announced-as-call-*`: a call block announced before its tool is known becomes a `message` block at the same order when its first chunk names `say`; the call then fails, and the message is withdrawn at that order (the state frame names `messageID`, `callId` and `order`).
- `replayed-call-before-its-block-*`: a call frame replayed before its block's announcement waits for it.
- `gap-*`: frames were lost, so an announcement may be missing; the message shows nothing more live until it is stored.
- `say-sent-whole-*`: a `say` (0) and a call (1) are announced. The `say` call starts with its whole arguments and its call key, and is answered: its text arrives as one `message` frame at order 0, with `callKey`, before the step is stored, while the call at order 1 runs. `say-sent-whole-baseline.json` is a `session.display_read` with no cursor then: the `say` block carries its text and `callKey`.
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
