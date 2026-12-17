# phone-reader-server-fallback-v1

A reply another model answered in place of the one asked for, recorded by the
host's server and stored by Third-Party Harnesses on OpenCode 2 and Pi, as
Chat Views serves it. The runner bodies are Third-Party Harnesses' synthetic
`thalamus-server-marker-display-v1` pairs (copied byte for byte into
`crates/occipital-module/tests/data/`), not live provider replies, fed through
Chat Views' real handlers.

Each stored reply holds four parts: an empty reasoning block the host wrote to
record the fallback (`0`), the model's own thinking (`1`), its reply (`2`) and
a second host block (`3`). The runner names `0` and `3` as host parts with the
code `server_fallback`, and records `model_fallback` with the models asked
for and answering, and no `by`, `category` or `cause`.

Chat Views serves:

- the row's parts without the two host blocks: the thinking and the reply;
- `modelFallback: {requested, answered}`, with neither `by` nor `cause`,
  since the runner recorded neither. OpenCode 2 names models with their
  provider (`anthropic/claude-opus-4-8`), Pi without.

This is the same projection as any reply whose host parts record a fallback
(`phone-reader-host-notes-v2`, `phone-reader-fallback-reason-v2`); this set
pins it for these two hosts' server markers.

## Files

- `01-opencode2-page`: the newest page of the OpenCode 2 chat.
- `02-pi-page`: the newest page of the Pi chat.

Each `.json` file is the response body, `{"result": …}`, and each
`.request.json` file is the request. `SHA256SUMS` covers every file but this
README.
