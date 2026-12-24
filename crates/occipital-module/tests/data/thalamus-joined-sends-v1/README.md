# Several sends in one stored message, and a reply's first name (v1)

Recorded on 24 December 2026 from the tree of Thalamus commit `cbd52f324b64992c8dc5da0890713c19d58ce848`
(its tests, on Linux), against `cortexkit-role-llm-runner` 0.10.67. Every word, id and account is made up.

| File | What it shows |
|---|---|
| `claude-code-framed-session-read.json` | Real Claude Code 2.1.357: two messages sent into a running turn, stored in one user message after a tool result. Each has the host's words around it (`host_frames`) and an item in `joined_sends` that covers exactly the person's words. |
| `claude-code-framed-session-history-display.json` | The same message as a display row, with the same list. |
| `claude-code-joined-session-read.json` | Two messages that waited for the turn's end, joined with a line feed into one text without a frame. From the gateway's test stand-in of Claude Code; the joined form is the real one. |
| `claude-code-joined-session-history-display.json` | The same as a display row. |
| `pi-live-name.json` | Real Pi 1.11.0: a reply's `message_started` with the name it streamed under, then the stored message on `session.read` and on `session.history`, both with that name as `live_id`. |

- `session.read` serves both facts only with `include_display_facts: true`.
- The sends in this set carry no `client_message_id`; an item has it when the app sent one.
- Without a place for every send, the list is left out and the message reads as its first sender's.
- A change of harness brings neither fact along yet. A move to another computer keeps `joined_sends`
  and loses `live_id`.
