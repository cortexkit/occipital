# phone-reader-tool-live-v2

This set is `phone-reader-tool-live-v1` with two files added: the view's row
and page templates, read by digest (`12-template-row`, `13-template-page`), so
a reader can evaluate them over the served data. Every other file is v1's
bytes.

A command as it runs, then as it ends. While a call runs, its provider may
write two new things for it (tool-display 0.1.18):

- a **start record**: what the provider knew when the call started, such as
  a command's description. It holds only fields the view's record schema
  declares, never `durationMs`, `outcome` or any other standard field.
- **live output**: what the call has produced so far, numbered by `seq`. Each
  write with a higher `seq` replaces the one before.

When the call ends, the record takes the start record's place, and the
detail takes the live output's place.

## What Chat Views serves

- `session.tool_records` serves the start record as `start`, only while the
  call has no record. Once the record arrives, `start` is never served again,
  so data that arrives late never replaces final data. A page reads it as
  `view.start`.
- `session.tool_detail` serves the live output as `live`, with its `seq`, only
  while the call has no detail. That includes the last body kept for a call
  whose provider never wrote a detail. A page reads it as `view.live`.
- `session.tool_records_watch` with `acceptLive: true` adds a notice
  `{callKey, liveSeq}` when live output grows, naming the newest `seq`. It
  sends one notice per call for each 250 ms of writes, so a burst of writes is
  one notice. The app reads the body with `session.tool_detail`. A watch
  without `acceptLive` is never told about live output. A start record, the
  record and the detail are announced to every watch as `{callKeys}`, as
  before.

Chat Views now advertises `start: true` and `max_live_bytes: 65536` in its
`role.describe` (`tool_display`), which is how providers know they may write
both.

## Files

The chat is on Model Runner, which stores a step before its calls run, so
the page holds the call while it runs.

- `01-page`: the running call, with its key and tool version.
- `02-views`: the view. Its record schema declares `description` (a `label`,
  short text a person reads) and `exitCode`. Its page draws
  `view.detail.output ?? view.live.output`.
- `03-watch-open`: a watch with `acceptLive: true` says it is listening.
- `04-watch-start`: the start record is stored, and the watch names the call.
- `05-records-running`: the call has no record, so its start record is
  served as `start`.
- `06-watch-live`: live output was written twice (`seq` 1 and 2) within one
  gathering window, and the watch names only `seq` 2.
- `07-detail-live`: the detail read answers the live output with `seq` 2.
- `08-watch-record`: the command ended and its record is stored.
- `09-records-ended`: the record is served, and `start` is gone.
- `10-watch-detail`: the detail is stored, which drops the live output.
- `11-detail`: the detail read answers the detail. A live write that arrived
  after it (`seq` 3) was answered `already_stored`, kept nowhere and announced
  to no watch.
- `12-template-row`, `13-template-page`: the row and page templates the view
  names, from `display.template`.

The command, its output and the pin are invented.
