# broca-tool-result-cut-v2

Model Runner 0.4.260 plus the llm-runner 0.10.43 / conformance kit 0.19.45 bump (cut note
on its own line, singular counts). Recorded on the Linux build server by the same recorder as v1:

    BROCA_TOOL_RESULT_CUT_SAMPLES="$PWD/<out-dir>" \
      scripts/linux-test.sh 'package(=broca-module-serve) & test(=tool_result_cut_is_resent_unchanged_after_restart)'

(test `tool_result_cut_is_resent_unchanged_after_restart` in
`crates/broca-module-serve/tests/tool_result_cut_samples.rs`).

Each case writes three files:

- `<case>.display.json`: the display tool result part from `session.history` (form display),
  with its `cut` member.
- `<case>.entries.json`: the raw `session.read` response.
- `<case>.session-entries.json`: the `session.entries` response a compaction provider reads
  (detail full).

## Cases

- `cut-on.*`: v1's case, unchanged. 2,000 empty lines then one 65,537-byte line. The kept text
  (the 2,000 `\n`) already ends a line, so the note follows it with no added newline:
  `...\n[The runner cut this result: 1 more line (65537 bytes) was left out.]`.
  `cut` is `{"lines_omitted":1,"bytes_omitted":65537}`.
- `cut-line.*`: new in v2. One 51,201-byte line. The 51,200 kept bytes don't end a line, so
  Model Runner adds a `\n` and the note starts its own line, with the singular byte count:
  `xxx...x\n[The runner cut this result: 0 more lines (1 byte) were left out.]`.
  `cut` is `{"lines_omitted":0,"bytes_omitted":1}`.

Results stored before this change keep the inline note they were stored with; nothing is
re-rendered.

`SHA256SUMS` covers every file here except itself.
