# `session.send_status` of a chat's first message: two more members in `baseline`

From Model Runner 0.4.307 on (not public yet), the answer of `session.send_status` about the message that created a chat carries the same `baseline` as the answer of `session.send` itself, also when
the same message is sent again. Until 0.4.306 two members were missing in `send_status` only:

- `baseline.cache`
- `baseline.session_capabilities`

Nothing else changes. Later messages, waiting ones and refused ones have no `baseline`, as before.

| File | What it is |
|---|---|
| `planned-before.json`, `planned-after.json` | a chat created with a plan, its first turn is running |
| `planless-before.json`, `planless-after.json` | a chat created without a plan |

Made by the test `send_status_matches_the_whole_repeat_reply_for_open_waiting_and_closed_sends` from the program's own replies; the names and the digest are synthetic.

**What to check:** does your reader of `session.send_status` take all four files, and does nothing in it compare the whole `baseline` of an earlier answer with a later one?
