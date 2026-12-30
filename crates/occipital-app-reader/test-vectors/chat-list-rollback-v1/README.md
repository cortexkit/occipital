# Reading a chat after an undo

`tail.json` is a full list read after the runner lost support for sealed history. Messages 21 through 30 are readable. The chat entry's `olderUnavailable.sealedThrough` is inclusive. There is no older cursor at this boundary. Only `sealed_history_not_requested` calls for an update. `unknown.json` shows a different cause with no specific remedy.

`unavailable.json` is the error body when even the newest message is inaccessible. `reopened.json` is the first full read after the runner can read the older messages again. It has a different log and no `olderUnavailable`.

The synthetic runner in `sealed_history.rs` supplies the messages. Times and revisions of the answers are normalized. The tests separately replay the two runners' recorded refusals.
