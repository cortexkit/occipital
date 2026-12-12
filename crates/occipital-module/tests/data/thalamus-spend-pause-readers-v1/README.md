# Spend-pause reader samples — verified at 28c3edaf9e

These are the published `spend-pause-readers-v1` fixtures, not a new recording.
On Linux, `spend_pause_reader_samples_match_all_four_projections` passed at
`28c3edaf9e8316ce7cf4c2f8468cc1824b140963`. It compares all four live stand-in
projections to the fixtures after normalizing generated IDs.

- `run-status.json`: reply body for `run.status`.
- `run-result.json`: reply body for `run.result`.
- `run-paused.json`: `event` member of a `session.subscribe` frame.
- `session-head.json`: reply body for `session.head`. The spend limit is alongside
  `last_run_state`, not inside it.

Verify the JSON files with `shasum -a 256 -c SHA256SUMS` from this directory.
