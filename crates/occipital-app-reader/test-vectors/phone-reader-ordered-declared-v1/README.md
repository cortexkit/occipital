# phone-reader-ordered-declared-v1

Third-Party Harnesses declaring `block_order` on all three of its hosts,
OpenCode 2.5.1, Pi 1.10.0 and Claude Code 2.1.346, as Chat Views serves a
stored ordered reply from each. The runner's recordings were made on the build
that turns ordering on, without the test-only switch that earlier recordings
used (`thalamus-block-order-declared-v1`).

Chat Views asks a runner for the ordered feed only when its `role.describe`
declares `block_order`, and here each host's recorded `role.describe` is the
one Chat Views reads. Each page is the newest page with `acceptOrderedFrames:
true`. Its one reply holds two text parts and a tool call, and every part
carries the `order` the runner gave it: 0, 1 and 2, the order the blocks were
announced live. An app replaces each live block with the stored part of the
same `messageID` and `order`.

These replies carry no `richUi`: the recorded session was not stamped. A
stamped reply carries it on the row as in `phone-reader-head-rich-v4`. None of
these rows streamed under a live id, so no page carries `liveIDs`. The live
feed from the same three hosts, with baselines, stored replies beside the
frames and Pi's `rekey`, is in `phone-reader-ordered-v6`.

| File | What it shows |
|---|---|
| `01-opencode2-page` | OpenCode 2's stored reply, parts ordered 0, 1, 2. |
| `02-pi-page` | Pi's stored reply, under its stored `mid`. |
| `03-claude-code-page` | Claude Code's stored reply. |

Each `.request.json` is the request the app sent. `SHA256SUMS` lists every
other file.
