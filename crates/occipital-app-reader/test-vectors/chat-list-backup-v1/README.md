# chat-list-backup-v1

What the entry `chat` says in `content.backup` while this computer doesn't back the chat's new messages up. The data is made up: these are the module's own answers when a runner reports such a chat in the form its contract gives.

| File | What it is |
| --- | --- |
| `elsewhere.json` | Another computer has the chat's backup, for example after it took the chat over. |
| `stopped.json` | The backup was refused. Trying again doesn't help until a person or an update changes something. |
| `behind.json` | The runner goes on trying by itself, but nothing got through for 15 minutes. It has no `causes`. |

## The rule

- `state` can get more values. An app that doesn't know one still says that new messages aren't being backed up.
- `sinceMs` is when it began, and `causes` are the reasons. `message` in a cause is for a log; an app words the `code`.
- The member comes, changes and goes while a chat is open. Without it there is nothing to say, and an app never concludes that a backup exists.
