# Peer message record, v2

This set replaces `phone-reader-peer-send-record-v1`. The tool catalog changed
in place: a call's row now starts with a `ToolHeader` and holds at most one
block after it, and shows no time; a page cuts no text and holds at most one
`OpenItem`; five icon names for `ToolHeader`'s `icon` (`checklist`, `worker`,
`reader`, `stamp`, `memory`) and twelve page-only parts were added. So its
digest is now
`sha256:ec7d53365fa0d805076e5d8b4e73a09f62b9368395459a1c4ebbc2f44bec4296`, and
v1's (`sha256:fca1248f…`) is no longer accepted. Prefrontal's recorded row
already keeps the row rules, so the set keeps it as prefrontal re-declares it
on the new digest: only the template digests in `02-views` and the `catalog`
member of the templates in `03` and `04` change. Every other file is v1's
bytes.

What the apps receive for a reply an agent sent with `peer_send` that names only the message it answers (`reply_to_pmid`) and no `agent`. The page holds no row for the message it answers, so the call's input doesn't say who got the reply. The record does: prefrontal's record for the call names the agent as `toAgent`.

Served through Chat Views' handlers from a synthetic OpenCode 2 chat. The view is prefrontal's own `peer_send` view for pin `tp2:peer_send:fd7251a7…:1`, as Chat Views kept it from prefrontal. The record has the shape prefrontal writes. Every id is synthetic. The harness doesn't change any of this: a Model Runner chat's call joins its record the same way.

- `01-page`: the call, with `callKey` `ck_peer`, its `schemaPin`, and its input `{message, reply_to_pmid}` with no `agent`.
- `02-views`: prefrontal's view of the pin. Its `recordSchema` declares `messageId`, `state` and `toAgent`.
- `03-template-row`, `04-template-page`: the view's row and page templates by digest.
- `05-records`: `session.tool_records` for `ck_peer`. The record is at `result.calls.ck_peer.record`: `{"durationMs":281,"messageId":"pm_2222222222222222","outcome":"success","state":"sent","toAgent":"agent_a1a1a1a1a1a1a1a1"}`.

Nothing here is new on the wire: the record reaches the apps the way every tool record does.
