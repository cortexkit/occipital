# The first known account reset

Each case uses `pool-reset.json` from runner contract 0.10.103. `direct` is the send refusal. `waiting` and `ended` are normalized chat reads, each with a message and the chat's current run. In `first_known_reset`, the first known reset is five minutes away, the runner checks again after five seconds, and the account that failed resets the next day. Only the last of these appears as `lastRun.error.resetsAtMs`.

With several accounts and no known reset, show no date. With one account or no snapshot, the failed account's own date still applies to that account. Never schedule a retry by `poolReset`.
