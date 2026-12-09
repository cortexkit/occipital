# Run-start plan reconcile replies

These are unmodified JSON reply bodies captured by the `broca-module` session-store tests, read as the session owner. `before` is after the refresh is accepted and before the next run starts; `after` is after that next run completes. `run.status` names the first run in the `before` capture and the next run in the `after` capture. Storage identities, cursors and wall-clock values are specific to these runs; the captures are examples, not golden inputs for other sessions.

| Fixture | What to check |
| --- | --- |
| `ttl-lapse` | The recorded request on a route with a reported lifetime is older than that lifetime. The next run applies the pending generation with `applied_by: "fold"`; the pending section is gone. |
| `six-hours` | The pending change is more than six hours old, but the fixture has no cache clock. The next run keeps the applied generation and leaves the change pending. |
| `no-note-form` | The route has no confirmed form for a system-text note. The next run sends no note, keeps its old system text, and leaves the change pending. |

In both waiting fixtures, `session.baseline` is byte-identical across the two reads. In `ttl-lapse`, `baseline.applied_generation` moves from `0` to `1`, `baseline.pending` is removed, and `baseline.effective` appears. `run.status` is byte-identical in each pair; `session.head` advances its history, last-run, and usage fields, with no change to the reply shape.

Regenerate from a test checkout by exporting `BROCA_RIDING_POINT_SAMPLES` to an output directory and running:

```sh
nice -n 10 env CARGO_INCREMENTAL=0 cargo nextest run --locked -p broca-module --lib \
  -E 'test(six_hours_do_not_force_a_pending_plan_to_apply) | test(a_system_change_on_a_route_without_a_form_waits) | test(a_reported_cache_lapse_reconciles_the_pending_plan)'
```

Verify the captured bytes from this directory with `shasum -a 256 -c SHA256SUMS`.
