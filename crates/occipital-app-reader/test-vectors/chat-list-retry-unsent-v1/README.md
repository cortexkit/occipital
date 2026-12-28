# Retry permission on a watch

Feed `opening.json` to `Held::opened`, then `changed.json` to `Held::noticed`. The sender loses permission to start a turn, so `retryUnsent` disappears. Revision numbers and times are normalized.
