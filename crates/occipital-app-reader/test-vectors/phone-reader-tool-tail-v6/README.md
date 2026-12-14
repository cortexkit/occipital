# phone-reader-tool-tail-v6

This set replaces `phone-reader-tool-tail-v5`. The tool catalog changed in
place: a call's row now starts with a `ToolHeader` and holds at most one block
after it, and shows no time; a page cuts no text and holds at most one
`OpenItem`; five icon names for `ToolHeader`'s `icon` (`checklist`, `worker`,
`reader`, `stamp`, `memory`) and twelve page-only parts were added. So its
digest is now
`sha256:ec7d53365fa0d805076e5d8b4e73a09f62b9368395459a1c4ebbc2f44bec4296`, and
v5's (`sha256:fca1248f…`) is no longer accepted. The sample row now starts
with a `ToolHeader`, which changes its template digest in `02-views`. Every
other file is v5's bytes.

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
