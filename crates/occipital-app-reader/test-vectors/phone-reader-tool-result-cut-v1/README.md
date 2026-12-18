# phone-reader-tool-result-cut-v1

How Chat Views serves a tool result that Model Runner cut at intake (runner contract 0.10.39). Model Runner cuts a result over 2,000 lines or 51,200 bytes and keeps the start of it, followed by one notice line, `[The runner cut this result: <L> more lines (<B> bytes) were left out.]`. The runner bodies are Model Runner's recordings of one oversized result, `broca-tool-result-cut-v1` (copied byte for byte into `crates/occipital-module/tests/data/`), fed through Chat Views' real handlers.

- **Cut (`cut-on`):** the stored output stays plain text, with the notice as its last line. The runner records the `cut` counts beside the output, and Chat Views doesn't pass them on. The call reads as one that succeeded (`isError: false` on an exact read). Its `content` is the text the model was given, ending with the notice, and `outputBytes` counts that text.
- **Discarded (`cut-off`):** today's rule, while the cut is switched off. The result is replaced by the runner's `tool_result_too_large` error. The call reads as failed (`isError: true`), and its `content` is the error as the model was given it.

A page row carries no `content`. An app reads it with an exact read of the message holding the call (`messageOrdinal`).

## Files

- `01-cut-on-page`: the newest page of the chat whose result was cut.
- `02-cut-on-exact`: the exact read of the message holding that call.
- `03-cut-off-page`: the newest page of the chat whose result was discarded.
- `04-cut-off-exact`: the exact read of the message holding that call.

Each `.json` file is the response body, `{"result": …}`, and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
