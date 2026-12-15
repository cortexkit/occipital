# phone-reader-ordered-declared-v2

Thalamus declaring `block_order` on all three hosts, as Chat Views serves it:
`phone-reader-ordered-declared-v1`'s ordered replies, recorded again, plus a
chat whose older reply came in as history. The pages are read with
`acceptOrderedFrames`.

The runner orders only what it announced live. A reply it took in as history
(adopted from another runner, or stored before it declared `block_order`)
carries no `part_orders`. Chat Views serves that reply's parts with no
`order`, and an app draws it as stored, with no live block to replace. A reply
announced live is served with each part's `order`, as in v1. One page can hold
both kinds.

The rows come from Thalamus's `thalamus-block-order-declared-v2.1`, recorded
on real OpenCode 2.5.1, Pi 1.10.0 and Claude Code 2.1.347. Every prompt and
reply is scripted.

## Files

- `01-opencode2-page`, `03-pi-page`, `05-claude-code-page`: each host's
  stored reply announced live: text, text and a tool call, with orders 0, 1
  and 2.
- `02-opencode2-history-page`, `04-pi-history-page`,
  `06-claude-code-history-page`: each host's chat with a reply taken in as
  history, then the person's message, then a reply announced live. The history
  reply's part has no `order`; the live reply's part has order 0. Pi's chat
  also stores a system row naming the recording's working folder, which Chat
  Views doesn't show, so its page has the same three rows.
