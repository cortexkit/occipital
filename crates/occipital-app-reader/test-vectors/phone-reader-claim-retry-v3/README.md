# phone-reader-claim-retry-v3

How a claim read is answered while a chat changes, and when it's answered with
an error. This set replaces `phone-reader-claim-retry-v2`, which stays
published unchanged.

## What changed from v2

**A claim on a busy chat gets its verdict at once.** Chat Views used to read a
page again when anything happened in the chat meanwhile, and answered
`observation_unstable` when something happened during both reads. A runner moves
its history's version whenever it changes a stored message, so an unchanged
version vouches for the held rows by itself. What the chat gained during the
read arrives with the next notice or read, as before. In the same way, a page
read on a busy chat keeps its `version` and `activityToken`, and no longer asks
the app to drop its token (`discardActivityToken`).

**The retryable error is now rare.** It comes only when the stored history was
rewritten between the reader's own reads, and it comes as an error frame, the
form v2's README described in words.

## The answers

- **a verdict:** the result has `claim` (`matched`, `diverged`,
  `cursor_expired`, `outside_window`) or `unchanged: true`;
- **an error frame** `{"code": "observation_unstable", "message": ...}`: send the
  same claim again shortly, keeping the held copy and `heldCopy`. Nothing about
  the held page is known to be wrong;
- **an error in the result**, `{error: {code, message, terminal}, diagnostics?}`:
  with `terminal: true` (`invalid_claim` here; `identity_unsupported`,
  `harness_mismatch` and `session_unknown` take the same form) this claim will
  never be answered, so read full pages instead. Keep reading `terminal: false`
  as the error frame above. No runner Chat Views reads today gets it, but the
  form stays in use for one that doesn't version its history.

## The files

Each `NN-*.request.json` is the app's request and `NN-*.json` the reply bytes
it receives, served through Chat Views' real handlers. The chat is a test
session on Model Runner, because a live one can't be made to change between two
reads on demand. All values are synthetic. The test
`app_reader::broca::tests::claim_retry_samples` in `occipital-module` serves
every request again and fails if a reply's bytes change.

| Files | Case |
|---|---|
| `01-newest-page` | The newest page the app holds, read with `acceptHeldCopy`. Its `version`, rows and `heldCopy` make the claim in `02` to `05`. |
| `02-claim-busy` | The claim while the chat changes between every two reads: `claim: "matched"`. |
| `03-claim-unstable` | The same request bytes while the stored history is rewritten between every two reads: the error frame `observation_unstable`. |
| `04-claim-retried` | The same request bytes once the rewrite is over: `claim: "cursor_expired"` with the page again, because the history has another version. |
| `05-claim-refused` | A claim without `sinceMessageId`: `invalid_claim`, `terminal: true`. |

`SHA256SUMS` covers every file but this README.
