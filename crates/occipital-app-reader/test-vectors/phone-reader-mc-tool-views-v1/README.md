# phone-reader-mc-tool-views-v1

Magic Context's tool views as the apps read them from Chat Views: the cards for
`ctx_expand`, `ctx_keep`, `ctx_memory`, `ctx_note`, `ctx_reduce` and
`ctx_search`. These designs reach the apps when Magic Context ships them.
Until then, a live chat draws these calls without a card.

Served by Chat Views' real handlers from Magic Context's recording
(`crates/occipital-module/tests/data/mc-tool-views-v1/`, copied byte for byte
from Magic Context's tag `mc-tool-views-v1`, commit `fae0c8ee`, path
`crates/mc-module/testdata/mc-tool-views-v1/`, whose SHA256SUMS digest starts
`7bae88ce8ab8e49e`; every name and text is synthetic). The recording has 7 tool versions, because `ctx_note` has two. For
each version it holds the `tool.views` answer and three calls, each with the
view of it the apps should see:

- `green`: the call's record, and its detail and declared reads where the tool
  has them.
- `red`: a failed call with its record.
- `legacy`: a stored result with no call key, so no display data joins it.

Here one Model Runner chat holds all 21 calls in that order, after the person's
message. The recording names each version's calls `fixture-green` and
`fixture-red`, so here each call's key is `<tool>-<version>-<case>`, such as
`ctx_note-1-green`. Each view goes through the checks a fetched view passes.
Each record and detail goes through Chat Views' real `display.write` from writer
`magic-context`. A stand-in provider answers each declared read with the answer
the recording's view shows. Chat Views' test checks that every served record,
detail and read answer equals the recording's view of that call.

- `01-page`: the newest page. A keyed call's tool part has its `callKey` and
  `schemaPin`. A legacy call has neither. A red call has `isError: true`.
- `02-views`: `display.views` for the 7 pins, from writer `magic-context`. Each
  has its row template, its page template (not `ctx_keep` or `ctx_reduce`, which
  draw a row only), record schema, template revision, summary words and declared
  reads. `ctx_memory` declares the read `memories` and `ctx_note` the read
  `notes`, both taking their ids from the record's `readIds`.
- `03-records`: `session.tool_records` for the 14 keyed calls: each `record`,
  and `detail: true` where a detail is kept.
- `04-detail-<key>`: `session.tool_detail` for each of the 6 green calls that
  keep a detail, such as `ctx_search`'s groups of hits. One hit is found by
  meaning alone and has no `spans`.
- `05-read-<key>-<read>`: `session.view_read` for the 3 green calls with a
  declared read, as an app makes it when it opens the call's page. The provider
  answers with the items now, one of them no longer found.
- `06-template-<tool>-<slot>-1`: `display.template` for each of the 10 row and
  page templates the views name by digest, once each, named after the first
  tool and slot that use it. Both `ctx_note` versions share theirs.
- `07-call-<key>`: an exact read (`session.transcript_page` with
  `messageOrdinal`) of the message holding each of the 14 keyed calls. The
  call's tool part carries its stored result whole as `content`, with
  `finishedAtMs`, `outputBytes` and, for a red call, `isError: true`. For a
  call with a declared read, it is the text the page keeps for an item the read
  no longer finds. A stored part carries no `phase`: a reader takes the call as
  answered because its result is there.

Each request is beside its reply as `<name>.request.json`; `SHA256SUMS` covers
every file but this README.
