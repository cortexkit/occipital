# `session.head` with the last run's error cause

Replies of the real `session.head` handler, recorded by
`catalog_trust::tests::a_run_keeps_its_period_and_ends_with_the_refusals_cause` at
Thalamus commit ce0e76906d (runner contract 0.10.54). Synthetic data only.

New member: `last_run_error.cause`, a string, present only when the run's own error has one.

| File | `last_run_error.cause` |
| --- | --- |
| `catalog_withdrawn.session-head.json` | absent |
| `catalog_replaced.session-head.json` | `model_list_replaced` |
| `catalog_unchecked.session-head.json` | `trust_record_unreadable` |

Other causes follow the runner contract's error table, for example a host's own refusal code.
