# phone-reader-watch-continues-v2

This set supersedes `phone-reader-watch-continues-v1`, which stays frozen. One
rule changes: on `matched`, the watch moves its claim's floor to the answer's
`vouchedFromMessageId`. Files `01` to `03` are byte-identical to v1, and `04`
is new: it is the first notice computed against the moved floor.

One transcript watch that goes on after a `diverged` notice. The app keeps the
watch open after every notice that carries a `resync` or `newTurns`, updates
what it holds, and never reopens the watch for it.

A Broca chat stores a step before its tool calls run, so a call's row gains
its result a moment later under the same page version. The watch then answers
`diverged` from that row. After sending a notice, the watch moves its own
claim to what the app holds once it applies that notice, and computes the next
notice against it:

- every notice: `heldVersion` becomes the notice's `version`;
- a claim verdict: `heldCopy` becomes the notice's `heldCopy`, or is dropped
  when it names none;
- `diverged`: `heldFloorMessageId` becomes `vouchedFromMessageId` when the
  notice has one, else it stays; `sinceMessageId` becomes the newest message of
  `resync`;
- `cursor_expired` and `outside_window`: the `resync` page is the new
  baseline, its oldest message the floor and its newest the since; an empty
  page clears both;
- `matched`: `heldFloorMessageId` becomes `vouchedFromMessageId`, the oldest
  row the answer compared, and `sinceMessageId` becomes the last of
  `newTurns`.

A `matched` answer vouches from a row above the claimed floor whenever the rows
from that floor to the newest no longer fit the page the watch reads (its
`limit`). In a busy chat that is most turns. Rows below the vouch are outside
that page, so no later answer would compare them either.

Each notice carries `answers`, the claim it was computed against, so an app can
check it holds the same. A watch ends by itself only when even the newest
message can't fit in a notice: that notice has no `resync`, and the app reads
the page and opens a new watch.

## Files

- `01-page`: the newest page an app holds while the call runs (`m40`, `m41`),
  read with `acceptHeldCopy` and a `limit` of 4.
- `02-watch-diverged`: the watch the app opens with that page as its claim, and
  its first notice once the call's result and the answer landed: `diverged`,
  with a `resync` of `m41` to `m43`. It names no `vouchedFromMessageId`, so the
  floor stays `m40`.
- `03-watch-matched`: the same watch's next notice, after a new message
  `m44`: `matched`, with `m44` as its new turn. Its `answers` is the first
  notice's `version` and `heldCopy`, floor `m40`, since `m43`. Five rows no
  longer fit a page of four, so it vouches from `m41`.
- `04-watch-matched-from-vouch`: the next notice, after `m45`: `matched`,
  with `m45` as its new turn. Its `answers` has floor `m41`, since `m44`, and
  `03`'s `version` and `heldCopy`.

Each `.json` file is the reply or notice Occipital's real request handling
sends; each `.request.json` is the request, the same watch request for every
notice. `SHA256SUMS` covers every file but this README.
