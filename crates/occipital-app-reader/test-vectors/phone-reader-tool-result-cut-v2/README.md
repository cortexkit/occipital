# phone-reader-tool-result-cut-v2

How Chat Views serves a tool result that Model Runner cut at intake (runner contract 0.10.43). Model Runner cuts a result over 2,000 lines or 51,200 bytes and keeps the start of it, followed by the note `[The runner cut this result: <L> more lines (<B> bytes) were left out.]`, which says `1 more line ... was` and `1 byte` when it counts one. The runner bodies are Model Runner's recordings `broca-tool-result-cut-v2` (copied byte for byte into `crates/occipital-module/tests/data/`), fed through Chat Views' real handlers.

**What changed from v1:** the note starts a line of its own. When the kept text already ends a line, the note follows it directly; when it doesn't, Model Runner adds a `\n` before the note. Counts of one are singular. There is no discarded case: Model Runner now cuts every oversized result.

- **`cut-on`:** v1's result, 2,000 empty lines and then one 65,537-byte line. The kept text ends a line, so the `content` ends `\n[The runner cut this result: 1 more line (65537 bytes) was left out.]`.
- **`cut-line`:** one 51,201-byte line. The kept 51,200 bytes don't end a line, so the `content` ends `x\n[The runner cut this result: 0 more lines (1 byte) were left out.]`.

In both, the call reads as one that succeeded (`isError: false`). Its `content` is the text the model was given, and `outputBytes` counts that text. The runner records the `cut` counts beside the output, and Chat Views doesn't pass them on. Apps show `content` as it comes and read no counts or wording from the note. A page row carries no `content`. An app reads it with an exact read of the message holding the call (`messageOrdinal`).

## Files

- `01-cut-on-page`, `02-cut-on-exact`: the newest page and the exact read of the message holding the call, for `cut-on`.
- `03-cut-line-page`, `04-cut-line-exact`: the same for `cut-line`.

Each `.json` file is the response body, `{"result": …}`, and each `.request.json` file is the request. `SHA256SUMS` covers every file but this README.
