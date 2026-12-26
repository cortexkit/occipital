# chat-list-holds-v1

A message that was accepted (`held: true`) and that its runner refuses for something
which the person, an account or the backup ends. It waits as long as that takes and
goes out by itself, without the 10 minutes that end any other kept message. Each file
is the entry alone, as `session.chat_read` has it in `entries`, an hour after the
message was written.

`content.awaits` says what it waits for: `reason` is the runner's code, `cause` what
the runner named, and `party` who ends it (`person` or `runner`).

| File | `awaits` | What it waits for |
|---|---|---|
| `from-the-backup.json` | `session_restoring`, `cause: "needs_folder"`, `path` | The chat comes back from the backup once the person names its folder. |
| `paused-for-a-sign-in.json` | `run_paused`, `cause: "auth_required"` | The Fonso's last reply is paused for a sign-in. |
| `paused-at-a-limit.json` | `run_paused`, `cause: "account_limit"` | The last reply is paused until the account may be used again. |
| `locked-vault.json` | `key_unavailable` | The Credential Vault is locked. |

`run_paused` comes with the causes `spend_limit` and `tool_held` as well, and
`session_restoring` with every reason that can pass. A cause that isn't named here
keeps the 10 minutes. `held.untilMs` is up to 30 days ahead and moves on while a message
waits, so an app shows no time from it. A message waits for a sleeping Fonso in the same way
(`chat-list-asleep-v1`).

`rev`, `asOf` and `atMs` have fixed numbers here. `SHA256SUMS` covers every file but
this README.
