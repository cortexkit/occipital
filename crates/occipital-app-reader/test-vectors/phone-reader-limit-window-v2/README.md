# phone-reader-limit-window-v2

This set replaces `phone-reader-limit-window-v1`, which stays frozen. Only
`04-last-run-seven-day-thalamus.json` changes. When routing refuses an account
because the whole pool is at its limit, its `reset_at_ms` is the time routing
asks again, not the provider's reset. The runner contract now keeps that time
out of `resets_at_ms` (as a wait in `retry_after_secs` only), and Thalamus
recorded the same run again under that rule. So that `lastRun` has
`retryAfterSecs` and no `resetsAtMs`, and an app shows the limit's name
without a reset time. Every other file is v1's bytes.

What the apps receive for a run that stopped on an account's usage limit when
the runner knows which limit it was. The runner contract names it with
`limit_window` (from 0.10.20), and Occipital passes it to the apps as
`lastRun.error.limitWindow`, beside `providerCode: "account_limit_exhausted"`
and the time it resets (`resetsAtMs`), so an app can say "5-hour limit ·
resets in 2 h 14 min".

The value is an open string. Today it's `five_hour`, `seven_day`, `monthly`
or `credit` (a spending or credit wall). An app words a value it doesn't know,
or an absent member, as a plain usage limit. Absent means the runner doesn't
know the window, never that no limit applied. It never decides a wait:
`resetsAtMs` and `retryAfterSecs` still do. Only a short lowercase identifier
passes; a value that reads like text never reaches the apps.

| File | What the app receives |
| --- | --- |
| `01-last-run-five-hour.json` | `lastRun` of a Model Runner chat stopped by Claude's 5-hour limit: `limitWindow: "five_hour"` |
| `02-last-run-seven-day.json` | `lastRun` of a Model Runner chat stopped by ChatGPT's weekly limit: `limitWindow: "seven_day"` |
| `03-last-run-window-unknown.json` | `lastRun` of a Model Runner chat stopped by a ChatGPT limit whose window the provider didn't name: no `limitWindow` |
| `04-last-run-seven-day-thalamus.json` | `lastRun` of a Thalamus chat whose run stopped when routing refused the account for its weekly limit: `limitWindow: "seven_day"`, routing's wait as `retryAfterSecs`, and no `resetsAtMs` |

Every `lastRun` is built from the runner's recorded `session.head` reply (its
`last_run_state` and `last_run_error`), copied unchanged
into `occipital-module/tests/data/broca-limit-window-v1/` and
`occipital-module/tests/data/thalamus-limit-window-v2/`. It's served on every
read that carries session facts (newest page, claim, details and transcript
watch), checked by
`occipital-module/src/app_reader/broca/tests/limit_window_samples.rs`.

A message waiting in the chat's `queuedSends` that is listed unsent because
that run ended carries no `limitWindow`: its `runnerCode` and `retryAfterMs`
are unchanged. Its wait is the same usage limit as the chat's `lastRun`.
`SHA256SUMS` lists every file but this README.
