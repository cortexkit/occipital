# AFT provider views for Occipital and the apps

AFT source: PR #1978 at commit `2420df8c960357d7a80405ed4a65dad8b8ea7f42`. The shared Occipital catalog digest is
`sha256:91c70fc8da7937f8c1acfa4d7b41c0ac4a716fde3a224d14124b65bcaaedc0e1`.

## Changes since v2

Hashline edit pins now serve Hashline-specific row and page templates. The
move record reports `movedCount: 1` and the destination path; its detail
frame carries both the source and destination paths. The plain PUT and
two-file Hashline patch are new cases.

When Shells is unavailable and there is no separate reader `view.output`,
the Bash page draws retained stdout and stderr from the display detail.
The recorder evaluates the terminal Bash pages with those projections
absent and checks that the rendered code block contains both streams.

## Recording

Run `subc::rich_ui::display::tests::reader_samples::record_aft_provider_views_v3` explicitly:

```sh
cargo test -p aft-subc --lib record_aft_provider_views_v3 -- --ignored --test-threads=1 --nocapture
```

The test invokes AFT's native bash, edit, hashline-edit, write, read and
apply-patch handlers. It uses the same display lifecycle entry points as the
`rich_ui` display tests and passes their publications through the production
`Outbox`, so each saved frame is the canonical `display.write` request AFT
sends. Background notice bytes come from the real completion queue and the
production notice recorder. JSON display and notice bodies are never written
by hand. All project roots are temporary and all file contents are synthetic.

The recorder calls `tool.catalog` through AFT's Occipital management route
and the real `tool.views` answer handler for all 36 served pins. It
runs 226 evaluations through occipital-lang 0.1.19's
`evaluate_template`: `ToolRow` and `ToolPage` for tools, with notice context
enabled for notices. Every record and completion is checked against the
record schema of the pin named in the frame. A mismatch fails with the
offending body and schema; no field is removed to make a sample fit.

## Layout

- `tool-catalog/default.json`: the full reply for Chat Views' unparameterized
`tool.catalog` read. `head.json`, `worker.json` and `reader.json` capture
the same operation with the corresponding explicit `preset` argument.
All four retain AFT's `generation` and `catalog_digest`.
- `tool-views/`: one one-pin `tool.views` answer per served legacy, versioned
and `nv1:aft:*` pin. Colons in pins become underscores in filenames.
- `calls/<case>/input.json`: the tool-call input. `001-*.json`, `002-*.json`,
etc. are every display request in emission order, named by kind.
- `notices/bash-finished.json` and `notices/bash-failed.json`: the canonical
notice records for real background completions.
- `SHA256SUMS`: sorted SHA-256 hashes of every other file, with paths relative
to this directory. The recorder prints the manifest's own SHA-256.
Timings and task IDs may vary on subsequent recordings.

The 11 call cases are `bash-finished`, `bash-failed`, `bash-running`
(captured after output starts but before completion; live bytes are not sent
in a `display.write`), `bash-stopped` (stopped by a person), `edit`
(one `edits[]` replacement), `edit-hashline-move`, `edit-hashline-put`,
`edit-hashline-patch` (two files), `write` (new file),
`read-30-lines`, and `apply-patch` (two files). Read has no display view and
AFT emits no `display.write` for it, so that case intentionally contains only
its input.
