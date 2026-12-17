# phone-reader-reply-method-v1

How each reply was meant to reach the person, as the apps read it from Chat
Views. A runner declaring `reply_method` records with every reply the method
of the plan in force for the step that wrote it (runner contract §9.28):

- `"say"`: the agent answers through prefrontal's `say`, so its plain text is
  work notes.
- `"text"`: the turn's final plain text is the answer.

A reply written before runners recorded it has no method: unknown. The apps
read each row by its own method, never by today's plan, which only
`session.details` names (`messageTool`). The replies here are made up for the
set and fed through Chat Views' real handlers, before any runner writes the
method, so the apps can read it first.

## On rows

Each assistant row carries `replyMethod: "say" | "text"`, absent when
unknown. A call named `say` is drawn as a message when its row's method is
`"say"`, or when prefrontal's message record for the call exists (only
prefrontal's `say` writes one). Any other call named `say` is a tool card.

## `turnSaid`

When a turn's method is unknown, the apps show its final plain text as the
answer only when the turn sent no `say` message. A turn can start pages before
its end, so Chat Views decides it. With `acceptTurnSaid: true` on
`session.transcript_page` or `session.transcript_watch`, a reply carries a
top-level map, by the id of the row that ends each turn it covers:

```json
"turnSaid": {"m6": true, "m10": false}
```

- A turn is a run, ending at the row the runner marks as the run's last. In
  imported history with no run ids, it runs from a person's message to the
  last reply before the next person's message or run message, and has ended
  only once that next message is read.
- Only a turn whose method is unknown is named. A turn whose last row records
  `"text"` or `"say"` needs no answer from Chat Views.
- Chat Views reads a turn back from the runner when it starts before the rows
  a reply holds, up to 2,000 messages. A row it hasn't read whole is not named:
  absent means undecided, never `false`.
- The map covers rows as `turnEnds` does: a page its rows, a claim answer
  every row it compared. It sits beside the rows, since a row becomes a turn's
  end in place when its run ends, so it changes no version or `heldCopy`. It is
  left out when it names no row.

## The Simple view

The Simple view now also shows a turn's final plain answer: on the row that
ends a turn whose method is `"text"`, or unknown with no `say` message in the
turn, its final text, when that is the row's last part past its reasoning.
Text before a call is work in progress. The view's version ends `:simple:4`.

## Live words

Each `display` frame, `say` text frame and baseline carries the `replyMethod`
of the step writing it, as it carries `richUi`, absent when unknown. A run
starts with its plan's method; a plan applied between two steps changes it,
or clears it to unknown, for the run's later words. A watch that joins a run
already going takes the method from the runner's head. Stored rows keep their
own.

## The chat

- `m1`, `m2`: imported history with no run ids: a question and its answer.
- `m3` to `m6`, run `r1`, method unknown: the person asks; the agent says
  "Build passed." through `say` (prefrontal's record marks the call as its
  own), then ends with a note.
- `m7` to `m10`, run `r2`, method unknown: the person asks; the agent reads a
  file and ends with its plain answer. It sends no message.
- `m11`, `m12`, run `r3`, method `"text"`: a question and its answer.
- `m13` to `m16`, run `r4`, method `"say"`: the person asks; the agent says
  "Merged." through `say` and ends with `sent`.

## Files

- `01-newest-page`: every row. `m12` carries `"text"`, `m14` and `m16`
  `"say"`, the rest nothing. `m4` and `m14` hold `message` parts. `turnSaid`
  names `m2` (`false`), `m6` (`true`) and `m10` (`false`).
- `02-page-split-after-say`: only `m5` and `m6`. `r1`'s message is on the page
  before, so Chat Views reads the run back: `turnSaid` says `m6: true`.
- `03-page-split-no-say`: only `m9` and `m10`. `r2` sent no message; `r1`'s
  message before it is another turn's: `m10: false`.
- `04-newest-page-without-opt-in`: the same page without `acceptTurnSaid`:
  no `turnSaid`.
- `05-simple-page`: the Simple view. It shows the person's messages, `m4`'s
  and `m14`'s messages, and the final answers `m2`, `m10` and `m12`, each
  trimmed to that text. `r1`'s note `m6` stays out, since `r1` sent a message.
- `06-watch-*`: a display watch while run `r5` streams. Its first words carry
  `"text"` (the run started under it); a plan applied between steps clears the
  method (`reply_method_changed` with `null`), so the next words carry none;
  the next apply sets `"say"`.
- `07-baseline`: a display read without a cursor then: its baseline frame
  carries `"say"`.

Each `.json` file is the response body or watch notice, and each
`.request.json` file is the request. `SHA256SUMS` covers every file but this
README.
