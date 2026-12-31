# chat-list-awaits-record-v1

A module's notices whose records come later than the notices themselves. The chat is made up; the record and its view are Code Tools' own, for a background command that ended.

`awaits-record.json` holds:

| Member | What it is |
| --- | --- |
| `notices` | The entries before their records came. The first rode a call's result, the second is a message of its own. Both have `awaitsRecord: true`. |
| `withTheirRecords` | The same two entries afterwards, with `noticeRecord` and without `awaitsRecord`. `id` and `place` are the same. |
| `withoutRecords` | Two older entries whose records never came, with `awaitsRecord: false`. |

## The rule

- `awaitsRecord: true` says that a record is on its way. An app draws the entry at once as it draws one with its record, with the same height and outside a group of calls, and doesn't show its `text`.
- The member goes when the record comes. If none came within about a minute, it becomes `false` and stays so, also when the chat is read anew later. The entry keeps its form, and opening it shows its `text`.
- Only notices of modules that promise a record for each one have the member (`notice-record-each/v1`). A notice without it stays as it is.
