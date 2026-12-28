# chat-list-stop-all-v2

Whether an app may offer "Stop everything" (`session.stop_all`) in a chat: the
chat's own entry (`kind: "chat"`), as `session.chat_read` answers it, with
`content.sender.stopAll`.

- `offered.json`: `true`. The chat's harness can do it, and the session's plan lets
  the app stop a turn.
- `not-offered.json`: `false`. The harness can't do it. "Stop" still works.
- `not-allowed.json`: `false`, too. The harness can do it, but the plan doesn't let
  the app stop anything (`interrupt: false`).

Without the member, nobody knows: Chat Views is older than the member, or the
harness hasn't said yet what it can do. If the harness's capabilities change
while the chat is open, Chat Views sends the entry again.
