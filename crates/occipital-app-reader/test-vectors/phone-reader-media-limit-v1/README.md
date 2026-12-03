# phone-reader-media-limit-v1

What the apps receive for a run that ended because the model request broke a
media limit: the pictures or files a message carried were more than the model
can take, and the runner's smaller retry couldn't get the request through.
The runner contract names this `media_limit_exceeded` (from 0.10.11), with
`class: "permanent"`. Occipital reads contract 0.10.13, so it passes the code
to the apps; a build on an older contract dropped it.

| File | What the app receives |
| --- | --- |
| `01-last-run-media-limit.json` | `lastRun` of a chat whose last run ended with `media_limit_exceeded` |
| `02-last-run-provider-code-only.json` | `lastRun` for the same refusal where the runner names only the provider's own code (`request_too_large`): a plain permanent failure with no `providerCode`, as every chat gets when its runner doesn't shrink media |
| `03-unsent-media-limit.json` | `queuedSends` with a message that waited behind that run: unsent, `reason: "error"`, `runnerCode: "media_limit_exceeded"`, and no wait (`retryAfterMs`), since the same request can't pass later |

The run errors are recorded: Broca's for both `lastRun` files (`before.json`
and `after.json` in `occipital-module/tests/data/broca-media-limit-error-1203/`),
and Thalamus's on OpenCode 2, Pi and Claude Code for the unsent message
(`occipital-module/tests/data/thalamus-run-media-limit-v1/`), which gives the
same waiting list on all three. Neither the broken limit (`detail.limit`), the
provider's own code nor the runner's message reaches the apps.

The `lastRun` files are served on every read that carries session facts
(newest page, claim, details and transcript watch), checked by
`occipital-module/src/app_reader/broca/tests/media_limit_error_1203.rs`. The
`queuedSends` file is what the waiting list holds once the runner says the
message's turn ended in that error, checked by
`occipital-module/src/app_reader/send/tests/run_media_limit_thalamus.rs`.
`SHA256SUMS` lists every file but this README.
