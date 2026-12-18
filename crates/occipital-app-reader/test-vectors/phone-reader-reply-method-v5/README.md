# phone-reader-reply-method-v5

This set replaces `phone-reader-reply-method-v4`, which stays frozen with the versions before it. Simple pages now name Simple rule 5 (`:simple:5`). The Simple view now shows every text part with words of a reply whose method is `text`, wherever it sits in its turn, and, with no method recorded, every text part with words of the reply that ends a turn with no `say` message in it. Rule 4 showed only the last text of a turn's last reply. Files 01 to 14 are v4's under the new versions; their rows read the same. Cases 15 and 16 are new: a turn recorded `"text"` that speaks between its calls, read in the Simple view while it runs (`15-text-turn-running-simple-page`) and once it has ended (`16-text-turn-ended-simple-page`), beside a turn of the same shape recorded `"say"`, which shows only its message. A block of only spaces shows nothing. The runner's history counter moves from 7 to 8 between them.

What v4 said, still true:

This set replaces `phone-reader-reply-method-v3`, which stays frozen with v1 and v2. Its cases are v3's. The ordered watch notices and reads (08, 09 and 11) now also name their live view's `mode` (`"ordered"`) beside their `ring`, as `phone-reader-ordered-v8` explains. The chat's runner declares `block_order`, as every runner whose blocks the ordered feed carries does.

What v3 said, still true:

This set adds cases 12 to 14 to `phone-reader-reply-method-v2`, which stays frozen with v1. Files 01 to 11 are byte-identical to v2's. Cases 12 and 13 add a turn with no run ids at the end of the history: once the history ends there and no run is going, nothing can join that turn, so Chat Views counts it as ended at once. Before, it waited for a next message. Case 14 reads the first chat's newest page asking for both `turnEnds` and `turnSaid`, as the apps read a chat.

How each reply was meant to reach the person, as the apps read it from Chat
Views. A runner declaring `reply_method` records with every reply the method
of the plan in force for the step that wrote it (runner contract §9.28):

- `"say"`: the agent answers through prefrontal's `say`, so its plain text is
  work notes.
- `"text"`: its plain text is the agent's words to the person.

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

When a turn's method is unknown, the apps show the plain text of its last
reply only when the turn sent no `say` message. A turn can start pages before
its end, so Chat Views decides it. With `acceptTurnSaid: true` on
`session.transcript_page` or `session.transcript_watch`, a reply carries a
top-level map, by the id of the row that ends each turn it covers:

```json
"turnSaid": {"m6": true, "m10": false}
```

- A turn is a run, ending at the row the runner marks as the run's last. In
  imported history with no run ids, it runs from a person's message to the
  last reply before the next person's message or run message, and has ended
  once that next message is read, or once a read reaches the history's
  newest message while no run is going and the history is fully taken in.
- Only a turn whose method is unknown is named. A turn whose last row records
  `"text"` or `"say"` needs no answer from Chat Views.
- Chat Views reads a turn back from the runner when it starts before the rows
  a reply holds, up to 2,000 messages. A row it hasn't read whole is not named:
  absent means undecided, never `false`.
- The map covers rows as `turnEnds` does: a page covers its rows, and the
  answer to a claim (an app's request to resume a chat it holds) covers every
  row it compared with the app's copy. It sits beside the rows, since a row
  becomes a turn's end in place when its run ends. So it changes neither the
  page's version nor `heldCopy`, the name of the copy a claim is checked
  against. It is left out when it names no row.

## The Simple view

The Simple view also shows the agent's plain words: every text part with
words of a reply whose method is `"text"`, wherever it sits in its turn, so
nothing waits for the turn's end, and, with no method recorded, every text
part with words of the reply that ends a turn with no `say` message in it. A
block of only spaces shows nothing. The view's version ends `:simple:5`.

## Live words

Each `display` frame, `say` text frame and baseline carries the `replyMethod`
of the step writing it, as it carries `richUi`, absent when unknown: on the
ordered feed too, and in a baseline on each live block of `blocks[]` and each
message of `messages[]`. A run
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
  and `m14`'s messages, and the plain answers `m2`, `m10` and `m12`, each
  trimmed to its text. `r1`'s note `m6` stays out, since `r1` sent a message.
- `06-watch-*`: a display watch while run `r5` streams. Its first words carry
  `"text"` (the run started under it); a plan applied between steps clears the
  method (`reply_method_changed` with `null`), so the next words carry none;
  the next apply sets `"say"`.
- `07-baseline`: a display read without a cursor then: its baseline frame
  carries `"say"`.
- `08-ordered-watch-*`: an ordered watch (`acceptOrderedFrames`) while run
  `r6`, under `"say"`, writes a note (block 0, `text`) and then starts a `say`
  message (block 1, `message`). The `block` frames carry no method; each
  `display` frame, the note's words and the message's text alike, carries
  `"say"`.
- `09-ordered-baseline`: the ordered feed's baseline then. Each live block in
  `blocks[]` carries `replyMethod` beside its text: the note and the message
  so far, both `"say"`.
- `10-message-baseline`: the plain feed's baseline then. Its `frame` (the
  note's words) and each entry of `messages[]` (the message being written)
  carry `"say"`.
- `11-ordered-watch-*`: the same ordered watch goes on. `m21` is stored, a
  plan applied before the next step sets `"text"`
  (`reply_method_changed`), and the next step's words (`m22`, block 0)
  carry `"text"`.
- `12-imported-newest-page`: another chat, holding only imported history with
  no run ids, a question and its answer, with no run going. `turnSaid` names
  the answer `m2: false`, since its turn sent no `say` message. The request
  asks for `turnEnds` too, which is left out: no message has a run id. A row
  `turnSaid` names always ends its turn, so the app takes the end from it.
- `13-imported-simple-page`: so its Simple view shows the answer.
- `14-newest-page-turn-ends`: the first chat's newest page asking for both.
  `turnEnds` is `["m6", "m10", "m12", "m16"]`, the rows that end their runs.
  `turnSaid` is `{"m2": false, "m6": true, "m10": false}`: `m2` ends a turn
  with no run ids, so only `turnSaid` names it; `m12` and `m16` record their
  method, so it names neither.

Each `.json` file is the response body or watch notice, and each
`.request.json` file is the request. `SHA256SUMS` covers every file but this
README.
