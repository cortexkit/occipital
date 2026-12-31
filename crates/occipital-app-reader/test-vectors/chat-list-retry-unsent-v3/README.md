# Retry permission on a watch

Feed `opening.json` to `Held::opened`, then `changed.json` to `Held::noticed`. The sender loses permission to start a turn, so `retryUnsent` changes from true to false. `older.json` is a separate synthetic opening without the member, as it comes while the chat's runner can't check a retry, and from older versions. Only `true` permits `session.retry_unsent`; without the member an app may offer the words as a new message, and on `false` it offers nothing. Revision numbers and times are normalized.
