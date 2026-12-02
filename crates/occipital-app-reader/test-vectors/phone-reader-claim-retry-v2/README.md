# phone-reader-claim-retry-v2

A claim read that is answered with an error instead of a verdict. A
`session.transcript_page` (or watch) that carries `claim` is answered one of
two ways:

- **a verdict:** the result has `claim` (`matched`, `diverged`,
  `cursor_expired`, `outside_window`) or `unchanged: true`;
- **an error:** the result has no `claim`, only
  `{error: {code, message, terminal}, diagnostics?}`.

`terminal` says what the app does next:

- **`terminal: false`** (`observation_unstable`): send the same claim again
  shortly, keeping the held copy and `heldCopy`. The chat changed while the
  reader looked at it twice, as during a run, so it couldn't say whether the
  held page is current. Nothing about the held page is wrong.
- **`terminal: true`** (`invalid_claim` here; `identity_unsupported`,
  `harness_mismatch` and `session_unknown` take the same form): this claim
  will never be answered. Read full pages instead of claiming.

Each `NN-*.request.json` is the app's request and `NN-*.json` the reply bytes
it receives, served through Occipital's real handlers. The chat is a test
Broca session, because a live one can't be made to change between two reads
on demand. All values are synthetic. The test
`app_reader::broca::tests::claim_retry_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change.

| Files | Case |
|---|---|
| `01-newest-page` | The newest page the app holds, read with `acceptHeldCopy`. Its `version`, rows and `heldCopy` make the claim in `02` to `04`. |
| `02-claim-unstable` | The claim while the session changes between every two reads: `observation_unstable`, `terminal: false`. No `claim`, `version` or `heldCopy`. |
| `03-claim-retried` | The same request bytes sent again once the session holds still: `claim: "matched"`, from the copy the app still holds. |
| `04-claim-refused` | A claim without `sinceMessageId`: `invalid_claim`, `terminal: true`. |

## Also an error frame

A reader can also refuse a claim read the usual way, as an error frame rather
than a result: `{"code": "observation_unstable", "message": …}`. That error
frame means the chat's stored history moved between two of the reader's own
reads of it. Treat it as
`terminal: false` above: send the claim again shortly.

## What changed from v1

v1's claims were reversed: they named the newest held message as
`heldFloorMessageId` and the oldest as `sinceMessageId`. A page lists its
rows oldest first, so the floor is the oldest held message (`old-a`) and
`sinceMessageId` the newest (`m22`), as the apps send them. The reads now ask
for `limit: 100`, as the apps do. The answers take the same forms.
