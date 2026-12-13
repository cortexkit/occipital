# Peer message record, v1

What the apps receive for a reply an agent sent with `peer_send` that names only the message it answers (`reply_to_pmid`) and no `agent`. The page holds no row for the message it answers, so the call's input doesn't say who got the reply. The record does: prefrontal's record for the call names the agent as `toAgent`.

Served through Chat Views' handlers from a synthetic OpenCode 2 chat. The view is prefrontal's own `peer_send` view for pin `tp2:peer_send:fd7251a7…:1`, as Chat Views kept it from prefrontal. The record has the shape prefrontal writes. Every id is synthetic. The harness doesn't change any of this: a Model Runner chat's call joins its record the same way.

- `01-page`: the call, with `callKey` `ck_peer`, its `schemaPin`, and its input `{message, reply_to_pmid}` with no `agent`.
- `02-views`: prefrontal's view of the pin. Its `recordSchema` declares `messageId`, `state` and `toAgent`.
- `03-template-row`, `04-template-page`: the view's row and page templates by digest.
- `05-records`: `session.tool_records` for `ck_peer`. The record is at `result.calls.ck_peer.record`: `{"durationMs":281,"messageId":"pm_2222222222222222","outcome":"success","state":"sent","toAgent":"agent_a1a1a1a1a1a1a1a1"}`.

Nothing here is new on the wire: the record reaches the apps the way every tool record does.
