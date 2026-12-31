# Retry permission on a watch

Feed `opening.json` to `Held::opened`, then `changed.json` to `Held::noticed`. The sender loses permission to start a turn, so `retryUnsent` changes from true to false. `older.json` is a separate synthetic opening with the field omitted as in older versions. Neither false nor absence authorizes a retry. Revision numbers and times are normalized.
