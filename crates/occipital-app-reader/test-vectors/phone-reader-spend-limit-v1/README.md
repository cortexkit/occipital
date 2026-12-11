# phone-reader-spend-limit-v1

What the apps receive for a run paused because it reached a spend limit, a
budget the person set for one agent, a project, a sign-in or overall. The
runner contract names the limit on the head as `last_run_spend_limit` (from
0.10.22), and Occipital passes it to the apps as `lastRun.spendLimit`, beside
`state: "paused"`, `reason: "spend_limit"` and the wait (`awaits.party:
"runner"`, the runner resumes the run by itself).

`spendLimit` has:

- `scope`: `alfonso` (one agent), `project`, `sign_in` or `overall`;
- `id`: the agent, project or sign-in the limit covers, absent for an overall one;
- `period`: `day` or `month`;
- `limitNanos` and `spentNanos`: the limit and what was spent this period, in
  US nanodollars (a billionth of a dollar), at most 2^53 - 1;
- `resetsAtMs`: when the period ends and the limit resets;
- `cardId`: the person's approval card for this pause, while it is open.

The runner removes the limit from the head once the run resumes or ends, so
the finished run's `lastRun` has none. A limit Occipital can't read, such as
one naming a scope or period added later, is left out, and the pause shows
without it.

| File | What the app receives |
| --- | --- |
| `01-last-run-paused-card-open.json` | `lastRun` of a run paused at a project's daily limit, with the approval card `example-card` open |
| `02-last-run-paused-no-card.json` | `lastRun` of the same pause with no card open: no `cardId` |
| `03-last-run-resumed-and-finished.json` | `lastRun` of the same run after it was allowed to go on and finished: no `spendLimit` |

Every `lastRun` is built from Model Runner's recorded `session.head` reply,
copied unchanged into
`occipital-module/tests/data/broca-spend-limit-writer-v1/`. It's served on
every read that carries session facts (newest page, claim, details and
transcript watch), checked by
`occipital-module/src/app_reader/broca/tests/spend_limit_samples.rs`.
`SHA256SUMS` lists every file but this README.
