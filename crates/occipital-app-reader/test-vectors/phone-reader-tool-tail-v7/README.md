# phone-reader-tool-tail-v7

This set replaces `phone-reader-tool-tail-v6`. The tool catalog changed in
place again: `Fact` gained an optional `detail` (an id or a code drawn beside
its value), and a row's `ToolHeader` may now sit alone in a `Slot` so it can
read the record. So its digest is now
`sha256:91c70fc8da7937f8c1acfa4d7b41c0ac4a716fde3a224d14124b65bcaaedc0e1`, and
v6's (`sha256:ec7d5336…`) is no longer accepted. Only the digest in `02-views`
changes. Every other file is v6's bytes.

A command whose row shows its last output lines (tool-display 0.1.12,
`text_lines`). The lines are a completion-only field: the view declares them
in its record schema's `completion_fields`, a record never carries them, and
the completion carries them once the command has answered.

## The field

- `display.views` serves the view's `recordSchema` with
  `completion_fields: {tail: "text_lines"}`, beside the ordinary `fields`.
- `session.tool_records` serves the completion with `tail` as the provider
  wrote it: zero to three lines, each `{text, tone?}`. `text` is 1 to 200
  characters with no control characters, and `tone` is `muted` or `danger`.
  A line without a tone uses the default tone.

A reader that checks a completion against its view's schema must know
`completion_fields`. If it doesn't, it refuses the completion for its
undeclared field, and the row stays without its completion.

## Files

- `01-page`: the newest page. The call carries its key and tool version, which
  joins the completion to it.
- `02-views`: the view, with the completion-only field in `recordSchema`.
- `03-records`: the completion, with three lines: one in the default tone,
  one `muted` and one `danger`.

The command, its output and the pin are invented.
