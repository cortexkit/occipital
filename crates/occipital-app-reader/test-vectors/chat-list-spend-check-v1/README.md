# Waiting for a spending check

Each file is an independent `session.chat_read` result from an invented chat with a simulated runner. The wait begins at `1797940800000` milliseconds since the Unix epoch. This is not a reached limit and there is no approval card.

- `queued.json`: the new message `c-1` has `content.awaits` with a 60-second deadline.
- `paused.json`: the `chat` entry has `content.lastRun.awaits` without a deadline. Use its `sinceMs` to measure how long the check has taken.
- `bounded.json`: the caller asked to stop if the check cannot finish in 60 seconds. The paused run has a deadline.
