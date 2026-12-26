# chat-list-vault-wait-v2

A message that waits because the credential vault of the Fonso's computer can't be reached, as the chat list tells it. Model Runner recorded its own answers with invented words; what stands here is the module's own answer to them. Written by `app_reader/broca/tests/send_awaits_samples.rs`. Versions are counted from 1 and every answer's `atMs` is the same.

`vault-wait.json` holds two answers of `session.chat_read` for one chat:

| Member | What happened |
| --- | --- |
| `waiting` | The message `c-first` is accepted. The runner tries again to reach the vault, and starts the turn as soon as it can. |
| `refused` | The vault didn't come back in time. The message was never given to a model. |

What an app reads from them:

- **While it waits,** the entry has the state `waiting`, and `awaits` says why: `reason` is `credential_vault_unavailable`, and at `deadlineMs` the runner gives up, five minutes after `sinceMs`.
- **Afterwards,** the entry has the state `refused` with the same code as `reason`, and no `awaits`. Sending the words again is a new message with a new id.
- **The chat's last run** has the code as `error.providerCode`, so a line about the chat can say the same.

New in this version: the entry `chat` names the tool the agent talks to the person through (`messageTool`). Nothing else changed.
